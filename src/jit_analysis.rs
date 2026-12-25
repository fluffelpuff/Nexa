//! What the JIT translates, shared by the compiler, the verifier and the VM.
//!
//! The developer decides: everything between `#jit` and `#end` is translated.
//! The compiler marks such code with `JitMark` before it and `JitEnd` after it;
//! a block around whole functions puts `JitMark` first in each of them, and
//! their region reaches to the end of the function. A region must pass
//! `analyze`: every reachable instruction in it belongs to the supported set and
//! works only on `int`, `byte`, `bool`, `float64` and `string` values and on
//! arrays, slices, maps and optionals of them. The
//! compiler reports a region that does not pass, and the verifier rejects such a
//! module, so the VM only ever meets regions it can translate.
//!
//! Machine code computes with `int`, `byte`, `bool`, `float64` and `string`
//! itself. A string slot holds a number in the run's string table; comparing,
//! joining and converting strings call fixed VM helpers without leaving machine
//! code. An array, slice, map or optional slot holds a number in the run's
//! value table, one entry for each slot that holds such a value, as each
//! variable holds its own value in the interpreter. Their instructions call one
//! fixed VM helper that runs the interpreter's own code for the instruction on
//! the slots. Every call is a step: machine code hands it to the interpreter,
//! which runs it with its own checks, memory and instruction charges, and then
//! continues in machine code; so is every other instruction on such values.
use crate::{Module, Op, Result, Type, Value};
use std::collections::BTreeMap;

const VALUES: &str = "uses a value that is not int, byte, bool, float64, string or an array, slice, map or optional of them";
const VARIABLES: &str = "uses a variable that is not int, byte, bool, float64, string or an array, slice, map or optional of them";
const RESULT: &str = "returns a value that is not int, byte, bool, float64, string or an array, slice, map or optional of them";

/// Longest function that is translated, in bytecode instructions.
pub const MAX_FUNCTION: usize = 50_000;
/// Longest basic block. Longer straight-line code is split.
pub(crate) const MAX_BLOCK: usize = 256;
/// Most machine slots (locals, operands and loops together).
pub const MAX_SLOTS: usize = 4096;

/// Whether `function` of `module` has code marked for the JIT.
pub fn marked(module: &Module, function: usize) -> bool {
    module.functions.get(function).is_some_and(|f| {
        f.code
            .iter()
            .any(|op| matches!(op, Op::JitMark | Op::JitEnd))
    })
}

/// The marked regions of `code`: the first instruction after each `JitMark` and
/// the position of its `JitEnd`, or the end of the code.
pub fn regions(code: &[Op]) -> Result<Vec<(usize, usize)>> {
    let mut regions = Vec::new();
    let mut open = None;
    for (pc, op) in code.iter().enumerate() {
        match op {
            Op::JitMark if open.is_some() => return Err("#jit blocks cannot be nested".into()),
            Op::JitMark => open = Some(pc + 1),
            Op::JitEnd => {
                let start = open.take().ok_or("JitEnd without JitMark")?;
                regions.push((start, pc));
            }
            _ => {}
        }
    }
    if let Some(start) = open {
        regions.push((start, code.len()));
    }
    Ok(regions)
}

/// Check that the JIT can translate `function` of `module`. The error says why not.
pub fn check(module: &Module, function: usize) -> Result<()> {
    analyze(module, function).map(|_| ())
}

/// Value representation in a machine slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Int,
    Byte,
    Bool,
    Float,
    /// A `string`: the slot holds its number in the run's string table.
    Text,
    /// An array, slice, map or optional: the slot holds its number in the
    /// run's value table.
    Object,
}

/// Kind of a value machine code computes with itself.
pub(crate) fn kind(ty: &Type) -> Option<Kind> {
    match ty {
        Type::Int => Some(Kind::Int),
        Type::Byte => Some(Kind::Byte),
        Type::Bool => Some(Kind::Bool),
        Type::Float64 => Some(Kind::Float),
        _ => None,
    }
}

/// The number of a kind that `ToText` passes to its helper.
#[cfg_attr(not(feature = "jit"), allow(dead_code))]
pub(crate) fn kind_code(kind: Kind) -> u32 {
    match kind {
        Kind::Int => 0,
        Kind::Byte => 1,
        Kind::Bool => 2,
        Kind::Float => 3,
        Kind::Text => 4,
        Kind::Object => 5,
    }
}

