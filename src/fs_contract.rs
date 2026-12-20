//! Stable std/fs contracts, available to the compiler even in a restricted build.
use crate::{Id, Signature, Type};
use std::sync::Arc;
const BASE: u128 = 0x4e45584153544400_0000000000005000;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum FsOp {
    ReadFile,
    ReadFileRange,
    WriteFile,
    WriteFileRange,
    AppendFile,
    TruncateFile,
    CreateFile,
    RemoveFile,
    CopyFile,
    Rename,
    Exists,
    IsFile,
    IsDirectory,
    FileSize,
    FileInfo,
    CreateDirectory,
    ReadDirectory,
    RemoveDirectory,
    ReadText,
    WriteText,
}
pub const OPERATIONS: [FsOp; 20] = [
    FsOp::ReadFile,
    FsOp::ReadFileRange,
    FsOp::WriteFile,
    FsOp::WriteFileRange,
    FsOp::AppendFile,
    FsOp::TruncateFile,
    FsOp::CreateFile,
    FsOp::RemoveFile,
    FsOp::CopyFile,
    FsOp::Rename,
    FsOp::Exists,
    FsOp::IsFile,
    FsOp::IsDirectory,
    FsOp::FileSize,
    FsOp::FileInfo,
    FsOp::CreateDirectory,
    FsOp::ReadDirectory,
    FsOp::RemoveDirectory,
    FsOp::ReadText,
    FsOp::WriteText,
];
impl FsOp {
    pub fn id(self) -> Id {
        Id::new(BASE + self as u128).expect("fixed filesystem ID")
    }
    pub fn from_id(id: Id) -> Option<Self> {
        id.get()
            .checked_sub(BASE)
            .and_then(|n| usize::try_from(n).ok())
            .and_then(|n| OPERATIONS.get(n).copied())
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::ReadFile => "ReadFile",
            Self::ReadFileRange => "ReadFileRange",
            Self::WriteFile => "WriteFile",
            Self::WriteFileRange => "WriteFileRange",
            Self::AppendFile => "AppendFile",
            Self::TruncateFile => "TruncateFile",
            Self::CreateFile => "CreateFile",
            Self::RemoveFile => "RemoveFile",
            Self::CopyFile => "CopyFile",
            Self::Rename => "Rename",
            Self::Exists => "Exists",
            Self::IsFile => "IsFile",
            Self::IsDirectory => "IsDirectory",
            Self::FileSize => "FileSize",
            Self::FileInfo => "FileInfo",
            Self::CreateDirectory => "CreateDirectory",
            Self::ReadDirectory => "ReadDirectory",
            Self::RemoveDirectory => "RemoveDirectory",
            Self::ReadText => "ReadText",
            Self::WriteText => "WriteText",
        }
    }
    pub fn signature(self) -> Signature {
        use FsOp::*;
        use Type::{Bool, Byte, Int, String};
        let bytes = || Type::Slice(Arc::new(Byte));
        let (args, result) = match self {
            ReadFile => (vec![String], bytes()),
            ReadFileRange => (vec![String, Int, Int], bytes()),
            WriteFile | AppendFile => (vec![String, bytes()], Bool),
            WriteFileRange => (vec![String, bytes(), Int], Bool),
            TruncateFile => (vec![String, Int], Bool),
            CopyFile | Rename => (vec![String, String], Bool),
            FileSize => (vec![String], Int),
            FileInfo => (vec![String], Type::Tuple(vec![Bool, Int, Int].into())),
            ReadDirectory => (vec![String], Type::Slice(Arc::new(String))),
            ReadText => (vec![String], String),
            WriteText => (vec![String, String], Bool),
            _ => (vec![String], Bool),
        };
        Signature {
            args,
            result: Some(result),
        }
    }
    pub fn writes(self) -> bool {
        matches!(
            self,
            Self::WriteFile
                | Self::WriteFileRange
                | Self::AppendFile
                | Self::TruncateFile
                | Self::CreateFile
                | Self::RemoveFile
                | Self::CopyFile
                | Self::Rename
                | Self::CreateDirectory
                | Self::RemoveDirectory
                | Self::WriteText
        )
    }
    pub fn two_paths(self) -> bool {
        matches!(self, Self::CopyFile | Self::Rename)
    }
    pub fn provider_op(self) -> Self {
        match self {
            Self::ReadText => Self::ReadFile,
            Self::WriteText => Self::WriteFile,
            _ => self,
        }
    }
    pub fn bit(self) -> u32 {
        1 << (self.provider_op() as u8)
    }
}
