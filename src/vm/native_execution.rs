//! Host target and scoped native execution boundary. Only explicitly opted-in,
//! verified straight-line CPU leaves have a raw entry; other code stays gated.
use super::security::{Restrictions, SecurityContext};
use super::{
    memory, NativeCallContext, NativeEntry, NativeExecutionFault, NativeOutcome, StackBudget,
    Target, Task, Vm,
};
use crate::native_abi::storage::CallStorage;
use crate::native_abi::{call_layout, machine_inline_type, Shape};
use crate::Result;
use crate::{Op, Signature};
#[path = "native_code_pages.rs"]
mod pages;

/// CPU backend required for native execution on the current host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NativeMachineArchitecture {
    Arm64,
    AppleArm64,
    X86_64,
}

/// Host target identity, not proof that machine-code execution is available.
/// The OS remains part of the target because calling conventions differ.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NativeMachineTarget {
    pub architecture: NativeMachineArchitecture,
    pub operating_system: &'static str,
}

impl NativeMachineTarget {
    pub(super) fn current() -> Option<Self> {
        Self::classify(
            std::env::consts::ARCH,
            std::env::consts::OS,
            usize::BITS,
            cfg!(target_endian = "little"),
        )
    }

    fn classify(
        arch: &str,
        os: &'static str,
        pointer_bits: u32,
        little_endian: bool,
    ) -> Option<Self> {
        if pointer_bits != 64
            || !little_endian
            || !matches!(
                os,
                "windows" | "linux" | "macos" | "android" | "freebsd" | "netbsd"
            )
        {
            return None;
        }
        let architecture = match (arch, os) {
            ("aarch64", "macos") => NativeMachineArchitecture::AppleArm64,
            ("aarch64", _) => NativeMachineArchitecture::Arm64,
            ("x86_64", _) => NativeMachineArchitecture::X86_64,
            _ => return None,
        };
        Some(Self {
            architecture,
            operating_system: os,
        })
    }
}

/// Control transfers reported by a machine-code decoder. All destinations
/// are offsets in the current function, never host addresses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum NativeControlTransfer {
    Next,
    DirectJump(usize),
    ConditionalJump(usize),
    DirectCall(usize),
    IndirectJump,
    IndirectCall,
    Return,
}

/// One decoded instruction in the current code area. This is structural
/// information only; an untrusted producer must not be used as a decoder.
#[derive(Clone, Copy, Debug)]
pub(super) struct NativeInstructionBoundary {
    pub(super) offset: usize,
    pub(super) len: usize,
    pub(super) transfer: NativeControlTransfer,
}

// Separate structural validity from authorization to execute raw transfers.
// A VM-dispatched gate can handle the latter without allowing raw CPU calls.
fn check_control_flow_structure(
    architecture: NativeMachineArchitecture,
    code_len: usize,
    instructions: &[NativeInstructionBoundary],
) -> Result<Option<&'static str>> {
    // Require a complete, ordered partition of the actual code bytes before
    // looking up targets. Page padding is not part of the code area.
    let mut end = 0usize;
    for instruction in instructions {
        let valid_len = match architecture {
            NativeMachineArchitecture::Arm64 | NativeMachineArchitecture::AppleArm64 => {
                instruction.len == 4
            }
            NativeMachineArchitecture::X86_64 => (1..=15).contains(&instruction.len),
        };
        if instruction.offset != end || !valid_len {
            return Err("invalid native instruction boundary".into());
        }
        end = end
            .checked_add(instruction.len)
            .filter(|&n| n <= code_len)
            .ok_or("native instruction outside code area")?;
    }
    if instructions.is_empty() || end != code_len {
        return Err("incomplete native instruction boundaries".into());
    }
    let check_target = |offset: usize| -> Result<()> {
        if offset >= code_len
            || instructions
                .binary_search_by_key(&offset, |instruction| instruction.offset)
                .is_err()
        {
            return Err("invalid native control transfer target".into());
        }
        Ok(())
    };
    let mut unavailable_gate = None;
    for instruction in instructions {
        // Addition is safe after the complete boundary check above.
        let next = instruction.offset + instruction.len;
        match instruction.transfer {
            NativeControlTransfer::Next => check_target(next)?,
            NativeControlTransfer::DirectJump(target) => check_target(target)?,
            NativeControlTransfer::ConditionalJump(target) => {
                check_target(target)?;
                check_target(next)?;
            }
            NativeControlTransfer::DirectCall(target) => {
                check_target(target)?;
                check_target(next)?;
                // The VM-owned call/return gate is not yet available for
                // CPU code. A valid local target alone cannot authorize it.
                unavailable_gate.get_or_insert("native machine call gate unavailable");
            }
            NativeControlTransfer::IndirectCall => {
                check_target(next)?;
                unavailable_gate.get_or_insert("unresolved native indirect control transfer");
            }
            NativeControlTransfer::IndirectJump => {
                unavailable_gate.get_or_insert("unresolved native indirect control transfer");
            }
            NativeControlTransfer::Return => {
                unavailable_gate.get_or_insert("native machine return gate unavailable");
            }
        }
    }
    Ok(unavailable_gate)
}

fn check_control_flow(
    architecture: NativeMachineArchitecture,
    code_len: usize,
    instructions: &[NativeInstructionBoundary],
) -> Result<()> {
    if let Some(error) = check_control_flow_structure(architecture, code_len, instructions)? {
        return Err(error.into());
    }
    Ok(())
}

/// The only raw CPU memory operands currently admitted are relative to the
/// immutable input/output bases. The entry gate must bind these registers to
/// the live call areas before such code can be sealed or executed.
#[derive(Clone, Copy)]
enum NativeMemoryAccess {
    InputRead { offset: usize, width: usize },
    OutputWrite { offset: usize, width: usize },
}

struct NativeMemoryLayout {
    input_size: usize,
    output_size: Option<usize>,
    whole_scalar: bool,
}

impl NativeMemoryLayout {
    fn from_signature(signature: &Signature) -> Result<Self> {
        let layout = call_layout(signature)?;
        Ok(Self {
            input_size: layout.inputs.layout.size,
            whole_scalar: layout
                .output
                .as_ref()
                .is_some_and(|output| output.shape == Shape::Scalar && output.layout.size <= 8),
            output_size: layout
                .output
                .filter(|_| signature.result.as_ref().is_some_and(machine_inline_type))
                .map(|output| output.layout.size),
        })
    }

    fn check(&self, access: NativeMemoryAccess) -> Result<()> {
        match access {
            NativeMemoryAccess::InputRead { offset, width } => {
                if offset
                    .checked_add(width)
                    .is_none_or(|end| end > self.input_size)
                {
                    return Err("native machine input memory bounds".into());
                }
            }
            NativeMemoryAccess::OutputWrite { offset, width } => {
                // The old single-scalar contract stays intact. Wider and
                // aggregate inline results may be written in bounded parts;
                // the leaf gate separately proves complete initialization.
                let size = self
                    .output_size
                    .ok_or("native machine scalar output bounds")?;
                if width == 0
                    || offset.checked_add(width).is_none_or(|end| end > size)
                    || (self.whole_scalar && (offset != 0 || width != size))
                {
                    return Err("native machine scalar output bounds".into());
                }
            }
        }
        Ok(())
    }
}

struct DecodedInstruction {
    boundary: NativeInstructionBoundary,
    memory: Option<NativeMemoryAccess>,
    touches_base: bool,
}

// Explicit guest operands cannot use the host stack or link register.
// Apple also reserves x18 and requires a valid frame record in x29.
// RET is handled separately by
// the VM-owned return gate, not as a guest register operand.
fn check_arm64_guest_register(
    architecture: NativeMachineArchitecture,
    register: u32,
) -> Result<()> {
    if matches!(register, 30 | 31)
        || (architecture == NativeMachineArchitecture::AppleArm64 && matches!(register, 18 | 29))
    {
        return Err("native ARM64 reserved register prohibited".into());
    }
    Ok(())
}

fn x86_indirect_uses_base(modrm: u8, extended: bool) -> Result<bool> {
    let register = (modrm & 7) + if extended { 8 } else { 0 };
    if register == 4 {
        return Err("native x86-64 stack register prohibited".into());
    }
    Ok(matches!(register, 14 | 15))
}

/// Decode recognized register-only instructions, local direct branches and
/// fixed-displacement integer ABI memory operands. No arbitrary addresses,
/// index registers, writeback or stack accesses are admitted.
fn decode_instruction(
    architecture: NativeMachineArchitecture,
    code: &[u8],
    offset: usize,
) -> Result<DecodedInstruction> {
    use NativeControlTransfer::*;
    let mut memory = None;
    let mut touches_base = false;
    let tail = code
        .get(offset..)
        .ok_or("native instruction outside code area")?;
    let relative = |base: usize, displacement: isize| -> Result<usize> {
        base.checked_add_signed(displacement)
            .ok_or_else(|| "native branch offset overflow".into())
    };
    let (len, transfer) = match architecture {
        NativeMachineArchitecture::Arm64 | NativeMachineArchitecture::AppleArm64 => {
            let raw = tail.get(..4).ok_or("truncated ARM64 instruction")?;
            let word = u32::from_le_bytes(raw.try_into().map_err(|_| "invalid ARM64 instruction")?);
            let transfer = if word == 0xd503201f {
                Next // NOP
            } else if word & 0xff000000 == 0xd4000000 || word & 0xff000000 == 0xd5000000 {
                // Exception generation and system instructions, including
                // SVC, HVC, SMC and system register operations. Only the
                // explicitly recognized NOP above is allowed in these groups.
                return Err("native ARM64 system instruction prohibited".into());
            } else if word & 0xfc000000 == 0x14000000 {
                let displacement = (((word << 6) as i32 >> 6) as isize) * 4;
                DirectJump(relative(offset, displacement)?)
            } else if word & 0xfc000000 == 0x94000000 {
                let displacement = (((word << 6) as i32 >> 6) as isize) * 4;
                DirectCall(relative(offset, displacement)?)
            } else if (word >> 5) & 31 != 31 && word & 0xfffffc1f == 0xd61f0000 {
                let register = (word >> 5) & 31;
                check_arm64_guest_register(architecture, register)?;
                touches_base = matches!(register, 27 | 28);
                IndirectJump // BR; no VM-authorized target yet.
            } else if (word >> 5) & 31 != 31 && word & 0xfffffc1f == 0xd63f0000 {
                let register = (word >> 5) & 31;
                check_arm64_guest_register(architecture, register)?;
                touches_base = matches!(register, 27 | 28);
                IndirectCall // BLR; no VM-authorized target yet.
            } else if word == 0xd65f03c0 {
                Return // RET x30; the VM return gate must authorize it.
            } else if word & 0xff000010 == 0x54000000 && word & 15 < 14 {
                let displacement = (((word << 8) as i32 >> 13) as isize) * 4;
                ConditionalJump(relative(offset, displacement)?)
            } else if matches!(word & 0x3fc00000, 0x39000000 | 0x39400000) {
                // Integer STR/LDR (unsigned immediate), no writeback.
                // x27 = input base, x28 = output base. Neither is a data operand.
                let base = (word >> 5) & 31;
                let reg = word & 31;
                if matches!(reg, 27 | 28 | 30 | 31) {
                    return Err("native ARM64 memory data register prohibited".into());
                }
                check_arm64_guest_register(architecture, reg)?;
                let width = 1usize << (word >> 30);
                let displacement = (((word >> 10) & 0xfff) as usize) * width;
                memory = Some(match (word & 0x00400000 != 0, base) {
                    (true, 27) => NativeMemoryAccess::InputRead {
                        offset: displacement,
                        width,
                    },
                    (false, 28) => NativeMemoryAccess::OutputWrite {
                        offset: displacement,
                        width,
                    },
                    _ => return Err("native ARM64 memory region prohibited".into()),
                });
                Next
            } else if word & 0x1f800000 == 0x11000000 && word & 31 != 31 && (word >> 5) & 31 != 31 {
                check_arm64_guest_register(architecture, word & 31)?;
                check_arm64_guest_register(architecture, (word >> 5) & 31)?;
                touches_base = matches!(word & 31, 27 | 28) || matches!((word >> 5) & 31, 27 | 28);
                Next // ADD/SUB (immediate), without SP or register 31.
            } else if word & 0x7f800000 == 0x52800000
                && word & 31 != 31
                && (word & 0x80000000 != 0 || word & 0x00400000 == 0)
            {
                check_arm64_guest_register(architecture, word & 31)?;
                touches_base = matches!(word & 31, 27 | 28);
                Next // MOVZ, with a valid immediate shift for the register width.
            } else {
                return Err("unverified ARM64 instruction".into());
            };
            (4, transfer)
        }
        NativeMachineArchitecture::X86_64 => {
            let branch = |len: usize,
                          displacement: isize,
                          conditional: bool|
             -> Result<(usize, NativeControlTransfer)> {
                let next = offset
                    .checked_add(len)
                    .ok_or("native instruction offset overflow")?;
                let target = relative(next, displacement)?;
                Ok((
                    len,
                    if conditional {
                        ConditionalJump(target)
                    } else {
                        DirectJump(target)
                    },
                ))
            };
            match tail {
                [0x90, ..] => (1, Next), // NOP
                // OS entry/exit, interrupts, system-register/descriptor
                // operations and port I/O. Other encodings and prefixes
                // remain subject to the restrictive allowlist below.
                [0x0f, 0x00 | 0x01 | 0x05 | 0x06 | 0x07 | 0x08 | 0x09 | 0x20..=0x23 | 0x30..=0x35, ..]
                | [0xcc..=0xcf | 0xe4..=0xe7 | 0xec..=0xef | 0xf1 | 0xf4 | 0xfa | 0xfb, ..] => {
                    return Err("native x86-64 system instruction prohibited".into());
                }
                [0xeb, displacement, ..] => branch(2, *displacement as i8 as isize, false)?,
                [0x70..=0x7f, displacement, ..] => branch(2, *displacement as i8 as isize, true)?,
                [0xe9, a, b, c, d, ..] => {
                    branch(5, i32::from_le_bytes([*a, *b, *c, *d]) as isize, false)?
                }
                [0xe8, a, b, c, d, ..] => {
                    let next = offset
                        .checked_add(5)
                        .ok_or("native instruction offset overflow")?;
                    let target = relative(next, i32::from_le_bytes([*a, *b, *c, *d]) as isize)?;
                    (5, DirectCall(target))
                }
                [0xff, modrm, ..] if *modrm & 0xf8 == 0xe0 => {
                    touches_base = x86_indirect_uses_base(*modrm, false)?;
                    (2, IndirectJump)
                }
                [0xff, modrm, ..] if *modrm & 0xf8 == 0xd0 => {
                    touches_base = x86_indirect_uses_base(*modrm, false)?;
                    (2, IndirectCall)
                }
                [rex @ 0x40..=0x4f, 0xff, modrm, ..] if *modrm & 0xf8 == 0xe0 => {
                    touches_base = x86_indirect_uses_base(*modrm, *rex & 1 != 0)?;
                    (3, IndirectJump)
                }
                [rex @ 0x40..=0x4f, 0xff, modrm, ..] if *modrm & 0xf8 == 0xd0 => {
                    touches_base = x86_indirect_uses_base(*modrm, *rex & 1 != 0)?;
                    (3, IndirectCall)
                }
                [0xc3, ..] => (1, Return), // No guest stack return without a VM gate.
                [0x0f, 0x80..=0x8f, a, b, c, d, ..] => {
                    branch(6, i32::from_le_bytes([*a, *b, *c, *d]) as isize, true)?
                }
                [0x41 | 0x49, 0x88 | 0x89 | 0x8a | 0x8b, ..] | [0x66, 0x41, 0x89 | 0x8b, ..] => {
                    // REX.B fixes the memory base to the extended register
                    // bank. r14 = input, r15 = output. REX.R/X are forbidden.
                    let (prefix, width) = match tail {
                        [0x41, 0x88 | 0x8a, ..] => (1, 1),
                        [0x41, 0x89 | 0x8b, ..] => (1, 4),
                        [0x49, 0x89 | 0x8b, ..] => (1, 8),
                        [0x66, 0x41, 0x89 | 0x8b, ..] => (2, 2),
                        _ => return Err("unverified x86-64 memory width".into()),
                    };
                    let opcode = tail[prefix];
                    let modrm = *tail
                        .get(prefix + 1)
                        .ok_or("truncated x86-64 memory operand")?;
                    if (modrm >> 3) & 7 == 4 {
                        return Err("native x86-64 memory data register prohibited".into());
                    }
                    let start = prefix + 2;
                    let (displacement, extra) = match modrm >> 6 {
                        0 => (0i32, 0),
                        1 => (
                            *tail
                                .get(start)
                                .ok_or("truncated x86-64 memory displacement")?
                                as i8 as i32,
                            1,
                        ),
                        2 => {
                            let raw = tail
                                .get(start..start + 4)
                                .ok_or("truncated x86-64 memory displacement")?;
                            (
                                i32::from_le_bytes(
                                    raw.try_into()
                                        .map_err(|_| "invalid x86-64 memory displacement")?,
                                ),
                                4,
                            )
                        }
                        _ => return Err("expected x86-64 memory operand".into()),
                    };
                    let displacement = usize::try_from(displacement)
                        .map_err(|_| "negative native memory displacement")?;
                    memory = Some(match (matches!(opcode, 0x8a | 0x8b), modrm & 7) {
                        (true, 6) => NativeMemoryAccess::InputRead {
                            offset: displacement,
                            width,
                        },
                        (false, 7) => NativeMemoryAccess::OutputWrite {
                            offset: displacement,
                            width,
                        },
                        _ => return Err("native x86-64 memory region prohibited".into()),
                    });
                    (start + extra, Next)
                }
                [0x48, opcode @ 0xb8..=0xbf, ..] if *opcode != 0xbc && tail.len() >= 10 => {
                    (10, Next)
                } // MOV r64, imm64, without RSP.
                [0x48, 0x01 | 0x29 | 0x31 | 0x39 | 0x89, modrm, ..]
                    if *modrm & 0xc0 == 0xc0 && *modrm & 7 != 4 && (*modrm >> 3) & 7 != 4 =>
                {
                    (3, Next)
                }
                // No other prefixes, memory operands, system operations,
                // stack operations or control transfers.
                _ => return Err("unverified x86-64 instruction".into()),
            }
        }
    };
    Ok(DecodedInstruction {
        boundary: NativeInstructionBoundary {
            offset,
            len,
            transfer,
        },
        memory,
        touches_base,
    })
}

#[cfg(test)]
fn verify_machine_code(
    architecture: NativeMachineArchitecture,
    code: &[u8],
    remaining: usize,
) -> Result<()> {
    verify_machine_code_with_memory(architecture, code, remaining, None).map(|_| ())
}

/// Returns whether the code needs the ABI memory-base binding. Verification
/// is conditional on that binding; it does not yet grant execution rights.
fn verify_machine_code_with_memory(
    architecture: NativeMachineArchitecture,
    code: &[u8],
    remaining: usize,
    signature: Option<&Signature>,
) -> Result<bool> {
    let verified = verify_machine_structure(architecture, code, remaining, signature)?;
    verified.require_raw_control()?;
    Ok(verified.uses_memory)
}

/// Shared result of byte decoding, ABI memory checks, reserved-register
/// checks and complete control-flow validation. Neither this result nor a
/// VM control state is an authorization to enter CPU code.
struct VerifiedMachineStructure {
    instructions: Vec<NativeInstructionBoundary>,
    uses_memory: bool,
    unavailable_control_gate: Option<&'static str>,
}

impl VerifiedMachineStructure {
    fn require_raw_control(&self) -> Result<()> {
        if let Some(error) = self.unavailable_control_gate {
            return Err(error.into());
        }
        Ok(())
    }

    fn require_raw_sealing(&self) -> Result<()> {
        self.require_raw_control()?;
        if self.uses_memory {
            return Err("native machine memory binding unavailable".into());
        }
        Ok(())
    }
}

fn verify_machine_structure(
    architecture: NativeMachineArchitecture,
    code: &[u8],
    remaining: usize,
    signature: Option<&Signature>,
) -> Result<VerifiedMachineStructure> {
    verify_machine_structure_with_layout(architecture, code, remaining, || {
        NativeMemoryLayout::from_signature(signature.ok_or("missing native memory layout")?)
    })
}

// Resolve the layout lazily, as before, but permit VM-owned dynamic byte
// views whose bounds are known only after handle resolution.
fn verify_machine_structure_with_layout(
    architecture: NativeMachineArchitecture,
    code: &[u8],
    remaining: usize,
    memory_layout: impl Fn() -> Result<NativeMemoryLayout>,
) -> Result<VerifiedMachineStructure> {
    let (instructions, uses_memory) =
        decode_verified_boundaries(architecture, code, remaining, memory_layout)?;
    let unavailable_control_gate =
        check_control_flow_structure(architecture, code.len(), &instructions)?;
    Ok(VerifiedMachineStructure {
        instructions,
        uses_memory,
        unavailable_control_gate,
    })
}

fn decode_verified_boundaries(
    architecture: NativeMachineArchitecture,
    code: &[u8],
    remaining: usize,
    memory_layout: impl Fn() -> Result<NativeMemoryLayout>,
) -> Result<(Vec<NativeInstructionBoundary>, bool)> {
    // First count the independently decoded instructions so the temporary
    // boundary table can be charged against the existing VM memory budget.
    let mut offset = 0usize;
    let mut count = 0usize;
    let mut layout = None;
    let mut touches_base = false;
    while offset < code.len() {
        let instruction = decode_instruction(architecture, code, offset)?;
        if let Some(access) = instruction.memory {
            if layout.is_none() {
                layout = Some(memory_layout()?);
            }
            layout
                .as_ref()
                .ok_or("missing native memory layout")?
                .check(access)?;
        }
        touches_base |= instruction.touches_base;
        offset = offset
            .checked_add(instruction.boundary.len)
            .ok_or("native instruction offset overflow")?;
        count = count
            .checked_add(1)
            .ok_or("native instruction count overflow")?;
    }
    if layout.is_some() && touches_base {
        return Err("native memory base register must remain reserved".into());
    }
    let table_size = |capacity: usize| -> Result<usize> {
        capacity
            .checked_mul(std::mem::size_of::<NativeInstructionBoundary>())
            .ok_or_else(|| "native instruction table size overflow".into())
    };
    if table_size(count)? > remaining {
        return Err("native verification memory budget exceeded".into());
    }
    let mut instructions = Vec::new();
    instructions
        .try_reserve_exact(count)
        .map_err(|_| "native instruction table allocation failed")?;
    if table_size(instructions.capacity())? > remaining {
        return Err("native verification memory budget exceeded".into());
    }
    offset = 0;
    while offset < code.len() {
        let instruction = decode_instruction(architecture, code, offset)?;
        offset += instruction.boundary.len;
        instructions.push(instruction.boundary);
    }
    Ok((instructions, layout.is_some()))
}

/// VM-owned machine-code bytes for one linked function. Staging bytes may
/// be sealed into read/execute pages; no guest address or entry is exposed.
pub(super) struct NativeCodeStorage {
    pub(super) function: Target,
    pub(super) machine_target: NativeMachineTarget,
    bytes: Vec<u8>,
    protected: Option<pages::CodePages>,
}

impl NativeCodeStorage {
    fn accounted_size(capacity: usize) -> Result<usize> {
        std::mem::size_of::<Self>()
            .checked_add(capacity)
            .ok_or_else(|| "native code storage size overflow".into())
    }

    pub(super) fn new(
        function: Target,
        machine_target: NativeMachineTarget,
        code: &[u8],
        remaining: usize,
    ) -> Result<Self> {
        if code.is_empty() {
            return Err("empty native code storage".into());
        }
        if Self::accounted_size(code.len())? > remaining {
            return Err("native code storage budget exceeded".into());
        }
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(code.len())
            .map_err(|_| "native code storage allocation failed")?;
        if Self::accounted_size(bytes.capacity())? > remaining {
            return Err("native code storage budget exceeded".into());
        }
        bytes.extend_from_slice(code);
        Ok(Self {
            function,
            machine_target,
            bytes,
            protected: None,
        })
    }

    pub(super) fn allocated_bytes(&self) -> Result<usize> {
        let capacity = self
            .protected
            .as_ref()
            .map_or(self.bytes.capacity(), |pages| pages.allocated_bytes());
        Self::accounted_size(capacity)
    }

    pub(super) fn bytes(&self) -> &[u8] {
        match &self.protected {
            Some(pages) => pages.bytes(),
            None => &self.bytes,
        }
    }

    /// Check local control-flow edges against the retained function bytes.
    /// A successful structural check is not machine-code verification and
    /// must never be treated as permission to enter the code.
    pub(super) fn check_control_flow(
        &self,
        instructions: &[NativeInstructionBoundary],
    ) -> Result<()> {
        check_control_flow(
            self.machine_target.architecture,
            self.bytes().len(),
            instructions,
        )
    }

    /// Verify the actual retained bytes, not producer-supplied metadata.
    pub(super) fn verify_machine_code(
        &self,
        remaining: usize,
        signature: &Signature,
    ) -> Result<()> {
        verify_machine_code_with_memory(
            self.machine_target.architecture,
            self.bytes(),
            remaining,
            Some(signature),
        )
        .map(|_| ())
    }

    pub(super) fn seal(&mut self, remaining: usize, signature: &Signature) -> Result<()> {
        if self.protected.is_some() {
            return Err("native code pages already sealed".into());
        }
        // Never grant OS execute permission to bytes rejected by the VM's
        // current verifier. Its temporary table is dropped before mapping;
        // verification and page allocation use the same remaining budget.
        // Drop the verification table before allocating protected pages.
        verify_machine_structure(
            self.machine_target.architecture,
            self.bytes(),
            remaining,
            Some(signature),
        )?
        .require_raw_sealing()?;
        let protected = pages::CodePages::seal(&self.bytes, remaining)?;
        self.bytes = Vec::new();
        self.protected = Some(protected);
        Ok(())
    }

    pub(super) fn is_sealed(&self) -> bool {
        self.protected.is_some()
    }

    pub(super) fn release_pages(&mut self) -> Result<()> {
        if let Some(pages) = &mut self.protected {
            pages.release()?;
        }
        Ok(())
    }
}

/// Control decisions from a future trusted dispatcher, never host addresses.
/// The gate itself derives direct targets and return addresses from verified
/// bytes. An indirect offset is local to the current function code area.
#[derive(Clone, Copy)]
pub(super) enum NativeControlDecision {
    None,
    Branch(bool),
    Indirect(usize),
}

/// Borrow the original allowances rather than reserving or resetting fuel.
struct NativeMachineBudget<'a> {
    fuel: &'a mut u32,
    stack: &'a mut StackBudget,
    shared: &'a mut Option<u64>,
}

impl NativeMachineBudget<'_> {
    fn charge(&mut self) -> Result<()> {
        if *self.fuel == 0 {
            return Err("native execution quantum exhausted".into());
        }
        self.stack.charge_instruction(self.shared)?;
        *self.fuel -= 1;
        Ok(())
    }
}

/// Invocation-local control state. This is not a CPU execution entry: calls,
/// branches and returns are resolved here rather than performed on a host
/// stack. Raw sealing retains its existing stricter verification policy.
pub(super) struct NativeMachineControl<'policy> {
    opcode_restrictions: &'policy Restrictions,
    security: Option<&'policy SecurityContext>,
    budget: NativeMachineBudget<'policy>,
    instructions: Vec<NativeInstructionBoundary>,
    position: Option<usize>,
    returns: Vec<usize>,
    remaining: usize,
    failed: Option<String>,
}

impl<'policy> NativeMachineControl<'policy> {
    // Machine instruction encodings alone cannot establish the Nexa opcode
    // semantics of a lowered instruction sequence. Until that correspondence
    // is verified, no machine control transition is authorized under any
    // opcode or feature restriction (including inherited restrictions).
    fn require_opcode_policy(
        opcode_restrictions: &Restrictions,
        security: Option<&SecurityContext>,
    ) -> Result<()> {
        if !opcode_restrictions.is_empty()
            || !security
                .map(SecurityContext::is_unrestricted)
                .transpose()?
                .unwrap_or(true)
        {
            return Err("native execution restricted".into());
        }
        Ok(())
    }

    fn new(
        area: &NativeCodeStorage,
        signature: &Signature,
        remaining: usize,
        opcode_restrictions: &'policy Restrictions,
        security: Option<&'policy SecurityContext>,
        budget: NativeMachineBudget<'policy>,
    ) -> Result<Self> {
        Self::require_opcode_policy(opcode_restrictions, security)?;
        // The VM control dispatcher may resolve the validated control edges;
        // it does not execute memory or register instructions. Raw sealing
        // must independently satisfy all of the outstanding gate requirements.
        let verified = verify_machine_structure(
            area.machine_target.architecture,
            area.bytes(),
            remaining,
            Some(signature),
        )?;
        let instructions = verified.instructions;
        let table_bytes = instructions
            .capacity()
            .checked_mul(std::mem::size_of::<NativeInstructionBoundary>())
            .ok_or("native instruction table size overflow")?;
        let remaining = remaining
            .checked_sub(table_bytes)
            .ok_or("native verification memory budget exceeded")?;
        Ok(Self {
            opcode_restrictions,
            security,
            budget,
            instructions,
            position: Some(0),
            returns: Vec::new(),
            remaining,
            failed: None,
        })
    }

    pub(super) fn position(&self) -> Option<usize> {
        self.position
    }

    fn instruction(&self, offset: usize) -> Result<NativeInstructionBoundary> {
        let index = self
            .instructions
            .binary_search_by_key(&offset, |instruction| instruction.offset)
            .map_err(|_| "invalid native control transfer target")?;
        Ok(self.instructions[index])
    }

    fn push_return(&mut self, offset: usize) -> Result<()> {
        self.instruction(offset)?;
        let width = std::mem::size_of::<usize>();
        let count = self
            .returns
            .len()
            .checked_add(1)
            .ok_or("native return stack size overflow")?;
        if count
            .checked_mul(width)
            .is_none_or(|bytes| bytes > self.remaining)
        {
            return Err("native return stack memory budget exceeded".into());
        }
        if count > self.returns.capacity() {
            // During a reallocation the old buffer may still be live.
            let peak = self
                .returns
                .capacity()
                .checked_add(count)
                .and_then(|n| n.checked_mul(width))
                .ok_or("native return stack size overflow")?;
            if peak > self.remaining {
                return Err("native return stack memory budget exceeded".into());
            }
            let old = self.returns.capacity();
            self.returns
                .try_reserve_exact(1)
                .map_err(|_| "native return stack allocation failed")?;
            if old
                .checked_add(self.returns.capacity())
                .and_then(|n| n.checked_mul(width))
                .is_none_or(|bytes| bytes > self.remaining)
            {
                return Err("native return stack memory budget exceeded".into());
            }
        }
        self.returns.push(offset);
        Ok(())
    }

    pub(super) fn advance(&mut self, decision: NativeControlDecision) -> Result<Option<usize>> {
        if let Some(error) = &self.failed {
            return Err(error.clone());
        }
        let result = Self::require_opcode_policy(self.opcode_restrictions, self.security)
            .and_then(|_| self.advance_inner(decision));
        if let Err(error) = &result {
            self.failed = Some(error.clone());
        }
        result
    }

    /// Faults reported by a trusted dispatcher use the existing native fault
    /// classification. The first fault remains authoritative at VM return.
    pub(super) fn report_fault(&mut self, fault: NativeExecutionFault) -> Result<()> {
        let error = self
            .failed
            .get_or_insert_with(|| fault.message().to_string());
        Err(error.clone())
    }

    fn advance_inner(&mut self, decision: NativeControlDecision) -> Result<Option<usize>> {
        use NativeControlDecision as Decision;
        use NativeControlTransfer::*;
        let instruction =
            self.instruction(self.position.ok_or("native control already returned")?)?;
        let next = instruction
            .offset
            .checked_add(instruction.len)
            .ok_or("native instruction offset overflow")?;
        // Each dispatched machine step consumes fuel before advancing, including
        // backedges, calls and returns. This does not replace guest-opcode
        // accounting or authorize execution of the corresponding CPU bytes.
        self.budget.charge()?;
        let target = match (instruction.transfer, decision) {
            (Next, Decision::None) => next,
            (DirectJump(target), Decision::None) => target,
            (ConditionalJump(target), Decision::Branch(taken)) => {
                if taken {
                    target
                } else {
                    next
                }
            }
            (IndirectJump, Decision::Indirect(target)) => target,
            (DirectCall(target), Decision::None) | (IndirectCall, Decision::Indirect(target)) => {
                self.instruction(target)?;
                self.push_return(next)?;
                target
            }
            (Return, Decision::None) => match self.returns.pop() {
                Some(target) => target,
                None => {
                    self.position = None;
                    return Ok(None); // Return to the owning VM invocation.
                }
            },
            _ => return Err("invalid native control decision".into()),
        };
        self.instruction(target)?;
        self.position = Some(target);
        Ok(self.position)
    }

    fn finish(&self) -> Result<()> {
        if let Some(error) = &self.failed {
            return Err(error.clone());
        }
        Self::require_opcode_policy(self.opcode_restrictions, self.security)?;
        if self.position.is_some() || !self.returns.is_empty() {
            return Err("native control did not return to VM".into());
        }
        Ok(())
    }
}

/// One native entry bound to the existing linked function, VM frame and ABI
/// storage. It borrows the original VM/task through NativeCallContext rather
/// than creating a second execution context or scheduler.
pub(super) struct NativeInvocation {
    target: Target,
    frame_depth: usize,
    frame_base: usize,
    storage_depth: usize,
}

impl NativeInvocation {
    pub(super) fn bind(task: &Task) -> Result<Self> {
        let frame = task.frames.last().ok_or("missing native frame")?;
        if task.native_calls.is_empty() {
            return Err("missing native call storage".into());
        }
        Ok(Self {
            target: frame.target,
            frame_depth: task.frames.len(),
            frame_base: frame.base,
            storage_depth: task.native_calls.len(),
        })
    }

    pub(super) fn validate(&self, task: &Task) -> Result<()> {
        if task.frames.len() != self.frame_depth {
            return Err("invalid native frame depth".into());
        }
        let frame = task.frames.last().ok_or("missing native frame")?;
        if frame.target.module != self.target.module
            || frame.target.function != self.target.function
            || frame.base != self.frame_base
        {
            return Err("invalid native frame identity".into());
        }
        if task.native_calls.len() != self.storage_depth {
            return Err("invalid native call storage depth".into());
        }
        Ok(())
    }

    pub(super) fn storage<'a>(&self, task: &'a Task) -> Result<&'a CallStorage> {
        self.validate(task)?;
        task.native_calls
            .get(self.storage_depth - 1)
            .ok_or_else(|| "missing native call storage".into())
    }

    pub(super) fn storage_mut<'a>(&self, task: &'a mut Task) -> Result<&'a mut CallStorage> {
        self.validate(task)?;
        task.native_calls
            .get_mut(self.storage_depth - 1)
            .ok_or_else(|| "missing native call storage".into())
    }

    // Only the existing trusted Rust entry may cross this boundary for now.
    // Host target identification alone does not authorize guest machine code.
    pub(super) fn invoke_trusted(
        &self,
        entry: NativeEntry,
        context: &mut NativeCallContext<'_>,
    ) -> Result<()> {
        self.validate(context.task)?;
        // Preserve the existing panic policy. In panic=abort builds Rust
        // terminates the process rather than returning an execution error.
        #[cfg(panic = "unwind")]
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| entry(context)))
            .map_err(|_| "native entry panicked".to_string())
            .and_then(|result| result);
        #[cfg(not(panic = "unwind"))]
        let result = entry(context);
        result
    }
}

// Raw CPU entry is deliberately limited to a finite, straight-line leaf on
// the supported host. The only raw transfer is the final RET to the trusted
// trampoline. All other control transfers still require the VM dispatcher.
#[cfg(all(
    target_pointer_width = "64",
    any(
        all(target_arch = "x86_64", target_os = "linux"),
        all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
    )
))]
fn verify_cpu_leaf(
    area: &NativeCodeStorage,
    signature: &Signature,
    remaining: usize,
) -> Result<()> {
    verify_cpu_leaf_body(area, signature, remaining, area.bytes()).map(|_| ())
}

// The indexed-sequence entry may have one separately verified address addition
// before the ordinary straight-line body. No branch into that prefix exists.
#[cfg(all(
    target_pointer_width = "64",
    any(
        all(target_arch = "x86_64", target_os = "linux"),
        all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
    )
))]
fn verify_cpu_leaf_body(
    area: &NativeCodeStorage,
    signature: &Signature,
    remaining: usize,
    code: &[u8],
) -> Result<usize> {
    use NativeControlTransfer::*;
    if Some(area.machine_target) != NativeMachineTarget::current() {
        return Err("unsupported native code target".into());
    }
    if !signature.args.iter().all(machine_inline_type)
        || !signature.result.as_ref().is_none_or(machine_inline_type)
    {
        return Err("unsupported native CPU leaf signature".into());
    }
    let verified = verify_machine_structure(
        area.machine_target.architecture,
        code,
        remaining,
        Some(signature),
    )?;
    let (last, body) = verified
        .instructions
        .split_last()
        .ok_or("empty native CPU leaf")?;
    if last.transfer != Return || !body.iter().all(|instruction| instruction.transfer == Next) {
        return Err("native CPU leaf requires straight-line code and final return".into());
    }
    // The verified table and coverage storage coexist only during this
    // check. Account for both using the existing live memory allowance.
    let table_bytes = verified
        .instructions
        .capacity()
        .checked_mul(std::mem::size_of::<NativeInstructionBoundary>())
        .ok_or("native instruction table size overflow")?;
    let available = remaining
        .checked_sub(table_bytes)
        .ok_or("native verification memory budget exceeded")?;
    let layout = NativeMemoryLayout::from_signature(signature)?;
    if let Some(size) = layout.output_size {
        if layout.whole_scalar {
            let mut wrote_output = false;
            for instruction in body {
                let decoded =
                    decode_instruction(area.machine_target.architecture, code, instruction.offset)?;
                if matches!(decoded.memory, Some(NativeMemoryAccess::OutputWrite { .. })) {
                    wrote_output = true;
                }
            }
            if !wrote_output {
                return Err("native CPU leaf output not initialized".into());
            }
        } else {
            check_leaf_output_coverage(
                area.machine_target.architecture,
                code,
                body,
                size,
                available,
            )?;
        }
    }
    Ok(verified.instructions.len())
}

