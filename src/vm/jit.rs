//! Translation of the functions marked for the JIT to machine code.
//!
//! Nothing here decides what is translated. The developer marks functions with
//! `#jit`; the compiler puts `JitMark` at their start and sets the module's JIT
//! flag. When the VM is created it translates exactly the marked functions of
//! the modules whose flag is set, unless the feature `jit` is disabled or the
//! host has no code generator. Everything else runs in the interpreter.
//!
//! The interpreter stays the reference. Generated code never reports an error
//! itself: wherever the interpreter could fail (overflow, zero divisor,
//! non-finite float, range checks) it hands the frame back at that instruction,
//! and the interpreter executes it and produces exactly its own error. Calls are
//! handed to the interpreter as well, which keeps frames, call depth, memory
//! accounting and security checks in one place; the caller continues in machine
//! code after the call returns.
//!
//! Instructions are charged per basic block before the block runs. A block runs
//! only if the whole block fits into the remaining quantum, stack allowance and
//! shared allowance; otherwise the interpreter continues instruction by
//! instruction, so pauses and budget errors happen at the same instruction as
//! without the JIT. A marked function that went back to the interpreter, for a
//! pause for example, re-enters machine code at its next loop iteration.
//!
//! Only macOS ARM64 has a code generator.
use super::{memory, Task, Vm};
use crate::jit_analysis::{analyze, decode, encode, Kind, Plan};
use crate::{Op, Result, Value};
use std::collections::BTreeMap;

#[cfg_attr(
    not(all(target_arch = "aarch64", target_os = "macos")),
    allow(dead_code)
)]
mod arm64;

/// Counters for tests and diagnostics.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct JitStatistics {
    /// Functions translated to machine code.
    pub compiled: u64,
    /// Functions that stay in the interpreter.
    pub rejected: u64,
    /// Times machine code was entered.
    pub entries: u64,
    /// Bytecode instructions executed as machine code.
    pub instructions: u64,
}

/// Whether this build has a code generator for the host.
pub(super) const SUPPORTED: bool = cfg!(all(target_arch = "aarch64", target_os = "macos"));

/// Total machine code of one VM.
#[cfg(all(target_arch = "aarch64", target_os = "macos"))]
const MAX_CODE_BYTES: usize = 64 * 1024 * 1024;

/// Exit kinds written by generated code into the exit record.
pub(super) const EXIT_RETURN: u64 = 1;
pub(super) const EXIT_BUDGET: u64 = 2;
pub(super) const EXIT_HANDOFF: u64 = 3;
pub(super) const EXIT_CALL: u64 = 4;

/// JIT position of an interpreter frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum JitFrame {
    /// The interpreter runs this frame.
    #[default]
    Interpreting,
    /// Machine code continues at this instruction: after `JitMark` or after a
    /// call it handed to the interpreter.
    Resume(usize),
    /// A loop jumped back to this instruction in the interpreter.
    BackEdge(usize),
    /// The function has no machine code: the interpreter keeps the frame.
    Never,
}

impl JitFrame {
    /// Whether the interpreter should ask the JIT before the next instruction.
    pub(super) fn pending(&self) -> bool {
        !matches!(self, JitFrame::Interpreting | JitFrame::Never)
    }
}

/// A translated function.
pub(super) struct Compiled {
    pub(super) plan: Plan,
    /// Machine-code offset of each block start.
    pub(super) entries: BTreeMap<usize, usize>,
    #[cfg(all(target_arch = "aarch64", target_os = "macos"))]
    pages: super::native_code_pages::CodePages,
}

enum Status {
    /// The code generator refused the function; it stays in the interpreter.
    Rejected,
    Compiled(Box<Compiled>),
}

/// JIT state of one VM.
#[derive(Default)]
pub(super) struct JitState {
    /// Set by `--disable-feature jit`.
    disabled: bool,
    functions: BTreeMap<(usize, usize), Status>,
    #[cfg(all(target_arch = "aarch64", target_os = "macos"))]
    code_bytes: usize,
    statistics: JitStatistics,
}

impl JitState {
    /// Whether machine code may run at all.
    pub(super) fn active(&self) -> bool {
        SUPPORTED && !self.disabled
    }

    pub(super) fn disable(&mut self) {
        self.disabled = true;
        self.functions.clear();
    }
}

/// What happened when machine code ran.
pub(super) enum JitOutcome {
    /// The function executed `Return` with this value.
    Returned(Option<Value>),
    /// The frame is back in the interpreter at its current position.
    Continue,
}

