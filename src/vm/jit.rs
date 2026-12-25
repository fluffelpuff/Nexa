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
//! Arrays, slices, maps and optionals live in a value table for the run, with
//! one entry for each slot that holds one, just as each variable holds its own
//! value in the interpreter; so a collection is shared between entries exactly
//! where the interpreter shares it, and is changed in place exactly where the
//! interpreter changes it in place. Their instructions call one VM helper that
//! runs the interpreter's own code for the instruction on the slots. It refuses
//! an instruction that would fail or that the memory limits may not leave room
//! for, and the interpreter runs it.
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
use crate::data_ops;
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
/// position, exit kind, the run's values, then the helpers.
pub(super) const EXIT_WORDS: usize = 9;
pub(super) const EXIT_RUN: usize = 4;
pub(super) const HELPER_EQ: usize = 5;
pub(super) const HELPER_CONCAT: usize = 6;
pub(super) const HELPER_TO_TEXT: usize = 7;
pub(super) const HELPER_OBJECT: usize = 8;

/// Slot word of a variable whose collection `TakeLocal` took out.
const TAKEN: u64 = u64::MAX;

/// What a helper returns when the interpreter has to run the instruction.
const NO: u64 = u64::MAX;

/// The values of one machine-code run and the memory new values may use.
pub(super) struct TextRun<'a> {
    /// The function's string constants first, then the strings that entered
    /// the run or were made in it.
    texts: Vec<Arc<str>>,
    /// Strings taken from collections, by address, so a loop over them does
    /// not fill the table.
    known: std::collections::HashMap<usize, u64>,
    /// Slots that may hold a string at once: operands, string variables and
    /// one more.
    copies: usize,
    /// The longest string of the run.
    longest: usize,
    /// Bytes for `copies` strings of `longest` bytes and for grown collections
    /// under the task limit.
    task_room: usize,
    /// Bytes for new strings and collections under the stack and shared limits.
    room: usize,
    /// The function's plan and code, for the collection helper.
    plan: &'a Plan,
    code: &'a [Op],
    /// The slots of the run.
    slots: *mut u64,
    /// One entry for each slot that holds a collection; `None` is free.
    objects: Vec<Option<Value>>,
    free: Vec<usize>,
    /// While limits apply (`measure`): the logical size of each entry and
    /// whether the run made or changed it; their sums over the live entries,
    /// and the sum when machine code started.
    measure: bool,
    sizes: Vec<(usize, bool)>,
    object_bytes: usize,
    fresh_bytes: usize,
    entry_object_bytes: usize,
}