// Only this exact, single address addition can consume the VM-checked byte
// offset supplied in the fourth trampoline argument. All remaining memory
// accesses are verified against the selected element, not the whole array.
#[cfg(any(
    test,
    all(
        target_pointer_width = "64",
        any(
            all(target_arch = "x86_64", target_os = "linux"),
            all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
        )
    )
))]
fn machine_array_address_prefix(architecture: NativeMachineArchitecture, code: &[u8]) -> usize {
    let prefix: &[u8] = match architecture {
        NativeMachineArchitecture::Arm64 | NativeMachineArchitecture::AppleArm64 => {
            &[0x7b, 0x03, 0x1a, 0x8b]
        } // ADD x27, x27, x26
        NativeMachineArchitecture::X86_64 => &[0x4d, 0x01, 0xee], // ADD r14, r13
    };
    if code.starts_with(prefix) {
        prefix.len()
    } else {
        0
    }
}

// SetIndex and SetField leaves can use the corresponding output-base addition.
#[cfg(any(
    test,
    all(
        target_pointer_width = "64",
        any(
            all(target_arch = "x86_64", target_os = "linux"),
            all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
        )
    )
))]
fn machine_index_output_prefix(architecture: NativeMachineArchitecture, code: &[u8]) -> usize {
    let prefix: &[u8] = match architecture {
        NativeMachineArchitecture::Arm64 | NativeMachineArchitecture::AppleArm64 => {
            &[0x9c, 0x03, 0x1a, 0x8b]
        } // ADD x28, x28, x26
        NativeMachineArchitecture::X86_64 => &[0x4d, 0x01, 0xef], // ADD r15, r13
    };
    if code.starts_with(prefix) {
        prefix.len()
    } else {
        0
    }
}

// Only used for finite straight-line code: every decoded store is executed
// once. No output byte may depend on the allocator's initial zero fill.
#[cfg(any(
    test,
    all(
        target_pointer_width = "64",
        any(
            all(target_arch = "x86_64", target_os = "linux"),
            all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
        )
    )
))]
fn check_leaf_output_coverage(
    architecture: NativeMachineArchitecture,
    code: &[u8],
    body: &[NativeInstructionBoundary],
    size: usize,
    remaining: usize,
) -> Result<()> {
    // Each recognized store writes at most eight bytes. The check is not a
    // new capacity limit: it avoids allocating a table for impossible output.
    if body.len().checked_mul(8).is_some_and(|bytes| bytes < size) {
        return Err("native CPU leaf output not initialized".into());
    }
    if size > remaining {
        return Err("native verification memory budget exceeded".into());
    }
    let mut written = Vec::<bool>::new();
    written
        .try_reserve_exact(size)
        .map_err(|_| "native output coverage allocation failed")?;
    if written.capacity() > remaining {
        return Err("native verification memory budget exceeded".into());
    }
    written.resize(size, false);
    for instruction in body {
        let decoded = decode_instruction(architecture, code, instruction.offset)?;
        if let Some(NativeMemoryAccess::OutputWrite { offset, width }) = decoded.memory {
            let end = offset
                .checked_add(width)
                .ok_or("native machine scalar output bounds")?;
            written
                .get_mut(offset..end)
                .ok_or("native machine scalar output bounds")?
                .fill(true);
        }
    }
    if written.iter().any(|byte| !byte) {
        return Err("native CPU leaf output not initialized".into());
    }
    Ok(())
}