/// The kind with number `code`, see `kind_code`.
#[cfg_attr(not(feature = "jit"), allow(dead_code))]
pub(crate) fn kind_from_code(code: u64) -> Option<Kind> {
    Some(match code {
        0 => Kind::Int,
        1 => Kind::Byte,
        2 => Kind::Bool,
        3 => Kind::Float,
        _ => return None,
    })
}

/// Kind of a value in marked code: a scalar, a `string`, or an array, slice,
/// map or optional of such values.
pub(crate) fn operand(ty: &Type) -> Option<Kind> {
    match ty {
        Type::String if !cfg!(feature = "without-string") => Some(Kind::Text),
        Type::Array(..) | Type::Slice(_) | Type::Map(..) | Type::Optional(_) if object(ty) => {
            Some(Kind::Object)
        }
        ty => kind(ty),
    }
}

/// Whether `ty` is an array, slice, map or optional whose members are
/// scalars, strings or such collections themselves.
fn object(ty: &Type) -> bool {
    let member = |ty: &Type| operand(ty).is_some();
    match ty {
        Type::Array(_, e) | Type::Slice(e) | Type::Optional(e) => member(e),
        Type::Map(k, v) => member(k) && member(v),
        _ => false,
    }
}

pub(crate) fn encode(value: &Value, kind: Kind) -> Option<u64> {
    match (value, kind) {
        (Value::Int(n), Kind::Int) => Some(*n as u64),
        (Value::Byte(n), Kind::Byte) => Some(u64::from(*n)),
        (Value::Bool(b), Kind::Bool) => Some(u64::from(*b)),
        (Value::Float64(bits), Kind::Float) => Some(*bits),
        _ => None,
    }
}

#[cfg_attr(not(feature = "jit"), allow(dead_code))]
pub(crate) fn decode(word: u64, kind: Kind) -> Result<Value> {
    Ok(match kind {
        Kind::Int => Value::Int(word as i64),
        Kind::Byte => Value::Byte(u8::try_from(word).map_err(|_| "invalid JIT byte value")?),
        Kind::Bool => match word {
            0 => Value::Bool(false),
            1 => Value::Bool(true),
            _ => return Err("invalid JIT bool value".into()),
        },
        Kind::Float => {
            let value = f64::from_bits(word);
            if !value.is_finite() || (value == 0.0 && word != 0) {
                return Err("invalid JIT float value".into());
            }
            Value::Float64(word)
        }
        Kind::Text => return Err("a string has no JIT slot".into()),
        Kind::Object => return Err("a collection has no JIT slot".into()),
    })
}

#[cfg_attr(not(feature = "jit"), allow(dead_code))]
/// Result of analysing one function.
pub(crate) struct Plan {
    /// String constants of the function: string table numbers 0, 1, ...
    pub(crate) texts: Vec<std::sync::Arc<str>>,
    /// The string table number of each string `Const`.
    pub(crate) constants: BTreeMap<usize, usize>,
    /// Kinds of all locals, arguments first; `None` for a local the JIT does
    /// not handle, which the marked code then never uses.
    pub(crate) locals: Vec<Option<Kind>>,
    /// Operand kinds before each instruction reached from a region, including
    /// the first position after leaving it; `None` elsewhere.
    pub(crate) stacks: Vec<Option<Vec<Kind>>>,
    /// Block starts with the position after their last instruction.
    pub(crate) blocks: BTreeMap<usize, usize>,
    /// Positions of the steps the interpreter runs.
    pub(crate) steps: std::collections::BTreeSet<usize>,
    /// Positions of the instructions the VM helper for collections runs.
    pub(crate) helpers: std::collections::BTreeSet<usize>,
    /// Positions of `LoopEnter`, which are also the loop keys.
    pub(crate) loops: Vec<usize>,
    /// Deepest operand stack.
    pub(crate) max_depth: usize,
}

#[cfg_attr(not(feature = "jit"), allow(dead_code))]
impl Plan {
    pub(crate) fn slots(&self) -> usize {
        self.locals.len() + self.max_depth + self.loops.len()
    }

    pub(crate) fn operand_slot(&self, depth: usize) -> usize {
        self.locals.len() + depth
    }

    pub(crate) fn loop_slot(&self, entry: usize) -> Option<usize> {
        self.loops
            .binary_search(&entry)
            .ok()
            .map(|index| self.locals.len() + self.max_depth + index)
    }

