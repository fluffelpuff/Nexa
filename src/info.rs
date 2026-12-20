//! Stable Info operands, shared by compiler, codec, verifier and runtime.
use crate::{Result, Signature, Type};

pub const OPCODE: u8 = 85;

macro_rules! info_queries {
    ($( $name:ident = $id:literal, $assembly:literal, $policy:literal, $result:ident, [$($arg:ident),*]; )*) => {
        #[derive(Clone, Copy, Debug, Eq, PartialEq)]
        #[repr(u8)]
        pub enum InfoQuery { $( $name = $id, )* }
        pub const QUERIES: &[InfoQuery] = &[$(InfoQuery::$name,)*];
        impl InfoQuery {
            pub fn from_id(id: u8) -> Result<Self> {
                match id { $( $id => Ok(Self::$name), )* _ => Err("unknown Info query".into()) }
            }
            pub fn name(self) -> &'static str { match self { $(Self::$name => stringify!($name),)* } }
            pub fn assembly(self) -> &'static str { match self { $(Self::$name => $assembly,)* } }
            pub fn policy(self) -> &'static str { match self { $(Self::$name => $policy,)* } }
            pub fn signature(self) -> Signature {
                match self { $(Self::$name => Signature { args: vec![$(Type::$arg),*], result: Some(Type::$result) },)* }
            }
            pub fn named(name: &str) -> Option<Self> { QUERIES.iter().copied().find(|q| q.name() == name) }
            pub fn from_assembly(name: &str) -> Result<Self> {
                QUERIES.iter().copied().find(|q| q.assembly() == name).ok_or_else(|| "unknown Info query".into())
            }
        }
    }
}
info_queries! {
    VMVersion = 1, "VM_VERSION", "info.vm.version", String, [];
    OperatingSystem = 3, "OPERATING_SYSTEM", "info.operating.system", String, [];
    Architecture = 4, "ARCHITECTURE", "info.architecture", String, [];
    ExecutionMode = 5, "EXECUTION_MODE", "info.execution.mode", String, [];
    StackId = 6, "STACK_ID", "info.stack.id", Int, [];
    IsRootStack = 7, "IS_ROOT_STACK", "info.is.root.stack", Bool, [];
    MemoryUsed = 8, "MEMORY_USED", "info.memory.used", Int, [];
    MemoryLimit = 9, "MEMORY_LIMIT", "info.memory.limit", Int, [];
    BuildFingerprint = 10, "BUILD_FINGERPRINT", "info.build.fingerprint", String, [];
    ExecutionEnvironment = 11, "EXECUTION_ENVIRONMENT", "info.execution.environment", String, [];
    ModuleName = 12, "MODULE_NAME", "info.module.name", String, [];
    ModuleVersion = 13, "MODULE_VERSION", "info.module.version", String, [];
    ParentStackId = 14, "PARENT_STACK_ID", "info.parent.stack.id", Int, [];
    QuantumRemaining = 15, "QUANTUM_REMAINING", "info.quantum.remaining", Int, [];
    QuantumLimit = 16, "QUANTUM_LIMIT", "info.quantum.limit", Int, [];
    StackFuelRemaining = 17, "STACK_FUEL_REMAINING", "info.stack.fuel.remaining", Int, [];
    SharedFuelRemaining = 18, "SHARED_FUEL_REMAINING", "info.shared.fuel.remaining", Int, [];
    StackMemoryLimit = 19, "STACK_MEMORY_LIMIT", "info.stack.memory.limit", Int, [];
    SharedMemoryLimit = 20, "SHARED_MEMORY_LIMIT", "info.shared.memory.limit", Int, [];
    SharedMemoryUsed = 21, "SHARED_MEMORY_USED", "info.shared.memory.used", Int, [];
    StackMemoryUsed = 22, "STACK_MEMORY_USED", "info.stack.memory.used", Int, [];
    FileSystemMode = 23, "FILESYSTEM_MODE", "info.filesystem.mode", String, [];
    FeatureAvailable = 24, "FEATURE_AVAILABLE", "info.feature.available", Bool, [String];
    DatatypeAvailable = 25, "DATATYPE_AVAILABLE", "info.datatype.available", Bool, [String];
    OpcodeAvailable = 26, "OPCODE_AVAILABLE", "info.opcode.available", Bool, [Int];
    OpcodeRestriction = 27, "OPCODE_RESTRICTION", "info.opcode.restriction", String, [Int];
    ProgramLanguage = 28, "PROGRAM_LANGUAGE", "info.program.language", String, [];
    QuantumUsed = 29, "QUANTUM_USED", "info.quantum.used", Int, [];
}