impl TextRun<'_> {
    fn text(&self, index: u64) -> Option<&Arc<str>> {
        self.texts.get(usize::try_from(index).ok()?)
    }

    /// Whether the memory limits leave room: `copies` strings of `longest`
    /// bytes and the growth of the collections under the task limit, and the
    /// new collections and strings under the stack and shared limits.
    fn admits(&self, longest: usize, object_bytes: usize, fresh_bytes: usize) -> bool {
        self.copies
            .checked_mul(longest)
            .and_then(|bytes| {
                bytes.checked_add(object_bytes.saturating_sub(self.entry_object_bytes))
            })
            .is_some_and(|bytes| bytes <= self.task_room)
            && fresh_bytes <= self.room
    }

    /// Whether `copies` strings of the longest length fit under the task limit.
    fn fits(&self, longest: usize) -> bool {
        self.admits(longest, self.object_bytes, self.fresh_bytes)
    }

    /// Add a string that entered the run from a variable or the stack.
    fn enter(&mut self, text: &Arc<str>) -> Option<u64> {
        self.texts.try_reserve(1).ok()?;
        self.longest = self.longest.max(text.len());
        self.texts.push(text.clone());
        u64::try_from(self.texts.len() - 1).ok()
    }

    /// Add a string taken from a collection, once for each address.
    fn enter_known(&mut self, text: &Arc<str>) -> Option<u64> {
        let address = Arc::as_ptr(text) as *const u8 as usize;
        if let Some(&index) = self.known.get(&address) {
            return Some(index);
        }
        let index = self.enter(text)?;
        self.known.insert(address, index);
        Some(index)
    }

    /// Add a string made in the run if the memory limits leave room for it.
    fn make(&mut self, text: Arc<str>) -> u64 {
        let longest = self.longest.max(text.len());
        let bytes = 64usize.saturating_add(text.len());
        if !self.fits(longest)
            || bytes > self.room.saturating_sub(self.fresh_bytes)
            || self.texts.try_reserve(1).is_err()
        {
            return NO;
        }
        self.room -= bytes;
        self.longest = longest;
        self.texts.push(text);
        u64::try_from(self.texts.len() - 1).unwrap_or(NO)
    }

    fn size(&self, value: &Value) -> usize {
        if self.measure {
            value.logical_size()
        } else {
            0
        }
    }

    fn object(&self, word: u64) -> Option<&Value> {
        self.objects.get(usize::try_from(word).ok()?)?.as_ref()
    }

    /// Store a collection in a free entry. `fresh` says whether its members
    /// may be new to the task's memory: everything but values that were part
    /// of the task, unchanged, when machine code started.
    fn alloc(&mut self, value: Value, fresh: bool) -> Option<u64> {
        let size = self.size(&value);
        let index = match self.free.pop() {
            Some(index) => index,
            None => {
                self.objects.try_reserve(1).ok()?;
                self.sizes.try_reserve(1).ok()?;
                self.objects.push(None);
                self.sizes.push((0, false));
                self.objects.len() - 1
            }
        };
        self.objects[index] = Some(value);
        self.sizes[index] = (size, fresh);
        self.object_bytes += size;
        if fresh {
            self.fresh_bytes += size;
        }
        u64::try_from(index).ok()
    }

    /// Take a collection out of its entry and free the entry.
    fn release(&mut self, word: u64) -> Option<Value> {
        let index = usize::try_from(word).ok()?;
        let value = self.objects.get_mut(index)?.take()?;
        let (size, fresh) = self.sizes[index];
        self.object_bytes -= size;
        if fresh {
            self.fresh_bytes -= size;
        }
        self.free.push(index);
        Some(value)
    }

    #[allow(unsafe_code)]
    fn slot(&self, index: usize) -> u64 {
        if index >= self.plan.slots() || self.slots.is_null() {
            return TAKEN;
        }
        // SAFETY: the slot buffer holds `plan.slots()` words and machine code
        // waits while the helper runs.
        unsafe { *self.slots.add(index) }
    }

    #[allow(unsafe_code)]
    fn set(&mut self, index: usize, word: u64) {
        if index < self.plan.slots() && !self.slots.is_null() {
            // SAFETY: as in `slot`.
            unsafe { *self.slots.add(index) = word }
        }
    }

    /// The value in operand slot `depth` of kind `k`, as a copy.
    fn operand(&self, depth: usize, k: Kind) -> Option<Value> {
        let word = self.slot(self.plan.operand_slot(depth));
        match k {
            Kind::Object => self.object(word).cloned(),
            Kind::Text => self.text(word).map(|text| Value::String(text.clone())),
            k => decode(word, k).ok(),
        }
    }

    /// Run the instruction at `pc` on the slots. `None` leaves it to the
    /// interpreter, with the slots unchanged.
    fn execute(&mut self, pc: usize) -> Option<()> {
        let plan = self.plan;
        let op = self.code.get(pc)?;
        let before = plan.stacks.get(pc)?.as_ref()?;
        let after = plan.stacks.get(pc + 1)?.as_ref()?;
        let depth = before.len();
        let top = |n: usize| depth.checked_sub(n).map(|d| plan.operand_slot(d));
        match op {
            Op::LoadLocal(i) => {
                let source = self.slot(crate::limits::position(*i));
                let value = self.object(source)?.clone();
                let fresh = self.sizes[usize::try_from(source).ok()?].1;
                let size = self.size(&value);
                let new = if fresh { size } else { 0 };
                if !self.admits(
                    self.longest,
                    self.object_bytes + size,
                    self.fresh_bytes + new,
                ) {
                    return None;
                }
                let word = self.alloc(value, fresh)?;
                self.set(plan.operand_slot(depth), word);
            }
            Op::Const(value) => {
                let size = self.size(value);
                if !self.admits(
                    self.longest,
                    self.object_bytes + size,
                    self.fresh_bytes + size,
                ) {
                    return None;
                }
                let word = self.alloc(value.clone(), true)?;
                self.set(plan.operand_slot(depth), word);
            }
            Op::TakeLocal(i) => {
                let local = crate::limits::position(*i);
                self.object(self.slot(local))?;
                self.set(plan.operand_slot(depth), self.slot(local));
                self.set(local, TAKEN);
            }
            Op::StoreLocal(i) => {
                let local = crate::limits::position(*i);
                let word = self.slot(top(1)?);
                self.object(word)?;
                match self.slot(local) {
                    TAKEN => {}
                    old => {
                        self.release(old)?;
                    }
                }
                self.set(local, word);
            }
            Op::Pop => {
                self.release(self.slot(top(1)?))?;
            }
            Op::SetIndex | Op::Append | Op::TakeIndex => self.update(op, before, after)?,
            op => self.compute(op, before, after)?,
        }
        Some(())
    }

    /// `Index`, `Len`, `Make` and the other instructions that leave their
    /// operands unchanged: run on copies, then replace the operands with the
    /// results if the limits leave room.
    fn compute(&mut self, op: &Op, before: &[Kind], after: &[Kind]) -> Option<()> {
        let plan = self.plan;
        let depth = before.len();
        let first = depth.checked_sub(depth.checked_add(1)?.checked_sub(after.len())?)?;
        let mut stack = Vec::new();
        stack.try_reserve_exact(depth - first).ok()?;
        for (d, kind) in before.iter().enumerate().take(depth).skip(first) {
            stack.push(self.operand(d, *kind)?);
        }
        if !data_ops::execute(op, &mut stack).ok()? {
            return None;
        }
        let result = stack.pop()?;
        let k = *after.get(first)?;
        // A member of a collection shares its parts with it.
        let shared = matches!(
            op,
            Op::Index | Op::Unwrap | Op::UnwrapOr | Op::RangeKey | Op::RangeValue
        );
        let released: usize = (first..depth)
            .filter(|d| before[*d] == Kind::Object)
            .map(|d| self.sizes[usize::try_from(self.slot(plan.operand_slot(d))).unwrap_or(0)])
            .map(|(size, _)| size)
            .sum();
        let released_fresh: usize = (first..depth)
            .filter(|d| before[*d] == Kind::Object)
            .map(|d| self.sizes[usize::try_from(self.slot(plan.operand_slot(d))).unwrap_or(0)])
            .filter(|(_, fresh)| *fresh)
            .map(|(size, _)| size)
            .sum();
        // A member of an unchanged value from the start is unchanged too.
        let new = !shared || released_fresh > 0 || {
            (first..depth).any(|d| {
                before[d] == Kind::Object
                    && usize::try_from(self.slot(plan.operand_slot(d)))
                        .ok()
                        .is_some_and(|index| self.sizes[index].1)
            })
        };
        let (size, longest) = match (&result, k) {
            (_, Kind::Object) => (self.size(&result), self.longest),
            (Value::String(text), Kind::Text) => (0, self.longest.max(text.len())),
            _ => (0, self.longest),
        };
        let objects = self.object_bytes - released + size;
        let fresh = self.fresh_bytes - released_fresh + if new { size } else { 0 };
        if !self.admits(longest, objects, fresh) {
            return None;
        }
        let word = match (result, k) {
            (value, Kind::Object) => {
                for (d, kind) in before.iter().enumerate().take(depth).skip(first) {
                    if *kind == Kind::Object {
                        self.release(self.slot(plan.operand_slot(d)))?;
                    }
                }
                self.alloc(value, new)?
            }
            (value, k) => {
                let word = match (&value, k) {
                    (Value::String(text), Kind::Text) => self.enter_known(text)?,
                    (value, k) => encode(value, k)?,
                };
                for (d, kind) in before.iter().enumerate().take(depth).skip(first) {
                    if *kind == Kind::Object {
                        self.release(self.slot(plan.operand_slot(d)))?;
                    }
                }
                word
            }
        };
        self.set(plan.operand_slot(first), word);
        Some(())
    }

    /// `SetIndex`, `Append` and `TakeIndex`: change the collection in its
    /// entry, in place where nothing else shares it, after checking that the
    /// instruction cannot fail and that the limits leave room.
    fn update(&mut self, op: &Op, before: &[Kind], after: &[Kind]) -> Option<()> {
        let plan = self.plan;
        let depth = before.len();
        let inputs = match op {
            Op::SetIndex => 3,
            Op::Append => 1 + 1,
            _ => 2,
        };
        let first = depth.checked_sub(inputs)?;
        if before[first] != Kind::Object {
            return None;
        }
        let entry = self.slot(plan.operand_slot(first));
        let index = usize::try_from(entry).ok()?;
        let mut operands = Vec::new();
        operands.try_reserve_exact(inputs - 1).ok()?;
        for (d, kind) in before.iter().enumerate().take(depth).skip(first + 1) {
            operands.push(self.operand(d, *kind)?);
        }
        let collection = self.object(entry)?;
        // The member that changes, and so the size of the collection after it.
        let (old, new) = match (op, collection, operands.as_slice()) {
            (Op::SetIndex, Value::Sequence(..), [key, value]) => {
                (self.size(&collection.index(key).ok()?), self.size(value))
            }
            (Op::SetIndex, Value::Map(..), [key, value]) => match collection.index(key).ok()? {
                Value::Optional(_, Some(old)) => (self.size(&old), self.size(value)),
                Value::Optional(_, None) => (0, self.size(key) + self.size(value)),
                _ => return None,
            },
            (Op::Append, Value::Sequence(crate::Type::Slice(_), _), [value]) => {
                (0, self.size(value))
            }
            (Op::TakeIndex, Value::Sequence(..), [key]) => {
                let member = collection.index(key).ok()?;
                (self.size(&member), self.size(&Value::Bool(false)))
            }
            _ => return None,
        };
        let (size, parent_fresh) = self.sizes[index];
        let grown = size - old + new;
        // A collection or string operand moves into the collection.
        let mut objects = self.object_bytes - size + grown;
        let mut fresh = self.fresh_bytes - if self.sizes[index].1 { size } else { 0 } + grown;
        let mut longest = self.longest;
        for (d, kind) in before.iter().enumerate().take(depth).skip(first + 1) {
            if *kind == Kind::Object {
                let (moved, was_fresh) =
                    self.sizes[usize::try_from(self.slot(plan.operand_slot(d))).ok()?];
                objects -= moved;
                if was_fresh {
                    fresh -= moved;
                }
            }
        }
        let member = if matches!(op, Op::TakeIndex) {
            let member = collection.index(&operands[0]).ok()?;
            match (&member, after.get(first + 2)?) {
                (_, Kind::Object) => {
                    objects += old;
                    if parent_fresh {
                        fresh += old;
                    }
                }
                (Value::String(text), Kind::Text) => longest = longest.max(text.len()),
                _ => {}
            }
            Some(member)
        } else {
            None
        };
        drop(member);
        if !self.admits(longest, objects, fresh) {
            return None;
        }
        // Nothing below fails but a failed allocation.
        for (d, kind) in before.iter().enumerate().take(depth).skip(first + 1) {
            if *kind == Kind::Object {
                self.release(self.slot(plan.operand_slot(d)))?;
            }
        }
        let collection = self.objects[index].take()?;
        let (size, was_fresh) = self.sizes[index];
        self.object_bytes -= size;
        if was_fresh {
            self.fresh_bytes -= size;
        }
        let mut stack = vec![collection];
        stack.extend(operands);
        if !data_ops::execute(op, &mut stack).ok()? {
            return None;
        }
        let words = if matches!(op, Op::TakeIndex) {
            let member = stack.pop()?;
            let key = stack.pop()?;
            let word = match (member, *after.get(first + 2)?) {
                (member, Kind::Object) => self.alloc(member, parent_fresh)?,
                (Value::String(text), Kind::Text) => self.enter_known(&text)?,
                (member, k) => encode(&member, k)?,
            };
            Some((encode(&key, Kind::Int)?, word))
        } else {
            None
        };
        let collection = stack.pop()?;
        let size = self.size(&collection);
        self.objects[index] = Some(collection);
        self.sizes[index] = (size, true);
        self.object_bytes += size;
        self.fresh_bytes += size;
        if let Some((key, member)) = words {
            self.set(plan.operand_slot(first + 1), key);
            self.set(plan.operand_slot(first + 2), member);
        }
        Some(())
    }
}