    /// End of the block that contains `pc`.
    pub(crate) fn block_end(&self, pc: usize) -> usize {
        self.blocks
            .range(..=pc)
            .next_back()
            .map_or(pc + 1, |(_, end)| *end)
    }
}

fn pop(stack: &mut Vec<Kind>) -> Result<Kind> {
    stack.pop().ok_or_else(|| "operand underflow".into())
}

fn pop_kind(stack: &mut Vec<Kind>, expected: Kind) -> Result<()> {
    if pop(stack)? != expected {
        return Err("operand kind".into());
    }
    Ok(())
}

/// The operand kinds after `op` when the interpreter runs it as a step, or
/// `None` when machine code computes it. `before` and `after` are the kinds the
/// verifier gives.
fn step(module: &Module, op: &Op, before: &[Kind], after: &[Kind]) -> Result<Option<Vec<Kind>>> {
    // What the instruction consumes and produces, beyond the unchanged part.
    let kept = before.iter().zip(after).take_while(|(a, b)| a == b).count();
    let touches = |k: Kind| before[kept..].contains(&k) || after[kept..].contains(&k);
    let step = match op {
        Op::CallHost(_) | Op::CallNSI(_) | Op::CallImport(_) => true,
        Op::Call(id) => {
            let callee = module
                .functions
                .iter()
                .find(|f| f.id == *id)
                .ok_or("call of an unknown function")?;
            if callee.asynchronous {
                return Err("calls an async function".into());
            }
            true
        }
        // Conversions to and from strings stay with the interpreter.
        Op::Convert(_) => touches(Kind::Text),
        // Instructions on collections that the helper does not run, such as
        // `==`. Machine code returns them through the interpreter too.
        _ => touches(Kind::Object),
    };
    Ok(step.then(|| after.to_vec()))
}

/// Whether the VM helper for collections runs `op`, with `stack` the operand
/// kinds before it.
fn helper(op: &Op, stack: &[Kind], locals: &[Option<Kind>]) -> bool {
    let top = stack.last() == Some(&Kind::Object);
    match op {
        Op::Index
        | Op::Len
        | Op::Append
        | Op::SetIndex
        | Op::TakeIndex
        | Op::Slice
        | Op::IsSome
        | Op::Unwrap
        | Op::UnwrapOr
        | Op::RangeKey
        | Op::RangeValue
        | Op::RemoveKey => true,
        Op::Make(ty, _) => object(ty),
        Op::Const(value) => object(&value.ty()),
        Op::LoadLocal(i) | Op::TakeLocal(i) => {
            locals.get(crate::limits::position(*i)) == Some(&Some(Kind::Object))
        }
        Op::StoreLocal(_) | Op::Pop => top,
        _ => false,
    }
}

fn terminator(op: &Op) -> bool {
    matches!(op, Op::Jump(_) | Op::LoopBack(_) | Op::Return)
}

