//! ARM64 code generator and the JIT profile of the machine-code check.
//!
//! Register use: x27 points at the slots (locals, operands, loop counters),
//! x28 at the exit record, x24 holds the instruction allowance and x25 the
//! instructions charged so far. x9-x13 and d0-d3 are scratch. The code never
//! uses SP, x18 or x29; it calls only the VM helpers named in the exit record
//! and leaves only by RET after writing the exit record:
//! word 0 = instructions charged, word 1 = the allowance, word 2 = bytecode
//! position, word 3 = exit kind, word 4 = the run (string and value tables),
//! words 5-8 = the helper addresses.
use super::{
    EXIT_BUDGET, EXIT_CALL, EXIT_HANDOFF, EXIT_RETURN, EXIT_RUN, HELPER_CONCAT, HELPER_EQ,
    HELPER_OBJECT, HELPER_TO_TEXT,
};
use crate::jit_analysis::{encode, kind, kind_code, Kind, Plan, MAX_BLOCK};
use crate::{Op, Result};
use std::collections::BTreeMap;

/// Machine code of one function and the byte offset of each block start.
pub(in crate::vm) struct Generated {
    pub(in crate::vm) words: Vec<u32>,
    pub(in crate::vm) entries: BTreeMap<usize, usize>,
}

const SLOTS: u32 = 27;
const EXIT: u32 = 28;
const LIMIT: u32 = 24;
const COUNT: u32 = 25;
const X0: u32 = 9;
const X1: u32 = 10;
const X2: u32 = 11;
const X3: u32 = 12;
const X4: u32 = 13;
const ZR: u32 = 31;
/// Argument and result registers of a helper call.
const A0: u32 = 0;
const A1: u32 = 1;
const A2: u32 = 2;
/// Holds the helper's address for `BLR`.
const IP0: u32 = 16;
/// Keeps the return address across a helper call; the entry saved it.
const SAVE: u32 = 19;
const LR: u32 = 30;
const BLR_IP0: u32 = 0xD63F_0000 | (IP0 << 5);

const EQ: u32 = 0;
const NE: u32 = 1;
const LO: u32 = 3;
const MI: u32 = 4;
const PL: u32 = 5;
const VS: u32 = 6;
const HI: u32 = 8;
const LS: u32 = 9;
const GE: u32 = 10;
const LT: u32 = 11;
const LE: u32 = 13;

const RET: u32 = 0xD65F_03C0;