impl NativeCallContext<'_> {
    /// Execute explicitly registered, trusted-lowering, verified leaf machine
    /// code on Linux x86-64/ARM64 and Apple ARM64. No raw branches, provider calls, callbacks or
    /// continuations can enter this path. Storage alone never enables entry.
    pub fn execute_machine_leaf(&mut self) -> Result<()> {
        self.operation(|context| {
            #[cfg(all(
                target_pointer_width = "64",
                any(
                    all(target_arch = "x86_64", target_os = "linux"),
                    all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
                )
            ))]
            {
                context.execute_machine_leaf_inner(false)
            }
            #[cfg(not(all(
                target_pointer_width = "64",
                any(
                    all(target_arch = "x86_64", target_os = "linux"),
                    all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
                )
            )))]
            {
                let _ = context;
                Err("native CPU leaf execution unavailable on this host".into())
            }
        })
    }

    /// Execute a registered leaf for LoadLocal(0), LoadLocal(1), Index, Return,
    /// or for independently resolved collection and key paths. The VM resolves
    /// the collection and key; machine input is the selected inline value at
    /// offset zero, or an inline sequence base with a VM-checked byte offset
    /// and one verified CPU address addition. Slices use temporary inline
    /// array storage for that entry. Maps stage optional values in key order
    /// after the VM resolves the key. No dynamic handle is exposed.
    /// The output has the original function result type and layout.
    pub fn execute_machine_index_leaf(&mut self) -> Result<()> {
        self.operation(|context| {
            #[cfg(all(
                target_pointer_width = "64",
                any(
                    all(target_arch = "x86_64", target_os = "linux"),
                    all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
                )
            ))]
            {
                context.execute_machine_leaf_inner(true)
            }
            #[cfg(not(all(
                target_pointer_width = "64",
                any(
                    all(target_arch = "x86_64", target_os = "linux"),
                    all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
                )
            )))]
            {
                let _ = context;
                Err("native CPU leaf execution unavailable on this host".into())
            }
        })
    }

    #[cfg(all(
        target_pointer_width = "64",
        any(
            all(target_arch = "x86_64", target_os = "linux"),
            all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
        )
    ))]
    #[allow(unsafe_code)]
    fn execute_machine_leaf_inner(&mut self, indexed: bool) -> Result<()> {
        let frame = self.task.frames.last().ok_or("missing native frame")?;
        if self.returned || frame.pc != 0 || self.task.stack.len() != frame.base {
            return Err("invalid native CPU leaf entry".into());
        }
        let target = frame.target;
        let function = &self.vm.program.modules[target.module].functions[target.function];
        #[cfg(not(feature = "without-reference"))]
        if indexed
            && !function.asynchronous
            && matches!(function.code.as_slice(), [.., Op::Index, Op::Return])
            && !matches!(
                function.code.as_slice(),
                [Op::LoadLocal(0), Op::LoadLocal(1), Op::Index, Op::Return]
            )
        {
            return self.execute_machine_nested_index_leaf(target);
        }
        // Non-inline index results use a VM-owned masked staging area for
        // the verified address prefix, or the existing index/field path.
        // Never bind the original array's handle slots to the CPU register.
        if indexed
            && self
                .signature
                .result
                .as_ref()
                .is_some_and(|ty| !machine_inline_type(ty))
            && matches!(
                function.code.as_slice(),
                [Op::LoadLocal(0), Op::LoadLocal(1), Op::Index, Op::Return]
            )
        {
            if matches!(
                self.signature.args.first(),
                Some(crate::Type::Array(..) | crate::Type::Slice(_) | crate::Type::Map(..))
            ) {
                let index = self
                    .vm
                    .native_code_index(target)
                    .ok_or("missing native code storage")?;
                let area = &self.vm.native_code[index];
                let prefix =
                    machine_array_address_prefix(area.machine_target.architecture, area.bytes());
                if prefix != 0 {
                    return self.execute_machine_masked_index_leaf(index, prefix);
                }
            }
            return self.execute_machine_field_leaf_inner();
        }
        // Whole handle-bearing values may only use the checked identity
        // pattern here. The VM retains the typed value; CPU sees masked bytes.
        if !indexed
            && !function.asynchronous
            && matches!(function.code.as_slice(), [Op::LoadLocal(0), Op::Return])
        {
            if let [ty] = self.signature.args.as_slice() {
                if self.signature.result.as_ref() == Some(ty)
                    && !machine_inline_type(ty)
                    && ty != &crate::Type::String
                {
                    let signature = self.signature.clone();
                    let index = self.prepare_staged_machine_leaf(&signature)?;
                    self.charge(0)?;
                    let value = self.argument(0)?;
                    self.charge(1)?;
                    let result = self.run_staged_machine_leaf(index, &signature, &value)?;
                    return self.set_result_inner(&result);
                }
            }
        }
        // The ordinary leaf admits only inline movement and typed fields.
        // The explicit index entry admits only the checked pattern below.
        let (last, body) = function
            .code
            .split_last()
            .ok_or("empty native CPU leaf function")?;
        if indexed {
            if function.asynchronous
                || self.signature.args.len() != 2
                || !matches!(
                    function.code.as_slice(),
                    [Op::LoadLocal(0), Op::LoadLocal(1), Op::Index, Op::Return]
                )
                || !self
                    .signature
                    .result
                    .as_ref()
                    .is_some_and(machine_inline_type)
            {
                return Err("unsupported native CPU index leaf bytecode".into());
            }
        } else if function.asynchronous
            || !function.locals.iter().all(machine_inline_type)
            || !matches!(last, Op::Return)
            || !body.iter().all(|op| match op {
                Op::Const(value) => machine_inline_type(&value.ty()),
                Op::Make(ty, _) => machine_inline_type(ty),
                Op::LoadLocal(_) | Op::StoreLocal(_) | Op::Pop | Op::Field(_) | Op::SetField(_) => {
                    true
                }
                _ => false,
            })
        {
            return Err("unsupported native CPU leaf bytecode".into());
        }
        let guest_count = function.code.len();
        let index = self
            .vm
            .native_code_index(target)
            .ok_or("missing native code storage")?;
        let selected_signature = if indexed {
            Some(Signature {
                args: vec![self
                    .signature
                    .result
                    .clone()
                    .ok_or("missing native index result")?],
                result: self.signature.result.clone(),
            })
        } else {
            None
        };
        let signature = selected_signature.as_ref().unwrap_or(self.signature);
        let remaining = self.vm.remaining_task_storage(self.task, self.roots)?;
        let area = &self.vm.native_code[index];
        let prefix = if indexed
            && matches!(
                self.signature.args.first(),
                Some(crate::Type::Array(..) | crate::Type::Slice(_) | crate::Type::Map(..))
            ) {
            machine_array_address_prefix(area.machine_target.architecture, area.bytes())
        } else {
            0
        };
        // The entire verified finite path is charged before CPU entry. Keep
        // the existing separate machine and Nexa opcode accounting intact.
        if prefix == 0 {
            verify_cpu_leaf(area, signature, remaining)?;
            self.with_machine_control_for(signature, |control| {
                while control.position().is_some() {
                    control.advance(NativeControlDecision::None)?;
                }
                Ok(())
            })?;
        } else {
            NativeMachineControl::require_opcode_policy(
                &self.vm.opcode_restrictions,
                self.task.security.as_ref(),
            )?;
            let count = verify_cpu_leaf_body(area, signature, remaining, &area.bytes()[prefix..])?
                .checked_add(1)
                .ok_or("native instruction count overflow")?;
            let mut budget = NativeMachineBudget {
                fuel: &mut self.task.fuel,
                stack: &mut self.task.budget,
                shared: &mut self.vm.shared_fuel_remaining,
            };
            for _ in 0..count {
                budget.charge()?;
            }
        }
        let mut staging = None;
        let mut array_offset = None;
        let mut expected_map_result = None;
        if indexed {
            // Charge the original loads and Index before resolving the key.
            // A failed index must not bypass the existing fuel allowances.
            for pc in 0..guest_count - 1 {
                self.charge(pc)?;
            }
            let key = self.argument(1)?;
            if let crate::Type::Array(..) = &self.signature.args[0] {
                // The inline array already has ABI storage. Bind the input
                // base directly to the checked element, not a copied array.
                let crate::Value::Int(key) = key else {
                    return Err("expected integer index".into());
                };
                let view_size = call_layout(signature)?.inputs.layout.size;
                array_offset = Some(self.storage()?.machine_array_index_offset(
                    self.signature,
                    key,
                    view_size,
                )?);
            } else {
                // Resolve dynamic handles using existing VM ownership checks;
                // use the interpreter's index/key semantics. Stage the
                // selected inline value, or a bounded inline slice view for
                // the exact address prefix, never a dynamic payload pointer.
                let collection = self.argument(0)?;
                let value = collection.index(&key)?;
                if self.signature.result.as_ref() != Some(&value.ty()) {
                    return Err("native CPU index result type mismatch".into());
                }
                self.vm.validate_native_value(self.task, &value)?;
                self.retain(&value)?;
                let mut remaining = self.vm.remaining_task_storage(self.task, self.roots)?;
                if prefix != 0 && matches!(&collection, crate::Value::Map(..)) {
                    let (storage, staged_signature, ordinal) =
                        self.stage_machine_map_index(&collection, &key, &value, &mut remaining)?;
                    let view_size = call_layout(signature)?.inputs.layout.size;
                    array_offset = Some(storage.machine_array_index_offset(
                        &staged_signature,
                        ordinal,
                        view_size,
                    )?);
                    staging = Some(storage);
                    expected_map_result = Some(value);
                } else if prefix != 0 {
                    // The slice handle has already been resolved and the
                    // index checked by Value::index. Encode its existing
                    // immutable elements into a temporary inline ABI array.
                    // This uses the same element layout and offset checks
                    // as a fixed array; no host Value addresses enter code.
                    let crate::Value::Sequence(crate::Type::Slice(element), items) = collection
                    else {
                        return Err("expected native slice argument".into());
                    };
                    let crate::Value::Int(key) = key else {
                        return Err("expected integer index".into());
                    };
                    let count = u64::try_from(items.len()).map_err(|_| "slice limit")?;
                    let ty = crate::Type::Array(count, element);
                    let staged_signature = Signature {
                        args: vec![ty.clone()],
                        result: signature.result.clone(),
                    };
                    let sequence = crate::Value::Sequence(ty, items);
                    let storage = CallStorage::new(
                        &staged_signature,
                        std::slice::from_ref(&sequence),
                        &mut remaining,
                    )?;
                    let view_size = call_layout(signature)?.inputs.layout.size;
                    array_offset = Some(storage.machine_array_index_offset(
                        &staged_signature,
                        key,
                        view_size,
                    )?);
                    staging = Some(storage);
                } else {
                    staging = Some(CallStorage::new(
                        signature,
                        std::slice::from_ref(&value),
                        &mut remaining,
                    )?);
                }
            }
            self.charge(guest_count - 1)?;
        } else {
            for pc in 0..guest_count {
                self.charge(pc)?;
            }
        }
        let extra = staging.as_ref().map_or(0, CallStorage::logical_size);
        let remaining = self
            .vm
            .remaining_task_storage(self.task, self.roots)?
            .checked_sub(extra)
            .ok_or("native index staging memory budget exceeded")?;
        // The staging bytes are already accounted for; charge the additional
        // temporary RX mapping while it exists. No VM callbacks can run here.
        let mut executable = pages::CodePages::seal(self.vm.native_code[index].bytes(), remaining)?;
        let storage = match staging.as_mut() {
            Some(storage) => storage,
            None => self.invocation.storage_mut(self.task)?,
        };
        let (input, output) = storage.machine_leaf_areas()?;
        // SAFETY: the exact immutable bytes passed verification above; no
        // arbitrary memory, stack writes, host calls or non-final transfers
        // are admitted. The owning call areas remain live and exclusively
        // borrowed throughout the call. For a prefixed sequence leaf the VM
        // checked the byte offset and complete selected element against the
        // live original or staged input area. The single prefix establishes the same input base
        // as the ordinary path, and the verified body cannot change it.
        if prefix == 0 {
            let input = input.wrapping_add(array_offset.unwrap_or(0));
            unsafe {
                executable.invoke_leaf(input, output)?;
            }
        } else {
            let offset = array_offset.ok_or("missing native array offset")?;
            unsafe {
                executable.invoke_indexed_leaf(input, output, offset)?;
            }
        }
        executable.release()?;
        let mut remaining = self
            .vm
            .remaining_task_storage(self.task, self.roots)?
            .checked_sub(extra)
            .ok_or("native index staging memory budget exceeded")?;
        let result = match staging {
            Some(storage) => storage.decode_machine_leaf_output(signature, &mut remaining)?,
            None => self
                .invocation
                .storage_mut(self.task)?
                .decode_machine_leaf_output(self.signature, &mut remaining)?,
        };
        if let Some(expected) = expected_map_result {
            if result.as_ref() != Some(&expected) {
                return Err("native map index result mismatch".into());
            }
        }
        if let Some(value) = result {
            self.set_result_inner(&value)?;
        }
        Ok(())
    }

    // Map lookup stays in the VM. For a present key, the existing ordered
    // entries determine the checked ordinal in a temporary array of optional
    // values. A missing key uses a single absent optional, even at the map
    // size limit. Neither map keys nor host payload pointers enter the CPU.
    #[cfg(all(
        target_pointer_width = "64",
        any(
            all(target_arch = "x86_64", target_os = "linux"),
            all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
        )
    ))]
    fn stage_machine_map_index(
        &self,
        collection: &crate::Value,
        key: &crate::Value,
        selected: &crate::Value,
        remaining: &mut usize,
    ) -> Result<(CallStorage, Signature, i64)> {
        use crate::{Type, Value};
        use std::sync::Arc;
        let Value::Map(Type::Map(key_ty, element), entries) = collection else {
            return Err("expected native map argument".into());
        };
        let result_ty = Type::Optional(element.clone());
        if &key.ty() != key_ty.as_ref() || selected.ty() != result_ty {
            return Err("native CPU map index type mismatch".into());
        }
        let ordinal = entries.iter().position(|(existing, _)| existing == key);
        let count = if ordinal.is_some() { entries.len() } else { 1 };
        let array_ty = Type::Array(
            u64::try_from(count).map_err(|_| "map limit")?,
            Arc::new(result_ty.clone()),
        );
        let signature = Signature {
            args: vec![array_ty.clone()],
            result: Some(result_ty.clone()),
        };
        // Pre-admit the temporary vector, its shared sequence copy and the
        // optional payload allocations while constructing the ABI area.
        let slot = std::mem::size_of::<Value>().max(64);
        let payload = slot
            .checked_add(2 * std::mem::size_of::<usize>())
            .ok_or("native map staging size overflow")?;
        let mut items = Vec::new();
        let item_bytes = slot
            .checked_mul(count)
            .ok_or("native map staging size overflow")?;
        let payload_bytes = if ordinal.is_some() {
            payload
                .checked_mul(count)
                .ok_or("native map staging size overflow")?
        } else {
            0
        };
        let temporary = item_bytes
            .checked_mul(2)
            .and_then(|bytes| bytes.checked_add(payload_bytes))
            .and_then(|bytes| bytes.checked_add(2 * std::mem::size_of::<usize>()))
            .ok_or("native map staging size overflow")?;
        if temporary > *remaining {
            return Err("native map staging memory budget exceeded".into());
        }
        items
            .try_reserve_exact(count)
            .map_err(|_| "native map staging allocation failed")?;
        let extra_capacity = items
            .capacity()
            .checked_sub(count)
            .and_then(|extra| extra.checked_mul(slot))
            .ok_or("native map staging size overflow")?;
        let temporary = temporary
            .checked_add(extra_capacity)
            .ok_or("native map staging size overflow")?;
        let mut available = remaining
            .checked_sub(temporary)
            .ok_or("native map staging memory budget exceeded")?;
        if ordinal.is_some() {
            items.extend(entries.iter().map(|(_, value)| {
                Value::Optional(result_ty.clone(), Some(Arc::new(value.clone())))
            }));
        } else {
            items.push(selected.clone());
        }
        let sequence = Value::Sequence(array_ty, items.into());
        let storage =
            CallStorage::new(&signature, std::slice::from_ref(&sequence), &mut available)?;
        *remaining = available
            .checked_add(temporary)
            .ok_or("native map staging size overflow")?;
        let ordinal =
            i64::try_from(ordinal.unwrap_or(0)).map_err(|_| "native map index overflow")?;
        Ok((storage, signature, ordinal))
    }

    // The collection and key may each be a checked operand path. Stage only
    // the selected result, or a private collection for the exact address
    // prefix; no dynamic payload pointer enters machine code.
    #[cfg(all(
        not(feature = "without-reference"),
        target_pointer_width = "64",
        any(
            all(target_arch = "x86_64", target_os = "linux"),
            all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
        )
    ))]
    fn execute_machine_nested_index_leaf(&mut self, target: Target) -> Result<()> {
        use crate::{Type, Value};
        let module = &self.vm.program.modules[target.module];
        let function = &module.functions[target.function];
        let code = &function.code;
        let count = code.len();
        let sequence = Self::machine_reference_frame_sequence(function, &code[..count - 2]);
        let start = if sequence {
            None
        } else {
            Some(
                Self::machine_reference_rhs_start(module, code)
                    .ok_or("unsupported native CPU index operand")?,
            )
        };
        let (collection_ty, key_ty) = if let Some(start) = start {
            (
                self.machine_reference_rhs_type(module, &code[..start])?,
                self.machine_reference_rhs_type(module, &code[start..count - 2])?,
            )
        } else {
            let (collection, key) =
                self.machine_reference_postfix_types(module, &code[..count - 2], true, true)?;
            (collection.ok_or("missing native index collection")?, key)
        };
        let result_ty = match collection_ty {
            Type::Array(_, element) | Type::Slice(element) if key_ty == Type::Int => {
                element.as_ref().clone()
            }
            Type::Map(key, element) if key.as_ref() == &key_ty => Type::Optional(element),
            _ => return Err("unsupported native CPU index leaf signature".into()),
        };
        if self.signature.result.as_ref() != Some(&result_ty) {
            return Err("unsupported native CPU index leaf signature".into());
        }
        let string = result_ty == Type::String;
        let signature = Signature {
            args: vec![result_ty.clone()],
            result: Some(result_ty),
        };
        let index = self
            .vm
            .native_code_index(target)
            .ok_or("missing native code storage")?;
        let area = &self.vm.native_code[index];
        let prefix = machine_array_address_prefix(area.machine_target.architecture, area.bytes());
        let index = if prefix != 0 {
            if machine_inline_type(&signature.args[0]) {
                NativeMachineControl::require_opcode_policy(
                    &self.vm.opcode_restrictions,
                    self.task.security.as_ref(),
                )?;
                let remaining = self.vm.remaining_task_storage(self.task, self.roots)?;
                let instructions =
                    verify_cpu_leaf_body(area, &signature, remaining, &area.bytes()[prefix..])?
                        .checked_add(1)
                        .ok_or("native instruction count overflow")?;
                let mut budget = NativeMachineBudget {
                    fuel: &mut self.task.fuel,
                    stack: &mut self.task.budget,
                    shared: &mut self.vm.shared_fuel_remaining,
                };
                for _ in 0..instructions {
                    budget.charge()?;
                }
            } else {
                let size = crate::native_abi::type_layout(&signature.args[0])?
                    .layout
                    .size;
                self.charge_machine_byte_leaf_with_prefix(index, size, prefix, false)?;
            }
            index
        } else if string {
            index
        } else {
            self.prepare_staged_machine_leaf(&signature)?
        };
        let (collection, key) = if let Some(start) = start {
            (
                self.resolve_machine_reference_rhs(target, 0, start)?,
                self.resolve_machine_reference_rhs(target, start, count - 2)?,
            )
        } else {
            let (collection, key) =
                self.resolve_machine_reference_postfix_operands(target, 0, count - 2, true, true)?;
            (collection.ok_or("missing native index collection")?, key)
        };
        self.charge(count - 2)?;
        let value = collection.index(&key)?;
        self.vm.validate_native_value(self.task, &value)?;
        self.retain(&value)?;
        self.charge(count - 1)?;
        let result = if prefix != 0 {
            self.run_machine_nested_index_prefix(index, &signature, collection, key, &value)?
        } else if string {
            let Value::String(text) = &value else {
                return Err("expected native string element".into());
            };
            self.run_machine_string_leaf(index, text, "")?
        } else {
            self.run_staged_machine_leaf(index, &signature, &value)?
        };
        if result != value {
            return Err("native index read result mismatch".into());
        }
        self.set_result_inner(&result)
    }

    #[cfg(all(
        not(feature = "without-reference"),
        target_pointer_width = "64",
        any(
            all(target_arch = "x86_64", target_os = "linux"),
            all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
        )
    ))]
    #[allow(unsafe_code)]
    fn run_machine_nested_index_prefix(
        &mut self,
        index: usize,
        signature: &Signature,
        collection: crate::Value,
        key: crate::Value,
        value: &crate::Value,
    ) -> Result<crate::Value> {
        use crate::{Type, Value};
        let masked = !machine_inline_type(&value.ty());
        let mut remaining = self.vm.remaining_task_storage(self.task, self.roots)?;
        let (mut staging, staged_signature, ordinal) = if matches!(&collection, Value::Map(..)) {
            self.stage_machine_map_index(&collection, &key, value, &mut remaining)?
        } else {
            let Value::Int(key) = key else {
                return Err("expected integer index".into());
            };
            let Value::Sequence(ty, items) = collection else {
                return Err("expected native sequence argument".into());
            };
            let array_ty = match ty {
                Type::Array(..) => ty,
                Type::Slice(element) => Type::Array(
                    u64::try_from(items.len()).map_err(|_| "slice limit")?,
                    element,
                ),
                _ => return Err("expected native sequence argument".into()),
            };
            let staged_signature = Signature {
                args: vec![array_ty.clone()],
                result: signature.result.clone(),
            };
            let sequence = Value::Sequence(array_ty, items);
            let storage = CallStorage::new(
                &staged_signature,
                std::slice::from_ref(&sequence),
                &mut remaining,
            )?;
            (storage, staged_signature, key)
        };
        let extra = staging.logical_size();
        let remaining = self
            .vm
            .remaining_task_storage(self.task, self.roots)?
            .checked_sub(extra)
            .ok_or("native index staging memory budget exceeded")?;
        let offset = if masked {
            staging.redact_machine_index_transfer(&staged_signature, ordinal, remaining)?
        } else {
            let view_size = call_layout(signature)?.inputs.layout.size;
            staging.machine_array_index_offset(&staged_signature, ordinal, view_size)?
        };
        let mut executable = pages::CodePages::seal(self.vm.native_code[index].bytes(), remaining)?;
        let (input, output) = staging.machine_leaf_areas()?;
        // SAFETY: the caller verified and charged the exact prefix and body
        // for the selected type. The offset is bounded by the private input
        // area, handles are masked and the body cannot change either base.
        unsafe {
            executable.invoke_indexed_leaf(input, output, offset)?;
        }
        executable.release()?;
        if masked {
            staging.check_machine_index_transfer(offset)?;
            return Ok(value.clone());
        }
        let mut remaining = self
            .vm
            .remaining_task_storage(self.task, self.roots)?
            .checked_sub(extra)
            .ok_or("native index staging memory budget exceeded")?;
        let result = staging
            .decode_machine_leaf_output(signature, &mut remaining)?
            .ok_or("missing native staged result")?;
        self.vm.validate_native_value(self.task, &result)?;
        Ok(result)
    }

    // A prefixed handle-bearing index leaf uses private masked array storage,
    // not the original ABI input. The output must match the selected bytes;
    // the VM returns the original typed element rather than decoding handles.
    #[cfg(all(
        target_pointer_width = "64",
        any(
            all(target_arch = "x86_64", target_os = "linux"),
            all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
        )
    ))]
    #[allow(unsafe_code)]
    fn execute_machine_masked_index_leaf(&mut self, index: usize, prefix: usize) -> Result<()> {
        use crate::{Type, Value};
        let frame = self.task.frames.last().ok_or("missing native frame")?;
        let function =
            &self.vm.program.modules[frame.target.module].functions[frame.target.function];
        let [collection_ty, key_ty] = self.signature.args.as_slice() else {
            return Err("unsupported native CPU index leaf signature".into());
        };
        let result_ty = match collection_ty {
            Type::Array(_, element) | Type::Slice(element) if key_ty == &Type::Int => {
                element.as_ref().clone()
            }
            Type::Map(key, element) if key.as_ref() == key_ty => Type::Optional(element.clone()),
            _ => return Err("unsupported native CPU index leaf signature".into()),
        };
        if function.asynchronous
            || self.signature.result.as_ref() != Some(&result_ty)
            || machine_inline_type(&result_ty)
        {
            return Err("unsupported native CPU index leaf signature".into());
        }
        let size = crate::native_abi::type_layout(&result_ty)?.layout.size;
        self.charge_machine_byte_leaf_with_prefix(index, size, prefix, false)?;
        self.charge(0)?;
        let collection = self.argument(0)?;
        self.charge(1)?;
        let key = self.argument(1)?;
        self.charge(2)?;
        let value = collection.index(&key)?;
        self.vm.validate_native_value(self.task, &value)?;
        self.retain(&value)?;
        let mut remaining = self.vm.remaining_task_storage(self.task, self.roots)?;
        let (mut staging, signature, key) = if matches!(&collection, Value::Map(..)) {
            self.stage_machine_map_index(&collection, &key, &value, &mut remaining)?
        } else {
            let Value::Int(key) = key else {
                return Err("expected integer index".into());
            };
            let Value::Sequence(ty, items) = collection else {
                return Err("expected native sequence argument".into());
            };
            let array_ty = match ty {
                Type::Array(..) => ty,
                Type::Slice(element) => Type::Array(
                    u64::try_from(items.len()).map_err(|_| "slice limit")?,
                    element,
                ),
                _ => return Err("expected native sequence argument".into()),
            };
            let signature = Signature {
                args: vec![array_ty.clone()],
                result: Some(result_ty),
            };
            let sequence = Value::Sequence(array_ty, items);
            let storage =
                CallStorage::new(&signature, std::slice::from_ref(&sequence), &mut remaining)?;
            (storage, signature, key)
        };
        let extra = staging.logical_size();
        self.charge(3)?;
        let remaining = self
            .vm
            .remaining_task_storage(self.task, self.roots)?
            .checked_sub(extra)
            .ok_or("native index staging memory budget exceeded")?;
        let offset = staging.redact_machine_index_transfer(&signature, key, remaining)?;
        let mut executable = pages::CodePages::seal(self.vm.native_code[index].bytes(), remaining)?;
        let (input, output) = staging.machine_leaf_areas()?;
        // SAFETY: the exact prefix consumes a VM-checked offset into private
        // masked storage. The verified straight-line body is bounded by the
        // selected element; neither its base nor the output base can change.
        unsafe {
            executable.invoke_indexed_leaf(input, output, offset)?;
        }
        executable.release()?;
        staging.check_machine_index_transfer(offset)?;
        drop(staging);
        self.set_result_inner(&value)
    }

    /// Execute a registered string leaf for identity, concatenation, field
    /// selection or sequence indexing. The VM resolves all handles first;
    /// the CPU receives only the selected UTF-8 bytes, never a handle token.
    pub fn execute_machine_string_leaf(&mut self) -> Result<()> {
        self.operation(|context| {
            #[cfg(all(
                target_pointer_width = "64",
                any(
                    all(target_arch = "x86_64", target_os = "linux"),
                    all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
                )
            ))]
            {
                context.execute_machine_string_leaf_inner()
            }
            #[cfg(not(all(
                target_pointer_width = "64",
                any(
                    all(target_arch = "x86_64", target_os = "linux"),
                    all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
                )
            )))]
            {
                let _ = context;
                Err("native CPU leaf execution unavailable on this host".into())
            }
        })
    }

    #[cfg(all(
        target_pointer_width = "64",
        any(
            all(target_arch = "x86_64", target_os = "linux"),
            all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
        )
    ))]
    fn execute_machine_string_leaf_inner(&mut self) -> Result<()> {
        use crate::{Type, Value};
        let frame = self.task.frames.last().ok_or("missing native frame")?;
        let target = frame.target;
        let function = &self.vm.program.modules[target.module].functions[target.function];
        if self.returned
            || frame.pc != 0
            || self.task.stack.len() != frame.base
            || function.asynchronous
            || self.signature.result != Some(Type::String)
        {
            return Err("unsupported native CPU string leaf signature".into());
        }
        let index = self
            .vm
            .native_code_index(frame.target)
            .ok_or("missing native code storage")?;
        let count = function.code.len();
        #[cfg(not(feature = "without-reference"))]
        if function
            .code
            .iter()
            .take(count.saturating_sub(1))
            .any(|op| match op {
                Op::Return => true,
                Op::Jump(destination)
                | Op::JumpFalse(destination)
                | Op::JumpFalseBlock(destination, _) => {
                    crate::limits::position(*destination) == count - 1
                }
                _ => false,
            })
        {
            // Different paths may produce a string without executing the
            // final concatenation. Stage the selected complete return value.
            return self.execute_machine_field_leaf_inner();
        }
        let (first, second) = match (self.signature.args.as_slice(), function.code.as_slice()) {
            ([Type::String], [Op::LoadLocal(0), Op::Return]) => {
                self.charge(0)?;
                (self.argument(0)?, None)
            }
            (
                [Type::String, Type::String],
                [Op::LoadLocal(0), Op::LoadLocal(1), Op::Concat, Op::Return],
            ) => {
                self.charge(0)?;
                let a = self.argument(0)?;
                self.charge(1)?;
                let b = self.argument(1)?;
                self.charge(2)?;
                (a, Some(b))
            }
            ([owner], [Op::LoadLocal(0), Op::Field(field), Op::Return])
                if owner.field(*field)? == Type::String =>
            {
                let field = *field;
                self.charge(0)?;
                let owner = self.argument(0)?;
                self.charge(1)?;
                let value = self.machine_selected_field(&owner, field)?;
                self.retain(&value)?;
                (value, None)
            }
            (
                [Type::Array(_, element) | Type::Slice(element), Type::Int],
                [Op::LoadLocal(0), Op::LoadLocal(1), Op::Index, Op::Return],
            ) if element.as_ref() == &Type::String => {
                self.charge(0)?;
                let collection = self.argument(0)?;
                self.charge(1)?;
                let key = self.argument(1)?;
                self.charge(2)?;
                let value = collection.index(&key)?;
                self.retain(&value)?;
                (value, None)
            }
            #[cfg(not(feature = "without-reference"))]
            (_, [.., Op::Concat, Op::Return]) => {
                let module = &self.vm.program.modules[target.module];
                let code = &module.functions[target.function].code;
                let (first, second) =
                    if Self::machine_reference_frame_sequence(function, &code[..count - 2]) {
                        let (first, second) = self.machine_reference_postfix_types(
                            module,
                            &code[..count - 2],
                            true,
                            true,
                        )?;
                        if first != Some(Type::String) || second != Type::String {
                            return Err("unsupported native CPU string leaf signature".into());
                        }
                        let (first, second) = self.resolve_machine_reference_postfix_operands(
                            target,
                            0,
                            count - 2,
                            true,
                            true,
                        )?;
                        (first.ok_or("missing native string operand")?, second)
                    } else {
                        let start = Self::machine_reference_rhs_start(module, code)
                            .ok_or("unsupported native CPU string operand")?;
                        if self.machine_reference_rhs_type(module, &code[..start])? != Type::String
                            || self.machine_reference_rhs_type(module, &code[start..count - 2])?
                                != Type::String
                        {
                            return Err("unsupported native CPU string leaf signature".into());
                        }
                        (
                            self.resolve_machine_reference_rhs(target, 0, start)?,
                            self.resolve_machine_reference_rhs(target, start, count - 2)?,
                        )
                    };
                self.charge(count - 2)?;
                (first, Some(second))
            }
            #[cfg(not(feature = "without-reference"))]
            (_, [operands @ .., Op::Return]) => {
                let module = &self.vm.program.modules[target.module];
                if self.machine_reference_postfix_type(module, operands, true)? != Type::String {
                    return Err("unsupported native CPU string leaf signature".into());
                }
                (
                    self.resolve_machine_reference_postfix(target, 0, count - 1, true)?,
                    None,
                )
            }
            _ => return Err("unsupported native CPU string leaf bytecode".into()),
        };
        let Value::String(first) = first else {
            return Err("expected native string".into());
        };
        let second = match second {
            Some(Value::String(value)) => Some(value),
            None => None,
            _ => return Err("expected native string".into()),
        };
        self.charge(count - 1)?;
        let result =
            self.run_machine_string_leaf(index, &first, second.as_deref().unwrap_or(""))?;
        self.set_result_inner(&result)
    }

    #[cfg(all(
        target_pointer_width = "64",
        any(
            all(target_arch = "x86_64", target_os = "linux"),
            all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
        )
    ))]
    #[allow(unsafe_code)]
    fn run_machine_string_leaf(
        &mut self,
        index: usize,
        first: &str,
        second: &str,
    ) -> Result<crate::Value> {
        let size = first
            .len()
            .checked_add(second.len())
            .ok_or("string size overflow")?;
        let remaining = self.charge_machine_byte_leaf(index, size)?;
        let area = &self.vm.native_code[index];
        // Both temporary buffers coexist with the original rooted handles.
        // Use the actual runtime byte length, not an array-format count.
        if size.checked_mul(2).is_none_or(|bytes| bytes > remaining) {
            return Err("native string staging memory budget exceeded".into());
        }
        let mut input = Vec::<u8>::new();
        input
            .try_reserve_exact(size)
            .map_err(|_| "native string staging allocation failed")?;
        let available = remaining
            .checked_sub(input.capacity())
            .ok_or("native string staging memory budget exceeded")?;
        if size > available {
            return Err("native string staging memory budget exceeded".into());
        }
        input.extend_from_slice(first.as_bytes());
        input.extend_from_slice(second.as_bytes());
        let mut output = Vec::<u8>::new();
        output
            .try_reserve_exact(size)
            .map_err(|_| "native string staging allocation failed")?;
        let available = available
            .checked_sub(output.capacity())
            .ok_or("native string staging memory budget exceeded")?;
        output.resize(size, 0);
        let mut executable = pages::CodePages::seal(area.bytes(), available)?;
        // SAFETY: the retained straight-line code was verified against these
        // exact byte lengths. The buffers stay live and exclusively owned;
        // the input is read-only and no handles or arena pointers are exposed.
        unsafe {
            executable.invoke_leaf(input.as_ptr(), output.as_mut_ptr())?;
        }
        executable.release()?;
        let text = std::str::from_utf8(&output).map_err(|_| "invalid native UTF-8 output")?;
        if output != input {
            return Err("native string leaf result mismatch".into());
        }
        // Account for the new immutable String while both buffers are live.
        if size.checked_add(64).is_none_or(|bytes| bytes > available) {
            return Err("native string result memory budget exceeded".into());
        }
        crate::Value::text(text)
    }

    #[cfg(all(
        target_pointer_width = "64",
        any(
            all(target_arch = "x86_64", target_os = "linux"),
            all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
        )
    ))]
    fn charge_machine_byte_leaf(&mut self, index: usize, size: usize) -> Result<usize> {
        self.charge_machine_byte_leaf_with_prefix(index, size, 0, false)
    }

    #[cfg(all(
        target_pointer_width = "64",
        any(
            all(target_arch = "x86_64", target_os = "linux"),
            all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
        )
    ))]
    fn charge_machine_byte_leaf_with_prefix(
        &mut self,
        index: usize,
        size: usize,
        prefix: usize,
        output_address: bool,
    ) -> Result<usize> {
        let remaining = self.vm.remaining_task_storage(self.task, self.roots)?;
        let area = &self.vm.native_code[index];
        if Some(area.machine_target) != NativeMachineTarget::current() {
            return Err("unsupported native code target".into());
        }
        NativeMachineControl::require_opcode_policy(
            &self.vm.opcode_restrictions,
            self.task.security.as_ref(),
        )?;
        let architecture = area.machine_target.architecture;
        let expected_prefix = if output_address {
            machine_index_output_prefix(architecture, area.bytes())
        } else {
            machine_array_address_prefix(architecture, area.bytes())
        };
        if prefix != 0 && prefix != expected_prefix {
            return Err("invalid native array address prefix".into());
        }
        let code = &area.bytes()[prefix..];
        let verified = verify_machine_structure_with_layout(architecture, code, remaining, || {
            Ok(NativeMemoryLayout {
                input_size: size,
                output_size: Some(size),
                whole_scalar: false,
            })
        })?;
        let (last, body) = verified
            .instructions
            .split_last()
            .ok_or("empty native CPU leaf")?;
        if last.transfer != NativeControlTransfer::Return
            || !body
                .iter()
                .all(|instruction| instruction.transfer == NativeControlTransfer::Next)
        {
            return Err("native CPU leaf requires straight-line code and final return".into());
        }
        let table_bytes = verified
            .instructions
            .capacity()
            .checked_mul(std::mem::size_of::<NativeInstructionBoundary>())
            .ok_or("native instruction table size overflow")?;
        check_leaf_output_coverage(
            architecture,
            code,
            body,
            size,
            remaining
                .checked_sub(table_bytes)
                .ok_or("native verification memory budget exceeded")?,
        )?;
        let count = verified
            .instructions
            .len()
            .checked_add(usize::from(prefix != 0))
            .ok_or("native instruction count overflow")?;
        drop(verified);
        let mut budget = NativeMachineBudget {
            fuel: &mut self.task.fuel,
            stack: &mut self.task.budget,
            shared: &mut self.vm.shared_fuel_remaining,
        };
        for _ in 0..count {
            budget.charge()?;
        }
        Ok(remaining)
    }

    /// Resolve a verified field path, replace a record or context slot, or
    /// construct an aggregate or context, or compare reference identities.
    /// The VM owns all allocations and
    /// reference operations; only the selected
    /// inline value, masked identity bytes or string bytes enter the CPU leaf.
    pub fn execute_machine_field_leaf(&mut self) -> Result<()> {
        self.operation(|context| {
            #[cfg(all(
                target_pointer_width = "64",
                any(
                    all(target_arch = "x86_64", target_os = "linux"),
                    all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
                )
            ))]
            {
                context.execute_machine_field_leaf_inner()
            }
            #[cfg(not(all(
                target_pointer_width = "64",
                any(
                    all(target_arch = "x86_64", target_os = "linux"),
                    all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
                )
            )))]
            {
                let _ = context;
                Err("native CPU leaf execution unavailable on this host".into())
            }
        })
    }

    #[cfg(all(
        target_pointer_width = "64",
        any(
            all(target_arch = "x86_64", target_os = "linux"),
            all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
        )
    ))]
    fn execute_machine_field_leaf_inner(&mut self) -> Result<()> {
        use crate::{Type, Value};
        let frame = self.task.frames.last().ok_or("missing native frame")?;
        let target = frame.target;
        let module = &self.vm.program.modules[target.module];
        let function = &module.functions[target.function];
        if self.returned
            || frame.pc != 0
            || self.task.stack.len() != frame.base
            || function.asynchronous
        {
            return Err("unsupported native CPU field leaf entry".into());
        }
        let count = function.code.len();
        #[cfg(not(feature = "without-reference"))]
        if function
            .code
            .iter()
            .take(count.saturating_sub(1))
            .any(|op| matches!(op, Op::Return))
            || (self.signature.result.is_none()
                && matches!(function.code.last(), Some(Op::Return))
                && (!matches!(
                    function.code.as_slice(),
                    [
                        ..,
                        Op::StoreState(_)
                            | Op::ContextStore(_)
                            | Op::StoreLocal(_)
                            | Op::Pop
                            | Op::Feature(crate::features::STRUCT_INSTANCE_WRITE, _),
                        Op::Return
                    ]
                ) || function.code.iter().any(|op| match op {
                    Op::Jump(destination)
                    | Op::JumpFalse(destination)
                    | Op::JumpFalseBlock(destination, _) => {
                        crate::limits::position(*destination) == count - 1
                    }
                    _ => false,
                })))
        {
            // Every reachable return is checked before any guest operation.
            // Keep the existing specialized final-store and address-prefix paths.
            self.machine_reference_postfix_flow_types(module, &function.code, true, 0, true)?;
            let ty = self.signature.result.clone();
            let string = ty.as_ref() == Some(&Type::String);
            let signature = Signature {
                args: ty.clone().into_iter().collect(),
                result: ty,
            };
            let index = if string {
                self.vm
                    .native_code_index(target)
                    .ok_or("missing native code storage")?
            } else {
                self.prepare_staged_machine_leaf(&signature)?
            };
            let (_, _, value) =
                self.resolve_machine_reference_postfix_flow(target, 0, count, true, 0, true)?;
            if let Some(value) = value {
                let result = if string {
                    let Value::String(text) = &value else {
                        return Err("expected native string".into());
                    };
                    self.run_machine_string_leaf(index, text, "")?
                } else {
                    self.run_staged_machine_leaf(index, &signature, &value)?
                };
                if result != value {
                    return Err("native local sequence result mismatch".into());
                }
                return self.set_result_inner(&result);
            }
            return self.run_machine_void_sequence(index, &signature);
        }
        #[cfg(not(feature = "without-reference"))]
        let general_return = self.signature.result.is_some()
            && matches!(function.code.last(), Some(Op::Return))
            && (matches!(function.code.first(), Some(Op::ContextCreate(_))) && count > 2
                || Self::machine_reference_frame_sequence(function, &function.code)
                || function.code.iter().any(|op| {
                    matches!(
                        op,
                        Op::StoreLocal(_)
                            | Op::Pop
                            | Op::ContextStore(_)
                            | Op::LoadState(_)
                            | Op::StoreState(_)
                            | Op::FunctionRef(_)
                            | Op::FunctionRefImport(_)
                            | Op::ContextFunctionRef(_)
                            | Op::VStackFunctionRef(_)
                            | Op::CallIndirect
                            | Op::CallContext(_)
                            | Op::Call(_)
                            | Op::CallImport(_)
                            | Op::RangeKey
                            | Op::RangeValue
                            | Op::ErrorNew
                            | Op::ErrorMessage
                            | Op::ToText
                            | Op::VStackCreate(_)
                            | Op::VStackStatus
                            | Op::Info(_)
                            | Op::Feature(
                                crate::features::QUERY
                                    | crate::features::VM_FEATURE_AVAILABLE
                                    | crate::features::NSI_AVAILABLE,
                                _
                            )
                            | Op::Jump(_)
                            | Op::JumpFalse(_)
                            | Op::JumpFalseBlock(..)
                            | Op::LoopEnter
                            | Op::LoopBack(_)
                            | Op::Feature(crate::features::STRUCT_INSTANCE_WRITE, _)
                    )
                }));
        // The general return path stages a complete value. An explicit
        // output-address prefix instead stages only the final field replacement.
        #[cfg(not(feature = "without-reference"))]
        let sequence_field_write = general_return
            && matches!(function.code.as_slice(), [.., Op::SetField(_), Op::Return])
            && self.vm.native_code_index(target).is_some_and(|index| {
                let area = &self.vm.native_code[index];
                machine_index_output_prefix(area.machine_target.architecture, area.bytes()) != 0
            });
        #[cfg(not(feature = "without-reference"))]
        if general_return && !sequence_field_write {
            // Resolve a complete control-flow sequence with frame locals,
            // rather than splitting it into independent argument expressions.
            let end = count - 1;
            let ty = self.machine_reference_postfix_type(module, &function.code[..end], true)?;
            if self.signature.result.as_ref() != Some(&ty) {
                return Err("unsupported native CPU local sequence signature".into());
            }
            let string = ty == Type::String;
            let signature = Signature {
                args: vec![ty.clone()],
                result: Some(ty),
            };
            let index = self
                .vm
                .native_code_index(target)
                .ok_or("missing native code storage")?;
            if let [operands @ .., member @ (Op::Field(_) | Op::ContextLoad(_)), Op::Return] =
                function.code.as_slice()
            {
                let area = &self.vm.native_code[index];
                let prefix =
                    machine_array_address_prefix(area.machine_target.architecture, area.bytes());
                if prefix != 0 {
                    let (slot, context) = match member {
                        Op::Field(field) => (*field, false),
                        Op::ContextLoad(slot) => (*slot, true),
                        _ => unreachable!(),
                    };
                    // Every path must produce the final member's owner, not
                    // jump past that member operation to the return.
                    let owner_ty = self.machine_reference_postfix_type(module, operands, true)?;
                    let selected_ty = if context {
                        let (_, descriptor) = self.vm.context_definition(&owner_ty)?;
                        descriptor
                            .slots
                            .get(crate::limits::position(slot))
                            .ok_or("context slot index")?
                            .ty
                            .clone()
                    } else {
                        owner_ty.field(slot)?
                    };
                    if selected_ty != signature.args[0] {
                        return Err("native member type mismatch".into());
                    }
                    self.prepare_machine_member_read_prefix(index, &signature, prefix)?;
                    let owner = self.resolve_machine_reference_postfix(target, 0, end - 1, true)?;
                    self.charge(end - 1)?;
                    let selected = if context {
                        self.vm.require_vm_feature("reference")?;
                        self.vm.validate_native_value(self.task, &owner)?;
                        self.vm
                            .references
                            .native_resolve(&owner, self.task.vstack.as_ref())?;
                        let bound = self
                            .task
                            .frames
                            .last()
                            .ok_or("missing native frame")?
                            .bound_context
                            .as_ref();
                        self.vm
                            .context_slot(target.module, bound, &owner, slot, false)?;
                        self.vm.references.values(&owner)?[crate::limits::position(slot)].clone()
                    } else {
                        self.machine_selected_field(&owner, slot)?
                    };
                    self.vm.validate_native_value(self.task, &selected)?;
                    self.retain(&selected)?;
                    self.charge(end)?;
                    let result = if context {
                        self.run_machine_context_read_prefix(
                            index, &signature, &owner, slot, &selected,
                        )?
                    } else {
                        self.run_machine_field_prefix(index, &signature, &owner, slot, &selected)?
                    };
                    if result != selected {
                        return Err((if context {
                            "native context read result mismatch"
                        } else {
                            "native field read result mismatch"
                        })
                        .into());
                    }
                    return self.set_result_inner(&result);
                }
            }
            let index = if string {
                index
            } else {
                self.prepare_staged_machine_leaf(&signature)?
            };
            let value = self.resolve_machine_reference_postfix(target, 0, end, true)?;
            self.charge(end)?;
            let result = if string {
                let Value::String(text) = &value else {
                    return Err("expected native string".into());
                };
                self.run_machine_string_leaf(index, text, "")?
            } else {
                self.run_staged_machine_leaf(index, &signature, &value)?
            };
            if result != value {
                return Err("native local sequence result mismatch".into());
            }
            return self.set_result_inner(&result);
        }
        #[cfg(not(feature = "without-reference"))]
        if let (None, [operands @ .., Op::StoreState(slot), Op::Return]) =
            (&self.signature.result, function.code.as_slice())
        {
            // A void sequence can stage its final state replacement instead
            // of requiring a synthetic guest return value. Earlier operations
            // remain part of the same existing VM transaction.
            let slot = *slot;
            let end = count - 2;
            let ty = self.machine_reference_postfix_type(module, operands, true)?;
            let state = module
                .states
                .get(crate::limits::position(slot))
                .ok_or("state index")?;
            if ty != state.initial.ty() {
                return Err("native state type mismatch".into());
            }
            let string = ty == Type::String;
            let signature = Signature {
                args: vec![ty.clone()],
                result: Some(ty),
            };
            let index = if string {
                self.vm
                    .native_code_index(target)
                    .ok_or("missing native code storage")?
            } else {
                self.prepare_staged_machine_leaf(&signature)?
            };
            let value = self.resolve_machine_reference_postfix(target, 0, end, true)?;
            self.charge(end)?;
            let replacement = if string {
                let Value::String(text) = &value else {
                    return Err("expected native string".into());
                };
                self.run_machine_string_leaf(index, text, "")?
            } else {
                self.run_staged_machine_leaf(index, &signature, &value)?
            };
            if replacement != value {
                return Err("native state store result mismatch".into());
            }
            self.vm.validate_native_value(self.task, &replacement)?;
            self.vm.admit_native_values(
                self.task,
                self.roots,
                std::slice::from_ref(&replacement),
            )?;
            let frame = self.task.frames.last().ok_or("missing native frame")?;
            self.vm
                .write_state(target.module, frame.scope.as_ref(), slot, replacement)?;
            self.charge(end + 1)?;
            return Ok(());
        }
        #[cfg(not(feature = "without-reference"))]
        if let (None, [operands @ .., Op::ContextStore(slot), Op::Return]) =
            (&self.signature.result, function.code.as_slice())
        {
            if !matches!(
                operands.first(),
                Some(Op::LoadLocal(_) | Op::Const(_) | Op::Make(_, 0))
            ) || Self::machine_reference_frame_sequence(function, operands)
                || operands.iter().any(|op| {
                    matches!(
                        op,
                        Op::StoreLocal(_)
                            | Op::Pop
                            | Op::ContextStore(_)
                            | Op::LoadState(_)
                            | Op::StoreState(_)
                            | Op::Call(_)
                            | Op::CallImport(_)
                            | Op::CallIndirect
                            | Op::CallContext(_)
                            | Op::RangeKey
                            | Op::RangeValue
                            | Op::ErrorNew
                            | Op::ErrorMessage
                            | Op::ToText
                            | Op::VStackCreate(_)
                            | Op::VStackStatus
                            | Op::Info(_)
                            | Op::Feature(
                                crate::features::QUERY
                                    | crate::features::VM_FEATURE_AVAILABLE
                                    | crate::features::NSI_AVAILABLE,
                                _
                            )
                            | Op::Jump(_)
                            | Op::JumpFalse(_)
                            | Op::JumpFalseBlock(..)
                            | Op::LoopEnter
                            | Op::LoopBack(_)
                            | Op::Feature(crate::features::STRUCT_INSTANCE_WRITE, _)
                    )
                })
            {
                // Keep the receiver and replacement on the same operand stack:
                // earlier writes, local bindings or other zero-input roots
                // can affect either operand.
                let slot = *slot;
                let end = count - 2;
                let (receiver, ty) =
                    self.machine_reference_postfix_types(module, operands, true, true)?;
                let receiver = receiver.ok_or("missing native context receiver")?;
                let (_, descriptor) = self.vm.context_definition(&receiver)?;
                if descriptor
                    .slots
                    .get(crate::limits::position(slot))
                    .map(|s| &s.ty)
                    != Some(&ty)
                {
                    return Err("context slot type mismatch".into());
                }
                let string = ty == Type::String;
                let signature = Signature {
                    args: vec![ty.clone()],
                    result: Some(ty),
                };
                let index = self
                    .vm
                    .native_code_index(target)
                    .ok_or("missing native code storage")?;
                let area = &self.vm.native_code[index];
                let prefix =
                    machine_index_output_prefix(area.machine_target.architecture, area.bytes());
                let index = if string || prefix != 0 {
                    index
                } else {
                    self.prepare_staged_machine_leaf(&signature)?
                };
                let (receiver, value) =
                    self.resolve_machine_reference_postfix_operands(target, 0, end, true, true)?;
                let receiver = receiver.ok_or("missing native context receiver")?;
                self.vm.require_vm_feature("reference")?;
                self.vm
                    .references
                    .native_resolve(&receiver, self.task.vstack.as_ref())?;
                self.charge(end)?;
                self.finish_machine_context_store(index, &signature, &receiver, &value, slot)?;
                return self.charge(end + 1);
            }
        }
        #[cfg(all(
            not(feature = "without-reference"),
            any(test, not(feature = "without-events-struct"))
        ))]
        if let (
            None,
            [operands @ .., Op::Feature(crate::features::STRUCT_INSTANCE_WRITE, destination), Op::Return],
        ) = (&self.signature.result, function.code.as_slice())
        {
            use crate::{
                features::{instance_operands, STRUCT_INSTANCE_WRITE},
                ReferenceType,
            };
            let end = count - 2;
            let (owner, _, _) = instance_operands(STRUCT_INSTANCE_WRITE, destination)?;
            let record = &module
                .execution
                .struct_events
                .get(owner)
                .ok_or("unknown struct instance owner")?
                .owner;
            let (receiver, ty) =
                self.machine_reference_postfix_types(module, operands, true, true)?;
            let receiver_ty = Type::Reference(ReferenceType::StructInstance(std::sync::Arc::new(
                record.clone(),
            )));
            if &ty != record || receiver.as_ref() != Some(&receiver_ty) {
                return Err("native struct instance owner mismatch".into());
            }
            let signature = Signature {
                args: vec![ty.clone()],
                result: Some(ty),
            };
            let index = self.prepare_staged_machine_leaf(&signature)?;
            let (receiver, value) =
                self.resolve_machine_reference_postfix_operands(target, 0, end, true, true)?;
            let receiver = receiver.ok_or("missing native struct instance receiver")?;
            self.vm.require_vm_feature("events.struct")?;
            self.vm.validate_native_value(self.task, &receiver)?;
            self.vm
                .references
                .native_resolve(&receiver, self.task.vstack.as_ref())?;
            self.charge(end)?;
            // Stage the complete replacement record, never the live instance.
            let replacement = self.run_staged_machine_leaf(index, &signature, &value)?;
            if replacement != value {
                return Err("native struct store result mismatch".into());
            }
            self.vm.admit_native_values(
                self.task,
                self.roots,
                std::slice::from_ref(&replacement),
            )?;
            self.vm
                .publish_native_struct_record(self.task, self.roots, &receiver, replacement)?;
            return self.charge(end + 1);
        }
        #[cfg(not(feature = "without-reference"))]
        if let (None, [operands @ .., final_op @ (Op::StoreLocal(_) | Op::Pop), Op::Return]) =
            (&self.signature.result, function.code.as_slice())
        {
            // Stage the final local or discarded operand even when the guest
            // returns no value. Earlier writes remain in the same transaction.
            let end = count - 2;
            let ty = self.machine_reference_postfix_type(module, operands, true)?;
            let local = if let Op::StoreLocal(local) = final_op {
                let local = crate::limits::position(*local);
                if function.locals.get(local) != Some(&ty) {
                    return Err("native local type mismatch".into());
                }
                Some(local)
            } else {
                None
            };
            let string = ty == Type::String;
            let signature = Signature {
                args: vec![ty.clone()],
                result: Some(ty),
            };
            let index = if string {
                self.vm
                    .native_code_index(target)
                    .ok_or("missing native code storage")?
            } else {
                self.prepare_staged_machine_leaf(&signature)?
            };
            let value = self.resolve_machine_reference_postfix(target, 0, end, true)?;
            self.charge(end)?;
            let result = if string {
                let Value::String(text) = &value else {
                    return Err("expected native string".into());
                };
                self.run_machine_string_leaf(index, text, "")?
            } else {
                self.run_staged_machine_leaf(index, &signature, &value)?
            };
            if result != value {
                return Err("native local sequence result mismatch".into());
            }
            if let Some(local) = local {
                self.set_local(local, &result)?;
            }
            return self.charge(end + 1);
        }
        // Allocation remains a VM operation. Admit the verified constructor
        // and its checked operand expressions, not arbitrary opcodes.
        if matches!(function.code.as_slice(), [.., Op::Make(..), Op::Return]) {
            return self.execute_machine_allocation_leaf_inner();
        }
        #[cfg(not(feature = "without-reference"))]
        if matches!(function.code.as_slice(), [loads @ .., Op::ContextCreate(_), Op::Return]
            if loads.iter().all(|op| matches!(op, Op::LoadLocal(_)))
                || !matches!(loads.first(), Some(Op::LoadLocal(0))))
        {
            return self.execute_machine_allocation_leaf_inner();
        }
        #[cfg(not(feature = "without-reference"))]
        if let [Op::LoadLocal(0), Op::LoadLocal(1), Op::ContextStore(slot), Op::Return] =
            function.code.as_slice()
        {
            return self.execute_machine_context_store_leaf_inner(*slot);
        }
        // A single replacement preserves all other fields and their handles.
        // The existing SetField operation constructs the immutable record.
        if let [Op::LoadLocal(0), Op::LoadLocal(1), Op::SetField(field), Op::Return] =
            function.code.as_slice()
        {
            let field = *field;
            let [owner, ty] = self.signature.args.as_slice() else {
                return Err("unsupported native CPU field leaf signature".into());
            };
            if !matches!(owner, Type::Struct(..))
                || owner.field(field)? != *ty
                || self.signature.result.as_ref() != Some(owner)
            {
                return Err("unsupported native CPU field leaf signature".into());
            }
            let signature = Signature {
                args: vec![ty.clone()],
                result: Some(ty.clone()),
            };
            let string = ty == &Type::String;
            let index = self
                .vm
                .native_code_index(target)
                .ok_or("missing native code storage")?;
            let area = &self.vm.native_code[index];
            let prefix =
                machine_index_output_prefix(area.machine_target.architecture, area.bytes());
            let index = if string || prefix != 0 {
                index
            } else {
                self.prepare_staged_machine_leaf(&signature)?
            };
            self.charge(0)?;
            let owner = self.argument(0)?;
            self.charge(1)?;
            let value = self.argument(1)?;
            self.charge(2)?;
            let replacement = if prefix != 0 {
                self.run_machine_field_write_prefix(
                    index,
                    prefix,
                    &signature,
                    &owner.ty(),
                    field,
                    &value,
                )?
            } else if string {
                let Value::String(text) = &value else {
                    return Err("expected native string field".into());
                };
                self.run_machine_string_leaf(index, text, "")?
            } else {
                self.run_staged_machine_leaf(index, &signature, &value)?
            };
            if prefix != 0 && replacement != value {
                return Err("native field replacement result mismatch".into());
            }
            self.retain(&replacement)?;
            let mut remaining = self.vm.remaining_task_storage(self.task, self.roots)?;
            let mut operands = vec![owner, replacement];
            crate::data_ops::execute_with_storage_budget(
                &Op::SetField(field),
                &mut operands,
                &mut remaining,
            )?;
            let record = operands.pop().ok_or("missing native field replacement")?;
            self.retain(&record)?;
            self.charge(3)?;
            return self.set_result_inner(&record);
        }
        #[cfg(not(feature = "without-reference"))]
        if let [.., Op::SetField(field), Op::Return] = function.code.as_slice() {
            let field = *field;
            let start = if sequence_field_write {
                None
            } else {
                Some(
                    Self::machine_reference_rhs_start(module, &function.code)
                        .ok_or("unsupported native CPU field replacement operand")?,
                )
            };
            let (owner, ty) = if let Some(start) = start {
                (
                    self.machine_reference_rhs_type(module, &function.code[..start])?,
                    self.machine_reference_rhs_type(module, &function.code[start..count - 2])?,
                )
            } else {
                let (owner, ty) = self.machine_reference_postfix_types(
                    module,
                    &function.code[..count - 2],
                    true,
                    true,
                )?;
                (owner.ok_or("missing native field owner")?, ty)
            };
            if !matches!(&owner, Type::Struct(..))
                || owner.field(field)? != ty
                || self.signature.result.as_ref() != Some(&owner)
            {
                return Err("unsupported native CPU field leaf signature".into());
            }
            let signature = Signature {
                args: vec![ty.clone()],
                result: Some(ty.clone()),
            };
            let string = ty == Type::String;
            let index = self
                .vm
                .native_code_index(target)
                .ok_or("missing native code storage")?;
            let area = &self.vm.native_code[index];
            let prefix =
                machine_index_output_prefix(area.machine_target.architecture, area.bytes());
            let index = if string || prefix != 0 {
                index
            } else {
                self.prepare_staged_machine_leaf(&signature)?
            };
            let (owner, value) = if let Some(start) = start {
                (
                    self.resolve_machine_reference_rhs(target, 0, start)?,
                    self.resolve_machine_reference_rhs(target, start, count - 2)?,
                )
            } else {
                let (owner, value) = self.resolve_machine_reference_postfix_operands(
                    target,
                    0,
                    count - 2,
                    true,
                    true,
                )?;
                (owner.ok_or("missing native field owner")?, value)
            };
            self.charge(count - 2)?;
            let replacement = if prefix != 0 {
                self.run_machine_field_write_prefix(
                    index,
                    prefix,
                    &signature,
                    &owner.ty(),
                    field,
                    &value,
                )?
            } else if string {
                let Value::String(text) = &value else {
                    return Err("expected native string field".into());
                };
                self.run_machine_string_leaf(index, text, "")?
            } else {
                self.run_staged_machine_leaf(index, &signature, &value)?
            };
            if replacement != value {
                return Err("native field replacement result mismatch".into());
            }
            self.retain(&replacement)?;
            let mut remaining = self.vm.remaining_task_storage(self.task, self.roots)?;
            let mut operands = vec![owner, replacement];
            crate::data_ops::execute_with_storage_budget(
                &Op::SetField(field),
                &mut operands,
                &mut remaining,
            )?;
            let record = operands.pop().ok_or("missing native field replacement")?;
            self.retain(&record)?;
            self.charge(count - 1)?;
            return self.set_result_inner(&record);
        }
        let (mut ty, steps) = match (self.signature.args.as_slice(), function.code.as_slice()) {
            ([owner, ..], [Op::LoadLocal(0), steps @ .., Op::Return]) if !steps.is_empty() => {
                (owner.clone(), steps)
            }
            #[cfg(not(feature = "without-reference"))]
            (_, [root, steps @ .., Op::Return]) if !steps.is_empty() => {
                let ty = match root {
                    Op::LoadLocal(root) => self
                        .signature
                        .args
                        .get(crate::limits::position(*root))
                        .ok_or("invalid native reference argument")?
                        .clone(),
                    Op::Const(value) => value.ty(),
                    Op::Make(ty, 0) => ty.clone(),
                    _ => return Err("unsupported native CPU field leaf bytecode".into()),
                };
                (ty, steps)
            }
            _ => return Err("unsupported native CPU field leaf bytecode".into()),
        };
        // A context store consumes two independently resolved operands.
        #[cfg(not(feature = "without-reference"))]
        let context_store = match steps.last() {
            Some(Op::ContextStore(slot)) => Some((
                Self::machine_reference_rhs_start(module, &function.code)
                    .ok_or("unsupported native CPU context store operand")?,
                *slot,
            )),
            _ => None,
        };
        #[cfg(feature = "without-reference")]
        let context_store: Option<(usize, u64)> = None;
        #[cfg(not(feature = "without-reference"))]
        let reference_equal = if matches!(steps.last(), Some(Op::RefEqual)) {
            Self::machine_reference_rhs_start(module, &function.code)
        } else {
            None
        };
        #[cfg(feature = "without-reference")]
        let reference_equal: Option<usize> = None;
        let path_end = if let Some((start, _)) = context_store {
            start
        } else {
            reference_equal.unwrap_or(count - 1)
        };
        let steps = &steps[..path_end - 1];
        // Derive every step from the verified bytecode and module owner
        // table before allocating or executing. Never accept a raw offset.
        // Each dynamic index consumes a key loaded from a typed argument;
        // the same argument can be used again at a later path position.
        #[cfg(not(feature = "without-reference"))]
        let context_read = steps.iter().any(|step| matches!(step, Op::ContextLoad(_)));
        let mut steps = steps;
        #[cfg(not(feature = "without-reference"))]
        let postfix_left = !matches!(function.code.first(), Some(Op::LoadLocal(0)))
            || !Self::machine_reference_linear_path(module, &function.code[..path_end]);
        #[cfg(not(feature = "without-reference"))]
        if postfix_left {
            ty = self.machine_reference_rhs_type(module, &function.code[..path_end])?;
            steps = &[];
        }
        while let Some((step, rest)) = steps.split_first() {
            #[cfg(not(feature = "without-reference"))]
            if let Some((extra, id)) = Self::machine_path_context_constructor(steps) {
                let descriptor = module
                    .execution
                    .contexts
                    .iter()
                    .find(|d| d.id == id)
                    .ok_or("unknown data context")?;
                if descriptor.slots.len() != extra + 1 || descriptor.slots[0].ty != ty {
                    return Err("context initializer type mismatch".into());
                }
                for (op, slot) in steps[..extra].iter().zip(&descriptor.slots[1..]) {
                    let Op::LoadLocal(argument) = op else {
                        return Err("invalid native context initializer".into());
                    };
                    if self.signature.args.get(crate::limits::position(*argument)) != Some(&slot.ty)
                    {
                        return Err("context initializer type mismatch".into());
                    }
                }
                ty = Type::Reference(crate::ReferenceType::Context(crate::DescriptorRef {
                    module: module.identity.clone(),
                    name: descriptor.name.clone(),
                    version: descriptor.version,
                }));
                steps = &steps[extra + 1..];
                continue;
            }
            steps = rest;
            ty = match step {
                Op::LoadLocal(key) => {
                    let key = self
                        .signature
                        .args
                        .get(crate::limits::position(*key))
                        .ok_or("invalid native index argument")?;
                    let Some((Op::Index, rest)) = steps.split_first() else {
                        return Err("unsupported native CPU field leaf bytecode".into());
                    };
                    steps = rest;
                    match ty {
                        Type::Array(_, element) | Type::Slice(element) if key == &Type::Int => {
                            element.as_ref().clone()
                        }
                        Type::Map(key_ty, element) if key_ty.as_ref() == key => {
                            Type::Optional(element)
                        }
                        _ => {
                            return Err("unsupported native CPU indexed field leaf signature".into())
                        }
                    }
                }
                Op::Field(field) => ty.field(*field)?,
                #[cfg(not(feature = "without-reference"))]
                Op::ContextCreate(id) => {
                    let descriptor = module
                        .execution
                        .contexts
                        .iter()
                        .find(|d| d.id == *id)
                        .ok_or("unknown data context")?;
                    // This branch handles the single resolved initializer.
                    if !matches!(descriptor.slots.as_slice(), [slot] if slot.ty == ty) {
                        return Err("context initializer type mismatch".into());
                    }
                    Type::Reference(crate::ReferenceType::Context(crate::DescriptorRef {
                        module: module.identity.clone(),
                        name: descriptor.name.clone(),
                        version: descriptor.version,
                    }))
                }
                #[cfg(not(feature = "without-reference"))]
                Op::ContextLoad(slot) => {
                    let (_, descriptor) = self.vm.context_definition(&ty)?;
                    descriptor
                        .slots
                        .get(crate::limits::position(*slot))
                        .ok_or("context slot index")?
                        .ty
                        .clone()
                }
                #[cfg(not(feature = "without-optional"))]
                Op::Unwrap => match ty {
                    Type::Optional(element) => element.as_ref().clone(),
                    _ => return Err("expected optional".into()),
                },
                #[cfg(any(test, not(feature = "without-events-struct")))]
                Op::Feature(id, operands)
                    if matches!(
                        *id,
                        crate::features::STRUCT_INSTANCE_READ
                            | crate::features::STRUCT_INSTANCE_CREATE
                    ) =>
                {
                    use crate::{
                        features::{instance_operands, STRUCT_INSTANCE_READ},
                        ReferenceType,
                    };
                    let (owner, _, _) = instance_operands(*id, operands)?;
                    let record = &module
                        .execution
                        .struct_events
                        .get(owner)
                        .ok_or("unknown struct instance owner")?
                        .owner;
                    let receiver = Type::Reference(ReferenceType::StructInstance(
                        std::sync::Arc::new(record.clone()),
                    ));
                    if *id == STRUCT_INSTANCE_READ && ty == receiver {
                        record.clone()
                    } else if *id != STRUCT_INSTANCE_READ && &ty == record {
                        receiver
                    } else {
                        return Err("native struct instance owner mismatch".into());
                    }
                }
                _ => return Err("unsupported native CPU field leaf bytecode".into()),
            };
        }
        #[cfg(not(feature = "without-reference"))]
        if let Some((start, slot)) = context_store {
            let (_, descriptor) = self.vm.context_definition(&ty)?;
            let slot_ty = &descriptor
                .slots
                .get(crate::limits::position(slot))
                .ok_or("context slot index")?
                .ty;
            let replacement_ty =
                self.machine_reference_rhs_type(module, &function.code[start..count - 2])?;
            if self.signature.result.is_some() || &replacement_ty != slot_ty {
                return Err("unsupported native CPU context store signature".into());
            }
            ty = slot_ty.clone();
        }
        #[cfg(not(feature = "without-reference"))]
        if let Some(start) = reference_equal {
            let other =
                self.machine_reference_rhs_type(module, &function.code[start..count - 2])?;
            if !matches!(&ty, Type::Reference(_))
                || other != ty
                || self.signature.result.as_ref() != Some(&Type::Bool)
            {
                return Err("unsupported native CPU reference equality signature".into());
            }
            ty = Type::Bool;
        }
        if context_store.is_none() && self.signature.result.as_ref() != Some(&ty) {
            return Err("unsupported native CPU field leaf signature".into());
        }
        let string = ty == Type::String;
        let signature = Signature {
            args: vec![ty.clone()],
            result: Some(ty),
        };
        let index = self
            .vm
            .native_code_index(target)
            .ok_or("missing native code storage")?;
        let area = &self.vm.native_code[index];
        let prefix = if matches!(
            function.code.as_slice(),
            [.., Op::Field(_) | Op::ContextLoad(_), Op::Return]
        ) {
            machine_array_address_prefix(area.machine_target.architecture, area.bytes())
        } else {
            0
        };
        let index = if prefix != 0 {
            self.prepare_machine_member_read_prefix(index, &signature, prefix)?;
            index
        } else if string
            || (context_store.is_some()
                && machine_index_output_prefix(area.machine_target.architecture, area.bytes()) != 0)
        {
            index
        } else {
            self.prepare_staged_machine_leaf(&signature)?
        };
        #[cfg(not(feature = "without-reference"))]
        let (mut value, mut pc) = if postfix_left {
            // A final address-prefixed read still uses the original checked
            // ABI staging path. Resolve only its owner here.
            let end = if prefix != 0 { path_end - 1 } else { path_end };
            (self.resolve_machine_reference_rhs(target, 0, end)?, end)
        } else {
            self.charge(0)?;
            (self.argument(0)?, 1)
        };
        #[cfg(feature = "without-reference")]
        let (mut value, mut pc) = {
            self.charge(0)?;
            (self.argument(0)?, 1)
        };
        while pc < path_end {
            #[cfg(not(feature = "without-reference"))]
            if let Some((extra, id)) = Self::machine_path_context_constructor(
                &self.vm.program.modules[target.module].functions[target.function].code
                    [pc..path_end],
            ) {
                value = self.allocate_machine_path_context(target, id, pc, extra, value)?;
                pc += extra + 1;
                self.vm.validate_native_value(self.task, &value)?;
                self.retain(&value)?;
                continue;
            }
            self.charge(pc)?;
            let op = &self.vm.program.modules[target.module].functions[target.function].code[pc];
            pc += 1;
            if let Op::LoadLocal(key) = op {
                let key = self.argument(crate::limits::position(*key))?;
                // The complete path was checked above, including the Index
                // following this argument load. Charge both before resolving.
                self.charge(pc)?;
                pc += 1;
                value = value.index(&key)?;
                self.vm.validate_native_value(self.task, &value)?;
                self.retain(&value)?;
                continue;
            }
            #[cfg(any(test, not(feature = "without-events-struct")))]
            if matches!(op, Op::Feature(crate::features::STRUCT_INSTANCE_CREATE, _)) {
                value = self.allocate_struct_instance(value)?;
                continue;
            }
            #[cfg(not(feature = "without-reference"))]
            if prefix != 0 && pc == path_end {
                if let Op::ContextLoad(slot) = op {
                    let slot = *slot;
                    self.vm.require_vm_feature("reference")?;
                    self.vm.validate_native_value(self.task, &value)?;
                    self.vm
                        .references
                        .native_resolve(&value, self.task.vstack.as_ref())?;
                    let bound = self
                        .task
                        .frames
                        .last()
                        .ok_or("missing native frame")?
                        .bound_context
                        .as_ref();
                    self.vm
                        .context_slot(target.module, bound, &value, slot, false)?;
                    let selected =
                        self.vm.references.values(&value)?[crate::limits::position(slot)].clone();
                    self.vm.validate_native_value(self.task, &selected)?;
                    self.retain(&selected)?;
                    self.charge(count - 1)?;
                    let result = self.run_machine_context_read_prefix(
                        index, &signature, &value, slot, &selected,
                    )?;
                    if result != selected {
                        return Err("native context read result mismatch".into());
                    }
                    return self.set_result_inner(&result);
                }
            }
            if prefix != 0 && pc == path_end {
                let Op::Field(field) = op else {
                    return Err("invalid native field address prefix".into());
                };
                let field = *field;
                let selected = self.machine_selected_field(&value, field)?;
                self.vm.validate_native_value(self.task, &selected)?;
                self.retain(&selected)?;
                self.charge(count - 1)?;
                let result =
                    self.run_machine_field_prefix(index, &signature, &value, field, &selected)?;
                if result != selected {
                    return Err("native field read result mismatch".into());
                }
                return self.set_result_inner(&result);
            }
            value = match op {
                Op::Field(field) => self.machine_selected_field(&value, *field)?,
                #[cfg(not(feature = "without-reference"))]
                Op::ContextCreate(id) => {
                    self.vm.require_vm_feature("reference")?;
                    let module = &self.vm.program.modules[target.module];
                    let descriptor = module
                        .execution
                        .contexts
                        .iter()
                        .find(|d| d.id == *id)
                        .ok_or("unknown data context")?;
                    if !matches!(descriptor.slots.as_slice(), [slot] if slot.ty == value.ty()) {
                        return Err("context initializer type mismatch".into());
                    }
                    let reference = crate::ReferenceType::Context(crate::DescriptorRef {
                        module: module.identity.clone(),
                        name: descriptor.name.clone(),
                        version: descriptor.version,
                    });
                    if !self.vm.references.turn_active() {
                        return Err("native allocation requires active turn".into());
                    }
                    if 64 > self.vm.remaining_task_storage(self.task, self.roots)? {
                        return Err("native allocation storage budget exceeded".into());
                    }
                    self.vm.validate_native_value(self.task, &value)?;
                    let mut values = Vec::new();
                    values
                        .try_reserve_exact(1)
                        .map_err(|_| "native allocation initializer allocation failed")?;
                    values.push(value);
                    self.vm
                        .admit_native_values(self.task, self.roots, &values)?;
                    self.vm
                        .allocate_reference(reference, values, self.task, self.roots)?
                }
                #[cfg(not(feature = "without-reference"))]
                Op::ContextLoad(slot) => {
                    self.vm.require_vm_feature("reference")?;
                    self.vm.validate_native_value(self.task, &value)?;
                    self.vm
                        .references
                        .native_resolve(&value, self.task.vstack.as_ref())?;
                    let bound = self
                        .task
                        .frames
                        .last()
                        .ok_or("missing native frame")?
                        .bound_context
                        .as_ref();
                    self.vm
                        .context_slot(target.module, bound, &value, *slot, false)?;
                    self.vm.references.values(&value)?[crate::limits::position(*slot)].clone()
                }
                #[cfg(not(feature = "without-optional"))]
                Op::Unwrap => match value {
                    Value::Optional(_, Some(inner)) => inner.as_ref().clone(),
                    _ => return Err("optional has no value".into()),
                },
                #[cfg(any(test, not(feature = "without-events-struct")))]
                Op::Feature(crate::features::STRUCT_INSTANCE_READ, _) => {
                    self.vm.require_vm_feature("events.struct")?;
                    self.vm.validate_native_value(self.task, &value)?;
                    // The arena checks owner, liveness and stack scope, and
                    // validates the contained reference edges before lending.
                    self.vm
                        .references
                        .native_resolve(&value, self.task.vstack.as_ref())?;
                    self.vm
                        .references
                        .struct_instance_record(&value, self.task.vstack.as_ref())?
                }
                _ => return Err("unsupported native CPU field leaf bytecode".into()),
            };
            self.vm.validate_native_value(self.task, &value)?;
            self.retain(&value)?;
        }
        #[cfg(not(feature = "without-reference"))]
        if let Some((start, slot)) = context_store {
            self.vm.require_vm_feature("reference")?;
            self.vm
                .references
                .native_resolve(&value, self.task.vstack.as_ref())?;
            let replacement = self.resolve_machine_reference_rhs(target, start, count - 2)?;
            self.charge(count - 2)?;
            self.finish_machine_context_store(index, &signature, &value, &replacement, slot)?;
            return self.charge(count - 1);
        }
        #[cfg(not(feature = "without-reference"))]
        if let Some(start) = reference_equal {
            self.vm.require_vm_feature("reference")?;
            let other = self.resolve_machine_reference_rhs(target, start, count - 2)?;
            self.charge(count - 2)?;
            // Match interpreter RefEqual semantics, including null identities
            // and rejection of live references that cannot be read here.
            self.vm.validate_native_value(self.task, &value)?;
            self.vm.validate_native_value(self.task, &other)?;
            for operand in [&value, &other] {
                if matches!(operand, Value::LiveReference(_)) {
                    self.vm.references.values(operand)?;
                }
            }
            let expected = Value::Bool(value == other);
            self.charge(count - 1)?;
            let result = self.run_staged_machine_leaf(index, &signature, &expected)?;
            if result != expected {
                return Err("native reference equality result mismatch".into());
            }
            return self.set_result_inner(&result);
        }
        self.charge(count - 1)?;
        let result = if string {
            let Value::String(text) = &value else {
                return Err("expected native string field".into());
            };
            self.run_machine_string_leaf(index, text, "")?
        } else {
            self.run_staged_machine_leaf(index, &signature, &value)?
        };
        #[cfg(not(feature = "without-reference"))]
        if context_read && result != value {
            return Err("native context read result mismatch".into());
        }
        self.set_result_inner(&result)
    }

    #[cfg(all(
        target_pointer_width = "64",
        any(
            all(target_arch = "x86_64", target_os = "linux"),
            all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
        )
    ))]
    fn prepare_machine_member_read_prefix(
        &mut self,
        index: usize,
        signature: &Signature,
        prefix: usize,
    ) -> Result<()> {
        let area = &self.vm.native_code[index];
        if machine_inline_type(&signature.args[0]) {
            NativeMachineControl::require_opcode_policy(
                &self.vm.opcode_restrictions,
                self.task.security.as_ref(),
            )?;
            let remaining = self.vm.remaining_task_storage(self.task, self.roots)?;
            let instructions =
                verify_cpu_leaf_body(area, signature, remaining, &area.bytes()[prefix..])?
                    .checked_add(1)
                    .ok_or("native instruction count overflow")?;
            let mut budget = NativeMachineBudget {
                fuel: &mut self.task.fuel,
                stack: &mut self.task.budget,
                shared: &mut self.vm.shared_fuel_remaining,
            };
            for _ in 0..instructions {
                budget.charge()?;
            }
        } else {
            let size = crate::native_abi::type_layout(&signature.args[0])?
                .layout
                .size;
            self.charge_machine_byte_leaf_with_prefix(index, size, prefix, false)?;
        }
        Ok(())
    }

    #[cfg(all(
        target_pointer_width = "64",
        any(
            all(target_arch = "x86_64", target_os = "linux"),
            all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
        )
    ))]
    #[allow(unsafe_code)]
    fn run_machine_field_prefix(
        &mut self,
        index: usize,
        signature: &Signature,
        owner: &crate::Value,
        field: u64,
        selected: &crate::Value,
    ) -> Result<crate::Value> {
        self.vm.validate_native_value(self.task, owner)?;
        let masked = !machine_inline_type(&selected.ty());
        let staged_signature = Signature {
            args: vec![owner.ty()],
            result: signature.result.clone(),
        };
        let mut remaining = self.vm.remaining_task_storage(self.task, self.roots)?;
        let mut staging = CallStorage::new(
            &staged_signature,
            std::slice::from_ref(owner),
            &mut remaining,
        )?;
        let remaining = self
            .vm
            .remaining_task_storage(self.task, self.roots)?
            .checked_sub(staging.logical_size())
            .ok_or("native field staging memory budget exceeded")?;
        let offset = staging.stage_machine_field_input(&staged_signature, field, remaining)?;
        let mut executable = pages::CodePages::seal(self.vm.native_code[index].bytes(), remaining)?;
        let (input, output) = staging.machine_leaf_areas()?;
        // SAFETY: the caller verified and charged the exact prefix and body
        // for the selected field type. The offset is bounded by the private
        // input area, handles are masked and neither base can be changed by the body.
        unsafe {
            executable.invoke_indexed_leaf(input, output, offset)?;
        }
        executable.release()?;
        if masked {
            staging.check_machine_index_transfer(offset)?;
            return Ok(selected.clone());
        }
        let mut remaining = self
            .vm
            .remaining_task_storage(self.task, self.roots)?
            .checked_sub(staging.logical_size())
            .ok_or("native field staging memory budget exceeded")?;
        let result = staging
            .decode_machine_leaf_output(signature, &mut remaining)?
            .ok_or("missing native staged result")?;
        self.vm.validate_native_value(self.task, &result)?;
        Ok(result)
    }

    #[cfg(all(
        not(feature = "without-reference"),
        target_pointer_width = "64",
        any(
            all(target_arch = "x86_64", target_os = "linux"),
            all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
        )
    ))]
    #[allow(unsafe_code)]
    fn run_machine_context_read_prefix(
        &mut self,
        index: usize,
        signature: &Signature,
        receiver: &crate::Value,
        slot: u64,
        selected: &crate::Value,
    ) -> Result<crate::Value> {
        let (_, descriptor) = self.vm.context_definition(&receiver.ty())?;
        let slots = Signature {
            args: descriptor.slots.iter().map(|s| s.ty.clone()).collect(),
            result: None,
        };
        let masked = !machine_inline_type(&selected.ty());
        let mut remaining = self.vm.remaining_task_storage(self.task, self.roots)?;
        let (mut staging, offset) = CallStorage::new_machine_context_input(
            signature,
            &slots,
            slot,
            selected,
            &mut remaining,
        )?;
        let remaining = self
            .vm
            .remaining_task_storage(self.task, self.roots)?
            .checked_sub(staging.logical_size())
            .ok_or("native context staging memory budget exceeded")?;
        let mut executable = pages::CodePages::seal(self.vm.native_code[index].bytes(), remaining)?;
        let (input, output) = staging.machine_leaf_areas()?;
        // SAFETY: the caller checked the slot's access rights and verified and
        // charged the exact prefix and body against the selected type. The
        // private input area bounds the offset; handle tokens are masked.
        unsafe {
            executable.invoke_indexed_leaf(input, output, offset)?;
        }
        executable.release()?;
        if masked {
            staging.check_machine_index_transfer(offset)?;
            return Ok(selected.clone());
        }
        let mut remaining = self
            .vm
            .remaining_task_storage(self.task, self.roots)?
            .checked_sub(staging.logical_size())
            .ok_or("native context staging memory budget exceeded")?;
        let result = staging
            .decode_machine_leaf_output(signature, &mut remaining)?
            .ok_or("missing native staged result")?;
        self.vm.validate_native_value(self.task, &result)?;
        Ok(result)
    }

    #[cfg(all(
        not(feature = "without-reference"),
        target_pointer_width = "64",
        any(
            all(target_arch = "x86_64", target_os = "linux"),
            all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
        )
    ))]
    fn machine_reference_frame_sequence(function: &crate::Function, code: &[Op]) -> bool {
        code.iter().any(|op| match op {
            Op::LoadLocal(local) => {
                crate::limits::position(*local) >= function.signature.args.len()
            }
            Op::StoreLocal(_)
            | Op::Pop
            | Op::LoadState(_)
            | Op::StoreState(_)
            | Op::ContextStore(_)
            | Op::Call(_)
            | Op::CallImport(_)
            | Op::CallIndirect
            | Op::CallContext(_)
            | Op::Jump(_)
            | Op::JumpFalse(_)
            | Op::JumpFalseBlock(..)
            | Op::LoopEnter
            | Op::LoopBack(_)
            | Op::Feature(crate::features::STRUCT_INSTANCE_WRITE, _) => true,
            _ => false,
        })
    }

    #[cfg(all(
        not(feature = "without-reference"),
        target_pointer_width = "64",
        any(
            all(target_arch = "x86_64", target_os = "linux"),
            all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
        )
    ))]
    fn machine_reference_rhs_start(module: &crate::Module, code: &[Op]) -> Option<usize> {
        Self::machine_reference_operand_start(module, code, code.len().checked_sub(2)?)
    }

    #[cfg(all(
        not(feature = "without-reference"),
        target_pointer_width = "64",
        any(
            all(target_arch = "x86_64", target_os = "linux"),
            all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
        )
    ))]
    fn machine_reference_operand_start(
        module: &crate::Module,
        code: &[Op],
        mut start: usize,
    ) -> Option<usize> {
        // A postfix operand can contain independently resolved index keys and
        // context initializers. Count its outstanding inputs without recursion.
        let mut needed = 1usize;
        while start > 0 {
            start -= 1;
            let inputs = match &code[start] {
                Op::LoadLocal(_)
                | Op::Const(_)
                | Op::FunctionRef(_)
                | Op::FunctionRefImport(_)
                | Op::VStackCreate(_) => 0,
                Op::ContextFunctionRef(_) | Op::VStackFunctionRef(_) | Op::VStackStatus => 1,
                Op::ToText | Op::ErrorNew | Op::ErrorMessage => 1,
                #[cfg(not(feature = "without-info"))]
                Op::Info(query) => query.signature().args.len(),
                Op::Feature(
                    crate::features::QUERY
                    | crate::features::VM_FEATURE_AVAILABLE
                    | crate::features::NSI_AVAILABLE,
                    _,
                ) => 0,
                Op::RangeKey | Op::RangeValue => 2,
                Op::Make(_, arity) => crate::limits::position(*arity),
                Op::Neg(_) | Op::Convert(_) => 1,
                Op::Add(_)
                | Op::Sub(_)
                | Op::Mul(_)
                | Op::Div(_)
                | Op::Rem(_)
                | Op::Lt(_)
                | Op::Le(_)
                | Op::Eq(_) => 2,
                #[cfg(not(feature = "without-bool"))]
                Op::Not => 1,
                #[cfg(not(feature = "without-bool"))]
                Op::And | Op::Or => 2,
                #[cfg(not(feature = "without-string"))]
                Op::Concat => 2,
                Op::Field(_) | Op::ContextLoad(_) => 1,
                #[cfg(any(test, not(feature = "without-events-struct")))]
                Op::Feature(id, _)
                    if matches!(
                        *id,
                        crate::features::STRUCT_INSTANCE_READ
                            | crate::features::STRUCT_INSTANCE_CREATE
                    ) =>
                {
                    1
                }
                #[cfg(not(feature = "without-optional"))]
                Op::Unwrap | Op::IsSome => 1,
                #[cfg(not(feature = "without-optional"))]
                Op::UnwrapOr => 2,
                Op::Len => 1,
                #[cfg(not(feature = "without-slice"))]
                Op::Append => 2,
                #[cfg(not(feature = "without-map"))]
                Op::RemoveKey => 2,
                #[cfg(not(feature = "without-slice"))]
                Op::Slice => 3,
                Op::Index | Op::SetField(_) | Op::RefEqual => 2,
                Op::SetIndex => 3,
                Op::ContextCreate(id) => {
                    let descriptor = module.execution.contexts.iter().find(|d| d.id == *id)?;
                    descriptor.slots.len()
                }
                _ => return None,
            };
            needed = needed.checked_sub(1)?.checked_add(inputs)?;
            if needed == 0 {
                return (start != 0).then_some(start);
            }
        }
        None
    }

    #[cfg(all(
        not(feature = "without-reference"),
        target_pointer_width = "64",
        any(
            all(target_arch = "x86_64", target_os = "linux"),
            all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
        )
    ))]
    fn machine_reference_linear_path(module: &crate::Module, code: &[Op]) -> bool {
        let [Op::LoadLocal(_), steps @ ..] = code else {
            return false;
        };
        let mut steps = steps;
        while let Some((step, rest)) = steps.split_first() {
            if let Some((extra, id)) = Self::machine_path_context_constructor(steps) {
                if !module
                    .execution
                    .contexts
                    .iter()
                    .any(|d| d.id == id && d.slots.len() == extra + 1)
                {
                    return false;
                }
                steps = &steps[extra + 1..];
                continue;
            }
            steps = rest;
            match step {
                Op::LoadLocal(_) => {
                    let Some((Op::Index, rest)) = steps.split_first() else {
                        return false;
                    };
                    steps = rest;
                }
                Op::Field(_) | Op::ContextLoad(_) => {}
                Op::ContextCreate(id)
                    if module
                        .execution
                        .contexts
                        .iter()
                        .any(|d| d.id == *id && d.slots.len() == 1) => {}
                #[cfg(not(feature = "without-optional"))]
                Op::Unwrap => {}
                #[cfg(any(test, not(feature = "without-events-struct")))]
                Op::Feature(id, _)
                    if matches!(
                        *id,
                        crate::features::STRUCT_INSTANCE_READ
                            | crate::features::STRUCT_INSTANCE_CREATE
                    ) => {}
                _ => return false,
            }
        }
        true
    }

    #[cfg(all(
        not(feature = "without-reference"),
        target_pointer_width = "64",
        any(
            all(target_arch = "x86_64", target_os = "linux"),
            all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
        )
    ))]
    fn machine_reference_postfix_type(
        &self,
        module: &crate::Module,
        code: &[Op],
        frame_locals: bool,
    ) -> Result<crate::Type> {
        self.machine_reference_postfix_types(module, code, frame_locals, false)
            .map(|(_, ty)| ty)
    }

    #[cfg(all(
        not(feature = "without-reference"),
        target_pointer_width = "64",
        any(
            all(target_arch = "x86_64", target_os = "linux"),
            all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
        )
    ))]
    fn machine_direct_callback_signature(&self, module: usize, op: &Op) -> Result<&Signature> {
        let target = match op {
            Op::Call(id) => *self.vm.program.functions[module]
                .get(id)
                .ok_or("unlinked native callback")?,
            Op::CallImport(id) => {
                let super::ImportTarget::Bytecode(target) = self.vm.program.imports[module]
                    .get(id)
                    .ok_or("unlinked native callback")?
                else {
                    return Err("native callback requires a linked guest function".into());
                };
                *target
            }
            _ => return Err("native callback position is not a synchronous call".into()),
        };
        let function = &self.vm.program.modules[target.module].functions[target.function];
        if function.asynchronous {
            return Err("native callback cannot suspend".into());
        }
        Ok(&function.signature)
    }

    #[cfg(all(
        not(feature = "without-reference"),
        target_pointer_width = "64",
        any(
            all(target_arch = "x86_64", target_os = "linux"),
            all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
        )
    ))]
    fn machine_reference_postfix_types(
        &self,
        module: &crate::Module,
        code: &[Op],
        frame_locals: bool,
        pair: bool,
    ) -> Result<(Option<crate::Type>, crate::Type)> {
        let (_, receiver, value) = self.machine_reference_postfix_flow_types(
            module,
            code,
            frame_locals,
            if pair { 2 } else { 1 },
            false,
        )?;
        Ok((receiver, value.ok_or("missing native operand")?))
    }

    #[cfg(all(
        not(feature = "without-reference"),
        target_pointer_width = "64",
        any(
            all(target_arch = "x86_64", target_os = "linux"),
            all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
        )
    ))]
    fn machine_reference_postfix_flow_types(
        &self,
        module: &crate::Module,
        code: &[Op],
        frame_locals: bool,
        operand_count: usize,
        complete: bool,
    ) -> Result<(
        Option<crate::Type>,
        Option<crate::Type>,
        Option<crate::Type>,
    )> {
        use crate::Type;
        let locals = if frame_locals {
            let frame = self.task.frames.last().ok_or("missing native frame")?;
            &module.functions[frame.target.function].locals
        } else {
            &self.signature.args
        };
        let mut stack: Vec<Type> = Vec::new();
        // Forward branches share the existing operand type rules. Keep only
        // pending join stacks, and charge their temporary storage to the
        // existing memory allowance. Verified loop boundaries have empty stacks.
        let mut joins: Vec<Option<Vec<Type>>> = Vec::new();
        let mut join_bytes = 0usize;
        let mut reachable = true;
        let mut saw_return = false;
        let type_size = std::mem::size_of::<Type>();
        let flow = frame_locals
            && code.iter().any(|op| {
                matches!(
                    op,
                    Op::Jump(_)
                        | Op::JumpFalse(_)
                        | Op::JumpFalseBlock(..)
                        | Op::LoopEnter
                        | Op::LoopBack(_)
                )
            });
        if flow {
            let count = code
                .len()
                .checked_add(1)
                .ok_or("native operand storage overflow")?;
            let bytes = count
                .checked_mul(std::mem::size_of::<Option<Vec<Type>>>())
                .ok_or("native operand storage overflow")?;
            if bytes > self.vm.remaining_task_storage(self.task, self.roots)? {
                return Err("native operand storage budget exceeded".into());
            }
            joins
                .try_reserve_exact(count)
                .map_err(|_| "native operand storage allocation failed")?;
            joins.resize_with(count, || None);
        }
        let flow_bytes = joins
            .capacity()
            .checked_mul(std::mem::size_of::<Option<Vec<Type>>>())
            .ok_or("native operand storage overflow")?;
        for pc in 0..=code.len() {
            if flow {
                if let Some(incoming) = joins[pc].take() {
                    join_bytes = incoming
                        .capacity()
                        .checked_mul(type_size)
                        .and_then(|n| join_bytes.checked_sub(n))
                        .ok_or("native operand storage overflow")?;
                    if reachable {
                        if stack != incoming {
                            return Err("inconsistent native branch stack".into());
                        }
                    } else {
                        stack = incoming;
                        reachable = true;
                    }
                }
            }
            let Some(op) = code.get(pc) else {
                break;
            };
            if !reachable {
                continue;
            }
            if complete && matches!(op, Op::Return) {
                if let Some(ty) = &self.signature.result {
                    if stack.pop().as_ref() != Some(ty) {
                        return Err("native sequence return type mismatch".into());
                    }
                }
                if !stack.is_empty() {
                    return Err("nonempty native sequence return stack".into());
                }
                saw_return = true;
                reachable = false;
                continue;
            }
            if flow {
                match op {
                    Op::LoopEnter => {
                        if !stack.is_empty() {
                            return Err("nonempty native loop entry stack".into());
                        }
                        continue;
                    }
                    Op::LoopBack(entry) => {
                        let entry = *entry as usize;
                        if entry + 1 >= pc || !matches!(code.get(entry), Some(Op::LoopEnter)) {
                            return Err("invalid native loop backedge".into());
                        }
                        if !stack.is_empty() {
                            return Err("nonempty native loop backedge stack".into());
                        }
                        // The verifier requires an empty stack at the loop header.
                        // The backedge has no fallthrough; only forward exits reach the join.
                        reachable = false;
                        continue;
                    }
                    _ => {}
                }
                let branch = match op {
                    Op::Jump(target) => Some((*target as usize, false)),
                    Op::JumpFalse(target) => Some((*target as usize, true)),
                    Op::JumpFalseBlock(target, end) => {
                        if *end as usize > code.len() {
                            return Err("invalid native branch target".into());
                        }
                        Some((*target as usize, true))
                    }
                    _ => None,
                };
                if let Some((target, conditional)) = branch {
                    if target <= pc || target > code.len() {
                        return Err("invalid native branch target".into());
                    }
                    if conditional && stack.pop() != Some(Type::Bool) {
                        return Err("native branch condition type mismatch".into());
                    }
                    if let Some(incoming) = &joins[target] {
                        if incoming != &stack {
                            return Err("inconsistent native branch stack".into());
                        }
                    } else {
                        let extra = if conditional { stack.len() } else { 0 };
                        let bytes = stack
                            .capacity()
                            .checked_add(extra)
                            .and_then(|n| n.checked_mul(type_size))
                            .and_then(|n| n.checked_add(join_bytes))
                            .and_then(|n| n.checked_add(flow_bytes))
                            .ok_or("native operand storage overflow")?;
                        if bytes > self.vm.remaining_task_storage(self.task, self.roots)? {
                            return Err("native operand storage budget exceeded".into());
                        }
                        let incoming = if conditional {
                            let mut copy = Vec::new();
                            copy.try_reserve_exact(stack.len())
                                .map_err(|_| "native operand storage allocation failed")?;
                            copy.extend_from_slice(&stack);
                            copy
                        } else {
                            std::mem::take(&mut stack)
                        };
                        join_bytes = incoming
                            .capacity()
                            .checked_mul(type_size)
                            .and_then(|n| n.checked_add(join_bytes))
                            .ok_or("native operand storage overflow")?;
                        joins[target] = Some(incoming);
                    }
                    if !conditional {
                        stack = Vec::new();
                        reachable = false;
                    }
                    continue;
                }
            }
            let ty = match op {
                Op::LoadLocal(root) => locals
                    .get(crate::limits::position(*root))
                    .ok_or("invalid native reference argument")?
                    .clone(),
                Op::LoadState(slot) if frame_locals => module
                    .states
                    .get(crate::limits::position(*slot))
                    .ok_or("state index")?
                    .initial
                    .ty(),
                Op::StoreState(slot) if frame_locals => {
                    let ty = stack.pop().ok_or("native state operand stack underflow")?;
                    let state = module
                        .states
                        .get(crate::limits::position(*slot))
                        .ok_or("state index")?;
                    if ty != state.initial.ty() {
                        return Err("native state type mismatch".into());
                    }
                    continue;
                }
                Op::StoreLocal(local) if frame_locals => {
                    let ty = stack.pop().ok_or("native local operand stack underflow")?;
                    if locals.get(crate::limits::position(*local)) != Some(&ty) {
                        return Err("native local type mismatch".into());
                    }
                    continue;
                }
                Op::Pop if frame_locals => {
                    stack.pop().ok_or("native operand stack underflow")?;
                    continue;
                }
                Op::Const(value) => {
                    value.validate_literal()?;
                    value.ty()
                }
                Op::Add(ty)
                | Op::Sub(ty)
                | Op::Mul(ty)
                | Op::Div(ty)
                | Op::Rem(ty)
                | Op::Lt(ty)
                | Op::Le(ty) => {
                    if !crate::data_ops::numeric(ty)
                        || stack.pop().as_ref() != Some(ty)
                        || stack.pop().as_ref() != Some(ty)
                    {
                        return Err("native numeric operand type mismatch".into());
                    }
                    if matches!(op, Op::Lt(_) | Op::Le(_)) {
                        Type::Bool
                    } else {
                        ty.clone()
                    }
                }
                Op::Eq(ty) => {
                    if ty.contains_reference() {
                        return Err("reference identity requires RefEqual".into());
                    }
                    if stack.pop().as_ref() != Some(ty) || stack.pop().as_ref() != Some(ty) {
                        return Err("equality operand type mismatch".into());
                    }
                    Type::Bool
                }
                #[cfg(not(feature = "without-bool"))]
                Op::Not | Op::And | Op::Or => {
                    if stack.pop() != Some(Type::Bool)
                        || (!matches!(op, Op::Not) && stack.pop() != Some(Type::Bool))
                    {
                        return Err("expected native boolean operand".into());
                    }
                    Type::Bool
                }
                Op::Neg(ty) => {
                    if !matches!(ty, Type::Int | Type::Float64 | Type::Float(_))
                        || stack.pop().as_ref() != Some(ty)
                    {
                        return Err("native negation operand type mismatch".into());
                    }
                    ty.clone()
                }
                Op::Convert(ty) => {
                    let from = stack.pop().ok_or("missing native conversion operand")?;
                    if !crate::data_ops::can_convert(&from, ty) {
                        return Err("invalid numeric conversion".into());
                    }
                    ty.clone()
                }
                #[cfg(not(feature = "without-string"))]
                Op::Concat => {
                    if stack.pop() != Some(Type::String) || stack.pop() != Some(Type::String) {
                        return Err("expected native string operands".into());
                    }
                    Type::String
                }
                #[cfg(not(feature = "without-string"))]
                Op::ToText => {
                    if !stack.pop().ok_or("missing native text operand")?.scalar() {
                        return Err("text conversion requires scalar".into());
                    }
                    Type::String
                }
                Op::Make(_, arity) => {
                    let count = crate::limits::position(*arity);
                    if stack.len() < count {
                        return Err("native aggregate initializer stack underflow".into());
                    }
                    if count == 0 {
                        // The constructor type checker pushes a result even for an empty aggregate.
                        if stack
                            .capacity()
                            .max(
                                stack
                                    .len()
                                    .checked_add(1)
                                    .ok_or("native operand storage overflow")?,
                            )
                            .checked_mul(std::mem::size_of::<Type>())
                            .ok_or("native operand storage overflow")?
                            > self.vm.remaining_task_storage(self.task, self.roots)?
                        {
                            return Err("native operand storage budget exceeded".into());
                        }
                        stack
                            .try_reserve_exact(1)
                            .map_err(|_| "native operand storage allocation failed")?;
                    }
                    if !crate::data_ops::check(op, &mut stack)? {
                        return Err("unsupported native aggregate constructor".into());
                    }
                    stack.pop().ok_or("missing native aggregate type")?
                }
                Op::Len
                | Op::Append
                | Op::RemoveKey
                | Op::Slice
                | Op::RangeKey
                | Op::RangeValue
                | Op::ErrorNew
                | Op::ErrorMessage => {
                    if !crate::data_ops::check(op, &mut stack)? {
                        return Err("unsupported native collection operand".into());
                    }
                    stack.pop().ok_or("missing native collection result")?
                }
                Op::SetField(_) | Op::SetIndex => {
                    if !crate::data_ops::check(op, &mut stack)? {
                        return Err("unsupported native aggregate replacement".into());
                    }
                    stack.pop().ok_or("missing native aggregate type")?
                }
                Op::RefEqual => {
                    let right = stack.pop().ok_or("missing native reference operand")?;
                    let left = stack.pop().ok_or("missing native reference operand")?;
                    if !matches!(&left, Type::Reference(_)) || left != right {
                        return Err("reference equality requires matching reference types".into());
                    }
                    Type::Bool
                }
                #[cfg(not(feature = "without-optional"))]
                Op::IsSome | Op::UnwrapOr => {
                    if !crate::data_ops::check(op, &mut stack)? {
                        return Err("unsupported native optional operand".into());
                    }
                    stack.pop().ok_or("missing native optional result")?
                }
                Op::Index => {
                    let key = stack.pop().ok_or("missing native index key")?;
                    match stack.pop().ok_or("missing native index collection")? {
                        Type::Array(_, element) | Type::Slice(element) if key == Type::Int => {
                            element.as_ref().clone()
                        }
                        Type::Map(key_ty, element) if key_ty.as_ref() == &key => {
                            Type::Optional(element)
                        }
                        _ => {
                            return Err("unsupported native CPU indexed field leaf signature".into())
                        }
                    }
                }
                Op::Field(field) => stack
                    .pop()
                    .ok_or("missing native field owner")?
                    .field(*field)?,
                Op::FunctionRef(id)
                | Op::FunctionRefImport(id)
                | Op::ContextFunctionRef(id)
                | Op::VStackFunctionRef(id) => {
                    use crate::ReferenceType;
                    // The linked program has already verified the capture and
                    // visibility rules. Derive the type from linked declarations,
                    // whose descriptor identities may now be module-qualified.
                    let frame = self.task.frames.last().ok_or("missing native frame")?;
                    let (asynchronous, mut signature, receiver) = match op {
                        Op::FunctionRef(_) => {
                            let function = module
                                .functions
                                .iter()
                                .find(|f| f.id == *id)
                                .ok_or("unknown execution function")?;
                            let receiver = if module.execution.contains_member(*id) {
                                Some(
                                    frame
                                        .bound_context
                                        .as_ref()
                                        .ok_or("unbound execution member reference")?
                                        .ty(),
                                )
                            } else {
                                None
                            };
                            (function.asynchronous, function.signature.clone(), receiver)
                        }
                        Op::FunctionRefImport(_) => {
                            let import = module
                                .imports
                                .iter()
                                .find(|i| i.id == *id)
                                .ok_or("unknown function reference import")?;
                            if import.symbol_version.is_none()
                                || crate::stdlib::reserved_path(&import.alias)
                            {
                                return Err(
                                    "function reference requires versioned guest import".into()
                                );
                            }
                            (import.asynchronous, import.signature.clone(), None)
                        }
                        Op::ContextFunctionRef(_) | Op::VStackFunctionRef(_) => {
                            let receiver = stack.pop().ok_or("missing native callable receiver")?;
                            let owner = if matches!(op, Op::ContextFunctionRef(_)) {
                                let (owner, descriptor) = self.vm.context_definition(&receiver)?;
                                if !descriptor.members.iter().any(|member| member.target == *id) {
                                    return Err("unknown context member".into());
                                }
                                owner
                            } else {
                                let (owner, descriptor) = self.vm.stack_definition(&receiver)?;
                                if !descriptor.members.iter().any(|member| member.target == *id) {
                                    return Err("unknown virtual stack member".into());
                                }
                                owner
                            };
                            let function = self.vm.program.modules[owner]
                                .functions
                                .iter()
                                .find(|f| f.id == *id)
                                .ok_or("unknown execution function")?;
                            (
                                function.asynchronous,
                                function.signature.clone(),
                                Some(receiver),
                            )
                        }
                        _ => unreachable!(),
                    };
                    if let Some(receiver @ Type::Reference(ReferenceType::Context(_))) =
                        receiver.as_ref()
                    {
                        if signature.args.first() != Some(receiver) {
                            return Err("invalid callable receiver".into());
                        }
                        signature.args.remove(0);
                    }
                    Type::Reference(ReferenceType::Callable {
                        asynchronous,
                        signature: std::sync::Arc::new(signature),
                    })
                }
                Op::Call(_) | Op::CallImport(_) if frame_locals => {
                    let frame = self.task.frames.last().ok_or("missing native frame")?;
                    let signature =
                        self.machine_direct_callback_signature(frame.target.module, op)?;
                    let base = stack
                        .len()
                        .checked_sub(signature.args.len())
                        .ok_or("native callback operand stack underflow")?;
                    if &stack[base..] != signature.args.as_slice() {
                        return Err("native callback argument type mismatch".into());
                    }
                    stack.truncate(base);
                    match &signature.result {
                        Some(ty) => ty.clone(),
                        None => continue,
                    }
                }
                Op::CallIndirect | Op::CallContext(_) if frame_locals => {
                    // Match the verifier's unique receiver and exact argument suffix.
                    let mut candidates = stack.iter().enumerate().filter_map(|(i, ty)| {
                        let (asynchronous, args, result) = match op {
                            Op::CallIndirect => {
                                let Type::Reference(crate::ReferenceType::Callable {
                                    asynchronous,
                                    signature,
                                }) = ty
                                else {
                                    return None;
                                };
                                (
                                    *asynchronous,
                                    signature.args.as_slice(),
                                    signature.result.as_ref(),
                                )
                            }
                            Op::CallContext(id) => {
                                let (owner, descriptor) = self.vm.context_definition(ty).ok()?;
                                if !descriptor.members.iter().any(|member| member.target == *id) {
                                    return None;
                                }
                                let callee = self.vm.program.functions[owner].get(id)?;
                                let f = &self.vm.program.modules[owner].functions[callee.function];
                                (
                                    f.asynchronous,
                                    f.signature.args.get(1..)?,
                                    f.signature.result.as_ref(),
                                )
                            }
                            _ => unreachable!(),
                        };
                        (&stack[i + 1..] == args).then(|| (i, asynchronous, result.cloned()))
                    });
                    let (i, asynchronous, result) =
                        candidates.next().ok_or("execution call operand mismatch")?;
                    if candidates.next().is_some() {
                        return Err("ambiguous execution receiver".into());
                    }
                    if asynchronous {
                        return Err("native callback cannot suspend".into());
                    }
                    stack.truncate(i);
                    match result {
                        Some(ty) => ty,
                        None => continue,
                    }
                }
                Op::ContextLoad(slot) => {
                    let receiver = stack.pop().ok_or("missing native context receiver")?;
                    let (_, descriptor) = self.vm.context_definition(&receiver)?;
                    descriptor
                        .slots
                        .get(crate::limits::position(*slot))
                        .ok_or("context slot index")?
                        .ty
                        .clone()
                }
                Op::ContextStore(slot) if frame_locals => {
                    let value = stack.pop().ok_or("missing native context replacement")?;
                    let receiver = stack.pop().ok_or("missing native context receiver")?;
                    let (_, descriptor) = self.vm.context_definition(&receiver)?;
                    if descriptor
                        .slots
                        .get(crate::limits::position(*slot))
                        .map(|s| &s.ty)
                        != Some(&value)
                    {
                        return Err("context slot type mismatch".into());
                    }
                    continue;
                }
                #[cfg(not(feature = "without-info"))]
                Op::Info(query) => {
                    let signature = query.signature();
                    let base = stack
                        .len()
                        .checked_sub(signature.args.len())
                        .ok_or("Info operand stack underflow")?;
                    if &stack[base..] != signature.args.as_slice() {
                        return Err("Info operand type mismatch".into());
                    }
                    stack.truncate(base);
                    signature.result.ok_or("missing Info result")?
                }
                Op::Feature(crate::features::QUERY, operands) => {
                    crate::features::query_target(operands)?;
                    Type::Bool
                }
                Op::Feature(crate::features::VM_FEATURE_AVAILABLE, operands) => {
                    crate::features::capability_query(operands)?;
                    Type::Bool
                }
                Op::Feature(crate::features::NSI_AVAILABLE, operands) => {
                    let contract = crate::binary::decode_nsi_contract(operands)?;
                    crate::contracts::Registry::default().register_nsi_function(contract)?;
                    Type::Bool
                }
                Op::VStackCreate(id) => {
                    let descriptor = module
                        .execution
                        .vstacks
                        .iter()
                        .find(|d| d.id == *id)
                        .ok_or("unknown virtual stack")?;
                    Type::Reference(crate::ReferenceType::VStack(crate::DescriptorRef {
                        module: module.identity.clone(),
                        name: descriptor.name.clone(),
                        version: descriptor.version,
                    }))
                }
                Op::VStackStatus => {
                    let receiver = stack.pop().ok_or("missing native virtual stack receiver")?;
                    self.vm.stack_entry(&receiver)?;
                    Type::Int
                }
                Op::ContextCreate(id) => {
                    let descriptor = module
                        .execution
                        .contexts
                        .iter()
                        .find(|d| d.id == *id)
                        .ok_or("unknown data context")?;
                    let base = stack
                        .len()
                        .checked_sub(descriptor.slots.len())
                        .ok_or("context initializer stack underflow")?;
                    if !descriptor
                        .slots
                        .iter()
                        .zip(&stack[base..])
                        .all(|(slot, ty)| &slot.ty == ty)
                    {
                        return Err("context initializer type mismatch".into());
                    }
                    stack.truncate(base);
                    Type::Reference(crate::ReferenceType::Context(crate::DescriptorRef {
                        module: module.identity.clone(),
                        name: descriptor.name.clone(),
                        version: descriptor.version,
                    }))
                }
                #[cfg(not(feature = "without-optional"))]
                Op::Unwrap => match stack.pop().ok_or("missing native optional")? {
                    Type::Optional(element) => element.as_ref().clone(),
                    _ => return Err("expected optional".into()),
                },
                #[cfg(any(test, not(feature = "without-events-struct")))]
                Op::Feature(crate::features::STRUCT_INSTANCE_WRITE, operands) if frame_locals => {
                    use crate::{
                        features::{instance_operands, STRUCT_INSTANCE_WRITE},
                        ReferenceType,
                    };
                    let value = stack.pop().ok_or("missing native struct instance record")?;
                    let receiver = stack
                        .pop()
                        .ok_or("missing native struct instance receiver")?;
                    let (owner, _, _) = instance_operands(STRUCT_INSTANCE_WRITE, operands)?;
                    let record = &module
                        .execution
                        .struct_events
                        .get(owner)
                        .ok_or("unknown struct instance owner")?
                        .owner;
                    if &value != record
                        || receiver
                            != Type::Reference(ReferenceType::StructInstance(std::sync::Arc::new(
                                record.clone(),
                            )))
                    {
                        return Err("native struct instance owner mismatch".into());
                    }
                    continue;
                }
                #[cfg(any(test, not(feature = "without-events-struct")))]
                Op::Feature(id, operands)
                    if matches!(
                        *id,
                        crate::features::STRUCT_INSTANCE_READ
                            | crate::features::STRUCT_INSTANCE_CREATE
                    ) =>
                {
                    use crate::{
                        features::{instance_operands, STRUCT_INSTANCE_READ},
                        ReferenceType,
                    };
                    let ty = stack
                        .pop()
                        .ok_or("missing native struct instance operand")?;
                    let (owner, _, _) = instance_operands(*id, operands)?;
                    let record = &module
                        .execution
                        .struct_events
                        .get(owner)
                        .ok_or("unknown struct instance owner")?
                        .owner;
                    let receiver = Type::Reference(ReferenceType::StructInstance(
                        std::sync::Arc::new(record.clone()),
                    ));
                    if *id == STRUCT_INSTANCE_READ && ty == receiver {
                        record.clone()
                    } else if *id != STRUCT_INSTANCE_READ && &ty == record {
                        receiver
                    } else {
                        return Err("native struct instance owner mismatch".into());
                    }
                }
                _ => return Err("unsupported native CPU reference operand".into()),
            };
            if stack
                .capacity()
                .max(
                    stack
                        .len()
                        .checked_add(1)
                        .ok_or("native operand storage overflow")?,
                )
                .checked_mul(type_size)
                .and_then(|n| n.checked_add(join_bytes))
                .and_then(|n| n.checked_add(flow_bytes))
                .ok_or("native operand storage overflow")?
                > self.vm.remaining_task_storage(self.task, self.roots)?
            {
                return Err("native operand storage budget exceeded".into());
            }
            stack
                .try_reserve_exact(1)
                .map_err(|_| "native operand storage allocation failed")?;
            stack.push(ty);
        }
        if complete {
            if reachable || !saw_return {
                return Err("native sequence does not complete a return".into());
            }
            return Ok((None, None, self.signature.result.clone()));
        }
        if !reachable || stack.len() != operand_count {
            return Err("unsupported native CPU reference operand".into());
        }
        let ty = stack.pop().ok_or("missing native operand")?;
        let second = stack.pop();
        Ok((stack.pop(), second, Some(ty)))
    }

    #[cfg(all(
        not(feature = "without-reference"),
        target_pointer_width = "64",
        any(
            all(target_arch = "x86_64", target_os = "linux"),
            all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
        )
    ))]
    fn resolve_machine_reference_postfix(
        &mut self,
        target: Target,
        start: usize,
        end: usize,
        frame_locals: bool,
    ) -> Result<crate::Value> {
        self.resolve_machine_reference_postfix_operands(target, start, end, frame_locals, false)
            .map(|(_, value)| value)
    }

    #[cfg(all(
        not(feature = "without-reference"),
        target_pointer_width = "64",
        any(
            all(target_arch = "x86_64", target_os = "linux"),
            all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
        )
    ))]
    fn resolve_machine_reference_postfix_operands(
        &mut self,
        target: Target,
        start: usize,
        end: usize,
        frame_locals: bool,
        pair: bool,
    ) -> Result<(Option<crate::Value>, crate::Value)> {
        let (_, receiver, value) = self.resolve_machine_reference_postfix_flow(
            target,
            start,
            end,
            frame_locals,
            if pair { 2 } else { 1 },
            false,
        )?;
        Ok((receiver, value.ok_or("missing native operand")?))
    }

    #[cfg(all(
        not(feature = "without-reference"),
        target_pointer_width = "64",
        any(
            all(target_arch = "x86_64", target_os = "linux"),
            all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
        )
    ))]
    fn resolve_machine_reference_postfix_flow(
        &mut self,
        target: Target,
        start: usize,
        end: usize,
        frame_locals: bool,
        operand_count: usize,
        complete: bool,
    ) -> Result<(
        Option<crate::Value>,
        Option<crate::Value>,
        Option<crate::Value>,
    )> {
        use crate::Value;
        // Temporary operands use the existing task stack, so they participate
        // in task, virtual-stack and shared memory admission and GC rooting.
        // Restore the entry stack on both success and failure.
        let base = self.task.stack.len();
        let pop = |stack: &mut Vec<Value>| -> Result<Value> {
            if stack.len() <= base {
                return Err("native operand stack underflow".into());
            }
            stack.pop().ok_or("native operand stack underflow".into())
        };
        let result = (|| -> Result<(Option<Value>, Option<Value>, Option<Value>)> {
            let mut next_pc = start;
            while next_pc < end {
                let pc = next_pc;
                next_pc = pc + 1;
                if complete
                    && matches!(
                        self.vm.program.modules[target.module].functions[target.function].code[pc],
                        Op::Return
                    )
                {
                    let value = if let Some(ty) = &self.signature.result {
                        let value = pop(&mut self.task.stack)?;
                        if &value.ty() != ty {
                            return Err("native sequence return type mismatch".into());
                        }
                        Some(value)
                    } else {
                        None
                    };
                    if self.task.stack.len() != base {
                        return Err("nonempty native sequence return stack".into());
                    }
                    if let Some(value) = &value {
                        self.retain(value)?;
                    }
                    self.charge(pc)?;
                    return Ok((None, None, value));
                }
                if frame_locals {
                    match &self.vm.program.modules[target.module].functions[target.function].code
                        [pc]
                    {
                        Op::LoopEnter => {
                            if self.task.stack.len() != base {
                                return Err("nonempty native loop entry stack".into());
                            }
                            self.charge(pc)?;
                            continue;
                        }
                        Op::LoopBack(entry) => {
                            let entry = *entry as usize;
                            if entry < start
                                || entry + 1 >= pc
                                || !matches!(
                                    self.vm.program.modules[target.module].functions
                                        [target.function]
                                        .code
                                        .get(entry),
                                    Some(Op::LoopEnter)
                                )
                            {
                                return Err("invalid native loop backedge".into());
                            }
                            if self.task.stack.len() != base {
                                return Err("nonempty native loop backedge stack".into());
                            }
                            self.charge(pc)?;
                            next_pc = entry + 1;
                            continue;
                        }
                        Op::Jump(destination) => {
                            let destination = *destination as usize;
                            if destination <= pc || destination > end {
                                return Err("invalid native branch target".into());
                            }
                            self.charge(pc)?;
                            next_pc = destination;
                            continue;
                        }
                        Op::JumpFalse(destination) | Op::JumpFalseBlock(destination, _) => {
                            let destination = *destination as usize;
                            if destination <= pc || destination > end {
                                return Err("invalid native branch target".into());
                            }
                            let Value::Bool(condition) = pop(&mut self.task.stack)? else {
                                return Err("native branch condition type mismatch".into());
                            };
                            self.charge_with_branch(pc, Some(!condition))?;
                            if !condition {
                                next_pc = destination;
                            }
                            continue;
                        }
                        _ => {}
                    }
                }
                // The existing callback gate charges its own bytecode position.
                let callback = frame_locals
                    && matches!(
                        self.vm.program.modules[target.module].functions[target.function]
                            .code
                            .get(pc),
                        Some(
                            Op::CallIndirect | Op::CallContext(_) | Op::Call(_) | Op::CallImport(_)
                        )
                    );
                if !callback {
                    self.charge(pc)?;
                }
                let op =
                    &self.vm.program.modules[target.module].functions[target.function].code[pc];
                let value = match op {
                    Op::LoadLocal(root) if frame_locals => {
                        self.local(crate::limits::position(*root))?
                    }
                    Op::LoadLocal(root) => self.argument(crate::limits::position(*root))?,
                    Op::LoadState(slot) if frame_locals => {
                        let frame = self.task.frames.last().ok_or("missing native frame")?;
                        let value =
                            self.vm
                                .read_state(target.module, frame.scope.as_ref(), *slot)?;
                        let state = self.vm.program.modules[target.module]
                            .states
                            .get(crate::limits::position(*slot))
                            .ok_or("state index")?;
                        if value.ty() != state.initial.ty() {
                            return Err("native state type mismatch".into());
                        }
                        value
                    }
                    Op::StoreState(slot) if frame_locals => {
                        let slot = *slot;
                        let value = pop(&mut self.task.stack)?;
                        let state = self.vm.program.modules[target.module]
                            .states
                            .get(crate::limits::position(slot))
                            .ok_or("state index")?;
                        if value.ty() != state.initial.ty() {
                            return Err("native state type mismatch".into());
                        }
                        self.vm.validate_native_value(self.task, &value)?;
                        self.vm.admit_native_values(
                            self.task,
                            self.roots,
                            std::slice::from_ref(&value),
                        )?;
                        let frame = self.task.frames.last().ok_or("missing native frame")?;
                        self.vm
                            .write_state(target.module, frame.scope.as_ref(), slot, value)?;
                        continue;
                    }
                    Op::StoreLocal(local) if frame_locals => {
                        let local = crate::limits::position(*local);
                        let value = pop(&mut self.task.stack)?;
                        self.set_local(local, &value)?;
                        continue;
                    }
                    Op::Pop if frame_locals => {
                        pop(&mut self.task.stack)?;
                        continue;
                    }
                    Op::Const(value) => {
                        value.validate_literal()?;
                        value.clone()
                    }
                    Op::Add(_)
                    | Op::Sub(_)
                    | Op::Mul(_)
                    | Op::Div(_)
                    | Op::Rem(_)
                    | Op::Lt(_)
                    | Op::Le(_) => {
                        let right = pop(&mut self.task.stack)?;
                        let left = pop(&mut self.task.stack)?;
                        crate::data_ops::numeric_binary(op, left, right)?
                    }
                    Op::Eq(ty) => {
                        if ty.contains_reference() {
                            return Err("reference identity requires RefEqual".into());
                        }
                        let right = pop(&mut self.task.stack)?;
                        let left = pop(&mut self.task.stack)?;
                        if &left.ty() != ty || &right.ty() != ty {
                            return Err("equality operand type mismatch".into());
                        }
                        Value::Bool(left == right)
                    }
                    #[cfg(not(feature = "without-bool"))]
                    Op::Not | Op::And | Op::Or => {
                        self.vm.require_vm_feature("bool")?;
                        let Value::Bool(right) = pop(&mut self.task.stack)? else {
                            return Err("expected native boolean operand".into());
                        };
                        if matches!(op, Op::Not) {
                            Value::Bool(!right)
                        } else {
                            let Value::Bool(left) = pop(&mut self.task.stack)? else {
                                return Err("expected native boolean operand".into());
                            };
                            Value::Bool(if matches!(op, Op::And) {
                                left && right
                            } else {
                                left || right
                            })
                        }
                    }
                    Op::Neg(ty) => {
                        let value = pop(&mut self.task.stack)?;
                        if &value.ty() != ty {
                            return Err("negation operand type mismatch".into());
                        }
                        crate::data_ops::negate(value)?
                    }
                    Op::Convert(ty) => crate::data_ops::convert(pop(&mut self.task.stack)?, ty)?,
                    #[cfg(not(feature = "without-string"))]
                    Op::Concat => {
                        self.vm.require_vm_feature("string")?;
                        let first = self
                            .task
                            .stack
                            .len()
                            .checked_sub(2)
                            .filter(|first| *first >= base)
                            .ok_or("native string operand stack underflow")?;
                        let [Value::String(left), Value::String(right)] = &self.task.stack[first..]
                        else {
                            return Err("expected native string operands".into());
                        };
                        let size = left
                            .len()
                            .checked_add(right.len())
                            .ok_or("string size overflow")?;
                        let bytes = size
                            .checked_add(64)
                            .ok_or("native string storage overflow")?;
                        if bytes > self.vm.remaining_task_storage(self.task, self.roots)? {
                            return Err("native string storage budget exceeded".into());
                        }
                        let mut text = String::new();
                        text.try_reserve_exact(size)
                            .map_err(|_| "native string allocation failed")?;
                        text.push_str(left);
                        text.push_str(right);
                        self.task.stack.truncate(first);
                        Value::String(text.into())
                    }
                    #[cfg(not(feature = "without-string"))]
                    Op::ToText => {
                        self.vm.require_vm_feature("string")?;
                        let value = pop(&mut self.task.stack)?;
                        if !value.ty().scalar() {
                            return Err("text conversion requires scalar".into());
                        }
                        value.to_text()
                    }
                    Op::RangeKey | Op::RangeValue | Op::ErrorNew | Op::ErrorMessage => {
                        let range = matches!(op, Op::RangeKey | Op::RangeValue);
                        let count = if range { 2 } else { 1 };
                        if self.task.stack.len().checked_sub(base).unwrap_or(0) < count {
                            return Err("native operand stack underflow".into());
                        }
                        if range {
                            self.vm.require_vm_feature("loop.range")?;
                        } else {
                            self.vm.require_vm_feature("error")?;
                            self.vm.require_vm_feature("string")?;
                        }
                        let mut remaining =
                            self.vm.remaining_task_storage(self.task, self.roots)?;
                        if !crate::data_ops::execute_with_storage_budget(
                            op,
                            &mut self.task.stack,
                            &mut remaining,
                        )? {
                            return Err("unsupported native range or error operand".into());
                        }
                        pop(&mut self.task.stack)?
                    }
                    Op::Make(_, arity) => {
                        let count = crate::limits::position(*arity);
                        let first = self
                            .task
                            .stack
                            .len()
                            .checked_sub(count)
                            .filter(|first| *first >= base)
                            .ok_or("native aggregate initializer stack underflow")?;
                        // Use the existing allocation-leaf admission and aggregate
                        // constructor, without exposing any reference handles to CPU code.
                        let mut remaining =
                            self.vm.remaining_task_storage(self.task, self.roots)?;
                        let bytes = super::value_size(self.task.stack[first..].iter())
                            .checked_add(64)
                            .ok_or("native allocation size overflow")?;
                        if bytes > remaining {
                            return Err("native allocation storage budget exceeded".into());
                        }
                        let mut values = Vec::new();
                        values
                            .try_reserve_exact(count)
                            .map_err(|_| "native allocation initializer allocation failed")?;
                        values.extend(self.task.stack.drain(first..));
                        self.vm
                            .admit_native_values(self.task, self.roots, &values)?;
                        if !crate::data_ops::execute_with_storage_budget(
                            op,
                            &mut values,
                            &mut remaining,
                        )? {
                            return Err("unsupported native aggregate constructor".into());
                        }
                        values.pop().ok_or("missing native allocation result")?
                    }
                    Op::Len | Op::Append | Op::RemoveKey | Op::Slice => {
                        let count = match op {
                            Op::Len => 1,
                            Op::Slice => 3,
                            _ => 2,
                        };
                        let first = self
                            .task
                            .stack
                            .len()
                            .checked_sub(count)
                            .filter(|first| *first >= base)
                            .ok_or("native collection operand stack underflow")?;
                        let operands = &self.task.stack[first..];
                        let mut remaining =
                            self.vm.remaining_task_storage(self.task, self.roots)?;
                        // Admit the new immutable collection while its original
                        // operands are still rooted, before copying any elements.
                        let bytes = match (op, operands) {
                            (Op::Len, [_]) => 0,
                            #[cfg(not(feature = "without-slice"))]
                            (
                                Op::Append,
                                [collection @ Value::Sequence(crate::Type::Slice(_), _), value],
                            ) => collection
                                .logical_size()
                                .checked_add(value.logical_size())
                                .ok_or("native collection size overflow")?,
                            #[cfg(not(feature = "without-map"))]
                            (Op::RemoveKey, [Value::Map(_, items), key]) => {
                                let mut bytes = 64usize;
                                for (existing, value) in
                                    items.iter().filter(|(existing, _)| existing != key)
                                {
                                    bytes = bytes
                                        .checked_add(existing.logical_size())
                                        .and_then(|n| n.checked_add(value.logical_size()))
                                        .ok_or("native collection size overflow")?;
                                }
                                bytes
                            }
                            #[cfg(not(feature = "without-slice"))]
                            (
                                Op::Slice,
                                [Value::Sequence(_, items), Value::Int(start), Value::Int(end)],
                            ) => {
                                let start =
                                    usize::try_from(*start).map_err(|_| "index out of range")?;
                                let end =
                                    usize::try_from(*end).map_err(|_| "index out of range")?;
                                let selected = items.get(start..end).ok_or("slice bounds")?;
                                super::value_size(selected.iter())
                                    .checked_add(64)
                                    .ok_or("native collection size overflow")?
                            }
                            _ => return Err("unsupported native collection operand".into()),
                        };
                        if bytes > remaining {
                            return Err("native collection storage budget exceeded".into());
                        }
                        if !crate::data_ops::execute_with_storage_budget(
                            op,
                            &mut self.task.stack,
                            &mut remaining,
                        )? {
                            return Err("unsupported native collection operand".into());
                        }
                        pop(&mut self.task.stack)?
                    }
                    Op::SetField(_) | Op::SetIndex => {
                        let count = if matches!(op, Op::SetIndex) { 3 } else { 2 };
                        let first = self
                            .task
                            .stack
                            .len()
                            .checked_sub(count)
                            .filter(|first| *first >= base)
                            .ok_or("native aggregate replacement stack underflow")?;
                        let mut remaining =
                            self.vm.remaining_task_storage(self.task, self.roots)?;
                        if matches!(op, Op::SetIndex) {
                            // As in the index-write leaf, admit the new collection
                            // while its original operands are still rooted.
                            let collection = &self.task.stack[first];
                            let key = &self.task.stack[first + 1];
                            let slots = match collection {
                                #[cfg(any(
                                    not(feature = "without-array"),
                                    not(feature = "without-slice")
                                ))]
                                Value::Sequence(_, items) => {
                                    collection.index(key)?;
                                    items.len()
                                }
                                #[cfg(not(feature = "without-map"))]
                                Value::Map(_, items) => items
                                    .len()
                                    .checked_add(usize::from(
                                        !items.iter().any(|(existing, _)| existing == key),
                                    ))
                                    .and_then(|count| count.checked_mul(2))
                                    .ok_or("native collection size overflow")?,
                                _ => return Err("not indexable".into()),
                            };
                            let bytes = slots
                                .checked_add(1)
                                .and_then(|count| count.checked_mul(64))
                                .ok_or("native collection size overflow")?;
                            if bytes > remaining {
                                return Err("native collection storage budget exceeded".into());
                            }
                        }
                        if !crate::data_ops::execute_with_storage_budget(
                            op,
                            &mut self.task.stack,
                            &mut remaining,
                        )? {
                            return Err("unsupported native aggregate replacement".into());
                        }
                        pop(&mut self.task.stack)?
                    }
                    Op::RefEqual => {
                        self.vm.require_vm_feature("reference")?;
                        let right = pop(&mut self.task.stack)?;
                        let left = pop(&mut self.task.stack)?;
                        if !matches!(left.ty(), crate::Type::Reference(_))
                            || left.ty() != right.ty()
                        {
                            return Err(
                                "reference equality requires matching reference types".into()
                            );
                        }
                        for operand in [&left, &right] {
                            self.vm.validate_native_value(self.task, operand)?;
                            if matches!(operand, Value::LiveReference(_)) {
                                self.vm.references.values(operand)?;
                            }
                        }
                        Value::Bool(left == right)
                    }
                    #[cfg(not(feature = "without-optional"))]
                    Op::IsSome | Op::UnwrapOr => {
                        let count = if matches!(op, Op::UnwrapOr) { 2 } else { 1 };
                        if self
                            .task
                            .stack
                            .len()
                            .checked_sub(base)
                            .is_none_or(|len| len < count)
                        {
                            return Err("native optional operand stack underflow".into());
                        }
                        let mut remaining =
                            self.vm.remaining_task_storage(self.task, self.roots)?;
                        if !crate::data_ops::execute_with_storage_budget(
                            op,
                            &mut self.task.stack,
                            &mut remaining,
                        )? {
                            return Err("unsupported native optional operand".into());
                        }
                        pop(&mut self.task.stack)?
                    }
                    Op::Index => {
                        let key = pop(&mut self.task.stack)?;
                        pop(&mut self.task.stack)?.index(&key)?
                    }
                    Op::Field(field) => {
                        let owner = pop(&mut self.task.stack)?;
                        self.machine_selected_field(&owner, *field)?
                    }
                    Op::FunctionRef(id)
                    | Op::FunctionRefImport(id)
                    | Op::ContextFunctionRef(id)
                    | Op::VStackFunctionRef(id) => {
                        use crate::{ReferenceType, Type};
                        self.vm.require_vm_feature("reference")?;
                        let id = *id;
                        let frame = self.task.frames.last().ok_or("missing native frame")?;
                        let (callee, receiver) = match op {
                            Op::FunctionRef(_) => {
                                let callee = self.vm.program.functions[target.module]
                                    .get(&id)
                                    .copied()
                                    .ok_or("unlinked function reference")?;
                                let module = &self.vm.program.modules[target.module];
                                if module.functions[callee.function].owner.is_some() {
                                    return Err(
                                        "component function reference is not supported".into()
                                    );
                                }
                                if module.execution.contains_member(id) {
                                    let receiver = frame
                                        .bound_context
                                        .clone()
                                        .ok_or("unbound execution member reference")?;
                                    let callee = self.vm.execution_member(
                                        target.module,
                                        frame.bound_context.as_ref(),
                                        &receiver,
                                        id,
                                    )?;
                                    (callee, Some(receiver))
                                } else {
                                    (callee, None)
                                }
                            }
                            Op::FunctionRefImport(_) => {
                                let import = self.vm.program.modules[target.module]
                                    .imports
                                    .iter()
                                    .find(|i| i.id == id)
                                    .ok_or("unknown function reference import")?;
                                if import.symbol_version.is_none()
                                    || crate::stdlib::reserved_path(&import.alias)
                                {
                                    return Err(
                                        "function reference requires versioned guest import".into(),
                                    );
                                }
                                let super::ImportTarget::Bytecode(callee) = self.vm.program.imports
                                    [target.module]
                                    .get(&id)
                                    .ok_or("unlinked function reference import")?
                                else {
                                    return Err(
                                        "function reference requires versioned guest import".into(),
                                    );
                                };
                                (*callee, None)
                            }
                            Op::ContextFunctionRef(_) => {
                                let receiver = pop(&mut self.task.stack)?;
                                let callee = self.vm.context_member(
                                    target.module,
                                    frame.bound_context.as_ref(),
                                    &receiver,
                                    id,
                                )?;
                                (callee, Some(receiver))
                            }
                            Op::VStackFunctionRef(_) => {
                                let receiver = pop(&mut self.task.stack)?;
                                if !matches!(
                                    receiver.ty(),
                                    Type::Reference(ReferenceType::VStack(_))
                                ) {
                                    return Err("expected virtual stack reference".into());
                                }
                                let callee = self.vm.execution_member(
                                    target.module,
                                    frame.bound_context.as_ref(),
                                    &receiver,
                                    id,
                                )?;
                                (callee, Some(receiver))
                            }
                            _ => unreachable!(),
                        };
                        if let Some(value) = &receiver {
                            self.vm.validate_native_value(self.task, value)?;
                            self.vm
                                .references
                                .native_resolve(value, self.task.vstack.as_ref())?;
                        }
                        if !self.vm.references.turn_active() {
                            return Err("native allocation requires active turn".into());
                        }
                        // The callable and its captured receiver remain VM-owned.
                        // Never expose a callable address to the CPU leaf.
                        self.vm
                            .make_callable(callee, receiver, self.task, self.roots)?
                    }
                    Op::Call(_) | Op::CallImport(_) if frame_locals => {
                        let signature =
                            self.machine_direct_callback_signature(target.module, op)?;
                        let i = self
                            .task
                            .stack
                            .len()
                            .checked_sub(signature.args.len())
                            .filter(|i| *i >= base)
                            .ok_or("native callback operand stack underflow")?;
                        if !self.task.stack[i..]
                            .iter()
                            .zip(&signature.args)
                            .all(|(value, ty)| value.ty() == *ty)
                        {
                            return Err("native callback argument type mismatch".into());
                        }
                        // Preserve the live argument suffix and earlier operands
                        // across the existing VM callback, just as for indirect calls.
                        self.vm.admit_native_values(
                            self.task,
                            self.roots,
                            &self.task.stack[i..],
                        )?;
                        let mut args = Vec::new();
                        args.try_reserve_exact(self.task.stack.len() - i)
                            .map_err(|_| "native callback argument allocation failed")?;
                        args.extend_from_slice(&self.task.stack[i..]);
                        let result = self.call_inner(pc, &args)?;
                        self.task.stack.truncate(i);
                        match result {
                            Some(value) => value,
                            None => continue,
                        }
                    }
                    Op::CallIndirect | Op::CallContext(_) if frame_locals => {
                        use crate::{ReferenceType, Type};
                        let mut candidates =
                            self.task.stack[base..]
                                .iter()
                                .enumerate()
                                .filter_map(|(i, value)| {
                                    let i = base + i;
                                    let matches_args = |args: &[Type]| {
                                        self.task.stack[i + 1..].len() == args.len()
                                            && self.task.stack[i + 1..]
                                                .iter()
                                                .zip(args)
                                                .all(|(value, ty)| value.ty() == *ty)
                                    };
                                    match op {
                                        Op::CallIndirect => {
                                            let Type::Reference(ReferenceType::Callable {
                                                signature,
                                                ..
                                            }) = value.ty()
                                            else {
                                                return None;
                                            };
                                            matches_args(&signature.args).then_some(i)
                                        }
                                        Op::CallContext(id) => {
                                            let (owner, descriptor) =
                                                self.vm.context_definition(&value.ty()).ok()?;
                                            if !descriptor
                                                .members
                                                .iter()
                                                .any(|member| member.target == *id)
                                            {
                                                return None;
                                            }
                                            let callee =
                                                self.vm.program.functions[owner].get(id)?;
                                            let f = &self.vm.program.modules[owner].functions
                                                [callee.function];
                                            matches_args(f.signature.args.get(1..)?).then_some(i)
                                        }
                                        _ => unreachable!(),
                                    }
                                });
                        let i = candidates.next().ok_or("execution call operand mismatch")?;
                        if candidates.next().is_some() {
                            return Err("ambiguous execution receiver".into());
                        }
                        // Keep the receiver and arguments rooted on the task stack
                        // across the nested callback. Admit the temporary copies.
                        self.vm.admit_native_values(
                            self.task,
                            self.roots,
                            &self.task.stack[i..],
                        )?;
                        let receiver = self.task.stack[i].clone();
                        let mut args = Vec::new();
                        args.try_reserve_exact(self.task.stack.len() - i - 1)
                            .map_err(|_| "native callback argument allocation failed")?;
                        args.extend_from_slice(&self.task.stack[i + 1..]);
                        let result = self.call_indirect_inner(pc, &receiver, &args)?;
                        self.task.stack.truncate(i);
                        match result {
                            Some(value) => value,
                            None => continue,
                        }
                    }
                    Op::ContextLoad(slot) => {
                        let receiver = pop(&mut self.task.stack)?;
                        self.vm.require_vm_feature("reference")?;
                        self.vm.validate_native_value(self.task, &receiver)?;
                        self.vm
                            .references
                            .native_resolve(&receiver, self.task.vstack.as_ref())?;
                        let bound = self
                            .task
                            .frames
                            .last()
                            .ok_or("missing native frame")?
                            .bound_context
                            .as_ref();
                        self.vm
                            .context_slot(target.module, bound, &receiver, *slot, false)?;
                        self.vm.references.values(&receiver)?[crate::limits::position(*slot)]
                            .clone()
                    }
                    Op::ContextStore(slot) if frame_locals => {
                        let slot = *slot;
                        let value = pop(&mut self.task.stack)?;
                        let receiver = pop(&mut self.task.stack)?;
                        self.vm.require_vm_feature("reference")?;
                        self.vm.validate_native_value(self.task, &receiver)?;
                        self.vm.validate_native_value(self.task, &value)?;
                        self.vm
                            .references
                            .native_resolve(&receiver, self.task.vstack.as_ref())?;
                        let bound = self
                            .task
                            .frames
                            .last()
                            .ok_or("missing native frame")?
                            .bound_context
                            .as_ref();
                        if self
                            .vm
                            .context_slot(target.module, bound, &receiver, slot, true)?
                            .ty
                            != value.ty()
                        {
                            return Err("context slot type mismatch".into());
                        }
                        self.retain(&receiver)?;
                        self.publish_machine_context_slot(&receiver, slot, value)?;
                        continue;
                    }
                    #[cfg(not(feature = "without-info"))]
                    Op::Info(query) => {
                        self.vm.require_vm_feature("info")?;
                        self.vm.require_vm_feature(query.policy())?;
                        let disabled = &self.vm.program.modules[target.module]
                            .execution
                            .disabled_features;
                        crate::features::require_compiler_feature(disabled, "info")?;
                        crate::features::require_compiler_feature(disabled, query.policy())?;
                        let signature = query.signature();
                        for ty in signature.args.iter().chain(signature.result.iter()) {
                            self.vm.check_vm_type(&self.vm.disabled_features, ty)?;
                        }
                        let first = self
                            .task
                            .stack
                            .len()
                            .checked_sub(signature.args.len())
                            .filter(|first| *first >= base)
                            .ok_or("Info operand stack underflow")?;
                        if !self.task.stack[first..]
                            .iter()
                            .zip(&signature.args)
                            .all(|(value, ty)| &value.ty() == ty)
                        {
                            return Err("Info operand type mismatch".into());
                        }
                        let bytes = signature
                            .args
                            .len()
                            .checked_mul(std::mem::size_of::<Value>())
                            .ok_or("native operand storage overflow")?;
                        if bytes > self.vm.remaining_task_storage(self.task, self.roots)? {
                            return Err("native operand storage budget exceeded".into());
                        }
                        let mut args = Vec::new();
                        args.try_reserve_exact(signature.args.len())
                            .map_err(|_| "native operand storage allocation failed")?;
                        args.extend(self.task.stack.drain(first..));
                        self.vm
                            .info_value(target.module, *query, &args, self.task, self.roots)?
                    }
                    Op::Feature(crate::features::QUERY, operands) => Value::Bool(
                        crate::features::available(crate::features::query_target(operands)?),
                    ),
                    Op::Feature(crate::features::VM_FEATURE_AVAILABLE, operands) => {
                        let query = crate::features::capability_query(operands)?;
                        Value::Bool(self.vm.named_feature_available(
                            target.module,
                            self.task.security.as_ref(),
                            query,
                        )?)
                    }
                    Op::Feature(crate::features::NSI_AVAILABLE, operands) => {
                        use crate::{features::*, RestrictionTarget};
                        let contract = crate::binary::decode_nsi_contract(operands)?;
                        let selector =
                            RestrictionTarget::Opcode(if contract.asynchronous { 80 } else { 79 });
                        let local = self
                            .task
                            .security
                            .as_ref()
                            .map(|security| security.mode(selector))
                            .transpose()?
                            .flatten();
                        let permitted = self
                            .vm
                            .opcode_restrictions
                            .mode(selector)
                            .max(local)
                            .is_none();
                        let disabled = &self.vm.program.modules[target.module]
                            .execution
                            .disabled_features;
                        let feature_allowed = self.vm.require_vm_feature("nsi").is_ok()
                            && require_compiler_feature(disabled, "nsi").is_ok()
                            && (!contract.asynchronous
                                || (self.vm.require_vm_feature("async").is_ok()
                                    && self.vm.require_vm_feature("await").is_ok()
                                    && require_compiler_feature(disabled, "async").is_ok()
                                    && require_compiler_feature(disabled, "await").is_ok()))
                            && contract
                                .signature
                                .args
                                .iter()
                                .chain(contract.signature.result.iter())
                                .all(|ty| {
                                    require_resolved_profile_type(disabled, ty).is_ok()
                                        && self
                                            .vm
                                            .check_vm_type(&self.vm.disabled_features, ty)
                                            .is_ok()
                                });
                        Value::Bool(
                            feature_allowed
                                && permitted
                                && self.vm.nsi_provider_available(&contract)
                                && self
                                    .vm
                                    .program
                                    .resolve_nsi_function(target.module, &contract)
                                    .is_ok(),
                        )
                    }
                    Op::VStackCreate(id) => {
                        self.vm.require_vm_feature("reference")?;
                        if !self.vm.references.turn_active() {
                            return Err("native allocation requires active turn".into());
                        }
                        let module = &self.vm.program.modules[target.module];
                        let descriptor = module
                            .execution
                            .vstacks
                            .iter()
                            .find(|d| d.id == *id)
                            .ok_or("unknown virtual stack")?;
                        let reference = crate::ReferenceType::VStack(crate::DescriptorRef {
                            module: module.identity.clone(),
                            name: descriptor.name.clone(),
                            version: descriptor.version,
                        });
                        self.vm
                            .allocate_reference(reference, vec![], self.task, self.roots)?
                    }
                    Op::VStackStatus => {
                        self.vm.require_vm_feature("reference")?;
                        let receiver = pop(&mut self.task.stack)?;
                        self.vm.validate_native_value(self.task, &receiver)?;
                        self.vm.stack_entry(&receiver.ty())?;
                        Value::Int(self.vm.references.stack_status(&receiver)?)
                    }
                    Op::ContextCreate(id) => {
                        self.vm.require_vm_feature("reference")?;
                        if !self.vm.references.turn_active() {
                            return Err("native allocation requires active turn".into());
                        }
                        let module = &self.vm.program.modules[target.module];
                        let descriptor = module
                            .execution
                            .contexts
                            .iter()
                            .find(|d| d.id == *id)
                            .ok_or("unknown data context")?;
                        let count = descriptor.slots.len();
                        let first = self
                            .task
                            .stack
                            .len()
                            .checked_sub(count)
                            .filter(|first| *first >= base)
                            .ok_or("context initializer stack underflow")?;
                        if !descriptor
                            .slots
                            .iter()
                            .zip(&self.task.stack[first..])
                            .all(|(slot, value)| slot.ty == value.ty())
                        {
                            return Err("context initializer type mismatch".into());
                        }
                        let reference = crate::ReferenceType::Context(crate::DescriptorRef {
                            module: module.identity.clone(),
                            name: descriptor.name.clone(),
                            version: descriptor.version,
                        });
                        let slots = count
                            .checked_mul(64)
                            .ok_or("native allocation size overflow")?;
                        if slots > self.vm.remaining_task_storage(self.task, self.roots)? {
                            return Err("native allocation storage budget exceeded".into());
                        }
                        let mut values = Vec::new();
                        values
                            .try_reserve_exact(count)
                            .map_err(|_| "native allocation initializer allocation failed")?;
                        values.extend(self.task.stack.drain(first..));
                        self.vm
                            .admit_native_values(self.task, self.roots, &values)?;
                        self.vm
                            .allocate_reference(reference, values, self.task, self.roots)?
                    }
                    #[cfg(not(feature = "without-optional"))]
                    Op::Unwrap => match pop(&mut self.task.stack)? {
                        Value::Optional(_, Some(inner)) => inner.as_ref().clone(),
                        _ => return Err("optional has no value".into()),
                    },
                    #[cfg(any(test, not(feature = "without-events-struct")))]
                    Op::Feature(crate::features::STRUCT_INSTANCE_WRITE, operands)
                        if frame_locals =>
                    {
                        use crate::{
                            features::{instance_operands, STRUCT_INSTANCE_WRITE},
                            ReferenceType, Type,
                        };
                        let (owner, _, _) = instance_operands(STRUCT_INSTANCE_WRITE, operands)?;
                        let record_ty = &self.vm.program.modules[target.module]
                            .execution
                            .struct_events
                            .get(owner)
                            .ok_or("unknown struct instance owner")?
                            .owner;
                        let record = pop(&mut self.task.stack)?;
                        let receiver = pop(&mut self.task.stack)?;
                        if &record.ty() != record_ty
                            || receiver.ty()
                                != Type::Reference(ReferenceType::StructInstance(
                                    std::sync::Arc::new(record_ty.clone()),
                                ))
                        {
                            return Err("native struct instance owner mismatch".into());
                        }
                        self.vm.require_vm_feature("events.struct")?;
                        self.vm.validate_native_value(self.task, &receiver)?;
                        self.vm.validate_native_value(self.task, &record)?;
                        self.vm
                            .references
                            .native_resolve(&receiver, self.task.vstack.as_ref())?;
                        self.retain(&receiver)?;
                        self.vm.admit_native_values(
                            self.task,
                            self.roots,
                            std::slice::from_ref(&record),
                        )?;
                        self.vm.publish_native_struct_record(
                            self.task, self.roots, &receiver, record,
                        )?;
                        continue;
                    }
                    #[cfg(any(test, not(feature = "without-events-struct")))]
                    Op::Feature(crate::features::STRUCT_INSTANCE_CREATE, _) => {
                        let record = pop(&mut self.task.stack)?;
                        self.allocate_struct_instance(record)?
                    }
                    #[cfg(any(test, not(feature = "without-events-struct")))]
                    Op::Feature(crate::features::STRUCT_INSTANCE_READ, _) => {
                        let receiver = pop(&mut self.task.stack)?;
                        self.vm.require_vm_feature("events.struct")?;
                        self.vm.validate_native_value(self.task, &receiver)?;
                        self.vm
                            .references
                            .native_resolve(&receiver, self.task.vstack.as_ref())?;
                        self.vm
                            .references
                            .struct_instance_record(&receiver, self.task.vstack.as_ref())?
                    }
                    _ => return Err("unsupported native CPU reference operand".into()),
                };
                self.vm.validate_native_value(self.task, &value)?;
                self.vm
                    .admit_native_values(self.task, self.roots, std::slice::from_ref(&value))?;
                self.task
                    .stack
                    .try_reserve_exact(1)
                    .map_err(|_| "native operand storage allocation failed")?;
                self.task.stack.push(value);
            }
            if complete {
                return Err("native sequence does not complete a return".into());
            }
            if self.task.stack.len().checked_sub(base) != Some(operand_count) {
                return Err("unsupported native CPU reference operand".into());
            }
            let value = pop(&mut self.task.stack)?;
            self.retain(&value)?;
            let second = if operand_count >= 2 {
                let second = pop(&mut self.task.stack)?;
                self.retain(&second)?;
                Some(second)
            } else {
                None
            };
            let first = if operand_count == 3 {
                let first = pop(&mut self.task.stack)?;
                self.retain(&first)?;
                Some(first)
            } else {
                None
            };
            Ok((first, second, Some(value)))
        })();
        self.task.stack.truncate(base);
        result
    }

    #[cfg(all(
        not(feature = "without-reference"),
        target_pointer_width = "64",
        any(
            all(target_arch = "x86_64", target_os = "linux"),
            all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
        )
    ))]
    fn machine_reference_rhs_type(
        &self,
        module: &crate::Module,
        code: &[Op],
    ) -> Result<crate::Type> {
        use crate::Type;
        if !Self::machine_reference_linear_path(module, code) {
            return self.machine_reference_postfix_type(module, code, false);
        }
        let [Op::LoadLocal(root), steps @ ..] = code else {
            return Err("unsupported native CPU reference operand".into());
        };
        let mut ty = self
            .signature
            .args
            .get(crate::limits::position(*root))
            .ok_or("invalid native reference argument")?
            .clone();
        let mut steps = steps;
        while let Some((step, rest)) = steps.split_first() {
            let constructor =
                Self::machine_path_context_constructor(steps).or_else(|| match step {
                    Op::ContextCreate(id) => Some((0, *id)),
                    _ => None,
                });
            if let Some((extra, id)) = constructor {
                let descriptor = module
                    .execution
                    .contexts
                    .iter()
                    .find(|d| d.id == id)
                    .ok_or("unknown data context")?;
                if descriptor.slots.len() != extra + 1 || descriptor.slots[0].ty != ty {
                    return Err("context initializer type mismatch".into());
                }
                for (op, slot) in steps[..extra].iter().zip(&descriptor.slots[1..]) {
                    let Op::LoadLocal(argument) = op else {
                        return Err("invalid native context initializer".into());
                    };
                    if self.signature.args.get(crate::limits::position(*argument)) != Some(&slot.ty)
                    {
                        return Err("context initializer type mismatch".into());
                    }
                }
                ty = Type::Reference(crate::ReferenceType::Context(crate::DescriptorRef {
                    module: module.identity.clone(),
                    name: descriptor.name.clone(),
                    version: descriptor.version,
                }));
                steps = &steps[extra + 1..];
                continue;
            }
            steps = rest;
            ty = match step {
                Op::LoadLocal(key) => {
                    let key = self
                        .signature
                        .args
                        .get(crate::limits::position(*key))
                        .ok_or("invalid native index argument")?;
                    let Some((Op::Index, rest)) = steps.split_first() else {
                        return Err("unsupported native CPU reference operand".into());
                    };
                    steps = rest;
                    match ty {
                        Type::Array(_, element) | Type::Slice(element) if key == &Type::Int => {
                            element.as_ref().clone()
                        }
                        Type::Map(key_ty, element) if key_ty.as_ref() == key => {
                            Type::Optional(element)
                        }
                        _ => {
                            return Err("unsupported native CPU indexed field leaf signature".into())
                        }
                    }
                }
                Op::Field(field) => ty.field(*field)?,
                Op::ContextLoad(slot) => {
                    let (_, descriptor) = self.vm.context_definition(&ty)?;
                    descriptor
                        .slots
                        .get(crate::limits::position(*slot))
                        .ok_or("context slot index")?
                        .ty
                        .clone()
                }
                #[cfg(not(feature = "without-optional"))]
                Op::Unwrap => match ty {
                    Type::Optional(element) => element.as_ref().clone(),
                    _ => return Err("expected optional".into()),
                },
                #[cfg(any(test, not(feature = "without-events-struct")))]
                Op::Feature(id, operands)
                    if matches!(
                        *id,
                        crate::features::STRUCT_INSTANCE_READ
                            | crate::features::STRUCT_INSTANCE_CREATE
                    ) =>
                {
                    use crate::{
                        features::{instance_operands, STRUCT_INSTANCE_READ},
                        ReferenceType,
                    };
                    let (owner, _, _) = instance_operands(*id, operands)?;
                    let record = &module
                        .execution
                        .struct_events
                        .get(owner)
                        .ok_or("unknown struct instance owner")?
                        .owner;
                    let receiver = Type::Reference(ReferenceType::StructInstance(
                        std::sync::Arc::new(record.clone()),
                    ));
                    if *id == STRUCT_INSTANCE_READ && ty == receiver {
                        record.clone()
                    } else if *id != STRUCT_INSTANCE_READ && &ty == record {
                        receiver
                    } else {
                        return Err("native struct instance owner mismatch".into());
                    }
                }
                _ => return Err("unsupported native CPU reference operand".into()),
            };
        }
        Ok(ty)
    }

    #[cfg(all(
        not(feature = "without-reference"),
        target_pointer_width = "64",
        any(
            all(target_arch = "x86_64", target_os = "linux"),
            all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
        )
    ))]
    fn resolve_machine_reference_rhs(
        &mut self,
        target: Target,
        mut pc: usize,
        end: usize,
    ) -> Result<crate::Value> {
        use crate::Value;
        let module = &self.vm.program.modules[target.module];
        if !Self::machine_reference_linear_path(
            module,
            &module.functions[target.function].code[pc..end],
        ) {
            return self.resolve_machine_reference_postfix(target, pc, end, false);
        }
        self.charge(pc)?;
        let Op::LoadLocal(root) =
            &self.vm.program.modules[target.module].functions[target.function].code[pc]
        else {
            return Err("unsupported native CPU reference operand".into());
        };
        let mut value = self.argument(crate::limits::position(*root))?;
        pc += 1;
        while pc < end {
            let steps =
                &self.vm.program.modules[target.module].functions[target.function].code[pc..end];
            let constructor =
                Self::machine_path_context_constructor(steps).or_else(|| match steps.first() {
                    Some(Op::ContextCreate(id)) => Some((0, *id)),
                    _ => None,
                });
            if let Some((extra, id)) = constructor {
                value = self.allocate_machine_path_context(target, id, pc, extra, value)?;
                pc += extra + 1;
                self.vm.validate_native_value(self.task, &value)?;
                self.retain(&value)?;
                continue;
            }
            self.charge(pc)?;
            let op = &self.vm.program.modules[target.module].functions[target.function].code[pc];
            pc += 1;
            #[cfg(any(test, not(feature = "without-events-struct")))]
            if matches!(op, Op::Feature(crate::features::STRUCT_INSTANCE_CREATE, _)) {
                value = self.allocate_struct_instance(value)?;
                continue;
            }
            value = match op {
                Op::LoadLocal(key) => {
                    let key = self.argument(crate::limits::position(*key))?;
                    // The complete RHS was checked before executing either operand.
                    self.charge(pc)?;
                    pc += 1;
                    value.index(&key)?
                }
                Op::Field(field) => self.machine_selected_field(&value, *field)?,
                Op::ContextLoad(slot) => {
                    self.vm.require_vm_feature("reference")?;
                    self.vm.validate_native_value(self.task, &value)?;
                    self.vm
                        .references
                        .native_resolve(&value, self.task.vstack.as_ref())?;
                    let bound = self
                        .task
                        .frames
                        .last()
                        .ok_or("missing native frame")?
                        .bound_context
                        .as_ref();
                    self.vm
                        .context_slot(target.module, bound, &value, *slot, false)?;
                    self.vm.references.values(&value)?[crate::limits::position(*slot)].clone()
                }
                #[cfg(not(feature = "without-optional"))]
                Op::Unwrap => match value {
                    Value::Optional(_, Some(inner)) => inner.as_ref().clone(),
                    _ => return Err("optional has no value".into()),
                },
                #[cfg(any(test, not(feature = "without-events-struct")))]
                Op::Feature(crate::features::STRUCT_INSTANCE_READ, _) => {
                    self.vm.require_vm_feature("events.struct")?;
                    self.vm.validate_native_value(self.task, &value)?;
                    self.vm
                        .references
                        .native_resolve(&value, self.task.vstack.as_ref())?;
                    self.vm
                        .references
                        .struct_instance_record(&value, self.task.vstack.as_ref())?
                }
                _ => return Err("unsupported native CPU reference operand".into()),
            };
            self.vm.validate_native_value(self.task, &value)?;
            self.retain(&value)?;
        }
        Ok(value)
    }

    #[cfg(all(
        not(feature = "without-reference"),
        target_pointer_width = "64",
        any(
            all(target_arch = "x86_64", target_os = "linux"),
            all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
        )
    ))]
    fn machine_path_context_constructor(steps: &[Op]) -> Option<(usize, crate::Id)> {
        // The first initializer is the resolved path value. Any additional
        // initializers must be argument loads immediately before ContextCreate.
        let extra = steps
            .iter()
            .take_while(|op| matches!(op, Op::LoadLocal(_)))
            .count();
        match steps.get(extra) {
            Some(Op::ContextCreate(id)) if extra != 0 => Some((extra, *id)),
            _ => None,
        }
    }

    #[cfg(all(
        not(feature = "without-reference"),
        target_pointer_width = "64",
        any(
            all(target_arch = "x86_64", target_os = "linux"),
            all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
        )
    ))]
    fn allocate_machine_path_context(
        &mut self,
        target: Target,
        id: crate::Id,
        pc: usize,
        extra: usize,
        first: crate::Value,
    ) -> Result<crate::Value> {
        self.vm.require_vm_feature("reference")?;
        if !self.vm.references.turn_active() {
            return Err("native allocation requires active turn".into());
        }
        let count = extra
            .checked_add(1)
            .ok_or("native allocation size overflow")?;
        let slots = count
            .checked_mul(64)
            .ok_or("native allocation size overflow")?;
        if slots > self.vm.remaining_task_storage(self.task, self.roots)? {
            return Err("native allocation storage budget exceeded".into());
        }
        self.vm.validate_native_value(self.task, &first)?;
        let mut values = Vec::new();
        values
            .try_reserve_exact(count)
            .map_err(|_| "native allocation initializer allocation failed")?;
        values.push(first);
        for position in pc..pc + extra {
            self.charge(position)?;
            let Op::LoadLocal(argument) =
                &self.vm.program.modules[target.module].functions[target.function].code[position]
            else {
                return Err("invalid native context initializer".into());
            };
            values.push(self.argument(crate::limits::position(*argument))?);
            if slots > self.vm.remaining_task_storage(self.task, self.roots)? {
                return Err("native allocation storage budget exceeded".into());
            }
        }
        self.charge(pc + extra)?;
        let module = &self.vm.program.modules[target.module];
        let descriptor = module
            .execution
            .contexts
            .iter()
            .find(|d| d.id == id)
            .ok_or("unknown data context")?;
        if descriptor.slots.len() != values.len()
            || !descriptor
                .slots
                .iter()
                .zip(&values)
                .all(|(slot, value)| slot.ty == value.ty())
        {
            return Err("context initializer type mismatch".into());
        }
        let reference = crate::ReferenceType::Context(crate::DescriptorRef {
            module: module.identity.clone(),
            name: descriptor.name.clone(),
            version: descriptor.version,
        });
        self.vm
            .admit_native_values(self.task, self.roots, &values)?;
        self.vm
            .allocate_reference(reference, values, self.task, self.roots)
    }

    #[cfg(all(
        target_pointer_width = "64",
        any(
            all(target_arch = "x86_64", target_os = "linux"),
            all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
        )
    ))]
    fn execute_machine_allocation_leaf_inner(&mut self) -> Result<()> {
        use crate::Value;
        let frame = self.task.frames.last().ok_or("missing native frame")?;
        let module = &self.vm.program.modules[frame.target.module];
        let function = &module.functions[frame.target.function];
        let [loads @ .., constructor, Op::Return] = function.code.as_slice() else {
            return Err("unsupported native CPU allocation leaf bytecode".into());
        };
        if loads.len() != self.signature.args.len()
            || !loads.iter().enumerate().all(
                |(index, op)| matches!(op, Op::LoadLocal(local) if crate::limits::position(*local) == index),
            )
        {
            #[cfg(not(feature = "without-reference"))]
            {
                // The constructor result can itself be the complete postfix
                // expression. Type-check it before any allocation or CPU entry.
                let target = frame.target;
                let end = function.code.len() - 1;
                let ty =
                    self.machine_reference_postfix_type(module, &function.code[..end], false)?;
                if self.signature.result.as_ref() != Some(&ty) {
                    return Err("unsupported native CPU allocation leaf signature".into());
                }
                let signature = Signature {
                    args: vec![ty.clone()],
                    result: Some(ty),
                };
                let index = self.prepare_staged_machine_leaf(&signature)?;
                let value = self.resolve_machine_reference_postfix(target, 0, end, false)?;
                self.charge(end)?;
                let result = self.run_staged_machine_leaf(index, &signature, &value)?;
                if result != value {
                    return Err("native allocation result mismatch".into());
                }
                return self.set_result_inner(&result);
            }
            #[cfg(feature = "without-reference")]
            return Err("unsupported native CPU allocation leaf operands".into());
        }
        let count = loads.len();
        let constructor: Op = constructor.clone();
        let slots = count
            .checked_mul(64)
            .ok_or("native allocation size overflow")?;
        if slots > self.vm.remaining_task_storage(self.task, self.roots)? {
            return Err("native allocation storage budget exceeded".into());
        }
        let ty = match &constructor {
            Op::Make(ty, arity) if crate::limits::position(*arity) == count => {
                let mut types = self.signature.args.clone();
                if !crate::data_ops::check(&constructor, &mut types)?
                    || types.as_slice() != std::slice::from_ref(ty)
                {
                    return Err("native allocation operand type mismatch".into());
                }
                ty.clone()
            }
            #[cfg(not(feature = "without-reference"))]
            Op::ContextCreate(id) => {
                let descriptor = module
                    .execution
                    .contexts
                    .iter()
                    .find(|d| d.id == *id)
                    .ok_or("unknown data context")?;
                if descriptor.slots.len() != count
                    || !descriptor
                        .slots
                        .iter()
                        .zip(&self.signature.args)
                        .all(|(slot, ty)| &slot.ty == ty)
                {
                    return Err("context initializer type mismatch".into());
                }
                crate::Type::Reference(crate::ReferenceType::Context(crate::DescriptorRef {
                    module: module.identity.clone(),
                    name: descriptor.name.clone(),
                    version: descriptor.version,
                }))
            }
            _ => return Err("unsupported native CPU allocation leaf bytecode".into()),
        };
        if self.signature.result.as_ref() != Some(&ty) {
            return Err("unsupported native CPU allocation leaf signature".into());
        }
        let signature = Signature {
            args: vec![ty.clone()],
            result: Some(ty.clone()),
        };
        let index = self.prepare_staged_machine_leaf(&signature)?;
        // The temporary initializer vector and its values coexist with the
        // original rooted arguments. Use the existing logical value charge.
        if slots > self.vm.remaining_task_storage(self.task, self.roots)? {
            return Err("native allocation storage budget exceeded".into());
        }
        let mut values = Vec::<Value>::new();
        values
            .try_reserve_exact(count)
            .map_err(|_| "native allocation initializer allocation failed")?;
        for pc in 0..count {
            self.charge(pc)?;
            values.push(self.argument(pc)?);
        }
        self.vm
            .admit_native_values(self.task, self.roots, &values)?;
        self.charge(count)?;
        let value = match constructor {
            Op::Make(..) => {
                // Non-record aggregate constructors allocate immutable value
                // slots. Reserve the existing logical value costs before
                // construction, while the initializers remain rooted.
                let mut remaining = self.vm.remaining_task_storage(self.task, self.roots)?;
                let bytes = super::value_size(values.iter())
                    .checked_add(64)
                    .ok_or("native allocation size overflow")?;
                if bytes > remaining {
                    return Err("native allocation storage budget exceeded".into());
                }
                if !crate::data_ops::execute_with_storage_budget(
                    &constructor,
                    &mut values,
                    &mut remaining,
                )? {
                    return Err("unsupported native CPU allocation leaf bytecode".into());
                }
                values.pop().ok_or("missing native allocation result")?
            }
            #[cfg(not(feature = "without-reference"))]
            Op::ContextCreate(_) => {
                self.vm.require_vm_feature("reference")?;
                let crate::Type::Reference(reference) = ty else {
                    return Err("expected native context reference".into());
                };
                if !self.vm.references.turn_active() {
                    return Err("native allocation requires active turn".into());
                }
                self.vm
                    .allocate_reference(reference, values, self.task, self.roots)?
            }
            _ => return Err("unsupported native CPU allocation leaf bytecode".into()),
        };
        self.vm.validate_native_value(self.task, &value)?;
        self.retain(&value)?;
        self.charge(count + 1)?;
        let result = self.run_staged_machine_leaf(index, &signature, &value)?;
        if result != value {
            return Err("native allocation result mismatch".into());
        }
        self.set_result_inner(&result)
    }

    #[cfg(all(
        not(feature = "without-reference"),
        target_pointer_width = "64",
        any(
            all(target_arch = "x86_64", target_os = "linux"),
            all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
        )
    ))]
    fn execute_machine_context_store_leaf_inner(&mut self, slot: u64) -> Result<()> {
        use crate::Type;
        let frame = self.task.frames.last().ok_or("missing native frame")?;
        let target = frame.target;
        let [receiver_ty, value_ty] = self.signature.args.as_slice() else {
            return Err("unsupported native CPU context store signature".into());
        };
        let (_, descriptor) = self.vm.context_definition(receiver_ty)?;
        if self.signature.result.is_some()
            || descriptor
                .slots
                .get(crate::limits::position(slot))
                .map(|s| &s.ty)
                != Some(value_ty)
        {
            return Err("unsupported native CPU context store signature".into());
        }
        let signature = Signature {
            args: vec![value_ty.clone()],
            result: Some(value_ty.clone()),
        };
        let string = value_ty == &Type::String;
        let index = self
            .vm
            .native_code_index(target)
            .ok_or("missing native code storage")?;
        let area = &self.vm.native_code[index];
        let prefix = machine_index_output_prefix(area.machine_target.architecture, area.bytes());
        let index = if string || prefix != 0 {
            index
        } else {
            self.prepare_staged_machine_leaf(&signature)?
        };
        self.vm.require_vm_feature("reference")?;
        self.charge(0)?;
        let receiver = self.argument(0)?;
        self.charge(1)?;
        let value = self.argument(1)?;
        self.charge(2)?;
        self.finish_machine_context_store(index, &signature, &receiver, &value, slot)?;
        self.charge(3)
    }

    #[cfg(all(
        not(feature = "without-reference"),
        target_pointer_width = "64",
        any(
            all(target_arch = "x86_64", target_os = "linux"),
            all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
        )
    ))]
    fn finish_machine_context_store(
        &mut self,
        index: usize,
        signature: &Signature,
        receiver: &crate::Value,
        value: &crate::Value,
        slot: u64,
    ) -> Result<()> {
        use crate::{Type, Value};
        let frame = self.task.frames.last().ok_or("missing native frame")?;
        self.vm.context_slot(
            frame.target.module,
            frame.bound_context.as_ref(),
            receiver,
            slot,
            true,
        )?;
        let area = &self.vm.native_code[index];
        let prefix = machine_index_output_prefix(area.machine_target.architecture, area.bytes());
        let replacement = if prefix != 0 {
            self.vm
                .references
                .native_resolve(receiver, self.task.vstack.as_ref())?;
            let (_, descriptor) = self.vm.context_definition(&receiver.ty())?;
            // Context slots have their own ordered descriptor, not a nominal struct type.
            let slots = Signature {
                args: descriptor.slots.iter().map(|s| s.ty.clone()).collect(),
                result: None,
            };
            self.run_machine_member_write_prefix(
                index,
                prefix,
                signature,
                value,
                |staging, remaining| {
                    staging.stage_machine_context_output(signature, &slots, slot, remaining)
                },
            )?
        } else if signature.args[0] == Type::String {
            let Value::String(text) = value else {
                return Err("expected native context string".into());
            };
            self.run_machine_string_leaf(index, text, "")?
        } else {
            self.run_staged_machine_leaf(index, signature, value)?
        };
        self.vm.validate_native_value(self.task, &replacement)?;
        if replacement.ty() != signature.args[0] {
            return Err("context slot type mismatch".into());
        }
        if &replacement != value {
            return Err("native context store result mismatch".into());
        }
        self.publish_machine_context_slot(receiver, slot, replacement)
    }

    #[cfg(all(
        not(feature = "without-reference"),
        target_pointer_width = "64",
        any(
            all(target_arch = "x86_64", target_os = "linux"),
            all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
        )
    ))]
    fn publish_machine_context_slot(
        &mut self,
        receiver: &crate::Value,
        slot: u64,
        replacement: crate::Value,
    ) -> Result<()> {
        self.retain(&replacement)?;
        // Keep the receiver's old edges rooted until the existing reference
        // journal takes ownership of them. No CPU store targets the arena.
        let old = self.vm.references.values(receiver)?;
        let bytes = super::value_size(old.iter().enumerate().map(|(i, v)| {
            if i == crate::limits::position(slot) {
                &replacement
            } else {
                v
            }
        }));
        if bytes > self.vm.remaining_task_storage(self.task, self.roots)? {
            return Err("native context storage budget exceeded".into());
        }
        let mut values = Vec::new();
        values
            .try_reserve_exact(old.len())
            .map_err(|_| "native context storage allocation failed")?;
        values.extend_from_slice(old);
        values[crate::limits::position(slot)] = replacement;
        if !self.vm.references.turn_active() {
            return Err("native mutation requires active turn".into());
        }
        self.vm
            .admit_native_values(self.task, self.roots, &values)?;
        self.vm.references.replace(receiver, values)?;
        self.vm.admit_native_values(self.task, self.roots, &[])
    }

    #[cfg(all(
        target_pointer_width = "64",
        any(
            all(target_arch = "x86_64", target_os = "linux"),
            all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
        )
    ))]
    fn machine_selected_field(&self, owner: &crate::Value, field: u64) -> Result<crate::Value> {
        let mut remaining = self.vm.remaining_task_storage(self.task, self.roots)?;
        match owner {
            crate::Value::Record(_, storage) => {
                storage.field_with_storage_budget(crate::limits::position(field), &mut remaining)
            }
            crate::Value::Tuple(_, values) => values
                .get(crate::limits::position(field))
                .cloned()
                .ok_or("field index".into()),
            _ => Err("expected record or tuple".into()),
        }
    }

    /// Execute a registered CPU leaf for a verified struct-instance field
    /// read, write or create-and-read. The VM resolves the live receiver and
    /// stages only inline or masked identity data. CPU writes never target the reference arena directly.
    #[cfg(any(test, not(feature = "without-events-struct")))]
    pub fn execute_machine_struct_leaf(&mut self) -> Result<()> {
        self.operation(|context| {
            #[cfg(all(
                target_pointer_width = "64",
                any(
                    all(target_arch = "x86_64", target_os = "linux"),
                    all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
                )
            ))]
            {
                context.execute_machine_struct_leaf_inner()
            }
            #[cfg(not(all(
                target_pointer_width = "64",
                any(
                    all(target_arch = "x86_64", target_os = "linux"),
                    all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
                )
            )))]
            {
                let _ = context;
                Err("native CPU leaf execution unavailable on this host".into())
            }
        })
    }

    #[cfg(all(
        any(test, not(feature = "without-events-struct")),
        target_pointer_width = "64",
        any(
            all(target_arch = "x86_64", target_os = "linux"),
            all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
        )
    ))]
    fn execute_machine_struct_leaf_inner(&mut self) -> Result<()> {
        use crate::{
            features::{
                instance_operands, STRUCT_INSTANCE_CREATE, STRUCT_INSTANCE_READ,
                STRUCT_INSTANCE_WRITE,
            },
            ReferenceType, Type,
        };
        let frame = self.task.frames.last().ok_or("missing native frame")?;
        let module = &self.vm.program.modules[frame.target.module];
        let function = &module.functions[frame.target.function];
        // Instance identities cannot be public return values in the current
        // verifier. Support construction followed by a read of the new record,
        // without exposing or manufacturing an instance handle in CPU code.
        if let [Op::LoadLocal(0), Op::Feature(create, source), Op::Feature(read, destination), Op::Return] =
            function.code.as_slice()
        {
            if *create == STRUCT_INSTANCE_CREATE
                && *read == STRUCT_INSTANCE_READ
                && source == destination
            {
                let (owner_index, _, _) = instance_operands(STRUCT_INSTANCE_CREATE, source)?;
                let owner = module
                    .execution
                    .struct_events
                    .get(owner_index)
                    .ok_or("unknown struct instance owner")?
                    .owner
                    .clone();
                if function.asynchronous
                    || self.signature.args.as_slice() != std::slice::from_ref(&owner)
                    || self.signature.result.as_ref() != Some(&owner)
                {
                    return Err("unsupported native CPU struct creation leaf signature".into());
                }
                let signature = Signature {
                    args: vec![owner.clone()],
                    result: Some(owner),
                };
                let index = self.prepare_staged_machine_leaf(&signature)?;
                self.charge(0)?;
                let value = self.argument(0)?;
                let record = self.run_staged_machine_leaf(index, &signature, &value)?;
                self.charge(1)?;
                let instance = self.allocate_struct_instance(record)?;
                self.charge(2)?;
                let record = self
                    .vm
                    .references
                    .struct_instance_record(&instance, self.task.vstack.as_ref())?;
                self.charge(3)?;
                return self.set_result_inner(&record);
            }
        }
        #[cfg(not(feature = "without-reference"))]
        if let [operands @ .., Op::SetField(field), Op::Feature(STRUCT_INSTANCE_WRITE, destination), Op::Return] =
            function.code.as_slice()
        {
            let argument_path = matches!(operands,
                [Op::LoadLocal(0), Op::LoadLocal(0), Op::Feature(STRUCT_INSTANCE_READ, source), path @ ..]
                    if source == destination && (path.len() > 1 || matches!(path, [Op::LoadLocal(1)])));
            if !argument_path || Self::machine_reference_frame_sequence(function, operands) {
                if self.returned
                    || frame.pc != 0
                    || self.task.stack.len() != frame.base
                    || function.asynchronous
                    || self.signature.result.is_some()
                {
                    return Err("unsupported native CPU struct leaf entry".into());
                }
                let target = frame.target;
                let end = function.code.len() - 3;
                let field = *field;
                let (owner_index, _, _) = instance_operands(STRUCT_INSTANCE_WRITE, destination)?;
                let owner = &module
                    .execution
                    .struct_events
                    .get(owner_index)
                    .ok_or("unknown struct instance owner")?
                    .owner;
                let receiver_ty = Type::Reference(ReferenceType::StructInstance(
                    std::sync::Arc::new(owner.clone()),
                ));
                let ty = owner.field(field)?;
                let (receiver, record, value) =
                    self.machine_reference_postfix_flow_types(module, operands, true, 3, false)?;
                if receiver.as_ref() != Some(&receiver_ty)
                    || record.as_ref() != Some(owner)
                    || value.as_ref() != Some(&ty)
                {
                    return Err("native struct instance owner mismatch".into());
                }
                let string = ty == Type::String;
                let signature = Signature {
                    args: vec![ty.clone()],
                    result: Some(ty),
                };
                let index = self
                    .vm
                    .native_code_index(target)
                    .ok_or("missing native code storage")?;
                let area = &self.vm.native_code[index];
                let prefix =
                    machine_index_output_prefix(area.machine_target.architecture, area.bytes());
                let index = if string || prefix != 0 {
                    index
                } else {
                    self.prepare_staged_machine_leaf(&signature)?
                };
                // The receiver, original record and replacement are all live
                // operands across the callback or local sequence.
                let (receiver, record, value) =
                    self.resolve_machine_reference_postfix_flow(target, 0, end, true, 3, false)?;
                let receiver = receiver.ok_or("missing native struct instance receiver")?;
                let record = record.ok_or("missing native struct instance record")?;
                let value = value.ok_or("missing native struct field replacement")?;
                self.vm.require_vm_feature("events.struct")?;
                self.vm.validate_native_value(self.task, &receiver)?;
                self.vm
                    .references
                    .native_resolve(&receiver, self.task.vstack.as_ref())?;
                self.charge(end)?;
                let replacement = if prefix != 0 {
                    self.run_machine_field_write_prefix(
                        index,
                        prefix,
                        &signature,
                        &record.ty(),
                        field,
                        &value,
                    )?
                } else if string {
                    let crate::Value::String(text) = &value else {
                        return Err("expected native string field".into());
                    };
                    self.run_machine_string_leaf(index, text, "")?
                } else {
                    self.run_staged_machine_leaf(index, &signature, &value)?
                };
                if replacement != value {
                    return Err("native struct field replacement result mismatch".into());
                }
                self.retain(&replacement)?;
                let mut remaining = self.vm.remaining_task_storage(self.task, self.roots)?;
                let mut operands = vec![record, replacement];
                crate::data_ops::execute_with_storage_budget(
                    &Op::SetField(field),
                    &mut operands,
                    &mut remaining,
                )?;
                let updated = operands.pop().ok_or("missing native field replacement")?;
                self.vm.validate_native_value(self.task, &updated)?;
                self.charge(end + 1)?;
                self.vm
                    .publish_native_struct_record(self.task, self.roots, &receiver, updated)?;
                return self.charge(end + 2);
            }
        }
        #[cfg(not(feature = "without-reference"))]
        if let [operands @ .., Op::Feature(STRUCT_INSTANCE_READ, _), Op::Field(_), Op::Return] =
            function.code.as_slice()
        {
            let prefixed = self
                .vm
                .native_code_index(frame.target)
                .is_some_and(|index| {
                    let area = &self.vm.native_code[index];
                    machine_array_address_prefix(area.machine_target.architecture, area.bytes())
                        != 0
                });
            if prefixed || !matches!(operands, [Op::LoadLocal(0)]) {
                // The general member leaf checks and resolves the instance
                // before transferring the selected field, including its prefix.
                return self.execute_machine_field_leaf_inner();
            }
        }
        #[cfg(not(feature = "without-reference"))]
        let local_update = (2..function.code.len()).find_map(|store| {
            let [Op::StoreLocal(local), Op::LoadLocal(destination), Op::LoadLocal(source), Op::Feature(read, operands), path @ ..,
                Op::SetField(field), Op::Feature(write, write_operands), Op::LoadLocal(result), Op::Feature(result_read, result_operands), Op::Return] = &function.code[store..] else {
                return None;
            };
            if local == destination && local == source && local == result && *read == STRUCT_INSTANCE_READ
                && *write == STRUCT_INSTANCE_WRITE && *result_read == STRUCT_INSTANCE_READ
                && operands == write_operands && operands == result_operands
                && matches!(&function.code[store - 1], Op::Feature(id, create_operands)
                    if *id == STRUCT_INSTANCE_CREATE && create_operands == operands) {
                Some((store, *local, *field, operands, path))
            } else { None }
        });
        #[cfg(not(feature = "without-reference"))]
        if let Some((store, local, field, operands, path)) = local_update {
            if self.returned || frame.pc != 0 || self.task.stack.len() != frame.base {
                return Err("invalid native CPU leaf entry".into());
            }
            let target = frame.target;
            let end = function.code.len() - 5;
            let local = crate::limits::position(local);
            let (owner_index, _, _) = instance_operands(STRUCT_INSTANCE_READ, operands)?;
            let owner = &module
                .execution
                .struct_events
                .get(owner_index)
                .ok_or("unknown struct instance owner")?
                .owner;
            let receiver_type = Type::Reference(ReferenceType::StructInstance(
                std::sync::Arc::new(owner.clone()),
            ));
            let ty = owner.field(field)?;
            if function.asynchronous
                || self.signature.result.as_ref() != Some(owner)
                || local < self.signature.args.len()
                || function.locals.get(local) != Some(&receiver_type)
            {
                return Err("unsupported native CPU struct leaf signature".into());
            }
            let sequence =
                Self::machine_reference_frame_sequence(function, &function.code[..store])
                    || Self::machine_reference_frame_sequence(function, path);
            if sequence {
                let (receiver, record, value) = self.machine_reference_postfix_flow_types(
                    module,
                    &function.code[..end],
                    true,
                    3,
                    false,
                )?;
                if receiver.as_ref() != Some(&receiver_type)
                    || record.as_ref() != Some(owner)
                    || value.as_ref() != Some(&ty)
                {
                    return Err("native struct instance owner mismatch".into());
                }
            } else if self.machine_reference_rhs_type(module, &function.code[..store])?
                != receiver_type
                || self.machine_reference_rhs_type(module, path)? != ty
            {
                return Err("unsupported native CPU struct leaf signature".into());
            }
            let string = ty == Type::String;
            let signature = Signature {
                args: vec![ty.clone()],
                result: Some(ty),
            };
            let index = self
                .vm
                .native_code_index(target)
                .ok_or("missing native code storage")?;
            let area = &self.vm.native_code[index];
            let prefix =
                machine_index_output_prefix(area.machine_target.architecture, area.bytes());
            let index = if string || prefix != 0 {
                index
            } else {
                self.prepare_staged_machine_leaf(&signature)?
            };
            self.vm.require_vm_feature("events.struct")?;
            let (receiver, record, value) = if sequence {
                let (receiver, record, value) =
                    self.resolve_machine_reference_postfix_flow(target, 0, end, true, 3, false)?;
                (
                    receiver.ok_or("missing native struct instance receiver")?,
                    record.ok_or("missing native struct instance record")?,
                    value.ok_or("missing native struct field replacement")?,
                )
            } else {
                let receiver = self.resolve_machine_reference_rhs(target, 0, store)?;
                self.charge(store)?;
                self.set_local(local, &receiver)?;
                self.charge(store + 1)?;
                self.charge(store + 2)?;
                self.charge(store + 3)?;
                self.vm
                    .references
                    .native_resolve(&receiver, self.task.vstack.as_ref())?;
                let record = self
                    .vm
                    .references
                    .struct_instance_record(&receiver, self.task.vstack.as_ref())?;
                self.retain(&record)?;
                let value = self.resolve_machine_reference_rhs(target, store + 4, end)?;
                (receiver, record, value)
            };
            if sequence {
                self.vm.validate_native_value(self.task, &receiver)?;
                self.vm
                    .references
                    .native_resolve(&receiver, self.task.vstack.as_ref())?;
            }
            self.charge(end)?;
            let replacement = if prefix != 0 {
                self.run_machine_field_write_prefix(
                    index,
                    prefix,
                    &signature,
                    &record.ty(),
                    field,
                    &value,
                )?
            } else if string {
                let crate::Value::String(text) = &value else {
                    return Err("expected native string field".into());
                };
                self.run_machine_string_leaf(index, text, "")?
            } else {
                self.run_staged_machine_leaf(index, &signature, &value)?
            };
            if replacement != value {
                return Err("native struct field replacement result mismatch".into());
            }
            self.retain(&replacement)?;
            let mut remaining = self.vm.remaining_task_storage(self.task, self.roots)?;
            let mut operands = vec![record, replacement];
            crate::data_ops::execute_with_storage_budget(
                &Op::SetField(field),
                &mut operands,
                &mut remaining,
            )?;
            let updated = operands.pop().ok_or("missing native field replacement")?;
            self.vm.validate_native_value(self.task, &updated)?;
            self.charge(end + 1)?;
            self.vm
                .publish_native_struct_record(self.task, self.roots, &receiver, updated)?;
            self.charge(end + 2)?;
            // The replacement expression may have rebound the local.
            // Read the return receiver at its actual bytecode position.
            let result_receiver = if sequence {
                self.local(local)?
            } else {
                receiver
            };
            self.charge(end + 3)?;
            let record = self
                .vm
                .references
                .struct_instance_record(&result_receiver, self.task.vstack.as_ref())?;
            self.retain(&record)?;
            self.charge(end + 4)?;
            return self.set_result_inner(&record);
        }
        #[cfg(not(feature = "without-reference"))]
        if let [.., Op::Feature(STRUCT_INSTANCE_READ, operands), Op::Return] =
            function.code.as_slice()
        {
            if self.returned
                || frame.pc != 0
                || self.task.stack.len() != frame.base
                || function.asynchronous
            {
                return Err("unsupported native CPU struct leaf entry".into());
            }
            let target = frame.target;
            let end = function.code.len() - 1;
            let (owner_index, _, _) = instance_operands(STRUCT_INSTANCE_READ, operands)?;
            let owner = &module
                .execution
                .struct_events
                .get(owner_index)
                .ok_or("unknown struct instance owner")?
                .owner;
            let ty = self.machine_reference_postfix_type(module, &function.code[..end], true)?;
            if &ty != owner || self.signature.result.as_ref() != Some(&ty) {
                return Err("unsupported native CPU struct leaf signature".into());
            }
            let signature = Signature {
                args: vec![ty.clone()],
                result: Some(ty),
            };
            let index = self.prepare_staged_machine_leaf(&signature)?;
            let value = self.resolve_machine_reference_postfix(target, 0, end, true)?;
            self.charge(end)?;
            let result = self.run_staged_machine_leaf(index, &signature, &value)?;
            if result != value {
                return Err("native struct record result mismatch".into());
            }
            return self.set_result_inner(&result);
        }
        #[cfg(not(feature = "without-reference"))]
        if matches!(
            function.code.as_slice(),
            [.., Op::Feature(STRUCT_INSTANCE_WRITE, _), Op::Return]
        ) && !matches!(
            function.code.as_slice(),
            [
                ..,
                Op::SetField(_),
                Op::Feature(STRUCT_INSTANCE_WRITE, _),
                Op::Return
            ]
        ) {
            // A whole-record store uses the existing checked record transfer.
            return self.execute_machine_field_leaf_inner();
        }
        #[cfg(not(feature = "without-reference"))]
        if let [Op::LoadLocal(0), Op::LoadLocal(0), Op::Feature(read, operands), path @ .., Op::SetField(field), Op::Feature(write, destination), Op::Return] =
            function.code.as_slice()
        {
            if *read == STRUCT_INSTANCE_READ
                && *write == STRUCT_INSTANCE_WRITE
                && operands == destination
                && path.len() > 1
            {
                if self.returned || frame.pc != 0 || self.task.stack.len() != frame.base {
                    return Err("invalid native CPU leaf entry".into());
                }
                let field = *field;
                let target = frame.target;
                let end = function.code.len() - 3;
                let (owner_index, _, _) = instance_operands(STRUCT_INSTANCE_READ, operands)?;
                let owner = &module
                    .execution
                    .struct_events
                    .get(owner_index)
                    .ok_or("unknown struct instance owner")?
                    .owner;
                let Some(Type::Reference(ReferenceType::StructInstance(receiver))) =
                    self.signature.args.first()
                else {
                    return Err("expected native struct instance".into());
                };
                if receiver.as_ref() != owner {
                    return Err("native struct instance owner mismatch".into());
                }
                let ty = owner.field(field)?;
                if function.asynchronous
                    || self.signature.result.is_some()
                    || self.machine_reference_rhs_type(module, path)? != ty
                {
                    return Err("unsupported native CPU struct leaf signature".into());
                }
                let string = ty == Type::String;
                let signature = Signature {
                    args: vec![ty.clone()],
                    result: Some(ty),
                };
                let index = self
                    .vm
                    .native_code_index(target)
                    .ok_or("missing native code storage")?;
                let area = &self.vm.native_code[index];
                let prefix =
                    machine_index_output_prefix(area.machine_target.architecture, area.bytes());
                let index = if string || prefix != 0 {
                    index
                } else {
                    self.prepare_staged_machine_leaf(&signature)?
                };
                self.vm.require_vm_feature("events.struct")?;
                self.charge(0)?;
                let receiver = self.argument(0)?;
                self.charge(1)?;
                self.charge(2)?;
                self.vm
                    .references
                    .native_resolve(&receiver, self.task.vstack.as_ref())?;
                let record = self
                    .vm
                    .references
                    .struct_instance_record(&receiver, self.task.vstack.as_ref())?;
                self.retain(&record)?;
                let value = self.resolve_machine_reference_rhs(target, 3, end)?;
                self.charge(end)?;
                let replacement = if prefix != 0 {
                    self.run_machine_field_write_prefix(
                        index,
                        prefix,
                        &signature,
                        &record.ty(),
                        field,
                        &value,
                    )?
                } else if string {
                    let crate::Value::String(text) = &value else {
                        return Err("expected native string field".into());
                    };
                    self.run_machine_string_leaf(index, text, "")?
                } else {
                    self.run_staged_machine_leaf(index, &signature, &value)?
                };
                if replacement != value {
                    return Err("native struct field replacement result mismatch".into());
                }
                self.retain(&replacement)?;
                let mut remaining = self.vm.remaining_task_storage(self.task, self.roots)?;
                let mut operands = vec![record, replacement];
                crate::data_ops::execute_with_storage_budget(
                    &Op::SetField(field),
                    &mut operands,
                    &mut remaining,
                )?;
                let updated = operands.pop().ok_or("missing native field replacement")?;
                self.vm.validate_native_value(self.task, &updated)?;
                self.charge(end + 1)?;
                self.vm
                    .publish_native_struct_record(self.task, self.roots, &receiver, updated)?;
                return self.charge(end + 2);
            }
        }
        let (field, operands, write) = match function.code.as_slice() {
            [Op::LoadLocal(0), Op::Feature(id, operands), Op::Field(field), Op::Return]
                if *id == STRUCT_INSTANCE_READ =>
            {
                (*field, operands, false)
            }
            [Op::LoadLocal(0), Op::LoadLocal(0), Op::Feature(read, operands), Op::LoadLocal(1), Op::SetField(field), Op::Feature(write, destination), Op::Return]
                if *read == STRUCT_INSTANCE_READ
                    && *write == STRUCT_INSTANCE_WRITE
                    && operands == destination =>
            {
                (*field, operands, true)
            }
            _ => return Err("unsupported native CPU struct leaf bytecode".into()),
        };
        let (owner_index, _, _) = instance_operands(STRUCT_INSTANCE_READ, operands)?;
        let owner = &module
            .execution
            .struct_events
            .get(owner_index)
            .ok_or("unknown struct instance owner")?
            .owner;
        let Some(Type::Reference(ReferenceType::StructInstance(receiver))) =
            self.signature.args.first()
        else {
            return Err("expected native struct instance".into());
        };
        if receiver.as_ref() != owner {
            return Err("native struct instance owner mismatch".into());
        }
        let ty = owner.field(field)?;
        let string_field = ty == Type::String;
        let scalar_field = crate::native_abi::type_layout(&ty)?.shape == Shape::Scalar;
        if function.asynchronous
            || (if write {
                self.signature.args.len() != 2
                    || self.signature.args.get(1) != Some(&ty)
                    || self.signature.result.is_some()
            } else {
                self.signature.args.len() != 1 || self.signature.result.as_ref() != Some(&ty)
            })
        {
            return Err("unsupported native CPU struct leaf signature".into());
        }
        let guest_count = function.code.len();
        if write {
            let index = self
                .vm
                .native_code_index(frame.target)
                .ok_or("missing native code storage")?;
            let area = &self.vm.native_code[index];
            let prefix =
                machine_index_output_prefix(area.machine_target.architecture, area.bytes());
            if prefix != 0 {
                if self.returned || frame.pc != 0 || self.task.stack.len() != frame.base {
                    return Err("invalid native CPU leaf entry".into());
                }
                let signature = Signature {
                    args: vec![ty.clone()],
                    result: Some(ty),
                };
                self.vm.require_vm_feature("events.struct")?;
                self.charge(0)?;
                let receiver = self.argument(0)?;
                self.charge(1)?;
                self.charge(2)?;
                self.vm
                    .references
                    .native_resolve(&receiver, self.task.vstack.as_ref())?;
                let record = self
                    .vm
                    .references
                    .struct_instance_record(&receiver, self.task.vstack.as_ref())?;
                self.retain(&record)?;
                self.charge(3)?;
                let value = self.argument(1)?;
                self.charge(4)?;
                let replacement = self.run_machine_field_write_prefix(
                    index,
                    prefix,
                    &signature,
                    &record.ty(),
                    field,
                    &value,
                )?;
                if replacement != value {
                    return Err("native struct field replacement result mismatch".into());
                }
                self.retain(&replacement)?;
                let mut remaining = self.vm.remaining_task_storage(self.task, self.roots)?;
                let mut operands = vec![record, replacement];
                crate::data_ops::execute_with_storage_budget(
                    &Op::SetField(field),
                    &mut operands,
                    &mut remaining,
                )?;
                let updated = operands.pop().ok_or("missing native field replacement")?;
                self.vm.validate_native_value(self.task, &updated)?;
                self.charge(5)?;
                self.vm
                    .publish_native_struct_record(self.task, self.roots, &receiver, updated)?;
                return self.charge(6);
            }
        }
        if string_field {
            let index = self
                .vm
                .native_code_index(frame.target)
                .ok_or("missing native code storage")?;
            let read_pc = if write { 2 } else { 1 };
            for pc in 0..=read_pc {
                self.charge(pc)?;
            }
            let path = [crate::limits::position(field)];
            let previous = self
                .resolve_struct_field(0, &path)?
                .ok_or("missing native string field")?;
            let value = if write { self.argument(1)? } else { previous };
            let crate::Value::String(text) = value else {
                return Err("expected native string field".into());
            };
            for pc in read_pc + 1..guest_count {
                self.charge(pc)?;
            }
            let result = self.run_machine_string_leaf(index, &text, "")?;
            return if write {
                self.write_struct_handle(0, &path, &result)
            } else {
                self.set_result_inner(&result)
            };
        }
        let signature = Signature {
            args: vec![ty.clone()],
            result: Some(ty),
        };
        let index = self.prepare_staged_machine_leaf(&signature)?;
        // Resolve the original receiver at the guest read, before CPU entry.
        // In the write case this also checks liveness, scope and field shape.
        let read_pc = if write { 2 } else { 1 };
        for pc in 0..=read_pc {
            self.charge(pc)?;
        }
        let path = [crate::limits::position(field)];
        if !scalar_field {
            let receiver = self.argument(0)?;
            self.vm.require_vm_feature("events.struct")?;
            self.vm
                .references
                .native_resolve(&receiver, self.task.vstack.as_ref())?;
            let record = self
                .vm
                .references
                .struct_instance_record(&receiver, self.task.vstack.as_ref())?;
            self.retain(&record)?;
            let previous = self.machine_selected_field(&record, field)?;
            self.retain(&previous)?;
            let value = if write { self.argument(1)? } else { previous };
            for pc in read_pc + 1..guest_count {
                self.charge(pc)?;
            }
            let result = self.run_staged_machine_leaf(index, &signature, &value)?;
            if !write {
                return self.set_result_inner(&result);
            }
            self.retain(&result)?;
            let mut remaining = self.vm.remaining_task_storage(self.task, self.roots)?;
            let mut operands = vec![record, result];
            crate::data_ops::execute_with_storage_budget(
                &Op::SetField(field),
                &mut operands,
                &mut remaining,
            )?;
            let updated = operands.pop().ok_or("missing native field replacement")?;
            self.vm.validate_native_value(self.task, &updated)?;
            self.vm
                .publish_native_struct_record(self.task, self.roots, &receiver, updated)?;
            return Ok(());
        }
        let previous = self.read_struct_scalar(0, &path)?;
        let value = if write { self.argument(1)? } else { previous };
        for pc in read_pc + 1..guest_count {
            self.charge(pc)?;
        }
        let result = self.run_staged_machine_leaf(index, &signature, &value)?;
        if write {
            // Publish only through the existing first-write journal and
            // reference-scope/memory admission path; no raw arena pointer.
            self.write_struct_scalar(0, &path, &result)
        } else {
            self.set_result_inner(&result)
        }
    }

    /// Execute a registered leaf for LoadLocal(0), LoadLocal(1),
    /// LoadLocal(2), SetIndex, Return. Machine input/output are one inline
    /// replacement value, masked identity bytes or UTF-8 bytes; the VM performs the collection update.
    pub fn execute_machine_index_write_leaf(&mut self) -> Result<()> {
        self.operation(|context| {
            #[cfg(all(
                target_pointer_width = "64",
                any(
                    all(target_arch = "x86_64", target_os = "linux"),
                    all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
                )
            ))]
            {
                context.execute_machine_index_write_leaf_inner()
            }
            #[cfg(not(all(
                target_pointer_width = "64",
                any(
                    all(target_arch = "x86_64", target_os = "linux"),
                    all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
                )
            )))]
            {
                let _ = context;
                Err("native CPU leaf execution unavailable on this host".into())
            }
        })
    }

    #[cfg(all(
        target_pointer_width = "64",
        any(
            all(target_arch = "x86_64", target_os = "linux"),
            all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
        )
    ))]
    fn execute_machine_index_write_leaf_inner(&mut self) -> Result<()> {
        use crate::Type;
        let frame = self.task.frames.last().ok_or("missing native frame")?;
        let target = frame.target;
        let module = &self.vm.program.modules[target.module];
        let function = &module.functions[target.function];
        let count = function.code.len();
        if function.asynchronous
            || !matches!(function.code.as_slice(), [.., Op::SetIndex, Op::Return])
        {
            return Err("unsupported native CPU index write leaf bytecode".into());
        }
        let direct = matches!(
            function.code.as_slice(),
            [
                Op::LoadLocal(0),
                Op::LoadLocal(1),
                Op::LoadLocal(2),
                Op::SetIndex,
                Op::Return
            ]
        );
        #[cfg(not(feature = "without-reference"))]
        let sequence = !direct
            && Self::machine_reference_frame_sequence(function, &function.code[..count - 2]);
        #[cfg(not(feature = "without-reference"))]
        let paths = if direct || sequence {
            None
        } else {
            let value = Self::machine_reference_rhs_start(module, &function.code)
                .ok_or("unsupported native CPU index write operand")?;
            let key = Self::machine_reference_operand_start(module, &function.code, value)
                .ok_or("unsupported native CPU index write operand")?;
            Some((key, value))
        };
        let (collection_ty, key_ty, value_ty) = if direct {
            let [collection, key, value] = self.signature.args.as_slice() else {
                return Err("unsupported native CPU index write leaf signature".into());
            };
            (collection.clone(), key.clone(), value.clone())
        } else {
            #[cfg(not(feature = "without-reference"))]
            {
                if sequence {
                    let (collection, key, value) = self.machine_reference_postfix_flow_types(
                        module,
                        &function.code[..count - 2],
                        true,
                        3,
                        false,
                    )?;
                    (
                        collection.ok_or("missing native index collection")?,
                        key.ok_or("missing native index key")?,
                        value.ok_or("missing native index replacement")?,
                    )
                } else {
                    let (key, value) = paths.ok_or("unsupported native CPU index write operand")?;
                    (
                        self.machine_reference_rhs_type(module, &function.code[..key])?,
                        self.machine_reference_rhs_type(module, &function.code[key..value])?,
                        self.machine_reference_rhs_type(module, &function.code[value..count - 2])?,
                    )
                }
            }
            #[cfg(feature = "without-reference")]
            {
                return Err("unsupported native CPU index write leaf bytecode".into());
            }
        };
        let valid = match &collection_ty {
            Type::Array(_, element) | Type::Slice(element) => {
                key_ty == Type::Int && element.as_ref() == &value_ty
            }
            Type::Map(key, element) => key.as_ref() == &key_ty && element.as_ref() == &value_ty,
            _ => false,
        };
        let string = value_ty == Type::String;
        if !valid || self.signature.result.as_ref() != Some(&collection_ty) {
            return Err("unsupported native CPU index write leaf signature".into());
        }
        let signature = Signature {
            args: vec![value_ty.clone()],
            result: Some(value_ty.clone()),
        };
        if self.returned || frame.pc != 0 || self.task.stack.len() != frame.base {
            return Err("invalid native CPU leaf entry".into());
        }
        let index = self
            .vm
            .native_code_index(target)
            .ok_or("missing native code storage")?;
        let area = &self.vm.native_code[index];
        let prefix = machine_index_output_prefix(area.machine_target.architecture, area.bytes());
        let index = if string || prefix != 0 {
            index
        } else {
            self.prepare_staged_machine_leaf(&signature)?
        };
        let (collection, key, value) = if direct {
            for pc in 0..4 {
                self.charge(pc)?;
            }
            (self.argument(0)?, self.argument(1)?, self.argument(2)?)
        } else {
            #[cfg(not(feature = "without-reference"))]
            {
                let operands = if sequence {
                    let (collection, key, value) = self.resolve_machine_reference_postfix_flow(
                        target,
                        0,
                        count - 2,
                        true,
                        3,
                        false,
                    )?;
                    (
                        collection.ok_or("missing native index collection")?,
                        key.ok_or("missing native index key")?,
                        value.ok_or("missing native index replacement")?,
                    )
                } else {
                    let (key, value) = paths.ok_or("unsupported native CPU index write operand")?;
                    (
                        self.resolve_machine_reference_rhs(target, 0, key)?,
                        self.resolve_machine_reference_rhs(target, key, value)?,
                        self.resolve_machine_reference_rhs(target, value, count - 2)?,
                    )
                };
                self.charge(count - 2)?;
                operands
            }
            #[cfg(feature = "without-reference")]
            {
                return Err("unsupported native CPU index write leaf bytecode".into());
            }
        };
        // Bounds are checked before entry. Map insertion remains legal;
        // the original immutable collection is never modified in place.
        if !matches!(&collection, crate::Value::Map(..)) {
            collection.index(&key)?;
        }
        self.charge(count - 1)?;
        let replacement = if prefix != 0 {
            let (count, ordinal) = match &collection {
                crate::Value::Sequence(_, items) => {
                    let crate::Value::Int(key) = &key else {
                        return Err("expected integer index".into());
                    };
                    (
                        items.len(),
                        usize::try_from(*key).map_err(|_| "index out of range")?,
                    )
                }
                crate::Value::Map(_, items) => {
                    match items.iter().position(|(existing, _)| existing == &key) {
                        Some(ordinal) => (items.len(), ordinal),
                        None => (
                            items
                                .len()
                                .checked_add(1)
                                .ok_or("native collection size overflow")?,
                            items.len(),
                        ),
                    }
                }
                _ => return Err("not indexable".into()),
            };
            self.run_machine_index_write_leaf(index, prefix, &signature, &value, count, ordinal)?
        } else if string {
            let crate::Value::String(text) = &value else {
                return Err("expected native string element".into());
            };
            self.run_machine_string_leaf(index, text, "")?
        } else {
            self.run_staged_machine_leaf(index, &signature, &value)?
        };
        if !direct && replacement != value {
            return Err("native index replacement result mismatch".into());
        }
        self.retain(&replacement)?;
        // The replacement allocates a new collection while the old one is
        // still rooted. Pre-admit its logical slots using the existing 64-byte
        // value-slot accounting, including a possible new map entry.
        let slots = match &collection {
            crate::Value::Sequence(_, items) => items.len(),
            crate::Value::Map(_, items) => items
                .len()
                .checked_add(if items.iter().any(|(existing, _)| existing == &key) {
                    0
                } else {
                    1
                })
                .and_then(|count| count.checked_mul(2))
                .ok_or("native collection size overflow")?,
            _ => return Err("not indexable".into()),
        };
        let bytes = slots
            .checked_add(1)
            .and_then(|count| count.checked_mul(64))
            .ok_or("native collection size overflow")?;
        if bytes > self.vm.remaining_task_storage(self.task, self.roots)? {
            return Err("native collection storage budget exceeded".into());
        }
        let result = collection.replace(key, replacement)?;
        self.set_result_inner(&result)
    }

    #[cfg(all(
        target_pointer_width = "64",
        any(
            all(target_arch = "x86_64", target_os = "linux"),
            all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
        )
    ))]
    #[allow(unsafe_code)]
    fn run_machine_index_write_leaf(
        &mut self,
        index: usize,
        prefix: usize,
        signature: &Signature,
        value: &crate::Value,
        count: usize,
        ordinal: usize,
    ) -> Result<crate::Value> {
        self.vm.validate_native_value(self.task, value)?;
        let masked = !machine_inline_type(&value.ty());
        if masked {
            self.charge_machine_byte_leaf_with_prefix(
                index,
                crate::native_abi::type_layout(&value.ty())?.layout.size,
                prefix,
                true,
            )?;
        } else {
            let area = &self.vm.native_code[index];
            NativeMachineControl::require_opcode_policy(
                &self.vm.opcode_restrictions,
                self.task.security.as_ref(),
            )?;
            if prefix == 0
                || prefix
                    != machine_index_output_prefix(area.machine_target.architecture, area.bytes())
            {
                return Err("invalid native indexed output prefix".into());
            }
            let remaining = self.vm.remaining_task_storage(self.task, self.roots)?;
            let count = verify_cpu_leaf_body(area, signature, remaining, &area.bytes()[prefix..])?
                .checked_add(1)
                .ok_or("native instruction count overflow")?;
            let mut budget = NativeMachineBudget {
                fuel: &mut self.task.fuel,
                stack: &mut self.task.budget,
                shared: &mut self.vm.shared_fuel_remaining,
            };
            for _ in 0..count {
                budget.charge()?;
            }
        }
        let mut remaining = self.vm.remaining_task_storage(self.task, self.roots)?;
        let mut staging = CallStorage::new(signature, std::slice::from_ref(value), &mut remaining)?;
        let mut remaining = self
            .vm
            .remaining_task_storage(self.task, self.roots)?
            .checked_sub(staging.logical_size())
            .ok_or("native indexed output staging memory budget exceeded")?;
        if masked {
            staging.redact_machine_transfer(signature, remaining)?;
        }
        let offset =
            staging.stage_machine_index_output(signature, count, ordinal, &mut remaining)?;
        let remaining = self
            .vm
            .remaining_task_storage(self.task, self.roots)?
            .checked_sub(staging.logical_size())
            .ok_or("native indexed output staging memory budget exceeded")?;
        let mut executable = pages::CodePages::seal(self.vm.native_code[index].bytes(), remaining)?;
        let (input, output) = staging.machine_leaf_areas()?;
        // SAFETY: the exact output prefix establishes the checked element
        // view within the private output array. The verified body can only
        // read its single input value and write within that element view.
        unsafe {
            executable.invoke_indexed_leaf(input, output, offset)?;
        }
        executable.release()?;
        if masked {
            staging.check_machine_index_output_transfer(offset)?;
            return Ok(value.clone());
        }
        let mut remaining = self
            .vm
            .remaining_task_storage(self.task, self.roots)?
            .checked_sub(staging.logical_size())
            .ok_or("native indexed output staging memory budget exceeded")?;
        let result = staging
            .decode_machine_leaf_output_at(signature, offset, &mut remaining)?
            .ok_or("missing native staged result")?;
        self.vm.validate_native_value(self.task, &result)?;
        Ok(result)
    }

    #[cfg(all(
        target_pointer_width = "64",
        any(
            all(target_arch = "x86_64", target_os = "linux"),
            all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
        )
    ))]
    fn run_machine_field_write_prefix(
        &mut self,
        index: usize,
        prefix: usize,
        signature: &Signature,
        owner: &crate::Type,
        field: u64,
        value: &crate::Value,
    ) -> Result<crate::Value> {
        self.run_machine_member_write_prefix(
            index,
            prefix,
            signature,
            value,
            |staging, remaining| {
                staging.stage_machine_field_output(signature, owner, field, remaining)
            },
        )
    }

    #[cfg(all(
        target_pointer_width = "64",
        any(
            all(target_arch = "x86_64", target_os = "linux"),
            all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
        )
    ))]
    #[allow(unsafe_code)]
    fn run_machine_member_write_prefix(
        &mut self,
        index: usize,
        prefix: usize,
        signature: &Signature,
        value: &crate::Value,
        stage: impl FnOnce(&mut CallStorage, &mut usize) -> Result<usize>,
    ) -> Result<crate::Value> {
        self.vm.validate_native_value(self.task, value)?;
        let masked = !machine_inline_type(&value.ty());
        if masked {
            self.charge_machine_byte_leaf_with_prefix(
                index,
                crate::native_abi::type_layout(&value.ty())?.layout.size,
                prefix,
                true,
            )?;
        } else {
            let area = &self.vm.native_code[index];
            NativeMachineControl::require_opcode_policy(
                &self.vm.opcode_restrictions,
                self.task.security.as_ref(),
            )?;
            if prefix == 0
                || prefix
                    != machine_index_output_prefix(area.machine_target.architecture, area.bytes())
            {
                return Err("invalid native field output prefix".into());
            }
            let remaining = self.vm.remaining_task_storage(self.task, self.roots)?;
            let count = verify_cpu_leaf_body(area, signature, remaining, &area.bytes()[prefix..])?
                .checked_add(1)
                .ok_or("native instruction count overflow")?;
            let mut budget = NativeMachineBudget {
                fuel: &mut self.task.fuel,
                stack: &mut self.task.budget,
                shared: &mut self.vm.shared_fuel_remaining,
            };
            for _ in 0..count {
                budget.charge()?;
            }
        }
        let mut remaining = self.vm.remaining_task_storage(self.task, self.roots)?;
        let mut staging = CallStorage::new(signature, std::slice::from_ref(value), &mut remaining)?;
        let mut remaining = self
            .vm
            .remaining_task_storage(self.task, self.roots)?
            .checked_sub(staging.logical_size())
            .ok_or("native field output staging memory budget exceeded")?;
        if masked {
            staging.redact_machine_transfer(signature, remaining)?;
        }
        let offset = stage(&mut staging, &mut remaining)?;
        let remaining = self
            .vm
            .remaining_task_storage(self.task, self.roots)?
            .checked_sub(staging.logical_size())
            .ok_or("native field output staging memory budget exceeded")?;
        let mut executable = pages::CodePages::seal(self.vm.native_code[index].bytes(), remaining)?;
        let (input, output) = staging.machine_leaf_areas()?;
        // SAFETY: the exact output prefix establishes the checked field
        // view within the private output record. The verified body can only
        // read its single input value and write within that field view.
        unsafe {
            executable.invoke_indexed_leaf(input, output, offset)?;
        }
        executable.release()?;
        if masked {
            staging.check_machine_index_output_transfer(offset)?;
            return Ok(value.clone());
        }
        let mut remaining = self
            .vm
            .remaining_task_storage(self.task, self.roots)?
            .checked_sub(staging.logical_size())
            .ok_or("native field output staging memory budget exceeded")?;
        let result = staging
            .decode_machine_leaf_output_at(signature, offset, &mut remaining)?
            .ok_or("missing native staged result")?;
        self.vm.validate_native_value(self.task, &result)?;
        Ok(result)
    }

    #[cfg(all(
        target_pointer_width = "64",
        any(
            all(target_arch = "x86_64", target_os = "linux"),
            all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
        )
    ))]
    fn prepare_staged_machine_leaf(&mut self, signature: &Signature) -> Result<usize> {
        let frame = self.task.frames.last().ok_or("missing native frame")?;
        if self.returned || frame.pc != 0 || self.task.stack.len() != frame.base {
            return Err("invalid native CPU leaf entry".into());
        }
        let index = self
            .vm
            .native_code_index(frame.target)
            .ok_or("missing native code storage")?;
        if let [ty] = signature.args.as_slice() {
            if signature.result.as_ref() == Some(ty) && !machine_inline_type(ty) {
                let size = crate::native_abi::type_layout(ty)?.layout.size;
                self.charge_machine_byte_leaf(index, size)?;
                return Ok(index);
            }
        }
        let remaining = self.vm.remaining_task_storage(self.task, self.roots)?;
        verify_cpu_leaf(&self.vm.native_code[index], signature, remaining)?;
        self.with_machine_control_for(signature, |control| {
            while control.position().is_some() {
                control.advance(NativeControlDecision::None)?;
            }
            Ok(())
        })?;
        Ok(index)
    }

    #[cfg(all(
        target_pointer_width = "64",
        any(
            all(target_arch = "x86_64", target_os = "linux"),
            all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
        )
    ))]
    #[allow(unsafe_code)]
    fn run_staged_machine_leaf(
        &mut self,
        index: usize,
        signature: &Signature,
        value: &crate::Value,
    ) -> Result<crate::Value> {
        self.vm.validate_native_value(self.task, value)?;
        let mut remaining = self.vm.remaining_task_storage(self.task, self.roots)?;
        let mut staging = CallStorage::new(signature, std::slice::from_ref(value), &mut remaining)?;
        let extra = staging.logical_size();
        let remaining = self
            .vm
            .remaining_task_storage(self.task, self.roots)?
            .checked_sub(extra)
            .ok_or("native staging memory budget exceeded")?;
        let masked = !machine_inline_type(&value.ty());
        if masked {
            staging.redact_machine_transfer(signature, remaining)?;
        }
        let mut executable = pages::CodePages::seal(self.vm.native_code[index].bytes(), remaining)?;
        let (input, output) = staging.machine_leaf_areas()?;
        // SAFETY: prepare_staged_machine_leaf verified and charged the exact
        // retained code against this signature. The temporary areas own all
        // accessible bytes; no raw reference, stack or provider access is
        // admitted. No callback or code replacement occurs between checks.
        unsafe {
            executable.invoke_leaf(input, output)?;
        }
        executable.release()?;
        if masked {
            // Never resolve or reconstruct handles from CPU output. Only an
            // exact masked transfer is accepted; return the original typed
            // value whose ownership was checked before entry.
            staging.check_machine_transfer()?;
            self.vm.validate_native_value(self.task, value)?;
            return Ok(value.clone());
        }
        let mut remaining = self
            .vm
            .remaining_task_storage(self.task, self.roots)?
            .checked_sub(extra)
            .ok_or("native staging memory budget exceeded")?;
        let result = staging
            .decode_machine_leaf_output(signature, &mut remaining)?
            .ok_or("missing native staged result")?;
        self.vm.validate_native_value(self.task, &result)?;
        Ok(result)
    }

    #[cfg(all(
        not(feature = "without-reference"),
        target_pointer_width = "64",
        any(
            all(target_arch = "x86_64", target_os = "linux"),
            all(target_arch = "aarch64", any(target_os = "linux", target_os = "macos"))
        )
    ))]
    #[allow(unsafe_code)]
    fn run_machine_void_sequence(&mut self, index: usize, signature: &Signature) -> Result<()> {
        if !signature.args.is_empty() || signature.result.is_some() {
            return Err("invalid native void sequence signature".into());
        }
        let mut remaining = self.vm.remaining_task_storage(self.task, self.roots)?;
        let mut staging = CallStorage::new(signature, &[], &mut remaining)?;
        let mut executable = pages::CodePages::seal(self.vm.native_code[index].bytes(), remaining)?;
        let (input, output) = staging.machine_leaf_areas()?;
        // SAFETY: prepare_staged_machine_leaf checked and charged the retained
        // code against an empty ABI. No input reads or output writes are allowed.
        unsafe {
            executable.invoke_leaf(input, output)?;
        }
        executable.release()
    }

    /// Bind VM-dispatched control to the active invocation and its retained
    /// code. The exclusive operation prevents nested VM mutations while the
    /// temporary table and return stack are charged against the live budgets.
    /// Only control transitions are provided; no machine instructions run here.
    pub(super) fn with_machine_control(
        &mut self,
        dispatch: impl FnOnce(&mut NativeMachineControl<'_>) -> Result<()>,
    ) -> Result<()> {
        self.with_machine_control_for(self.signature, dispatch)
    }

    fn with_machine_control_for(
        &mut self,
        signature: &Signature,
        dispatch: impl FnOnce(&mut NativeMachineControl<'_>) -> Result<()>,
    ) -> Result<()> {
        self.operation(|context| {
            let frame = context.task.frames.last().ok_or("missing native frame")?;
            if frame.pc != 0 || context.task.stack.len() != frame.base {
                return Err("invalid native machine control entry".into());
            }
            let index = context
                .vm
                .native_code_index(frame.target)
                .ok_or("missing native code storage")?;
            let area = &context.vm.native_code[index];
            if Some(area.machine_target) != NativeMachineTarget::current() {
                return Err("unsupported native code target".into());
            }
            let remaining = context
                .vm
                .remaining_task_storage(context.task, context.roots)?;
            let mut control = NativeMachineControl::new(
                area,
                signature,
                remaining,
                &context.vm.opcode_restrictions,
                context.task.security.as_ref(),
                NativeMachineBudget {
                    fuel: &mut context.task.fuel,
                    stack: &mut context.task.budget,
                    shared: &mut context.vm.shared_fuel_remaining,
                },
            )?;
            let result = dispatch(&mut control);
            // The first gate failure cannot be hidden by a dispatcher, even
            // if it returns success or reports a different error afterward.
            if let Some(error) = &control.failed {
                return Err(error.clone());
            }
            result?;
            control.finish()
        })
    }
}

impl Vm {
    pub(super) fn execute_native_frame(
        &mut self,
        task: &mut Task,
        roots: &memory::Roots<'_>,
        entry: NativeEntry,
    ) -> Result<NativeOutcome> {
        if !self.native_context_allowed(task)? {
            return Err("native execution restricted".into());
        }
        let frame = task.frames.last().ok_or("missing native frame")?;
        let signature = self.program.modules[frame.target.module].functions[frame.target.function]
            .signature
            .clone();
        let args = frame
            .locals
            .get(..signature.args.len())
            .ok_or("missing native arguments")?;
        for value in args {
            self.validate_native_value(task, value)?;
        }
        let mut remaining = self.remaining_task_storage(task, roots)?;
        let storage =
            crate::native_abi::storage::CallStorage::new(&signature, args, &mut remaining)?;
        task.native_calls
            .try_reserve(1)
            .map_err(|_| "native call allocation failed")?;
        let storage_depth = task.native_calls.len();
        task.native_calls.push(storage);
        task.frames
            .last_mut()
            .ok_or("missing native frame")?
            .native_resume = None;
        let result = (|| {
            self.admit_native_values(task, roots, &[])?;
            let invocation = NativeInvocation::bind(task)?;
            let mut context = NativeCallContext {
                vm: &mut *self,
                task: &mut *task,
                roots,
                signature: &signature,
                invocation: &invocation,
                failed: None,
                handoff: None,
                returned: false,
            };
            let result = invocation.invoke_trusted(entry, &mut context);
            if let Some(error) = context.failed.take() {
                return Err(error);
            }
            result?;
            if !context.vm.native_context_allowed(context.task)? {
                return Err("native execution restricted".into());
            }
            invocation.validate(context.task)?;
            if let Some(resume) = context.handoff {
                let frame = context
                    .task
                    .frames
                    .last_mut()
                    .ok_or("missing native frame")?;
                if frame.pc.checked_add(1) != Some(resume) {
                    return Err("invalid native await continuation".into());
                }
                frame.native_resume = Some(resume);
                return Ok(NativeOutcome::Await);
            }
            let frame = context.task.frames.last().ok_or("missing native frame")?;
            let function =
                &context.vm.program.modules[frame.target.module].functions[frame.target.function];
            if !context.returned
                || !frame
                    .pc
                    .checked_sub(1)
                    .and_then(|pc| function.code.get(pc))
                    .is_some_and(|op| matches!(op, Op::Return))
            {
                return Err("native entry did not complete its return instruction".into());
            }
            let mut remaining = context
                .vm
                .remaining_task_storage(context.task, context.roots)?;
            let result = context.storage()?.result(&signature, &mut remaining)?;
            if let Some(value) = &result {
                context.vm.validate_native_value(context.task, value)?;
            }
            context
                .vm
                .admit_native_values(context.task, context.roots, result.as_slice())?;
            Ok(NativeOutcome::Returned(result))
        })();
        // Also discard any nested ABI areas left by an interrupted callback.
        // The existing drive path rolls back the task on Err.
        task.native_calls.truncate(storage_depth);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn boundary(
        offset: usize,
        len: usize,
        transfer: NativeControlTransfer,
    ) -> NativeInstructionBoundary {
        NativeInstructionBoundary {
            offset,
            len,
            transfer,
        }
    }

    #[test]
    fn array_address_prefix_is_exact_and_not_an_ordinary_guest_instruction() {
        for (architecture, prefix) in [
            (
                NativeMachineArchitecture::Arm64,
                &[0x7b, 0x03, 0x1a, 0x8b][..],
            ),
            (
                NativeMachineArchitecture::AppleArm64,
                &[0x7b, 0x03, 0x1a, 0x8b][..],
            ),
            (NativeMachineArchitecture::X86_64, &[0x4d, 0x01, 0xee][..]),
        ] {
            assert_eq!(
                machine_array_address_prefix(architecture, prefix),
                prefix.len()
            );
            assert_eq!(
                machine_array_address_prefix(architecture, &prefix[..prefix.len() - 1]),
                0
            );
            let mut changed = prefix.to_vec();
            changed[0] ^= 1;
            assert_eq!(machine_array_address_prefix(architecture, &changed), 0);
            assert!(decode_instruction(architecture, prefix, 0).is_err());
        }
    }

    #[test]
    fn index_output_prefix_is_exact_and_not_an_ordinary_guest_instruction() {
        for (architecture, prefix) in [
            (
                NativeMachineArchitecture::Arm64,
                &[0x9c, 0x03, 0x1a, 0x8b][..],
            ),
            (
                NativeMachineArchitecture::AppleArm64,
                &[0x9c, 0x03, 0x1a, 0x8b][..],
            ),
            (NativeMachineArchitecture::X86_64, &[0x4d, 0x01, 0xef][..]),
        ] {
            assert_eq!(
                machine_index_output_prefix(architecture, prefix),
                prefix.len()
            );
            assert_eq!(
                machine_index_output_prefix(architecture, &prefix[..prefix.len() - 1]),
                0
            );
            assert_eq!(machine_array_address_prefix(architecture, prefix), 0);
            assert!(decode_instruction(architecture, prefix, 0).is_err());
        }
    }

    #[test]
    fn arm64_machine_memory_requires_immutable_abi_bases_and_valid_bounds() {
        let signature = Signature {
            args: vec![crate::Type::Int],
            result: Some(crate::Type::Int),
        };
        let encode = |words: &[u32]| -> Vec<u8> {
            words.iter().flat_map(|word| word.to_le_bytes()).collect()
        };
        for architecture in [
            NativeMachineArchitecture::Arm64,
            NativeMachineArchitecture::AppleArm64,
        ] {
            let verify = |words: &[u32]| {
                verify_machine_code_with_memory(
                    architecture,
                    &encode(words),
                    usize::MAX,
                    Some(&signature),
                )
            };
            // LDR x2,[x27]; STR x2,[x28]; local branch (no CPU entry).
            assert_eq!(verify(&[0xf9400362, 0xf9000382, 0x14000000]).unwrap(), true);
            assert!(verify(&[0x39401f62, 0x14000000]).is_ok()); // last input byte
            for word in [
                0xf9400762, 0xf9000362, 0xf9400382, 0xf9400342, 0xf940037b, 0xf8408762, 0xf8636b62,
                0xb9000382, 0xf9000782,
            ] {
                assert!(verify(&[word, 0x14000000]).is_err());
            }
            for word in [0xd280001b, 0x91000382] {
                // modify or copy a reserved base
                assert!(verify(&[word, 0xf9400362, 0x14000000]).is_err());
                assert!(verify(&[0xf9400362, word, 0x14000000]).is_err());
                assert_eq!(verify(&[word, 0x14000000]).unwrap(), false); // unchanged register-only policy
            }
            assert!(verify_machine_code(
                architecture,
                &encode(&[0xf9400362, 0x14000000]),
                usize::MAX
            )
            .is_err());
        }
    }

    #[test]
    fn x86_machine_memory_requires_immutable_abi_bases_and_valid_bounds() {
        let signature = Signature {
            args: vec![crate::Type::Int],
            result: Some(crate::Type::Int),
        };
        let architecture = NativeMachineArchitecture::X86_64;
        let verify = |bytes: &[u8]| {
            let mut code = bytes.to_vec();
            code.extend_from_slice(&[0xeb, 0xfe]);
            verify_machine_code_with_memory(architecture, &code, usize::MAX, Some(&signature))
        };
        assert_eq!(verify(&[0x49, 0x8b, 0x06, 0x49, 0x89, 0x07]).unwrap(), true);
        assert!(verify(&[0x41, 0x8a, 0x46, 7]).is_ok());
        assert!(verify(&[0x66, 0x41, 0x8b, 0x06]).is_ok());
        for bytes in [
            &[0x49, 0x8b, 0x46, 8][..],
            &[0x49, 0x89, 0x06],
            &[0x49, 0x8b, 0x07],
            &[0x49, 0x8b, 0x45, 0],
            &[0x49, 0x8b, 0x46, 0xf8],
            &[0x49, 0x8b, 0x04, 0x0e],
            &[0x4d, 0x8b, 0x36],
            &[0x49, 0x8b, 0x26],
            &[0x41, 0x89, 0x07],
            &[0x49, 0x89, 0x47, 8],
            &[0x49, 0x8b, 0x86, 0x80, 0, 0, 0],
        ] {
            assert!(verify(bytes).is_err());
        }
        assert!(verify_machine_code_with_memory(
            architecture,
            &[0x49, 0x8b, 0x86],
            usize::MAX,
            Some(&signature)
        )
        .is_err());
    }

    #[test]
    fn machine_inline_output_checks_parts_and_complete_coverage() {
        let ty = crate::Type::Float(crate::FloatWidth::F128);
        let signature = Signature {
            args: vec![ty.clone()],
            result: Some(ty),
        };
        let layout = NativeMemoryLayout::from_signature(&signature).unwrap();
        assert!(layout
            .check(NativeMemoryAccess::OutputWrite {
                offset: 8,
                width: 8
            })
            .is_ok());
        assert!(layout
            .check(NativeMemoryAccess::OutputWrite {
                offset: 9,
                width: 8
            })
            .is_err());
        assert!(layout
            .check(NativeMemoryAccess::OutputWrite {
                offset: usize::MAX,
                width: 8
            })
            .is_err());
        let x86 = [0x49, 0x89, 0x07, 0x49, 0x89, 0x47, 8, 0xc3];
        let arm: Vec<u8> = [0xf9000380u32, 0xf9000780, 0xd65f03c0]
            .iter()
            .flat_map(|word| word.to_le_bytes())
            .collect();
        for (architecture, bytes) in [
            (NativeMachineArchitecture::X86_64, &x86[..]),
            (NativeMachineArchitecture::Arm64, &arm[..]),
            (NativeMachineArchitecture::AppleArm64, &arm[..]),
        ] {
            let verified =
                verify_machine_structure(architecture, bytes, usize::MAX, Some(&signature))
                    .unwrap();
            let (_, body) = verified.instructions.split_last().unwrap();
            assert!(check_leaf_output_coverage(architecture, bytes, body, 16, 16).is_ok());
            assert!(check_leaf_output_coverage(architecture, bytes, &body[..1], 16, 16).is_err());
            assert!(check_leaf_output_coverage(architecture, bytes, body, 16, 15).is_err());
            let duplicate = [body[0], body[0]];
            assert!(check_leaf_output_coverage(architecture, bytes, &duplicate, 16, 16).is_err());
        }
        let handle_record = crate::Type::Struct(
            "HandleRecord".into(),
            vec![("text".into(), crate::Type::String)].into(),
        );
        let signature = Signature {
            args: vec![],
            result: Some(handle_record),
        };
        assert!(NativeMemoryLayout::from_signature(&signature)
            .unwrap()
            .check(NativeMemoryAccess::OutputWrite {
                offset: 0,
                width: 8
            })
            .is_err());
    }

    #[test]
    fn machine_memory_layout_uses_logical_signature_not_allocation_padding() {
        let signature = Signature {
            args: vec![crate::Type::Byte],
            result: Some(crate::Type::String),
        };
        let layout = NativeMemoryLayout::from_signature(&signature).unwrap();
        assert!(layout
            .check(NativeMemoryAccess::InputRead {
                offset: 0,
                width: 1
            })
            .is_ok());
        assert!(layout
            .check(NativeMemoryAccess::InputRead {
                offset: 1,
                width: 1
            })
            .is_err());
        assert!(layout
            .check(NativeMemoryAccess::InputRead {
                offset: 0,
                width: 8
            })
            .is_err());
        assert!(layout
            .check(NativeMemoryAccess::InputRead {
                offset: usize::MAX,
                width: 8
            })
            .is_err());
        assert!(layout
            .check(NativeMemoryAccess::OutputWrite {
                offset: 0,
                width: 8
            })
            .is_err());
        let empty = NativeMemoryLayout::from_signature(&Signature {
            args: vec![],
            result: None,
        })
        .unwrap();
        assert!(empty
            .check(NativeMemoryAccess::InputRead {
                offset: 0,
                width: 1
            })
            .is_err());
        assert!(empty
            .check(NativeMemoryAccess::OutputWrite {
                offset: 0,
                width: 1
            })
            .is_err());
    }

    #[test]
    fn native_verifier_decodes_arm64_bytes() {
        let encode = |words: &[u32]| -> Vec<u8> {
            words.iter().flat_map(|word| word.to_le_bytes()).collect()
        };
        let code = encode(&[0xd2800540, 0x91000400, 0x54ffffc1, 0x14000000]);
        for architecture in [
            NativeMachineArchitecture::Arm64,
            NativeMachineArchitecture::AppleArm64,
        ] {
            assert!(verify_machine_code(architecture, &code, usize::MAX).is_ok());
            assert!(
                verify_machine_code(architecture, &code[..code.len() - 1], usize::MAX).is_err()
            );
            assert!(verify_machine_code(architecture, &code, 0).is_err());
            // Out-of-area branches, fall-through, memory and system instructions,
            // calls, returns, SP operands and invalid MOVZ shift for W registers.
            for word in [
                0x14000001, 0x17ffffff, 0xd503201f, 0xf9400000, 0xf9000000, 0xd4000001, 0x94000000,
                0xd65f03c0, 0xd61f0000, 0x910003e0, 0x9100001f, 0x52c00000, 0xffffffff,
            ] {
                assert!(verify_machine_code(architecture, &encode(&[word]), usize::MAX).is_err());
                // A trailing valid branch must not hide a disallowed instruction.
                if !matches!(word, 0x14000001 | 0xd503201f) {
                    assert!(verify_machine_code(
                        architecture,
                        &encode(&[word, 0x14000000]),
                        usize::MAX
                    )
                    .is_err());
                }
            }
        }
    }

    #[test]
    fn native_verifier_decodes_x86_64_bytes() {
        let architecture = NativeMachineArchitecture::X86_64;
        let code = [
            0x48, 0xb8, 42, 0, 0, 0, 0, 0, 0, 0, 0x48, 0x01, 0xc8, 0x75, 0xf1, 0xeb, 0xfe,
        ];
        assert!(verify_machine_code(architecture, &code, usize::MAX).is_ok());
        assert!(
            verify_machine_code(architecture, &[0xe9, 0xfb, 0xff, 0xff, 0xff], usize::MAX).is_ok()
        );
        assert!(verify_machine_code(
            architecture,
            &[0x0f, 0x85, 0xfa, 0xff, 0xff, 0xff, 0xeb, 0xfe],
            usize::MAX
        )
        .is_ok());
        let mut bad = code;
        bad[14] = 0xf2; // JNZ targets byte 1, inside MOV, not an instruction boundary.
        assert!(verify_machine_code(architecture, &bad, usize::MAX).is_err());
        assert!(verify_machine_code(architecture, &code[..9], usize::MAX).is_err());
        assert!(verify_machine_code(architecture, &code, 0).is_err());
        for rejected in [
            &[0x48, 0x89, 0x08][..],
            &[0x48, 0x89, 0xc4],
            &[0x0f, 0x05],
            &[0xcd, 0x80],
            &[0xc3],
            &[0xff, 0xe0],
            &[0xe8, 0, 0, 0, 0],
            &[0x66, 0x90],
            &[0xcc],
        ] {
            let mut candidate = rejected.to_vec();
            candidate.extend_from_slice(&[0xeb, 0xfe]);
            assert!(verify_machine_code(architecture, &candidate, usize::MAX).is_err());
        }
        for rejected in [&[][..], &[0xeb], &[0xeb, 0xff], &[0xeb, 0x7f], &[0x90]] {
            assert!(verify_machine_code(architecture, rejected, usize::MAX).is_err());
        }
    }

    #[test]
    fn native_arm64_system_instructions_and_host_transfers_are_rejected() {
        for architecture in [
            NativeMachineArchitecture::Arm64,
            NativeMachineArchitecture::AppleArm64,
        ] {
            for word in [
                0xd4000001u32,
                0xd4000002,
                0xd4000003,
                0xd4200000,
                0xd4400000,
                0xd53bd040,
                0xd51bd040,
                0xd69f03e0,
                0xd61f0000,
                0xd63f0000,
                0x94000000,
                0xd65f03c0,
            ] {
                let mut code = word.to_le_bytes().to_vec();
                code.extend_from_slice(&0x14000000u32.to_le_bytes());
                assert!(verify_machine_code(architecture, &code, usize::MAX).is_err());
            }
        }
    }

    #[test]
    fn native_x86_system_instructions_and_host_transfers_are_rejected() {
        let architecture = NativeMachineArchitecture::X86_64;
        for rejected in [
            &[0x0f, 0x05][..],
            &[0x0f, 0x07],
            &[0x0f, 0x34],
            &[0x0f, 0x35],
            &[0xcd, 0x80],
            &[0xcc],
            &[0xcf],
            &[0x0f, 0x32],
            &[0x0f, 0x01, 0xf8],
            &[0xec],
            &[0xe6, 0x80],
            &[0xf4],
            &[0xff, 0xd0],
            &[0xff, 0xe0],
            &[0xe8, 0, 0, 0, 0],
            &[0xc3],
            &[0x66, 0x0f, 0x05],
            &[0x48, 0x0f, 0x05],
        ] {
            let mut code = rejected.to_vec();
            code.extend_from_slice(&[0xeb, 0xfe]);
            assert!(verify_machine_code(architecture, &code, usize::MAX).is_err());
        }
        // System-opcode bytes in an immediate are data, not instructions.
        let code = [0x48, 0xb8, 0x0f, 0x05, 0xcd, 0x80, 0, 0, 0, 0, 0xeb, 0xfe];
        assert!(verify_machine_code(architecture, &code, usize::MAX).is_ok());
    }

    #[test]
    fn native_direct_jumps_stay_on_instruction_boundaries() {
        use NativeControlTransfer::*;
        for architecture in [
            NativeMachineArchitecture::Arm64,
            NativeMachineArchitecture::AppleArm64,
            NativeMachineArchitecture::X86_64,
        ] {
            let target = NativeMachineTarget {
                architecture,
                operating_system: "linux",
            };
            let area = NativeCodeStorage::new(
                Target {
                    module: 0,
                    function: 0,
                },
                target,
                &[0; 12],
                usize::MAX,
            )
            .unwrap();
            let mut instructions = [
                boundary(0, 4, Next),
                boundary(4, 4, ConditionalJump(0)),
                boundary(8, 4, DirectJump(4)),
            ];
            assert!(area.check_control_flow(&instructions).is_ok());
            for invalid in [1, 5, 12, 4096, usize::MAX] {
                instructions[2].transfer = DirectJump(invalid);
                assert!(area.check_control_flow(&instructions).is_err());
            }
            instructions[2].transfer = ConditionalJump(0);
            assert!(area.check_control_flow(&instructions).is_err());
            instructions[2].transfer = Next;
            assert!(area.check_control_flow(&instructions).is_err());
        }
    }

    #[test]
    fn native_instruction_boundaries_must_cover_the_code_area() {
        use NativeControlTransfer::*;
        let x86 = NativeMachineArchitecture::X86_64;
        let valid = [boundary(0, 2, Next), boundary(2, 5, DirectJump(0))];
        assert!(check_control_flow(x86, 7, &valid).is_ok());
        assert!(check_control_flow(x86, 8, &valid).is_err());
        assert!(check_control_flow(x86, 6, &valid).is_err());
        assert!(check_control_flow(
            x86,
            7,
            &[boundary(0, 2, Next), boundary(3, 4, DirectJump(0))]
        )
        .is_err());
        assert!(check_control_flow(
            x86,
            7,
            &[boundary(0, 2, Next), boundary(1, 6, DirectJump(0))]
        )
        .is_err());
        assert!(check_control_flow(x86, 16, &[boundary(0, 16, DirectJump(0))]).is_err());
        assert!(check_control_flow(x86, 0, &[]).is_err());
        assert!(check_control_flow(x86, 1, &[boundary(0, 0, DirectJump(0))]).is_err());
        assert!(check_control_flow(NativeMachineArchitecture::Arm64, 7, &valid).is_err());
    }

    #[test]
    fn machine_control_transfers_are_decoded_but_not_authorized() {
        use NativeControlTransfer::*;
        for architecture in [
            NativeMachineArchitecture::Arm64,
            NativeMachineArchitecture::AppleArm64,
        ] {
            for (word, expected) in [
                (0x94000001u32, DirectCall(4)),
                (0xd61f0000, IndirectJump),
                (0xd63f0000, IndirectCall),
                (0xd65f03c0, Return),
            ] {
                let mut code = word.to_le_bytes().to_vec();
                code.extend_from_slice(&0x14000000u32.to_le_bytes());
                let decoded = decode_instruction(architecture, &code, 0).unwrap().boundary;
                assert_eq!(decoded.transfer, expected);
                assert_eq!(decoded.len, 4);
                assert!(verify_machine_code(architecture, &code, usize::MAX).is_err());
            }
        }
        let architecture = NativeMachineArchitecture::X86_64;
        for (bytes, expected) in [
            (&[0xe8, 0, 0, 0, 0][..], DirectCall(5)),
            (&[0xff, 0xe0], IndirectJump),
            (&[0xff, 0xd0], IndirectCall),
            (&[0x41, 0xff, 0xe0], IndirectJump),
            (&[0x41, 0xff, 0xd0], IndirectCall),
            (&[0xc3], Return),
        ] {
            let mut code = bytes.to_vec();
            code.extend_from_slice(&[0xeb, 0xfe]);
            let decoded = decode_instruction(architecture, &code, 0).unwrap().boundary;
            assert_eq!(decoded.transfer, expected);
            assert_eq!(decoded.len, bytes.len());
            assert!(verify_machine_code(architecture, &code, usize::MAX).is_err());
        }
    }

    #[test]
    fn native_calls_validate_target_and_return_boundary_before_gate_denial() {
        let architecture = NativeMachineArchitecture::X86_64;
        // Valid local target and return position: still denied by the absent gate.
        let valid = [0xe8, 0, 0, 0, 0, 0xeb, 0xfe];
        assert_eq!(
            verify_machine_code(architecture, &valid, usize::MAX).unwrap_err(),
            "native machine call gate unavailable"
        );
        // Target inside CALL's displacement, outside code, or missing continuation.
        for bytes in [
            &[0xe8, 0xfc, 0xff, 0xff, 0xff, 0xeb, 0xfe][..],
            &[0xe8, 2, 0, 0, 0, 0xeb, 0xfe],
            &[0xe8, 0xfb, 0xff, 0xff, 0xff],
            &[0xff, 0xd0],
        ] {
            assert_eq!(
                verify_machine_code(architecture, bytes, usize::MAX).unwrap_err(),
                "invalid native control transfer target"
            );
        }
        // A later invalid edge cannot be hidden behind a gate-denied call.
        let invalid_later = [0xe8, 0, 0, 0, 0, 0xeb, 0xff];
        assert_eq!(
            verify_machine_code(architecture, &invalid_later, usize::MAX).unwrap_err(),
            "invalid native control transfer target"
        );
        for architecture in [
            NativeMachineArchitecture::Arm64,
            NativeMachineArchitecture::AppleArm64,
        ] {
            let words = [0x94000001u32, 0x14000000];
            let code: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
            assert_eq!(
                verify_machine_code(architecture, &code, usize::MAX).unwrap_err(),
                "native machine call gate unavailable"
            );
            let words = [0x94000002u32, 0x14000000];
            let code: Vec<u8> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
            assert_eq!(
                verify_machine_code(architecture, &code, usize::MAX).unwrap_err(),
                "invalid native control transfer target"
            );
        }
    }

    #[test]
    fn machine_control_transfers_cannot_seal_without_vm_gate() {
        let signature = Signature {
            args: vec![],
            result: None,
        };
        for (architecture, code) in [
            (
                NativeMachineArchitecture::Arm64,
                &[1, 0, 0, 0x94, 0, 0, 0, 0x14][..],
            ),
            (
                NativeMachineArchitecture::AppleArm64,
                &[1, 0, 0, 0x94, 0, 0, 0, 0x14][..],
            ),
            (
                NativeMachineArchitecture::X86_64,
                &[0xe8, 0, 0, 0, 0, 0xeb, 0xfe][..],
            ),
        ] {
            let target = NativeMachineTarget {
                architecture,
                operating_system: "linux",
            };
            let mut area = NativeCodeStorage::new(
                Target {
                    module: 0,
                    function: 0,
                },
                target,
                code,
                usize::MAX,
            )
            .unwrap();
            let before = area.allocated_bytes().unwrap();
            assert!(area.verify_machine_code(usize::MAX, &signature).is_err());
            assert!(area.seal(usize::MAX, &signature).is_err());
            assert!(!area.is_sealed());
            assert_eq!(area.bytes(), code);
            assert_eq!(area.allocated_bytes().unwrap(), before);
        }
    }

    #[test]
    fn shared_machine_verification_requires_both_memory_and_control_gates() {
        let mut fuel = u32::MAX;
        let mut stack = StackBudget::default();
        let mut shared = None;
        let restrictions = Restrictions::default();
        let signature = Signature {
            args: vec![crate::Type::Int],
            result: Some(crate::Type::Int),
        };
        for (architecture, code) in [
            // LDR x0,[x27]; STR x0,[x28]; RET.
            (
                NativeMachineArchitecture::Arm64,
                &[0x60, 3, 0x40, 0xf9, 0x80, 3, 0, 0xf9, 0xc0, 3, 0x5f, 0xd6][..],
            ),
            (
                NativeMachineArchitecture::AppleArm64,
                &[0x60, 3, 0x40, 0xf9, 0x80, 3, 0, 0xf9, 0xc0, 3, 0x5f, 0xd6][..],
            ),
            // MOV rax,[r14]; MOV [r15],rax; RET.
            (
                NativeMachineArchitecture::X86_64,
                &[0x49, 0x8b, 6, 0x49, 0x89, 7, 0xc3][..],
            ),
        ] {
            let target = NativeMachineTarget {
                architecture,
                operating_system: "linux",
            };
            let mut area = NativeCodeStorage::new(
                Target {
                    module: 0,
                    function: 0,
                },
                target,
                code,
                usize::MAX,
            )
            .unwrap();
            let verified =
                verify_machine_structure(architecture, code, usize::MAX, Some(&signature)).unwrap();
            assert!(verified.uses_memory);
            assert_eq!(
                verified.unavailable_control_gate,
                Some("native machine return gate unavailable")
            );
            assert!(verified.require_raw_sealing().is_err());
            assert!(NativeMachineControl::new(
                &area,
                &signature,
                usize::MAX,
                &restrictions,
                None,
                NativeMachineBudget {
                    fuel: &mut fuel,
                    stack: &mut stack,
                    shared: &mut shared
                }
            )
            .is_ok());
            assert!(area.verify_machine_code(usize::MAX, &signature).is_err());
            assert!(area.seal(usize::MAX, &signature).is_err());
            assert!(!area.is_sealed());
            assert_eq!(area.bytes(), code);
            let empty = Signature {
                args: vec![],
                result: None,
            };
            assert!(NativeMachineControl::new(
                &area,
                &empty,
                usize::MAX,
                &restrictions,
                None,
                NativeMachineBudget {
                    fuel: &mut fuel,
                    stack: &mut stack,
                    shared: &mut shared
                }
            )
            .is_err());
        }
    }

    #[test]
    fn shared_machine_verification_rejects_indirect_use_of_bound_bases() {
        let mut fuel = u32::MAX;
        let mut stack = StackBudget::default();
        let mut shared = None;
        let restrictions = Restrictions::default();
        let signature = Signature {
            args: vec![crate::Type::Int],
            result: None,
        };
        for (architecture, code) in [
            // LDR x0,[x27]; BR x27.
            (
                NativeMachineArchitecture::Arm64,
                &[0x60, 3, 0x40, 0xf9, 0x60, 3, 0x1f, 0xd6][..],
            ),
            // LDR x0,[x27]; BLR x28; RET.
            (
                NativeMachineArchitecture::AppleArm64,
                &[
                    0x60, 3, 0x40, 0xf9, 0x80, 3, 0x3f, 0xd6, 0xc0, 3, 0x5f, 0xd6,
                ][..],
            ),
            // MOV rax,[r14]; JMP r14.
            (
                NativeMachineArchitecture::X86_64,
                &[0x49, 0x8b, 6, 0x41, 0xff, 0xe6][..],
            ),
            // MOV rax,[r14]; CALL r15; RET.
            (
                NativeMachineArchitecture::X86_64,
                &[0x49, 0x8b, 6, 0x41, 0xff, 0xd7, 0xc3][..],
            ),
        ] {
            let target = NativeMachineTarget {
                architecture,
                operating_system: "linux",
            };
            let area = NativeCodeStorage::new(
                Target {
                    module: 0,
                    function: 0,
                },
                target,
                code,
                usize::MAX,
            )
            .unwrap();
            assert_eq!(
                verify_machine_code_with_memory(architecture, code, usize::MAX, Some(&signature))
                    .unwrap_err(),
                "native memory base register must remain reserved"
            );
            assert!(NativeMachineControl::new(
                &area,
                &signature,
                usize::MAX,
                &restrictions,
                None,
                NativeMachineBudget {
                    fuel: &mut fuel,
                    stack: &mut stack,
                    shared: &mut shared
                }
            )
            .is_err());
        }
    }

    #[test]
    fn machine_verification_protects_host_control_and_apple_platform_registers() {
        let encode = |words: &[u32]| -> Vec<u8> {
            words.iter().flat_map(|word| word.to_le_bytes()).collect()
        };
        for architecture in [
            NativeMachineArchitecture::Arm64,
            NativeMachineArchitecture::AppleArm64,
        ] {
            for word in [0xd280001e, 0x910003c0, 0xd61f03c0, 0xd63f03c0] {
                assert!(decode_instruction(architecture, &encode(&[word]), 0).is_err());
            }
            assert!(decode_instruction(architecture, &encode(&[0xd65f03c0]), 0).is_ok());
        }
        for word in [
            0xd2800012, 0x91000240, 0xf9400372, 0xd61f0240, 0xd63f0240, 0xd280001d, 0x910003a0,
            0xf940037d, 0xd61f03a0, 0xd63f03a0,
        ] {
            let code = encode(&[word]);
            assert!(decode_instruction(NativeMachineArchitecture::AppleArm64, &code, 0).is_err());
            assert!(decode_instruction(NativeMachineArchitecture::Arm64, &code, 0).is_ok());
        }
        for bytes in [&[0xff, 0xe4][..], &[0xff, 0xd4], &[0x48, 0xff, 0xe4]] {
            assert!(decode_instruction(NativeMachineArchitecture::X86_64, bytes, 0).is_err());
        }
        // REX.B selects r12 rather than rsp; the existing local gate handles it.
        assert!(
            decode_instruction(NativeMachineArchitecture::X86_64, &[0x41, 0xff, 0xe4], 0).is_ok()
        );
    }

    #[test]
    fn machine_control_rejects_global_local_and_inherited_opcode_restrictions() {
        let mut fuel = u32::MAX;
        let mut stack = StackBudget::default();
        let mut shared = None;
        use crate::{RestrictionMode, RestrictionTarget};
        let signature = Signature {
            args: vec![],
            result: None,
        };
        let target = NativeMachineTarget {
            architecture: NativeMachineArchitecture::X86_64,
            operating_system: "linux",
        };
        let area = NativeCodeStorage::new(
            Target {
                module: 0,
                function: 0,
            },
            target,
            &[0xc3],
            usize::MAX,
        )
        .unwrap();
        let selector = RestrictionTarget::Opcode(crate::binary::opcode_tag(&Op::Pop));
        for mode in [RestrictionMode::Trap, RestrictionMode::Skip] {
            let mut global = Restrictions::default();
            global.restrict(selector, mode);
            assert!(NativeMachineControl::new(
                &area,
                &signature,
                usize::MAX,
                &global,
                None,
                NativeMachineBudget {
                    fuel: &mut fuel,
                    stack: &mut stack,
                    shared: &mut shared
                }
            )
            .is_err());
            let global = Restrictions::default();
            let parent = SecurityContext::default();
            let child = SecurityContext::default();
            let descendant = SecurityContext::default();
            child.inherit(Some(&parent)).unwrap();
            descendant.inherit(Some(&child)).unwrap();
            parent.restrict(selector, mode).unwrap();
            for security in [&parent, &child, &descendant] {
                assert!(NativeMachineControl::new(
                    &area,
                    &signature,
                    usize::MAX,
                    &global,
                    Some(security),
                    NativeMachineBudget {
                        fuel: &mut fuel,
                        stack: &mut stack,
                        shared: &mut shared
                    }
                )
                .is_err());
            }
            assert!(NativeMachineControl::new(
                &area,
                &signature,
                usize::MAX,
                &global,
                None,
                NativeMachineBudget {
                    fuel: &mut fuel,
                    stack: &mut stack,
                    shared: &mut shared
                }
            )
            .is_ok());
        }
    }

    #[test]
    fn machine_control_rechecks_live_policy_before_advance_and_finish() {
        let mut fuel = u32::MAX;
        let mut stack = StackBudget::default();
        let mut shared = None;
        use crate::{RestrictionMode, RestrictionTarget};
        use NativeControlDecision as Decision;
        let signature = Signature {
            args: vec![],
            result: None,
        };
        let target = NativeMachineTarget {
            architecture: NativeMachineArchitecture::X86_64,
            operating_system: "linux",
        };
        let area = NativeCodeStorage::new(
            Target {
                module: 0,
                function: 0,
            },
            target,
            &[0x90, 0xc3],
            usize::MAX,
        )
        .unwrap();
        let global = Restrictions::default();
        for restrict_after_return in [false, true] {
            let parent = SecurityContext::default();
            let child = SecurityContext::default();
            child.inherit(Some(&parent)).unwrap();
            let mut gate = NativeMachineControl::new(
                &area,
                &signature,
                usize::MAX,
                &global,
                Some(&child),
                NativeMachineBudget {
                    fuel: &mut fuel,
                    stack: &mut stack,
                    shared: &mut shared,
                },
            )
            .unwrap();
            assert_eq!(gate.advance(Decision::None).unwrap(), Some(1));
            if restrict_after_return {
                assert_eq!(gate.advance(Decision::None).unwrap(), None);
            }
            parent
                .restrict(
                    RestrictionTarget::Opcode(crate::binary::opcode_tag(&Op::Pop)),
                    RestrictionMode::Trap,
                )
                .unwrap();
            if !restrict_after_return {
                assert_eq!(
                    gate.advance(Decision::None).unwrap_err(),
                    "native execution restricted"
                );
                assert_eq!(gate.position(), Some(1));
                assert_eq!(
                    gate.advance(Decision::Indirect(usize::MAX)).unwrap_err(),
                    "native execution restricted"
                );
            }
            assert_eq!(gate.finish().unwrap_err(), "native execution restricted");
        }
    }

    #[test]
    fn vm_control_resolves_nested_calls_and_indirect_targets_without_host_addresses() {
        let mut fuel = u32::MAX;
        let mut stack = StackBudget::default();
        let mut shared = None;
        let restrictions = Restrictions::default();
        use NativeControlDecision as Decision;
        let signature = Signature {
            args: vec![],
            result: None,
        };
        for (architecture, code, positions) in [
            // BL 8; RET; BLR x0; RET; BR x0; RET.
            (
                NativeMachineArchitecture::Arm64,
                &[
                    2, 0, 0, 0x94, 0xc0, 3, 0x5f, 0xd6, 0, 0, 0x3f, 0xd6, 0xc0, 3, 0x5f, 0xd6, 0,
                    0, 0x1f, 0xd6, 0xc0, 3, 0x5f, 0xd6,
                ][..],
                [8, 16, 20, 12, 4],
            ),
            (
                NativeMachineArchitecture::AppleArm64,
                &[
                    2, 0, 0, 0x94, 0xc0, 3, 0x5f, 0xd6, 0, 0, 0x3f, 0xd6, 0xc0, 3, 0x5f, 0xd6, 0,
                    0, 0x1f, 0xd6, 0xc0, 3, 0x5f, 0xd6,
                ][..],
                [8, 16, 20, 12, 4],
            ),
            // CALL 6; RET; CALL rax; RET; JMP rax; RET.
            (
                NativeMachineArchitecture::X86_64,
                &[0xe8, 1, 0, 0, 0, 0xc3, 0xff, 0xd0, 0xc3, 0xff, 0xe0, 0xc3][..],
                [6, 9, 11, 8, 5],
            ),
        ] {
            let target = NativeMachineTarget {
                architecture,
                operating_system: "linux",
            };
            let area = NativeCodeStorage::new(
                Target {
                    module: 0,
                    function: 0,
                },
                target,
                code,
                usize::MAX,
            )
            .unwrap();
            let mut gate = NativeMachineControl::new(
                &area,
                &signature,
                usize::MAX,
                &restrictions,
                None,
                NativeMachineBudget {
                    fuel: &mut fuel,
                    stack: &mut stack,
                    shared: &mut shared,
                },
            )
            .unwrap();
            assert_eq!(gate.position(), Some(0));
            for (decision, expected) in [
                (Decision::None, positions[0]),
                (Decision::Indirect(positions[1]), positions[1]),
                (Decision::Indirect(positions[2]), positions[2]),
                (Decision::None, positions[3]),
                (Decision::None, positions[4]),
            ] {
                assert_eq!(gate.advance(decision).unwrap(), Some(expected));
            }
            assert_eq!(gate.advance(Decision::None).unwrap(), None);
            gate.finish().unwrap();
            assert!(gate.advance(Decision::None).is_err());
            assert!(gate.finish().is_err());
            assert!(area.verify_machine_code(usize::MAX, &signature).is_err());
            assert!(!area.is_sealed());
        }
    }

    #[test]
    fn vm_control_rejects_bad_indirect_targets_and_forged_returns() {
        let mut fuel = u32::MAX;
        let mut stack = StackBudget::default();
        let mut shared = None;
        let restrictions = Restrictions::default();
        use NativeControlDecision as Decision;
        let signature = Signature {
            args: vec![],
            result: None,
        };
        let target = NativeMachineTarget {
            architecture: NativeMachineArchitecture::X86_64,
            operating_system: "linux",
        };
        let code = [0xff, 0xd0, 0xc3, 0xc3]; // CALL rax; RET; RET.
        let area = NativeCodeStorage::new(
            Target {
                module: 0,
                function: 0,
            },
            target,
            &code,
            usize::MAX,
        )
        .unwrap();
        for invalid in [1, code.len(), usize::MAX] {
            let mut gate = NativeMachineControl::new(
                &area,
                &signature,
                usize::MAX,
                &restrictions,
                None,
                NativeMachineBudget {
                    fuel: &mut fuel,
                    stack: &mut stack,
                    shared: &mut shared,
                },
            )
            .unwrap();
            let error = gate.advance(Decision::Indirect(invalid)).unwrap_err();
            assert_eq!(error, "invalid native control transfer target");
            assert_eq!(gate.advance(Decision::Indirect(3)).unwrap_err(), error);
            assert_eq!(gate.finish().unwrap_err(), error);
        }
        let mut gate = NativeMachineControl::new(
            &area,
            &signature,
            usize::MAX,
            &restrictions,
            None,
            NativeMachineBudget {
                fuel: &mut fuel,
                stack: &mut stack,
                shared: &mut shared,
            },
        )
        .unwrap();
        assert_eq!(gate.advance(Decision::Indirect(3)).unwrap(), Some(3));
        assert!(gate.advance(Decision::Indirect(2)).is_err()); // Return cannot supply a target.
        assert!(gate.finish().is_err());
    }

    #[test]
    fn vm_control_return_stack_uses_remaining_memory_and_requires_root_return() {
        let mut fuel = u32::MAX;
        let mut stack = StackBudget::default();
        let mut shared = None;
        let restrictions = Restrictions::default();
        use NativeControlDecision as Decision;
        let signature = Signature {
            args: vec![],
            result: None,
        };
        let target = NativeMachineTarget {
            architecture: NativeMachineArchitecture::X86_64,
            operating_system: "linux",
        };
        let code = [0xe8, 0xfb, 0xff, 0xff, 0xff, 0xc3]; // Recursive CALL 0; RET.
        let area = NativeCodeStorage::new(
            Target {
                module: 0,
                function: 0,
            },
            target,
            &code,
            usize::MAX,
        )
        .unwrap();
        let table = 2 * std::mem::size_of::<NativeInstructionBoundary>();
        assert!(NativeMachineControl::new(
            &area,
            &signature,
            table - 1,
            &restrictions,
            None,
            NativeMachineBudget {
                fuel: &mut fuel,
                stack: &mut stack,
                shared: &mut shared
            }
        )
        .is_err());
        let mut gate = NativeMachineControl::new(
            &area,
            &signature,
            table + std::mem::size_of::<usize>(),
            &restrictions,
            None,
            NativeMachineBudget {
                fuel: &mut fuel,
                stack: &mut stack,
                shared: &mut shared,
            },
        )
        .unwrap();
        assert!(gate.finish().is_err());
        assert_eq!(gate.advance(Decision::None).unwrap(), Some(0));
        assert_eq!(
            gate.advance(Decision::None).unwrap_err(),
            "native return stack memory budget exceeded"
        );
        assert!(gate.finish().is_err());
    }

    #[test]
    fn machine_control_charges_backedges_against_all_existing_allowances() {
        use NativeControlDecision as Decision;
        let restrictions = Restrictions::default();
        let signature = Signature {
            args: vec![],
            result: None,
        };
        let target = NativeMachineTarget {
            architecture: NativeMachineArchitecture::X86_64,
            operating_system: "linux",
        };
        let area = NativeCodeStorage::new(
            Target {
                module: 0,
                function: 0,
            },
            target,
            &[0xeb, 0xfe],
            usize::MAX,
        )
        .unwrap(); // JMP 0
        for (mut fuel, mut shared, stack_limit, expected) in [
            (2, Some(9), 9, "native execution quantum exhausted"),
            (9, Some(2), 9, "shared instruction budget exhausted"),
            (9, Some(9), 2, "virtual stack instruction budget exhausted"),
        ] {
            let start_fuel = fuel;
            let start_shared = shared.unwrap();
            let mut stack =
                StackBudget::from_guest(crate::Value::Int(-1), crate::Value::Int(stack_limit))
                    .unwrap();
            {
                let mut gate = NativeMachineControl::new(
                    &area,
                    &signature,
                    usize::MAX,
                    &restrictions,
                    None,
                    NativeMachineBudget {
                        fuel: &mut fuel,
                        stack: &mut stack,
                        shared: &mut shared,
                    },
                )
                .unwrap();
                for _ in 0..2 {
                    assert_eq!(gate.advance(Decision::None).unwrap(), Some(0));
                }
                assert_eq!(gate.advance(Decision::None).unwrap_err(), expected);
                assert_eq!(gate.position(), Some(0));
                assert_eq!(gate.advance(Decision::None).unwrap_err(), expected);
                assert_eq!(gate.finish().unwrap_err(), expected);
            }
            assert_eq!(fuel, start_fuel - 2);
            assert_eq!(shared, Some(start_shared - 2));
            assert_eq!(stack.fuel_remaining, Some(stack_limit as u64 - 2));
        }
    }

    #[test]
    fn machine_control_charges_calls_and_returns_and_keeps_first_fault() {
        use NativeControlDecision as Decision;
        let restrictions = Restrictions::default();
        let signature = Signature {
            args: vec![],
            result: None,
        };
        let target = NativeMachineTarget {
            architecture: NativeMachineArchitecture::X86_64,
            operating_system: "linux",
        };
        let area = NativeCodeStorage::new(
            Target {
                module: 0,
                function: 0,
            },
            target,
            &[0xe8, 1, 0, 0, 0, 0xc3, 0xc3],
            usize::MAX,
        )
        .unwrap();
        let mut fuel = 3;
        let mut shared = Some(3);
        let mut stack =
            StackBudget::from_guest(crate::Value::Int(-1), crate::Value::Int(3)).unwrap();
        {
            let mut gate = NativeMachineControl::new(
                &area,
                &signature,
                usize::MAX,
                &restrictions,
                None,
                NativeMachineBudget {
                    fuel: &mut fuel,
                    stack: &mut stack,
                    shared: &mut shared,
                },
            )
            .unwrap();
            assert_eq!(gate.advance(Decision::None).unwrap(), Some(6));
            assert_eq!(gate.advance(Decision::None).unwrap(), Some(5));
            assert_eq!(gate.advance(Decision::None).unwrap(), None);
            gate.finish().unwrap();
        }
        assert_eq!(fuel, 0);
        assert_eq!(shared, Some(0));
        assert_eq!(stack.fuel_remaining, Some(0));
        let mut gate = NativeMachineControl::new(
            &area,
            &signature,
            usize::MAX,
            &restrictions,
            None,
            NativeMachineBudget {
                fuel: &mut fuel,
                stack: &mut stack,
                shared: &mut shared,
            },
        )
        .unwrap();
        let error = gate
            .report_fault(NativeExecutionFault::MemoryAccess)
            .unwrap_err();
        assert_eq!(error, NativeExecutionFault::MemoryAccess.message());
        assert_eq!(
            gate.report_fault(NativeExecutionFault::InvalidInstruction)
                .unwrap_err(),
            error
        );
        assert_eq!(gate.advance(Decision::None).unwrap_err(), error);
        assert_eq!(gate.finish().unwrap_err(), error);
    }

    #[test]
    fn native_machine_calls_indirect_jumps_and_returns_are_not_authorized() {
        use NativeControlTransfer::*;
        let architecture = NativeMachineArchitecture::Arm64;
        for transfer in [
            DirectCall(4),
            DirectCall(8),
            IndirectJump,
            IndirectCall,
            Return,
        ] {
            let instructions = [boundary(0, 4, transfer), boundary(4, 4, DirectJump(0))];
            assert!(check_control_flow(architecture, 8, &instructions).is_err());
        }
    }

    #[test]
    fn host_target_distinguishes_native_backends_and_os() {
        for os in ["windows", "linux", "macos", "android", "freebsd", "netbsd"] {
            let arm = NativeMachineTarget::classify("aarch64", os, 64, true).unwrap();
            assert_eq!(arm.operating_system, os);
            assert_eq!(
                arm.architecture,
                if os == "macos" {
                    NativeMachineArchitecture::AppleArm64
                } else {
                    NativeMachineArchitecture::Arm64
                }
            );
            let x86 = NativeMachineTarget::classify("x86_64", os, 64, true).unwrap();
            assert_eq!(x86.architecture, NativeMachineArchitecture::X86_64);
            assert_eq!(x86.operating_system, os);
        }
    }

    #[test]
    fn unsupported_machine_targets_are_not_selected() {
        for (arch, os, bits, little_endian) in [
            ("wasm32", "unknown", 32, true),
            ("riscv64", "linux", 64, true),
            ("aarch64", "ios", 64, true),
            ("x86_64", "linux", 32, true),
            ("aarch64", "linux", 64, false),
        ] {
            assert!(NativeMachineTarget::classify(arch, os, bits, little_endian).is_none());
        }
    }
}