/// Check that the marked regions of a function are fully supported and compute
/// the operand kinds.
pub(crate) fn analyze(module: &Module, function: usize) -> Result<Plan> {
    let f = module
        .functions
        .get(function)
        .ok_or("function index outside the module")?;
    if f.asynchronous {
        return Err("#jit cannot be used in an async function".into());
    }
    if f.code.is_empty() || f.code.len() > MAX_FUNCTION {
        return Err("the function is longer than 50000 instructions".into());
    }
    let code = &f.code;
    let regions = regions(code)?;
    let mut region = vec![false; code.len()];
    for &(start, end) in &regions {
        region[start..end].fill(true);
    }
    // Operand types before and after each instruction, from the verifier.
    let mut before: Vec<Option<Vec<Type>>> = vec![None; code.len()];
    let mut after: Vec<Option<Vec<Type>>> = vec![None; code.len()];
    crate::verifier::function_types(module, f, |pc, stack| {
        let side = if before[pc].is_none() {
            &mut before
        } else {
            &mut after
        };
        side[pc] = Some(stack.to_vec());
    })?;
    let operands = |types: &Option<Vec<Type>>| -> Result<Vec<Kind>> {
        types
            .as_ref()
            .ok_or("unreachable instruction")?
            .iter()
            .map(|ty| operand(ty).ok_or_else(|| VALUES.into()))
            .collect()
    };
    let mut steps = std::collections::BTreeSet::new();
    let mut helpers = std::collections::BTreeSet::new();
    let mut texts: Vec<std::sync::Arc<str>> = Vec::new();
    let mut constants = BTreeMap::new();
    let locals: Vec<Option<Kind>> = f.locals.iter().map(operand).collect();
    let local = |index: u64| -> Result<Kind> {
        locals
            .get(crate::limits::position(index))
            .ok_or("local index")?
            .ok_or_else(|| VARIABLES.into())
    };
    let numeric = |ty: &Type| -> Result<Kind> {
        match kind(ty) {
            Some(k @ (Kind::Int | Kind::Byte | Kind::Float)) => Ok(k),
            _ => Err(
                "arithmetic, comparisons and conversions work only on int, byte and float64".into(),
            ),
        }
    };
    let mut stacks: Vec<Option<Vec<Kind>>> = vec![None; code.len()];
    let mut loops = Vec::new();
    let mut max_depth = 0usize;
    let mut work = Vec::new();
    for &(start, end) in &regions {
        if start < end {
            stacks[start] = Some(Vec::new());
            work.push(start);
        }
    }
    while let Some(pc) = work.pop() {
        let mut stack = stacks[pc].clone().ok_or("missing stack")?;
        let mut next = vec![pc + 1];
        if stack != operands(&before[pc])? {
            return Err("operand kinds".into());
        }
        if helper(&code[pc], &stack, &locals) {
            helpers.insert(pc);
            stack = operands(&after[pc])?;
        } else if let Some(result) = step(module, &code[pc], &stack, &operands(&after[pc])?)? {
            steps.insert(pc);
            stack = result;
            if matches!(code[pc], Op::Return) {
                next.clear();
            }
        } else {
            match &code[pc] {
                Op::Const(Value::String(text)) if operand(&Type::String).is_some() => {
                    let index = match texts.iter().position(|known| known == text) {
                        Some(index) => index,
                        None => {
                            texts.push(text.clone());
                            texts.len() - 1
                        }
                    };
                    constants.insert(pc, index);
                    stack.push(Kind::Text);
                }
                Op::Const(value) => {
                    let k = kind(&value.ty())
                        .ok_or("constants must be int, byte, bool, float64 or string")?;
                    encode(value, k)
                        .ok_or("constants must be int, byte, bool, float64 or string")?;
                    stack.push(k);
                }
                Op::LoadLocal(i) => stack.push(local(*i)?),
                Op::StoreLocal(i) => pop_kind(&mut stack, local(*i)?)?,
                Op::Pop => {
                    pop(&mut stack)?;
                }
                Op::Add(ty) | Op::Sub(ty) | Op::Mul(ty) | Op::Div(ty) | Op::Rem(ty) => {
                    let k = numeric(ty)?;
                    if k == Kind::Float && matches!(code[pc], Op::Rem(_)) {
                        return Err("% on float64 cannot be translated".into());
                    }
                    pop_kind(&mut stack, k)?;
                    pop_kind(&mut stack, k)?;
                    stack.push(k);
                }
                Op::Lt(ty) | Op::Le(ty) => {
                    let k = numeric(ty)?;
                    pop_kind(&mut stack, k)?;
                    pop_kind(&mut stack, k)?;
                    stack.push(Kind::Bool);
                }
                Op::Neg(ty) => {
                    let k = numeric(ty)?;
                    if k == Kind::Byte {
                        return Err("negating a byte cannot be translated".into());
                    }
                    pop_kind(&mut stack, k)?;
                    stack.push(k);
                }
                Op::Eq(ty) => {
                    let k = operand(ty)
                        .ok_or("== works only on int, byte, bool, float64 and string")?;
                    pop_kind(&mut stack, k)?;
                    pop_kind(&mut stack, k)?;
                    stack.push(Kind::Bool);
                }
                Op::Not => {
                    pop_kind(&mut stack, Kind::Bool)?;
                    stack.push(Kind::Bool);
                }
                Op::Concat => {
                    pop_kind(&mut stack, Kind::Text)?;
                    pop_kind(&mut stack, Kind::Text)?;
                    stack.push(Kind::Text);
                }
                Op::ToText => {
                    if pop(&mut stack)? == Kind::Text {
                        return Err("ToText needs a scalar".into());
                    }
                    stack.push(Kind::Text);
                }
                Op::And | Op::Or => {
                    pop_kind(&mut stack, Kind::Bool)?;
                    pop_kind(&mut stack, Kind::Bool)?;
                    stack.push(Kind::Bool);
                }
                Op::Convert(ty) => {
                    let to = numeric(ty)?;
                    if pop(&mut stack)? == Kind::Bool {
                        return Err("a bool cannot be converted".into());
                    }
                    stack.push(to);
                }
                Op::Jump(target) => next = vec![crate::limits::position(*target)],
                Op::JumpFalse(target) | Op::JumpFalseBlock(target, _) => {
                    pop_kind(&mut stack, Kind::Bool)?;
                    next.push(crate::limits::position(*target));
                }
                Op::LoopEnter => {
                    if let Err(index) = loops.binary_search(&pc) {
                        loops.insert(index, pc);
                    }
                }
                Op::LoopBack(entry) => {
                    let entry = crate::limits::position(*entry);
                    if !matches!(code.get(entry), Some(Op::LoopEnter)) {
                        return Err("loop back edge".into());
                    }
                    if !region.get(entry).copied().unwrap_or(false) {
                        return Err("a loop that starts outside the #jit block ends in it".into());
                    }
                    next = vec![entry + 1];
                }
                Op::Return => {
                    let result = match &f.signature.result {
                        Some(ty) => vec![operand(ty).ok_or(RESULT)?],
                        None => vec![],
                    };
                    if stack != result {
                        return Err("return operands".into());
                    }
                    next.clear();
                }
                op => {
                    let name = format!("{op:?}");
                    let name = name.split('(').next().unwrap_or("instruction");
                    return Err(format!("uses {name}, which the JIT cannot translate"));
                }
            }
        }
        max_depth = max_depth.max(stack.len());
        for n in next {
            // Outside the region the interpreter continues with this stack.
            let slot = stacks.get_mut(n).ok_or("successor outside function")?;
            match slot {
                None => {
                    *slot = Some(stack.clone());
                    if region[n] {
                        work.push(n);
                    }
                }
                Some(known) if *known == stack => {}
                Some(_) => return Err("operand kinds differ at a join".into()),
            }
        }
    }
    // Block starts: region starts, branch targets and every instruction after a
    // branch or a call. Long straight-line runs are split.
    let reachable = |pc: usize| region[pc] && stacks[pc].is_some();
    let mut starts = std::collections::BTreeSet::new();
    for &(start, end) in &regions {
        if start < end {
            starts.insert(start);
        }
    }
    for (pc, op) in code.iter().enumerate() {
        if !reachable(pc) {
            continue;
        }
        let targets: &[u64] = match op {
            Op::Jump(t) | Op::JumpFalse(t) | Op::JumpFalseBlock(t, _) => std::slice::from_ref(t),
            _ => &[],
        };
        for t in targets {
            if reachable(crate::limits::position(*t)) {
                starts.insert(crate::limits::position(*t));
            }
        }
        if let Op::LoopBack(entry) = op {
            starts.insert(crate::limits::position(*entry) + 1);
        }
        if (matches!(
            op,
            Op::Jump(_) | Op::JumpFalse(_) | Op::JumpFalseBlock(..) | Op::LoopBack(_) | Op::Return
        ) || steps.contains(&pc))
            && pc + 1 < code.len()
            && reachable(pc + 1)
        {
            starts.insert(pc + 1);
        }
    }
    let mut blocks = BTreeMap::new();
    let mut pending: Vec<usize> = starts.into_iter().collect();
    pending.reverse();
    while let Some(start) = pending.pop() {
        if blocks.contains_key(&start) {
            continue;
        }
        let mut pc = start;
        let end = loop {
            if terminator(&code[pc])
                || steps.contains(&pc)
                || matches!(code[pc], Op::JumpFalse(_) | Op::JumpFalseBlock(..))
                || pc + 1 >= code.len()
                || !reachable(pc + 1)
                || blocks.contains_key(&(pc + 1))
                || pending.last() == Some(&(pc + 1))
            {
                break pc + 1;
            }
            if pc + 1 - start >= MAX_BLOCK {
                pending.push(pc + 1);
                break pc + 1;
            }
            pc += 1;
        };
        blocks.insert(start, end);
    }
    for (&start, &end) in &blocks {
        if !reachable(start)
            || (end < code.len() && stacks[end].is_none() && !terminator(&code[end - 1]))
        {
            return Err("block boundary".into());
        }
    }
    let plan = Plan {
        texts,
        constants,
        locals,
        stacks,
        steps,
        helpers,
        blocks,
        loops,
        max_depth,
    };
    if plan.slots() >= MAX_SLOTS {
        return Err(
            "too many local variables, loops and intermediate values (at most 4095)".into(),
        );
    }
    Ok(plan)
}