fn ldr(rt: u32, rn: u32, word: usize) -> u32 {
    0xF940_0000 | ((word as u32) << 10) | (rn << 5) | rt
}
fn str_x(rt: u32, rn: u32, word: usize) -> u32 {
    0xF900_0000 | ((word as u32) << 10) | (rn << 5) | rt
}
fn ldr_d(dt: u32, rn: u32, word: usize) -> u32 {
    0xFD40_0000 | ((word as u32) << 10) | (rn << 5) | dt
}
fn str_d(dt: u32, rn: u32, word: usize) -> u32 {
    0xFD00_0000 | ((word as u32) << 10) | (rn << 5) | dt
}
fn movz(rd: u32, imm: u32, hw: u32) -> u32 {
    0xD280_0000 | (hw << 21) | (imm << 5) | rd
}
fn movk(rd: u32, imm: u32, hw: u32) -> u32 {
    0xF280_0000 | (hw << 21) | (imm << 5) | rd
}
fn add_imm(rd: u32, rn: u32, imm: u32) -> u32 {
    0x9100_0000 | (imm << 10) | (rn << 5) | rd
}
fn sub_imm(rd: u32, rn: u32, imm: u32) -> u32 {
    0xD100_0000 | (imm << 10) | (rn << 5) | rd
}
fn cmp_imm(rn: u32, imm: u32) -> u32 {
    0xF100_001F | (imm << 10) | (rn << 5)
}
fn cmn_imm(rn: u32, imm: u32) -> u32 {
    0xB100_001F | (imm << 10) | (rn << 5)
}
fn reg3(base: u32, rd: u32, rn: u32, rm: u32) -> u32 {
    base | (rm << 16) | (rn << 5) | rd
}
fn adds(rd: u32, rn: u32, rm: u32) -> u32 {
    reg3(0xAB00_0000, rd, rn, rm)
}
fn subs(rd: u32, rn: u32, rm: u32) -> u32 {
    reg3(0xEB00_0000, rd, rn, rm)
}
fn add(rd: u32, rn: u32, rm: u32) -> u32 {
    reg3(0x8B00_0000, rd, rn, rm)
}
fn and(rd: u32, rn: u32, rm: u32) -> u32 {
    reg3(0x8A00_0000, rd, rn, rm)
}
fn orr(rd: u32, rn: u32, rm: u32) -> u32 {
    reg3(0xAA00_0000, rd, rn, rm)
}
fn mov(rd: u32, rm: u32) -> u32 {
    orr(rd, ZR, rm)
}
fn cmp(rn: u32, rm: u32) -> u32 {
    subs(ZR, rn, rm)
}
fn negs(rd: u32, rm: u32) -> u32 {
    subs(rd, ZR, rm)
}
fn mul(rd: u32, rn: u32, rm: u32) -> u32 {
    reg3(0x9B00_7C00, rd, rn, rm)
}
fn smulh(rd: u32, rn: u32, rm: u32) -> u32 {
    reg3(0x9B40_7C00, rd, rn, rm)
}
fn msub(rd: u32, rn: u32, rm: u32, ra: u32) -> u32 {
    reg3(0x9B00_8000, rd, rn, rm) | (ra << 10)
}
fn sdiv(rd: u32, rn: u32, rm: u32) -> u32 {
    reg3(0x9AC0_0C00, rd, rn, rm)
}
fn udiv(rd: u32, rn: u32, rm: u32) -> u32 {
    reg3(0x9AC0_0800, rd, rn, rm)
}
fn asr63(rd: u32, rn: u32) -> u32 {
    0x937F_FC00 | (rn << 5) | rd
}
fn cset(rd: u32, cond: u32) -> u32 {
    0x9A9F_07E0 | ((cond ^ 1) << 12) | rd
}
fn eor1(rd: u32, rn: u32) -> u32 {
    0xD240_0000 | (rn << 5) | rd
}
fn fadd(d: u32, n: u32, m: u32) -> u32 {
    reg3(0x1E60_2800, d, n, m)
}
fn fsub(d: u32, n: u32, m: u32) -> u32 {
    reg3(0x1E60_3800, d, n, m)
}
fn fmul(d: u32, n: u32, m: u32) -> u32 {
    reg3(0x1E60_0800, d, n, m)
}
fn fdiv(d: u32, n: u32, m: u32) -> u32 {
    reg3(0x1E60_1800, d, n, m)
}
fn fneg(d: u32, n: u32) -> u32 {
    0x1E61_4000 | (n << 5) | d
}
fn fabs(d: u32, n: u32) -> u32 {
    0x1E60_C000 | (n << 5) | d
}
fn fcmp(n: u32, m: u32) -> u32 {
    0x1E60_2000 | (m << 16) | (n << 5)
}
fn fcmp_zero(n: u32) -> u32 {
    0x1E60_2008 | (n << 5)
}
fn fmov_from_x(d: u32, n: u32) -> u32 {
    0x9E67_0000 | (n << 5) | d
}
fn scvtf(d: u32, n: u32) -> u32 {
    0x9E62_0000 | (n << 5) | d
}
fn ucvtf(d: u32, n: u32) -> u32 {
    0x9E63_0000 | (n << 5) | d
}
fn fcvtzs(d: u32, n: u32) -> u32 {
    0x9E78_0000 | (n << 5) | d
}
fn fcvtzu(d: u32, n: u32) -> u32 {
    0x9E79_0000 | (n << 5) | d
}

#[derive(Clone, Copy)]
enum Fixup {
    /// B: 26-bit word offset.
    Branch,
    /// B.cond, CBZ, CBNZ: 19-bit word offset at bit 5.
    Short,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Stub {
    pc: usize,
    kind: u64,
    /// Instructions of the block that were charged but did not run.
    skipped: usize,
}

#[derive(Default)]
struct Asm {
    words: Vec<u32>,
    labels: Vec<Option<usize>>,
    fixups: Vec<(usize, Fixup, usize)>,
    stubs: BTreeMap<Stub, usize>,
}

impl Asm {
    fn emit(&mut self, word: u32) {
        self.words.push(word);
    }

    fn label(&mut self) -> usize {
        self.labels.push(None);
        self.labels.len() - 1
    }

    fn bind(&mut self, label: usize) {
        self.labels[label] = Some(self.words.len());
    }

    fn b(&mut self, label: usize) {
        self.fixups.push((self.words.len(), Fixup::Branch, label));
        self.emit(0x1400_0000);
    }

    fn b_cond(&mut self, cond: u32, label: usize) {
        self.fixups.push((self.words.len(), Fixup::Short, label));
        self.emit(0x5400_0000 | cond);
    }

    fn cbz(&mut self, rt: u32, label: usize) {
        self.fixups.push((self.words.len(), Fixup::Short, label));
        self.emit(0xB400_0000 | rt);
    }