/// The instruction at position `pc` on collections: 0, or "no".
#[allow(unsafe_code)]
extern "C" fn object_op(run: *mut TextRun, pc: u64) -> u64 {
    // SAFETY: as in `text_eq`.
    let run = unsafe { &mut *run };
    match usize::try_from(pc).ok().and_then(|pc| run.execute(pc)) {
        Some(()) => 0,
        None => NO,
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
    slots: *mut u64,
    count: usize,
    exit: &mut [u64; EXIT_WORDS],
) -> Result<bool> {
    #[cfg(all(target_arch = "aarch64", target_os = "macos"))]
    {
        if count != compiled.plan.slots() {
            return Err("JIT slot count".into());
        }
        // SAFETY: the code passed the JIT verifier for exactly plan.slots()
        // slots and the exit record, `offset` is a recorded block start, the
        // slot buffer of `count` words and the exit record stay alive and are
        // used by nothing else but the helpers while the code runs, and the
        // exit record holds the run's values and the helper addresses.
        unsafe {
            compiled
                .pages
                .invoke_jit(offset, slots, exit.as_mut_ptr())?;
        }
        Ok(true)
    }
    #[cfg(not(all(target_arch = "aarch64", target_os = "macos")))]
    {
        let _ = (compiled, offset, slots, count, exit);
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
                    "jit"
                        | "int"
                        | "byte"
                        | "bool"
                        | "float64"
                        | "string"
                        | "array"
                        | "slice"
                        | "map"
                        | "optional"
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

    /// The value tables and memory room of a run, or `None` when machine
    /// code may not start. `depth` operands, `loops` new loop counters (a loop
    /// entry 32 bytes) and the stand-ins of `taken` variables are charged as
    /// scalars (64 bytes), and `copies` string slots as strings of the longest
    /// length the run may see.
    #[allow(clippy::too_many_arguments)]
    fn jit_text_run<'a>(
        &self,
        task: &Task,
        roots: &memory::Roots<'_>,
        plan: &'a Plan,
        code: &'a [Op],
        depth: usize,
        loops: usize,
        taken: usize,
        copies: usize,
    ) -> Option<TextRun<'a>> {
        let mut texts = Vec::new();
        texts.try_reserve_exact(plan.texts.len()).ok()?;
        texts.extend(plan.texts.iter().cloned());
        let mut run = TextRun {
            longest: texts.iter().map(|text| text.len()).max().unwrap_or(0),
            texts,
            known: std::collections::HashMap::new(),
            copies,
            task_room: usize::MAX,
            room: usize::MAX,
            plan,
            code,
            slots: std::ptr::null_mut(),
            objects: Vec::new(),
            free: Vec::new(),
            measure: false,
            sizes: Vec::new(),
            object_bytes: 0,
            fresh_bytes: 0,
            entry_object_bytes: 0,
        };
        if self.limits.memory.task == usize::MAX
            && self.shared_memory_limit.is_none()
            && task.budget.memory_limit.is_none()
        {
            return Some(run);
        }
        run.measure = true;
        let count = depth
            .saturating_add(loops.div_ceil(2))
            .saturating_add(taken);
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
        let object_locals = plan
            .locals
            .iter()
            .filter(|k| **k == Some(Kind::Object))
            .count();
        let copies = plan.max_depth.saturating_add(text_locals).saturating_add(1);
        let code = &self.program.modules[key.0].functions[key.1].code;
        let Some(mut texts) = self.jit_text_run(
            t,
            roots,
            plan,
            code,
            plan.max_depth,
            new_loops,
            object_locals,
            copies,
        ) else {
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
                (Value::Sequence(..) | Value::Map(..) | Value::Optional(..), Kind::Object) => {
                    texts.alloc(value.clone(), false)
                }
                (_, Kind::Object) => None,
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
        texts.entry_object_bytes = texts.object_bytes;
        if filled.is_none() || !texts.fits(texts.longest) {
            return Ok(None);
        }
        let mut exit = [0u64; EXIT_WORDS];
        exit[1] = limit;
        let slot_words = slots.as_mut_ptr();
        texts.slots = slot_words;
        exit[EXIT_RUN] = std::ptr::addr_of_mut!(texts) as u64;
        exit[HELPER_EQ] = text_eq as usize as u64;
        exit[HELPER_CONCAT] = text_concat as usize as u64;
        exit[HELPER_TO_TEXT] = text_from as usize as u64;
        exit[HELPER_OBJECT] = object_op as usize as u64;
        if !run(compiled, offset, slot_words, slots.len(), &mut exit)? {
            return Ok(None);
        }
        let [executed, _, exit_pc, kind, ..] = exit;
        // Values leave the run: each collection entry once, a taken variable
        // as the interpreter's stand-in.
        let mut value = |word: u64, k: Kind| -> Result<Value> {
            match k {
                Kind::Text => texts
                    .text(word)
                    .map(|text| Value::String(text.clone()))
                    .ok_or_else(|| "invalid JIT string".into()),
                Kind::Object if word == TAKEN => Ok(Value::Bool(false)),
                Kind::Object => texts
                    .release(word)
                    .ok_or_else(|| "invalid JIT collection".into()),
                k => decode(word, k),
            }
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
