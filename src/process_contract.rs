//! Stable std/process contract. A provider outside the VM core starts the programs;
//! the VM only checks the calls and hands out `process::Process` references.
use crate::{Id, ReferenceType, Signature, Type};
use std::sync::Arc;
const BASE: u128 = 0x4e45584153544400_0000000000005200;
/// Package path of the contract.
pub const PATH: &str = "std/process";
/// Feature name that switches the package off, in the compiler and in the VM.
pub const FEATURE: &str = "process";
/// Most child processes that one VM may have running at the same time.
pub const MAX_RUNNING: usize = 16;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
#[repr(u8)]
pub enum ProcOp {
    Start,
    Write,
    CloseInput,
    Read,
    ReadError,
    Wait,
    Kill,
}
pub const OPERATIONS: [ProcOp; 7] = [
    ProcOp::Start,
    ProcOp::Write,
    ProcOp::CloseInput,
    ProcOp::Read,
    ProcOp::ReadError,
    ProcOp::Wait,
    ProcOp::Kill,
];
impl ProcOp {
    pub fn id(self) -> Id {
        Id::new(BASE + self as u128).expect("fixed process ID")
    }
    pub fn from_id(id: Id) -> Option<Self> {
        id.get()
            .checked_sub(BASE)
            .and_then(|n| usize::try_from(n).ok())
            .and_then(|n| OPERATIONS.get(n).copied())
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Start => "Start",
            Self::Write => "Write",
            Self::CloseInput => "CloseInput",
            Self::Read => "Read",
            Self::ReadError => "ReadError",
            Self::Wait => "Wait",
            Self::Kill => "Kill",
        }
    }
    pub fn named(path: &str, name: &str) -> Option<Self> {
        if path != PATH {
            return None;
        }
        OPERATIONS.into_iter().find(|op| op.name() == name)
    }
    /// Processes are references, so a build without references has no processes.
    pub fn build_enabled(self) -> bool {
        !cfg!(feature = "without-reference")
    }
    pub fn signature(self) -> Signature {
        let bytes = || Type::Slice(Arc::new(Type::Byte));
        let process = || Type::Reference(ReferenceType::Process);
        let (args, result) = match self {
            Self::Start => (
                vec![Type::String, Type::Slice(Arc::new(Type::String))],
                process(),
            ),
            Self::Write => (vec![process(), bytes()], Type::Int),
            Self::CloseInput | Self::Kill => (vec![process()], Type::Bool),
            Self::Read | Self::ReadError => (vec![process(), Type::Int], bytes()),
            Self::Wait => (vec![process()], Type::Int),
        };
        Signature {
            args,
            result: Some(result),
        }
    }
    /// What the provider answers. `Start` returns the token the VM chose; only the
    /// VM turns it into a reference.
    pub fn wire_result(self) -> Type {
        match self {
            Self::Start => Type::Int,
            _ => self.signature().result.expect("process result"),
        }
    }
}

/// Requests the VM sends, after the trusted routing values `awaited` (bool) and the
/// process token (int):
///
/// - `Start`: native path of the program (string), arguments (string[]) and the
///   environment the Nexa program sees (map[string, string]).
/// - `Write`: bytes. `Read`/`ReadError`: largest number of bytes, at least 1.
/// - `CloseInput`, `Wait`, `Kill`: nothing more.
pub const REQUEST_PREFIX: usize = 2;