/// Enter machine code. Returns `false` where this host has no generator.
#[allow(unsafe_code)]
fn run(compiled: &Compiled, offset: usize, slots: &mut [u64], exit: &mut [u64; 4]) -> Result<bool> {
    #[cfg(all(target_arch = "aarch64", target_os = "macos"))]
    {
        if slots.len() != compiled.plan.slots() {
            return Err("JIT slot count".into());
        }
        // SAFETY: the code passed the JIT verifier for exactly plan.slots()
        // slots and a four-word exit record, `offset` is a recorded block
        // start, and both buffers stay alive and exclusively borrowed.
        unsafe {
            compiled
                .pages
                .invoke_jit(offset, slots.as_mut_ptr(), exit.as_mut_ptr())?;
        }
        Ok(true)
    }
    #[cfg(not(all(target_arch = "aarch64", target_os = "macos")))]
    {
        let _ = (compiled, offset, slots, exit);
        Ok(false)
    }
}

impl super::StackBudget {
    fn allowance(&self, shared: Option<u64>) -> u64 {
        self.fuel_remaining
            .unwrap_or(u64::MAX)
            .min(shared.unwrap_or(u64::MAX))
    }

    fn charge_many(&mut self, count: u64, shared: &mut Option<u64>) -> Result<()> {
        if count > self.allowance(*shared) {
            return Err("JIT instruction count exceeds allowance".into());
        }
        if let Some(remaining) = shared {
            *remaining -= count;
        }
        if let Some(remaining) = &mut self.fuel_remaining {
            *remaining -= count;
        }
        Ok(())
    }
}

impl Vm {
    /// Counters of translated functions and executed machine code.
    pub fn jit_statistics(&self) -> JitStatistics {
        self.jit.statistics
    }

    /// Translate the marked functions of every module whose JIT flag is set.
    pub(super) fn jit_prepare(&mut self) {
        if !self.jit.active() {
            return;
        }
        for module in 0..self.program.modules.len() {
            if !self.program.modules[module].jit {
                continue;
            }
            for function in 0..self.program.modules[module].functions.len() {
                if crate::jit_analysis::marked(&self.program.modules[module], function) {
                    self.jit_compile((module, function));
                }
            }
        }
    }

    /// The same conditions as native entries, restricted to what generated
    /// code can do: scalar operations without any profile that limits them.
    fn jit_allowed(&self, task: &Task, module: usize, function: usize) -> Result<bool> {
        let profile_limits = |names: &[String]| {
            names.iter().any(|name| {
                matches!(name.as_str(), "jit" | "int" | "byte" | "bool" | "float64")
                    || crate::features::loop_feature(name)
            })
        };
        if !self.references.turn_active()
            || task.trace.is_some()
            || !self.opcode_restrictions.is_empty()
            || profile_limits(&self.disabled_features)
            || self
                .restricted_type_instructions
                .range((module, function, 0)..=(module, function, usize::MAX))
                .next()
                .is_some()
            || task.frames.iter().any(|frame| {
                profile_limits(
                    &self.program.modules[frame.target.module]
                        .execution
                        .disabled_features,
                )
            })
        {
            return Ok(false);
        }
        let f = &self.program.modules[module].functions[function];
        if self.require_function_features(module, f).is_err()
            || self.check_vm_frame_types(f).is_err()
        {
            return Ok(false);
        }
        match &task.security {
            Some(security) => security.is_unrestricted(),
            None => Ok(true),
        }
    }

    fn jit_compile(&mut self, key: (usize, usize)) {
        let compiled = (|| -> Result<Compiled> {
            let plan = analyze(&self.program.modules[key.0], key.1)?;
            #[cfg(all(target_arch = "aarch64", target_os = "macos"))]
            {
                let code = &self.program.modules[key.0].functions[key.1].code;
                let generated = arm64::generate(&plan, code)?;
                arm64::verify(&generated.words, plan.slots(), &generated.entries)?;
                let bytes: Vec<u8> = generated
                    .words
                    .iter()
                    .flat_map(|word| word.to_le_bytes())
                    .collect();
                let remaining = MAX_CODE_BYTES.saturating_sub(self.jit.code_bytes);
                let pages = super::native_code_pages::CodePages::seal(&bytes, remaining)?;
                self.jit.code_bytes += pages.allocated_bytes();
                Ok(Compiled {
                    plan,
                    entries: generated.entries,
                    pages,
                })
            }
            #[cfg(not(all(target_arch = "aarch64", target_os = "macos")))]
            {
                let _ = plan;
                Err("no JIT code generator for this host".into())
            }
        })();
        let status = match compiled {
            Ok(compiled) => {
                self.jit.statistics.compiled += 1;
                Status::Compiled(Box::new(compiled))
            }
            Err(_) => {
                self.jit.statistics.rejected += 1;
                Status::Rejected
            }
        };
        self.jit.functions.insert(key, status);
    }

