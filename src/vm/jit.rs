//! Translation of the functions marked for the JIT to machine code.
//!
//! Nothing here decides what is translated. The developer marks code with
//! `#jit ... #end`; the compiler puts `JitMark` before it and sets the module's
//! JIT flag. When the VM is created it translates exactly the marked functions
//! of the modules whose flag is set, unless the feature `jit` is disabled or the
//! host has no code generator. Everything else runs in the interpreter.
//!
//! Strings live in a string table for the duration of one machine-code run; a
//! string slot holds its number. Comparing, joining and converting strings call
//! VM helpers whose addresses the exit record carries. A helper makes a new
//! string only while the memory it may still use, computed when machine code is
//! entered, leaves room for it; otherwise the interpreter runs the instruction
//! and reports its own error at the same place.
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
use crate::jit_analysis::{analyze, decode, encode, kind_from_code, Kind, Plan};
use crate::{Op, Result, Value};
use std::collections::BTreeMap;
use std::sync::Arc;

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

/// Words of the exit record: instructions executed, instruction limit, exit
/// position, exit kind, the string table of the run, then the helpers.
pub(super) const EXIT_WORDS: usize = 8;
pub(super) const EXIT_RUN: usize = 4;
pub(super) const HELPER_EQ: usize = 5;
pub(super) const HELPER_CONCAT: usize = 6;
pub(super) const HELPER_TO_TEXT: usize = 7;

/// What a helper returns when the interpreter has to run the instruction.
const NO: u64 = u64::MAX;

/// The strings of one machine-code run and the memory new strings may use.
pub(super) struct TextRun {
    /// The function's string constants first, then the strings that entered
    /// the run or were made in it.
    texts: Vec<Arc<str>>,
    /// Slots that may hold a string at once: operands, string variables and
    /// one more.
    copies: usize,
    /// The longest string of the run.
    longest: usize,
    /// Bytes for `copies` strings of `longest` bytes under the task limit.
    task_room: usize,
    /// Bytes for new strings under the stack and shared limits.
    room: usize,
}

impl TextRun {
    fn text(&self, index: u64) -> Option<&Arc<str>> {
        self.texts.get(usize::try_from(index).ok()?)
    }

    /// Whether `copies` strings of the longest length fit under the task limit.
    fn fits(&self, longest: usize) -> bool {
        self.copies
            .checked_mul(longest)
            .is_some_and(|bytes| bytes <= self.task_room)
    }

    /// Add a string that entered the run from a variable or the stack.
    fn enter(&mut self, text: &Arc<str>) -> Option<u64> {
        self.texts.try_reserve(1).ok()?;
        self.longest = self.longest.max(text.len());
        self.texts.push(text.clone());
        u64::try_from(self.texts.len() - 1).ok()
    }

    /// Add a string made in the run if the memory limits leave room for it.
    fn make(&mut self, text: Arc<str>) -> u64 {
        let longest = self.longest.max(text.len());
        let bytes = 64usize.saturating_add(text.len());
        if !self.fits(longest) || bytes > self.room || self.texts.try_reserve(1).is_err() {
            return NO;
        }
        self.room -= bytes;
        self.longest = longest;
        self.texts.push(text);
        u64::try_from(self.texts.len() - 1).unwrap_or(NO)
    }
}

/// `==` on two strings: 1 or 0.
#[allow(unsafe_code)]
extern "C" fn text_eq(run: *mut TextRun, a: u64, b: u64) -> u64 {
    // SAFETY: machine code passes the run that `jit_step` put into the exit
    // record; it stays alive and is not otherwise used while the code runs.
    let run = unsafe { &*run };
    match (run.text(a), run.text(b)) {
        (Some(a), Some(b)) => u64::from(a == b),
        _ => NO,
    }
}

/// `Concat`: the new string's number.
#[allow(unsafe_code)]
extern "C" fn text_concat(run: *mut TextRun, a: u64, b: u64) -> u64 {
    // SAFETY: as in `text_eq`.
    let run = unsafe { &mut *run };
    let (Some(a), Some(b)) = (run.text(a).cloned(), run.text(b).cloned()) else {
        return NO;
    };
    let Ok(size) = crate::limits::add_size(a.len(), b.len()) else {
        return NO;
    };
    let mut joined = String::new();
    if joined.try_reserve_exact(size).is_err() {
        return NO;
    }
    joined.push_str(&a);
    joined.push_str(&b);
    run.make(joined.into())
}