    fn stub(&mut self, pc: usize, kind: u64, skipped: usize) -> usize {
        let stub = Stub { pc, kind, skipped };
        if let Some(&label) = self.stubs.get(&stub) {
            return label;
        }
        let label = self.label();
        self.stubs.insert(stub, label);
        label
    }

    fn mov_imm(&mut self, rd: u32, value: u64) {
        if value == 0 {
            self.emit(movz(rd, 0, 0));
            return;
        }
        let mut first = true;
        for hw in 0..4 {
            let part = ((value >> (16 * hw)) & 0xFFFF) as u32;
            if part != 0 {
                self.emit(if first {
                    movz(rd, part, hw)
                } else {
                    movk(rd, part, hw)
                });
                first = false;
            }
        }
    }

    /// Emit the exit stubs and resolve every branch.
    fn finish(mut self) -> Result<Vec<u32>> {
        let stubs: Vec<(Stub, usize)> = self.stubs.iter().map(|(s, l)| (*s, *l)).collect();
        for (stub, label) in stubs {
            self.bind(label);
            if stub.skipped > 0 {
                self.emit(sub_imm(COUNT, COUNT, stub.skipped as u32));
            }
            self.mov_imm(X0, stub.pc as u64);
            self.emit(str_x(X0, EXIT, 2));
            self.mov_imm(X0, stub.kind);
            self.emit(str_x(X0, EXIT, 3));
            self.emit(str_x(COUNT, EXIT, 0));
            self.emit(RET);
        }
        for &(at, fixup, label) in &self.fixups {
            let target = self.labels[label].ok_or("unbound JIT label")?;
            let delta = target as i64 - at as i64;
            self.words[at] |= match fixup {
                Fixup::Branch => {
                    if !(-(1 << 25)..(1 << 25)).contains(&delta) {
                        return Err("JIT branch out of range".into());
                    }
                    (delta as u32) & 0x03FF_FFFF
                }
                Fixup::Short => {
                    if !(-(1 << 18)..(1 << 18)).contains(&delta) {
                        return Err("JIT branch out of range".into());
                    }
                    ((delta as u32) & 0x7_FFFF) << 5
                }
            };
        }
        Ok(self.words)
    }
}

/// Translate a function whose plan was accepted by the analysis.
pub(in crate::vm) fn generate(plan: &Plan, code: &[Op]) -> Result<Generated> {
    let mut asm = Asm::default();
    let mut labels = BTreeMap::new();
    for &start in plan.blocks.keys() {
        labels.insert(start, asm.label());
    }
    // A position outside the translated blocks continues in the interpreter.
    let block = |asm: &mut Asm, pc: usize| -> usize {
        labels
            .get(&pc)
            .copied()
            .unwrap_or_else(|| asm.stub(pc, EXIT_HANDOFF, 0))
    };
    let mut entries = BTreeMap::new();
    let starts: Vec<(usize, usize)> = plan.blocks.iter().map(|(s, e)| (*s, *e)).collect();
    for (index, &(start, end)) in starts.iter().enumerate() {
        let label = block(&mut asm, start);
        asm.bind(label);
        entries.insert(start, asm.words.len() * 4);
        let cost = end - start;
        if cost == 0 || cost > MAX_BLOCK {
            return Err("JIT block size".into());
        }
        // Charge the whole block or leave before it.
        asm.emit(add_imm(X0, COUNT, cost as u32));
        asm.emit(cmp(X0, LIMIT));
        let budget = asm.stub(start, EXIT_BUDGET, 0);
        asm.b_cond(HI, budget);
        asm.emit(mov(COUNT, X0));
        for pc in start..end {
            let depth = plan.stacks[pc]
                .as_ref()
                .ok_or("JIT unreachable instruction")?
                .len();
            lower(&mut asm, plan, code, pc, end, depth, &block)?;
        }
        let last = &code[end - 1];
        let falls_through = !plan.steps.contains(&(end - 1))
            && !matches!(last, Op::Jump(_) | Op::LoopBack(_) | Op::Return);
        if falls_through && starts.get(index + 1).map(|(s, _)| *s) != Some(end) {
            let label = block(&mut asm, end);
            asm.b(label);
        }
    }
    let words = asm.finish()?;
    Ok(Generated { words, entries })
}

fn lower(
    asm: &mut Asm,
    plan: &Plan,
    code: &[Op],
    pc: usize,
    end: usize,
    depth: usize,
    block: &dyn Fn(&mut Asm, usize) -> usize,
) -> Result<()> {
    let stack = plan.stacks[pc]
        .as_ref()
        .ok_or("JIT unreachable instruction")?;
    let slot = |d: usize| plan.operand_slot(d);
    let top = |n: usize| -> Result<usize> {
        depth
            .checked_sub(n)
            .map(slot)
            .ok_or_else(|| "JIT operand underflow".into())
    };
    let handoff = |asm: &mut Asm| asm.stub(pc, EXIT_HANDOFF, end - pc);
    let position = |index: u64| crate::limits::position(index);
    // The interpreter runs a step and then continues in machine code after it.
    if plan.steps.contains(&pc) {
        let exit = asm.stub(pc, EXIT_CALL, end - pc);
        asm.b(exit);
        return Ok(());
    }
    // The collection helper runs the instruction on the slots itself.
    if plan.helpers.contains(&pc) {
        let failed = handoff(asm);
        let at = u32::try_from(pc)
            .ok()
            .filter(|at| *at <= 0xFFFF)
            .ok_or("JIT position")?;
        call_helper(asm, HELPER_OBJECT, movz(A1, at, 0), mov(A2, ZR), failed);
        return Ok(());
    }
    match &code[pc] {
        Op::Const(_) if plan.constants.contains_key(&pc) => {
            asm.mov_imm(X0, plan.constants[&pc] as u64);
            asm.emit(str_x(X0, SLOTS, slot(depth)));
        }
        Op::Concat => {
            let failed = handoff(asm);
            call_helper(
                asm,
                HELPER_CONCAT,
                ldr(A1, SLOTS, top(2)?),
                ldr(A2, SLOTS, top(1)?),
                failed,
            );
            asm.emit(str_x(X0, SLOTS, top(2)?));
        }
        Op::ToText => {
            let failed = handoff(asm);
            let k = stack[depth - 1];
            call_helper(
                asm,
                HELPER_TO_TEXT,
                ldr(A1, SLOTS, top(1)?),
                movz(A2, kind_code(k), 0),
                failed,
            );
            asm.emit(str_x(X0, SLOTS, top(1)?));
        }
        Op::Eq(_) if stack[depth - 1] == Kind::Text => {
            let failed = handoff(asm);
            call_helper(
                asm,
                HELPER_EQ,
                ldr(A1, SLOTS, top(2)?),
                ldr(A2, SLOTS, top(1)?),
                failed,
            );
            asm.emit(str_x(X0, SLOTS, top(2)?));
        }
        Op::Const(value) => {
            let k = kind(&value.ty()).ok_or("JIT constant")?;
            asm.mov_imm(X0, encode(value, k).ok_or("JIT constant")?);
            asm.emit(str_x(X0, SLOTS, slot(depth)));
        }
        Op::LoadLocal(i) => {
            asm.emit(ldr(X0, SLOTS, position(*i)));
            asm.emit(str_x(X0, SLOTS, slot(depth)));
        }
        Op::StoreLocal(i) => {
            asm.emit(ldr(X0, SLOTS, top(1)?));
            asm.emit(str_x(X0, SLOTS, position(*i)));
        }
        Op::Pop | Op::JitMark => {}
        Op::LoopEnter => {
            let counter = plan.loop_slot(pc).ok_or("JIT loop slot")?;
            asm.emit(movz(X0, 0, 0));
            asm.emit(str_x(X0, SLOTS, counter));
        }
        Op::LoopBack(entry) => {
            let entry = position(*entry);
            let counter = plan.loop_slot(entry).ok_or("JIT loop slot")?;
            let trap = handoff(asm);
            asm.emit(ldr(X0, SLOTS, counter));
            asm.emit(cmn_imm(X0, 1));
            asm.b_cond(EQ, trap);
            asm.emit(add_imm(X0, X0, 1));
            asm.emit(str_x(X0, SLOTS, counter));
            let label = block(asm, entry + 1);
            asm.b(label);
        }
        Op::Jump(target) => {
            let label = block(asm, position(*target));
            asm.b(label);
        }
        Op::JumpFalse(target) | Op::JumpFalseBlock(target, _) => {
            asm.emit(ldr(X0, SLOTS, top(1)?));
            let label = block(asm, position(*target));
            asm.cbz(X0, label);
        }
        Op::Return => {
            let exit = asm.stub(pc, EXIT_RETURN, 0);
            asm.b(exit);
        }
        Op::Not => {
            asm.emit(ldr(X0, SLOTS, top(1)?));
            asm.emit(eor1(X0, X0));
            asm.emit(str_x(X0, SLOTS, top(1)?));
        }
        Op::And | Op::Or => {
            asm.emit(ldr(X0, SLOTS, top(2)?));
            asm.emit(ldr(X1, SLOTS, top(1)?));
            asm.emit(if matches!(code[pc], Op::And) {
                and(X0, X0, X1)
            } else {
                orr(X0, X0, X1)
            });
            asm.emit(str_x(X0, SLOTS, top(2)?));
        }
        Op::Eq(_) => {
            asm.emit(ldr(X0, SLOTS, top(2)?));
            asm.emit(ldr(X1, SLOTS, top(1)?));
            asm.emit(cmp(X0, X1));
            asm.emit(cset(X0, EQ));
            asm.emit(str_x(X0, SLOTS, top(2)?));
        }
        Op::Lt(_) | Op::Le(_) => {
            let less = matches!(code[pc], Op::Lt(_));
            let k = stack[depth - 1];
            if k == Kind::Float {
                asm.emit(ldr_d(0, SLOTS, top(2)?));
                asm.emit(ldr_d(1, SLOTS, top(1)?));
                asm.emit(fcmp(0, 1));
                asm.emit(cset(X0, if less { MI } else { LS }));
            } else {
                asm.emit(ldr(X0, SLOTS, top(2)?));
                asm.emit(ldr(X1, SLOTS, top(1)?));
                asm.emit(cmp(X0, X1));
                let cond = match (k, less) {
                    (Kind::Int, true) => LT,
                    (Kind::Int, false) => LE,
                    (_, true) => LO,
                    (_, false) => LS,
                };
                asm.emit(cset(X0, cond));
            }
            asm.emit(str_x(X0, SLOTS, top(2)?));
        }
        Op::Add(_) | Op::Sub(_) | Op::Mul(_) | Op::Div(_) | Op::Rem(_) => {
            let k = stack[depth - 1];
            let trap = handoff(asm);
            if k == Kind::Float {
                asm.emit(ldr_d(0, SLOTS, top(2)?));
                asm.emit(ldr_d(1, SLOTS, top(1)?));
                match code[pc] {
                    Op::Add(_) => asm.emit(fadd(0, 0, 1)),
                    Op::Sub(_) => asm.emit(fsub(0, 0, 1)),
                    Op::Mul(_) => asm.emit(fmul(0, 0, 1)),
                    Op::Div(_) => {
                        asm.emit(fcmp_zero(1));
                        asm.b_cond(EQ, trap);
                        asm.emit(fdiv(0, 0, 1));
                    }
                    _ => return Err("JIT float remainder".into()),
                }
                finish_float(asm, trap);
                asm.emit(str_d(0, SLOTS, top(2)?));
                return Ok(());
            }
            asm.emit(ldr(X0, SLOTS, top(2)?));
            asm.emit(ldr(X1, SLOTS, top(1)?));
            match (k, &code[pc]) {
                (Kind::Int, Op::Add(_)) => {
                    asm.emit(adds(X0, X0, X1));
                    asm.b_cond(VS, trap);
                }
                (Kind::Int, Op::Sub(_)) => {
                    asm.emit(subs(X0, X0, X1));
                    asm.b_cond(VS, trap);
                }
                (Kind::Int, Op::Mul(_)) => {
                    asm.emit(mul(X2, X0, X1));
                    asm.emit(smulh(X3, X0, X1));
                    asm.emit(asr63(X4, X2));
                    asm.emit(cmp(X3, X4));
                    asm.b_cond(NE, trap);
                    asm.emit(mov(X0, X2));
                }
                (Kind::Int, Op::Div(_) | Op::Rem(_)) => {
                    // checked_div / checked_rem: zero divisor and MIN / -1.
                    asm.cbz(X1, trap);
                    let fine = asm.label();
                    asm.emit(cmn_imm(X1, 1));
                    asm.b_cond(NE, fine);
                    asm.mov_imm(X2, i64::MIN as u64);
                    asm.emit(cmp(X0, X2));
                    asm.b_cond(EQ, trap);
                    asm.bind(fine);
                    if matches!(code[pc], Op::Div(_)) {
                        asm.emit(sdiv(X0, X0, X1));
                    } else {
                        asm.emit(sdiv(X2, X0, X1));
                        asm.emit(msub(X0, X2, X1, X0));
                    }
                }
                (Kind::Byte, Op::Add(_)) => {
                    asm.emit(add(X0, X0, X1));
                    asm.emit(cmp_imm(X0, 255));
                    asm.b_cond(HI, trap);
                }
                (Kind::Byte, Op::Sub(_)) => {
                    asm.emit(subs(X0, X0, X1));
                    asm.b_cond(LO, trap);
                }
                (Kind::Byte, Op::Mul(_)) => {
                    asm.emit(mul(X0, X0, X1));
                    asm.emit(cmp_imm(X0, 255));
                    asm.b_cond(HI, trap);
                }
                (Kind::Byte, Op::Div(_)) => {
                    asm.cbz(X1, trap);
                    asm.emit(udiv(X0, X0, X1));
                }
                (Kind::Byte, Op::Rem(_)) => {
                    asm.cbz(X1, trap);
                    asm.emit(udiv(X2, X0, X1));
                    asm.emit(msub(X0, X2, X1, X0));
                }
                _ => return Err("JIT arithmetic".into()),
            }
            asm.emit(str_x(X0, SLOTS, top(2)?));
        }
        Op::Neg(_) => {
            let trap = handoff(asm);
            if stack[depth - 1] == Kind::Float {
                asm.emit(ldr_d(0, SLOTS, top(1)?));
                asm.emit(fneg(0, 0));
                finish_float(asm, trap);
                asm.emit(str_d(0, SLOTS, top(1)?));
            } else {
                asm.emit(ldr(X0, SLOTS, top(1)?));
                asm.emit(negs(X0, X0));
                asm.b_cond(VS, trap);
                asm.emit(str_x(X0, SLOTS, top(1)?));
            }
        }
        Op::Convert(ty) => {
            let from = stack[depth - 1];
            let to = kind(ty).ok_or("JIT conversion")?;
            let trap = handoff(asm);
            match (from, to) {
                (a, b) if a == b => {}
                (Kind::Byte, Kind::Int) => {}
                (Kind::Int, Kind::Byte) => {
                    asm.emit(ldr(X0, SLOTS, top(1)?));
                    asm.emit(cmp_imm(X0, 255));
                    asm.b_cond(HI, trap);
                }
                (Kind::Int | Kind::Byte, Kind::Float) => {
                    asm.emit(ldr(X0, SLOTS, top(1)?));
                    asm.emit(if from == Kind::Int {
                        scvtf(0, X0)
                    } else {
                        ucvtf(0, X0)
                    });
                    asm.emit(str_d(0, SLOTS, top(1)?));
                }
                (Kind::Float, Kind::Int) => {
                    asm.emit(ldr_d(0, SLOTS, top(1)?));
                    asm.mov_imm(X1, (-9_223_372_036_854_775_808.0f64).to_bits());
                    asm.emit(fmov_from_x(1, X1));
                    asm.emit(fcmp(0, 1));
                    asm.b_cond(MI, trap);
                    asm.mov_imm(X1, 9_223_372_036_854_775_808.0f64.to_bits());
                    asm.emit(fmov_from_x(1, X1));
                    asm.emit(fcmp(0, 1));
                    asm.b_cond(GE, trap);
                    asm.emit(fcvtzs(X0, 0));
                    asm.emit(str_x(X0, SLOTS, top(1)?));
                }
                (Kind::Float, Kind::Byte) => {
                    asm.emit(ldr_d(0, SLOTS, top(1)?));
                    asm.emit(fcmp_zero(0));
                    asm.b_cond(MI, trap);
                    asm.mov_imm(X1, 256.0f64.to_bits());
                    asm.emit(fmov_from_x(1, X1));
                    asm.emit(fcmp(0, 1));
                    asm.b_cond(GE, trap);
                    asm.emit(fcvtzu(X0, 0));
                    asm.emit(str_x(X0, SLOTS, top(1)?));
                }
                _ => return Err("JIT conversion".into()),
            }
        }
        _ => return Err("JIT instruction".into()),
    }
    Ok(())
}

/// Call a VM helper with the run in x0 and `first`, `second` loading x1 and x2.
/// The result lands in x9; the helper's "no" (all ones) leaves to the
/// interpreter at the instruction, which then runs it itself.
fn call_helper(asm: &mut Asm, helper: usize, first: u32, second: u32, failed: usize) {
    asm.emit(ldr(A0, EXIT, EXIT_RUN));
    asm.emit(first);
    asm.emit(second);
    asm.emit(mov(SAVE, LR));
    asm.emit(ldr(IP0, EXIT, helper));
    asm.emit(BLR_IP0);
    asm.emit(mov(LR, SAVE));
    asm.emit(mov(X0, A0));
    asm.emit(cmn_imm(X0, 1));
    asm.b_cond(EQ, failed);
}

/// A float result must be finite; zero is stored as positive zero.
fn finish_float(asm: &mut Asm, trap: usize) {
    asm.emit(fabs(1, 0));
    asm.mov_imm(X4, f64::INFINITY.to_bits());
    asm.emit(fmov_from_x(2, X4));
    asm.emit(fcmp(1, 2));
    asm.b_cond(PL, trap);
    asm.emit(fmov_from_x(3, ZR));
    asm.emit(fadd(0, 0, 3));
}

/// The JIT profile of the machine-code check: only the instruction forms the
/// generator emits, only its registers, memory only in the slot area or as
/// stores into the exit record, branches only inside the function, and RET as
/// the only way out. The one call is `BLR x16` to a VM helper: the word before
/// it loads x16 from the helper words of the exit record, and the word after it
/// restores the return address. Helper arguments are slots, kind numbers and,
/// for the collection helper, the bytecode position.
pub(in crate::vm) fn verify(
    words: &[u32],
    slots: usize,
    entries: &BTreeMap<usize, usize>,
) -> Result<()> {
    if words.is_empty() || words.len() > (1 << 24) {
        return Err("JIT code size".into());
    }
    for offset in entries.values() {
        if offset % 4 != 0 || offset / 4 >= words.len() {
            return Err("JIT entry offset".into());
        }
    }
    match words.last() {
        Some(&RET) => {}
        Some(&word) if word & 0xFC00_0000 == 0x1400_0000 => {}
        _ => return Err("JIT code can run past its end".into()),
    }
    for (at, &word) in words.iter().enumerate() {
        let before = at.checked_sub(1).and_then(|i| words.get(i)).copied();
        let after = words.get(at + 1).copied();
        if helper_call(word, before, after, slots)? {
            continue;
        }
        check(word, at, words.len(), slots)
            .map_err(|error| format!("JIT check at word {at}: {error}"))?;
    }
    Ok(())
}

/// Whether `word` is one of the fixed forms of a helper call. `before` and
/// `after` are the neighbouring words.
fn helper_call(word: u32, before: Option<u32>, after: Option<u32>, slots: usize) -> Result<bool> {
    let helpers = [HELPER_EQ, HELPER_CONCAT, HELPER_TO_TEXT, HELPER_OBJECT];
    let loads_helper = |w: Option<u32>| helpers.iter().any(|&h| w == Some(ldr(IP0, EXIT, h)));
    if word == BLR_IP0 {
        if !loads_helper(before) || after != Some(mov(LR, SAVE)) {
            return Err("a call must load a VM helper just before it".into());
        }
        return Ok(true);
    }
    if helpers.iter().any(|&h| word == ldr(IP0, EXIT, h)) {
        if after != Some(BLR_IP0) {
            return Err("a helper address must be called at once".into());
        }
        return Ok(true);
    }
    if word == ldr(A0, EXIT, EXIT_RUN)
        || word == mov(SAVE, LR)
        || word == mov(LR, SAVE)
        || word == mov(X0, A0)
        || (0..4).any(|code| word == movz(A2, code, 0))
        || word == mov(A2, ZR)
        || word & 0xFFE0_001F == movz(A1, 0, 0)
        || (word & 0xFFC0_0000 == 0xF940_0000
            && matches!(word & 31, A1 | A2)
            && (word >> 5) & 31 == SLOTS
            && (((word >> 10) & 0xFFF) as usize) < slots)
    {
        return Ok(true);
    }
    Ok(false)
}

fn check(word: u32, at: usize, len: usize, slots: usize) -> Result<()> {
    let rd = word & 31;
    let rn = (word >> 5) & 31;
    let rm = (word >> 16) & 31;
    let ra = (word >> 10) & 31;
    let dest = |r: u32| -> Result<()> {
        if (9..=13).contains(&r) || r == COUNT {
            Ok(())
        } else {
            Err(format!("register x{r} may not be written"))
        }
    };
    let source = |r: u32| -> Result<()> {
        if (9..=13).contains(&r) || r == LIMIT || r == COUNT || r == ZR {
            Ok(())
        } else {
            Err(format!("register x{r} may not be read"))
        }
    };
    let pointer_source = |r: u32| -> Result<()> {
        if r == ZR {
            return Err("SP may not be used".into());
        }
        source(r)
    };
    let fp = |r: u32| -> Result<()> {
        if r <= 3 {
            Ok(())
        } else {
            Err(format!("register d{r} may not be used"))
        }
    };
    let target = |delta: i64| -> Result<()> {
        let to = at as i64 + delta;
        if (0..len as i64).contains(&to) {
            Ok(())
        } else {
            Err("branch outside the function".into())
        }
    };
    let short = || ((((word >> 5) & 0x7_FFFF) << 13) as i32 >> 13) as i64;
    if word == RET {
        return Ok(());
    }
    if word & 0xFC00_0000 == 0x1400_0000 {
        return target((((word & 0x03FF_FFFF) << 6) as i32 >> 6) as i64);
    }
    if word & 0xFF00_0010 == 0x5400_0000 {
        if word & 15 >= 14 {
            return Err("unconditional B.cond".into());
        }
        return target(short());
    }
    if word & 0xFF00_0000 == 0xB400_0000 {
        source(rd)?;
        return target(short());
    }
    let imm12 = ((word >> 10) & 0xFFF) as usize;
    match word & 0xFFC0_0000 {
        0xF940_0000 => {
            // LDR Xt, [x27, #slot]
            if rn != SLOTS || imm12 >= slots {
                return Err("load outside the slot area".into());
            }
            return dest(rd);
        }
        0xF900_0000 => {
            match rn {
                SLOTS if imm12 < slots => {}
                EXIT if matches!(imm12, 0 | 2 | 3) => {}
                _ => return Err("store outside the slot area or exit record".into()),
            }
            return source(rd);
        }
        0xFD40_0000 | 0xFD00_0000 => {
            if rn != SLOTS || imm12 >= slots {
                return Err("float access outside the slot area".into());
            }
            return fp(rd);
        }
        0x9100_0000 | 0xD100_0000 => {
            // ADD/SUB immediate without shift.
            dest(rd)?;
            return pointer_source(rn);
        }
        _ => {}
    }
    if matches!(word & 0xFF80_0000, 0xD280_0000 | 0xF280_0000) {
        return dest(rd);
    }
    if matches!(word & 0xFFC0_001F, 0xF100_001F | 0xB100_001F) {
        return pointer_source(rn);
    }
    match word & 0xFFE0_FC00 {
        0xAB00_0000 | 0xEB00_0000 => {
            // ADDS/SUBS (also CMP and NEGS with the zero register).
            if rd != ZR {
                dest(rd)?;
            }
            source(rn)?;
            return source(rm);
        }
        0x8B00_0000 | 0x8A00_0000 | 0xAA00_0000 => {
            dest(rd)?;
            source(rn)?;
            return source(rm);
        }
        0x9B40_7C00 | 0x9AC0_0C00 | 0x9AC0_0800 => {
            dest(rd)?;
            source(rn)?;
            return source(rm);
        }
        0x1E60_0800 | 0x1E60_1800 | 0x1E60_2800 | 0x1E60_3800 => {
            fp(rd)?;
            fp(rn)?;
            return fp(rm);
        }
        _ => {}
    }
    if matches!(word & 0xFFE0_8000, 0x9B00_0000 | 0x9B00_8000) {
        dest(rd)?;
        source(rn)?;
        source(rm)?;
        return source(ra);
    }
    if word & 0xFFFF_0FE0 == 0x9A9F_07E0 {
        if (word >> 12) & 15 >= 14 {
            return Err("invalid CSET condition".into());
        }
        return dest(rd);
    }
    match word & 0xFFFF_FC00 {
        0x937F_FC00 | 0xD240_0000 => {
            dest(rd)?;
            return source(rn);
        }
        0x1E61_4000 | 0x1E60_C000 => {
            fp(rd)?;
            return fp(rn);
        }
        0x9E67_0000 | 0x9E62_0000 | 0x9E63_0000 => {
            fp(rd)?;
            return source(rn);
        }
        0x9E78_0000 | 0x9E79_0000 => {
            dest(rd)?;
            return fp(rn);
        }
        _ => {}
    }
    if word & 0xFFE0_FC1F == 0x1E60_2000 {
        fp(rn)?;
        return fp(rm);
    }
    if word & 0xFFFF_FC1F == 0x1E60_2008 {
        return fp(rn);
    }
    Err(format!(
        "instruction {word:#010x} is not in the JIT profile"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodings_match_the_architecture_manual() {
        assert_eq!(ldr(9, 27, 3), 0xF940_0F69);
        assert_eq!(str_x(25, 28, 0), 0xF900_0399);
        assert_eq!(adds(9, 9, 10), 0xAB0A_0129);
        assert_eq!(cmp(9, 24), 0xEB18_013F);
        assert_eq!(mov(25, 9), 0xAA09_03F9);
        assert_eq!(cset(9, LT), 0x9A9F_A7E9);
        assert_eq!(asr63(13, 11), 0x937F_FD6D);
        assert_eq!(movz(9, 0x7FF0, 3), 0xD2EF_FE09);
        assert_eq!(fmov_from_x(3, ZR), 0x9E67_03E3);
    }

    #[test]
    fn check_rejects_foreign_instructions() {
        // BL, BLR, SVC, STR through SP, writes to x30.
        for word in [
            0x9400_0000,
            0xD63F_0120,
            0xD400_0001,
            0xF900_03E9,
            0xAA09_03FE,
        ] {
            assert!(check(word, 0, 4, 8).is_err(), "{word:#x}");
        }
        assert!(check(ldr(9, 27, 8), 0, 4, 8).is_err());
        assert!(check(ldr(9, 27, 7), 0, 4, 8).is_ok());
        assert!(check(str_x(9, 28, 1), 0, 4, 8).is_err());
        assert!(check(0x1400_0004, 0, 4, 8).is_err());
    }
}