    /// Whether the budgets leave room for the deepest operand stack and every
    /// loop of the function. Without that room the interpreter runs, so a
    /// memory error happens at the same instruction as without the JIT.
    fn jit_headroom(
        &self,
        task: &Task,
        roots: &memory::Roots<'_>,
        depth: usize,
        loops: usize,
    ) -> bool {
        if self.limits.memory.task == usize::MAX
            && self.shared_memory_limit.is_none()
            && task.budget.memory_limit.is_none()
        {
            return true;
        }
        // A scalar is charged 64 bytes and a loop entry 32 bytes.
        let count = depth.saturating_add(loops.div_ceil(2));
        let mut extra = Vec::new();
        if extra.try_reserve_exact(count).is_err() {
            return false;
        }
        extra.resize(count, Value::Int(0));
        Self::task_size(task)
            .checked_add(super::value_size(extra.iter()))
            .is_some_and(|bytes| self.admit_task_bytes(bytes).is_ok())
            && memory::admit_stack_memory(task, |account| account.values(&extra)).is_ok()
            && self
                .admit_shared_memory(|account| {
                    roots(account)?;
                    account.task(task)?;
                    account.values(&extra)
                })
                .is_ok()
    }

    /// Run machine code for the current frame if it is at a position where
    /// that is possible. `None` leaves everything to the interpreter.
    pub(super) fn jit_step(
        &mut self,
        t: &mut Task,
        roots: &memory::Roots<'_>,
    ) -> Result<Option<JitOutcome>> {
        let Some(frame) = t.frames.last_mut() else {
            return Ok(None);
        };
        let pc = frame.pc;
        match frame.jit {
            JitFrame::Interpreting | JitFrame::Never => return Ok(None),
            JitFrame::Resume(at) | JitFrame::BackEdge(at) if at == pc => {}
            _ => {
                frame.jit = JitFrame::Interpreting;
                return Ok(None);
            }
        }
        if t.fuel == 0 {
            // Keep the position for the next quantum.
            return Ok(None);
        }
        frame.jit = JitFrame::Interpreting;
        let key = (frame.target.module, frame.target.function);
        if !matches!(self.jit.functions.get(&key), Some(Status::Compiled(_))) {
            frame.jit = JitFrame::Never;
            return Ok(None);
        }
        if !self.jit_allowed(t, key.0, key.1)? {
            return Ok(None);
        }
        let Some(Status::Compiled(compiled)) = self.jit.functions.get(&key) else {
            return Ok(None);
        };
        let plan = &compiled.plan;
        let Some(&offset) = compiled.entries.get(&pc) else {
            return Ok(None);
        };
        let Some(expected) = plan.stacks.get(pc).and_then(Option::as_ref) else {
            return Ok(None);
        };
        let frame = t.frames.last().ok_or("missing JIT frame")?;
        let base = frame.base;
        if t.stack.len() != base + expected.len() {
            return Ok(None);
        }
        let cost = (plan.block_end(pc) - pc) as u64;
        let limit = u64::from(t.fuel).min(t.budget.allowance(self.shared_fuel_remaining));
        if limit < cost {
            return Ok(None);
        }
        let new_loops = plan
            .loops
            .iter()
            .filter(|entry| !frame.loops.contains_key(&(**entry as u64)))
            .count();
        if !self.jit_headroom(t, roots, plan.max_depth, new_loops) {
            return Ok(None);
        }
        // Fill the slots: locals, operands, loop counters.
        let mut slots = Vec::new();
        slots
            .try_reserve_exact(plan.slots())
            .map_err(|_| "JIT slot allocation failed")?;
        slots.resize(plan.slots(), 0);
        let filled = (|| -> Option<()> {
            for (index, (value, k)) in frame.locals.iter().zip(&plan.locals).enumerate() {
                if let Some(k) = k {
                    slots[index] = encode(value, *k)?;
                }
            }
            // A string keeps its place on the interpreter's stack.
            for (depth, (value, k)) in t.stack[base..].iter().zip(expected).enumerate() {
                if *k != Kind::Text {
                    slots[plan.operand_slot(depth)] = encode(value, *k)?;
                }
            }
            for &entry in &plan.loops {
                let slot = plan.loop_slot(entry)?;
                slots[slot] = match frame.loops.get(&(entry as u64)) {
                    Some(&count) => u64::try_from(count).ok().filter(|c| *c != u64::MAX)?,
                    None => u64::MAX,
                };
            }
            (frame.locals.len() == plan.locals.len()).then_some(())
        })();
        if filled.is_none() {
            return Ok(None);
        }
        let mut exit = [0u64, limit, 0, 0];
        if !run(compiled, offset, &mut slots, &mut exit)? {
            return Ok(None);
        }
        let [executed, _, exit_pc, kind] = exit;
        let exit_pc = usize::try_from(exit_pc).map_err(|_| "invalid JIT exit position")?;
        let result = (|| -> Result<JitOutcome> {
            if executed > limit {
                return Err("JIT instruction count exceeds allowance".into());
            }
            let stack = plan
                .stacks
                .get(exit_pc)
                .and_then(Option::as_ref)
                .ok_or("invalid JIT exit position")?;
            if kind == EXIT_RETURN {
                let frame = t.frames.last().ok_or("missing JIT frame")?;
                let function =
                    &self.program.modules[frame.target.module].functions[frame.target.function];
                if !matches!(function.code.get(exit_pc), Some(Op::Return)) {
                    return Err("invalid JIT return position".into());
                }
                let value = match stack.last() {
                    Some(&k) => Some(decode(slots[plan.operand_slot(stack.len() - 1)], k)?),
                    None => None,
                };
                t.stack.truncate(base);
                return Ok(JitOutcome::Returned(value));
            }
            if !matches!(kind, EXIT_BUDGET | EXIT_HANDOFF | EXIT_CALL) {
                return Err("invalid JIT exit".into());
            }
            // Hand the frame back with the interpreter's own representation.
            let mut operands = Vec::new();
            operands
                .try_reserve_exact(stack.len())
                .map_err(|_| "JIT operand allocation failed")?;
            for (depth, k) in stack.iter().enumerate() {
                operands.push(if *k == Kind::Text {
                    // Machine code never moves a string: it is still where the
                    // interpreter left it when machine code started.
                    match t.stack.get_mut(base + depth) {
                        Some(value @ Value::String(_)) => std::mem::replace(value, Value::Int(0)),
                        _ => return Err("invalid JIT string position".into()),
                    }
                } else {
                    decode(slots[plan.operand_slot(depth)], *k)?
                });
            }
            let mut locals = Vec::new();
            locals
                .try_reserve_exact(plan.locals.len())
                .map_err(|_| "JIT local allocation failed")?;
            for (index, k) in plan.locals.iter().enumerate() {
                locals.push(k.map(|k| decode(slots[index], k)).transpose()?);
            }
            t.stack.truncate(base);
            t.stack.extend(operands);
            let frame = t.frames.last_mut().ok_or("missing JIT frame")?;
            for (local, value) in frame.locals.iter_mut().zip(locals) {
                if let Some(value) = value {
                    *local = value;
                }
            }
            for &entry in &plan.loops {
                let slot = plan.loop_slot(entry).ok_or("invalid JIT loop slot")?;
                match slots[slot] {
                    u64::MAX => {
                        frame.loops.remove(&(entry as u64));
                    }
                    count => {
                        let count = usize::try_from(count).map_err(|_| "loop counter overflow")?;
                        frame.loops.insert(entry as u64, count);
                    }
                }
            }
            frame.pc = exit_pc;
            frame.jit = if kind == EXIT_CALL {
                JitFrame::Resume(exit_pc + 1)
            } else {
                JitFrame::Interpreting
            };
            Ok(JitOutcome::Continue)
        })();
        // Charge what ran, also when the exit itself is invalid.
        let charged = u32::try_from(executed.min(u64::from(t.fuel))).unwrap_or(t.fuel);
        t.fuel -= charged;
        t.budget
            .charge_many(u64::from(charged), &mut self.shared_fuel_remaining)?;
        self.jit.statistics.entries += 1;
        self.jit.statistics.instructions += u64::from(charged);
        result.map(Some)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slot_values_round_trip() {
        for (value, k) in [
            (Value::Int(-5), Kind::Int),
            (Value::Int(i64::MIN), Kind::Int),
            (Value::Byte(255), Kind::Byte),
            (Value::Bool(true), Kind::Bool),
            (Value::Float64(1.5f64.to_bits()), Kind::Float),
            (Value::Float64(0), Kind::Float),
        ] {
            assert_eq!(decode(encode(&value, k).unwrap(), k).unwrap(), value);
        }
        assert!(encode(&Value::Int(1), Kind::Byte).is_none());
        assert!(decode(256, Kind::Byte).is_err());
        assert!(decode(2, Kind::Bool).is_err());
        assert!(decode((-0.0f64).to_bits(), Kind::Float).is_err());
        assert!(decode(f64::INFINITY.to_bits(), Kind::Float).is_err());
    }
}