/// `ToText` of a scalar of kind number `code`: the new string's number.
#[allow(unsafe_code)]
extern "C" fn text_from(run: *mut TextRun, word: u64, code: u64) -> u64 {
    // SAFETY: as in `text_eq`.
    let run = unsafe { &mut *run };
    let Some(kind) = kind_from_code(code) else {
        return NO;
    };
    match decode(word, kind).map(|value| value.to_text()) {
        Ok(Value::String(text)) => run.make(text),
        _ => NO,
    }
}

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
fn run(
    compiled: &Compiled,
    offset: usize,
    slots: &mut [u64],
    exit: &mut [u64; EXIT_WORDS],
) -> Result<bool> {
    #[cfg(all(target_arch = "aarch64", target_os = "macos"))]
    {
        if slots.len() != compiled.plan.slots() {
            return Err("JIT slot count".into());
        }
        // SAFETY: the code passed the JIT verifier for exactly plan.slots()
        // slots and the exit record, `offset` is a recorded block start, both
        // buffers stay alive and exclusively borrowed, and the exit record
        // holds the run's string table and the helper addresses.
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
                matches!(
                    name.as_str(),
                    "jit" | "int" | "byte" | "bool" | "float64" | "string"
                ) || crate::features::loop_feature(name)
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

    /// The string table and memory room of a run, or `None` when machine
    /// code may not start. `depth` operands and `loops` new loop counters are
    /// charged as scalars (64 bytes, a loop entry 32), and `copies` string slots
    /// as strings of the longest length the run may see.
    fn jit_text_run(
        &self,
        task: &Task,
        roots: &memory::Roots<'_>,
        plan: &Plan,
        depth: usize,
        loops: usize,
        copies: usize,
    ) -> Option<TextRun> {
        let mut texts = Vec::new();
        texts.try_reserve_exact(plan.texts.len()).ok()?;
        texts.extend(plan.texts.iter().cloned());
        let mut run = TextRun {
            longest: texts.iter().map(|text| text.len()).max().unwrap_or(0),
            texts,
            copies,
            task_room: usize::MAX,
            room: usize::MAX,
        };
        if self.limits.memory.task == usize::MAX
            && self.shared_memory_limit.is_none()
            && task.budget.memory_limit.is_none()
        {
            return Some(run);
        }
        let count = depth.saturating_add(loops.div_ceil(2));
        let mut extra = Vec::new();
        extra.try_reserve_exact(count).ok()?;
        extra.resize(count, Value::Int(0));
        if self.limits.memory.task != usize::MAX {
            run.task_room =
                self.limits.memory.task.checked_sub(
                    Self::task_size(task).checked_add(super::value_size(extra.iter()))?,
                )?;
        }
        let stack = memory::remaining_stack_memory(task, |account| account.values(&extra)).ok()?;
        let shared = self
            .remaining_shared_memory(|account| {
                roots(account)?;
                account.task(task)?;
                account.values(&extra)
            })
            .ok()?;
        // A constant counts once when it is first used.
        let constants = plan
            .texts
            .iter()
            .try_fold(0usize, |n, text| n.checked_add(64)?.checked_add(text.len()))?;
        run.room = stack.min(shared).checked_sub(constants)?;
        Some(run)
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
        let text_locals = plan
            .locals
            .iter()
            .filter(|k| **k == Some(Kind::Text))
            .count();
        let copies = plan.max_depth.saturating_add(text_locals).saturating_add(1);
        let Some(mut texts) = self.jit_text_run(t, roots, plan, plan.max_depth, new_loops, copies)
        else {
            return Ok(None);
        };
        // Fill the slots: locals, operands, loop counters.
        let mut slots = Vec::new();
        slots
            .try_reserve_exact(plan.slots())
            .map_err(|_| "JIT slot allocation failed")?;
        slots.resize(plan.slots(), 0);
        let filled = (|| -> Option<()> {
            let mut enter = |value: &Value, k: Kind| match (value, k) {
                (Value::String(text), Kind::Text) => texts.enter(text),
                (_, Kind::Text) => None,
                (value, k) => encode(value, k),
            };
            for (index, (value, k)) in frame.locals.iter().zip(&plan.locals).enumerate() {
                if let Some(k) = k {
                    slots[index] = enter(value, *k)?;
                }
            }
            for (depth, (value, k)) in t.stack[base..].iter().zip(expected).enumerate() {
                slots[plan.operand_slot(depth)] = enter(value, *k)?;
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
        if filled.is_none() || !texts.fits(texts.longest) {
            return Ok(None);
        }
        let mut exit = [0u64; EXIT_WORDS];
        exit[1] = limit;
        exit[EXIT_RUN] = std::ptr::addr_of_mut!(texts) as u64;
        exit[HELPER_EQ] = text_eq as usize as u64;
        exit[HELPER_CONCAT] = text_concat as usize as u64;
        exit[HELPER_TO_TEXT] = text_from as usize as u64;
        if !run(compiled, offset, &mut slots, &mut exit)? {
            return Ok(None);
        }
        let [executed, _, exit_pc, kind, ..] = exit;
        let value = |word: u64, k: Kind| -> Result<Value> {
            if k == Kind::Text {
                return texts
                    .text(word)
                    .map(|text| Value::String(text.clone()))
                    .ok_or_else(|| "invalid JIT string".into());
            }
            decode(word, k)
        };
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
                    Some(&k) => Some(value(slots[plan.operand_slot(stack.len() - 1)], k)?),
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
                operands.push(value(slots[plan.operand_slot(depth)], *k)?);
            }
            let mut locals = Vec::new();
            locals
                .try_reserve_exact(plan.locals.len())
                .map_err(|_| "JIT local allocation failed")?;
            for (index, k) in plan.locals.iter().enumerate() {
                locals.push(k.map(|k| value(slots[index], k)).transpose()?);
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
