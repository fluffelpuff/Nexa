#![deny(unsafe_code)]
pub mod binary;
#[cfg(all(feature = "runtime", not(target_arch = "wasm32")))]
pub mod bridge;
pub mod execution;
pub mod features;
pub mod foreign;
pub mod info;
pub mod jit_analysis;
pub mod native_abi;
pub use features::{RestrictionMode, RestrictionTarget};
pub mod contracts;
pub mod embedded;
#[cfg(all(feature = "runtime", not(feature = "without-fs")))]
pub mod filesystem;
pub mod fs_contract;
#[cfg(feature = "runtime")]
pub mod network;
pub mod network_contract;
pub mod process_contract;
pub mod stdlib;
pub mod text_host;
#[doc(hidden)]
#[path = "stdlib_entropy.rs"]
pub mod trusted_entropy;
pub use contracts::{
    HostEvent, HostFunction, Id, ModuleIdentity, NsiEvent, NsiFunction, NsiSymbol,
};
pub mod dynload;
pub mod launch;
pub mod linker;
pub mod privacy;
#[cfg(feature = "runtime")]
pub mod privacy_host;
#[cfg(feature = "runtime")]
mod scheduler;
pub mod type_exports;
pub mod ui;
pub mod verifier;
#[cfg(feature = "runtime")]
pub mod vm;

pub type Result<T> = std::result::Result<T, String>;

/// Semantic version of the host/VM ABI.
pub const ABI_VERSION: &str = "1.0.0";

/// Packed as major (16 bits), minor (8 bits), patch (8 bits).
pub const ABI_VERSION_CODE: u32 = 0x00010000;
pub mod limits;
pub use limits::FORMAT_COUNT;

pub mod float;
pub mod standalone;
pub mod static_link;
pub use float::FloatWidth;
pub mod data;
pub mod data_ops;
pub use data::{DescriptorRef, EnumBase, ReferenceType, Type, Value};
/// Ordered parameter types and optional return type of a callable symbol.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Signature {
    /// Parameter types in invocation order.
    pub args: Vec<Type>,
    /// Return type, or `None` for a void function.
    pub result: Option<Type>,
}
/// Typed reference to a symbol provided by a linked library.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Import {
    /// Module-local identifier used by import instructions.
    pub id: Id,
    /// Identifier of the exported target symbol.
    pub target: Id,
    /// Whether calls to the target may suspend.
    pub asynchronous: bool,
    /// Logical library path used for resolution.
    pub alias: String,
    /// Expected exported symbol name.
    pub symbol: String,
    /// Exact dynamic symbol version; native standard imports have none.
    pub symbol_version: Option<SymbolVersion>,
    /// Required callable signature.
    pub signature: Signature,
}
/// Initial value and storage policy of a module state slot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct State {
    /// Declared state identifier.
    pub name: String,
    /// Initial typed value before runtime changes.
    pub initial: Value,
    /// Persistence category of the slot.
    pub storage: Storage,
}
/// Wire-level storage category for a state declaration.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum Storage {
    #[default]
    State = 0,
    Store = 1,
    Persist = 2,
}
/// NXBC instruction with its typed operands; the verifier checks its stack and control-flow effects.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Op {
    Const(Value),
    LoadLocal(u64),
    StoreLocal(u64),
    LoadState(u64),
    StoreState(u64),
    Add(Type),
    Sub(Type),
    Mul(Type),
    Div(Type),
    Rem(Type),
    Neg(Type),
    Eq(Type),
    Lt(Type),
    Le(Type),
    Not,
    And,
    Or,
    ScheduleTimer(Id),
    CancelTimer(Id),
    CancelTask(Id),
    Emit(Id),
    Call(Id),
    CallImport(Id),
    CallHost(Id),
    AwaitCall(Id),
    AwaitHost(Id),
    AwaitImport(Id),
    DeferCall(Id),
    DeferImport(Id),
    ErrorNew,
    ErrorMessage,
    Jump(u64),
    JumpFalse(u64),
    /// Existing wire opcode 20 with independently verified structured skip end.
    JumpFalseBlock(u64, u64),
    Pop,
    Return,
    ToText,
    Concat,
    Convert(Type),
    RangeKey,
    RangeValue,
    LoopEnter,
    LoopBack(u64),
    Make(Type, u64),
    Field(u64),
    SetField(u64),
    Index,
    Len,
    Append,
    SetIndex,
    RemoveKey,
    IsSome,
    UnwrapOr,
    Unwrap,
    Slice,
    // Format-2 execution instructions; runtime execution remains disabled until binding and scheduling are implemented.
    ContextCreate(Id),
    ContextLoad(u64),
    ContextStore(u64),
    RefEqual,
    FunctionRef(Id),
    FunctionRefImport(Id),
    ContextFunctionRef(Id),
    CallIndirect,
    AwaitIndirect,
    CallContext(Id),
    AwaitContext(Id),
    VStackCreate(Id),
    VStackSetBudget,
    VStackStart,
    VStackStatus,
    VStackCancel,
    VStackYield,
    VStackSuspend,
    VStackResume,
    VStackJoin,
    VStackFunctionRef(Id),
    SubscribeHost(HostEvent, Id),
    UnsubscribeHost,
    CallNSI(NsiFunction),
    AwaitNSI(NsiFunction),
    SubscribeNSI(NsiEvent, Id),
    UnsubscribeNSI,
    Feature(u16, Vec<u8>),
    RestrictOpcode(RestrictionTarget, RestrictionMode),
    Info(info::InfoQuery),
    /// Pops a chunk ID and pushes whether the dynamic data section has that chunk.
    HasChunk,
    /// Pops a chunk ID and pushes `(byte[], error)` with the chunk's bytes.
    ReadChunk,
    /// Starts code marked for the JIT (`#jit`); the operand stack is empty. The
    /// code up to the next `JitEnd`, or to the end of the function, is translated
    /// to machine code when the module's JIT flag is set and the host has a JIT.
    /// Changes no value.
    JitMark,
    /// Ends code marked for the JIT. Changes no value.
    JitEnd,
    /// Pushes the value of a local and leaves the local without a value, so a
    /// collection that only the local held can be changed in place. Only an
    /// update may follow until `StoreLocal` gives the local a value again:
    /// `TakeLocal i; (key TakeIndex)*; (key value SetIndex | value Append);
    /// SetIndex*; StoreLocal i` with one final `SetIndex` for each
    /// `TakeIndex`, where each key and value is one `Const` or `LoadLocal` of
    /// another local.
    TakeLocal(u64),
    /// Pops an index and an array or slice and pushes the collection, the
    /// index and the member, which it takes out of the collection. A later
    /// `SetIndex` with the index puts a member back (see `TakeLocal`).
    TakeIndex,
}
/// Decoded function declaration and instruction body.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Function {
    /// Module-scoped callable identifier.
    pub id: Id,
    /// Declared function name.
    pub name: String,
    /// Whether other modules may resolve this function.
    pub exported: bool,
    /// Parameter and return types.
    pub signature: Signature,
    /// Owning component, or `None` for a module-level function.
    pub owner: Option<Id>,
    /// Whether execution may suspend.
    pub asynchronous: bool,
    /// Types of allocated local slots, in index order.
    pub locals: Vec<Type>,
    /// Instruction vector in program-counter order.
    pub code: Vec<Op>,
}
/// In-memory execution profile, inferred from NXBF UI presence when loading.
///
/// Rust variant names remain stable for host API compatibility. Human-readable
/// names are provided by [`Language::name`]; the discriminants are wire values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Language {
    /// NX# application language (logic and declarative UI).
    Sharp = 0x53,
    /// NX++ logic-only profile.
    PlusPlus = 0x2b,
}
impl Language {
    /// Decodes the host ABI language profile tag.
    ///
    /// `tag` (`u8`) identifies NX# (`0x53`) or NX++ (`0x2b`).
    /// Returns the corresponding `Language`.
    ///
    /// # Errors
    ///
    /// Returns an error for unknown profile tags.
    pub fn from_byte(tag: u8) -> Result<Self> {
        match tag {
            0x53 => Ok(Self::Sharp),
            0x2b => Ok(Self::PlusPlus),
            _ => Err("unknown NXBC language profile".into()),
        }
    }

    /// Returns the static public language name (`&'static str`) of this profile.
    ///
    /// This display name is used by CLI diagnostics and does not change the
    /// wire discriminant or allocate memory.
    pub fn name(self) -> &'static str {
        match self {
            Self::Sharp => "NX#",
            Self::PlusPlus => "NX++",
        }
    }
}
/// Numeric library release version stored in the NXBC linking section.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct LibraryVersion {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
}
impl LibraryVersion {
    /// Default version until a compiler caller supplies an explicit release version.
    pub const INITIAL: Self = Self {
        major: 1,
        minor: 0,
        patch: 0,
    };
    /// The provider must have the same major and be at least the required release.
    pub fn satisfies(self, required: Self) -> bool {
        self.major == required.major && self >= required
    }
}
impl std::str::FromStr for LibraryVersion {
    type Err = String;

    fn from_str(value: &str) -> Result<Self> {
        fn part(s: Option<&str>) -> Result<u64> {
            let s = s.ok_or("expected library version MAJOR.MINOR.PATCH")?;
            if s.is_empty()
                || !s.bytes().all(|b| b.is_ascii_digit())
                || (s.len() > 1 && s.starts_with('0'))
            {
                return Err("expected numeric library version MAJOR.MINOR.PATCH".into());
            }
            s.parse()
                .map_err(|_| "library version component out of range".into())
        }
        let mut parts = value.split('.');
        let version = Self {
            major: part(parts.next())?,
            minor: part(parts.next())?,
            patch: part(parts.next())?,
        };
        if parts.next().is_some() {
            return Err("expected library version MAJOR.MINOR.PATCH".into());
        }
        Ok(version)
    }
}
impl std::fmt::Display for LibraryVersion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)
    }
}
/// Exact version of an exported symbol, independent of the library release.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct SymbolVersion {
    pub major: u64,
    pub minor: u64,
}
impl SymbolVersion {
    pub const INITIAL: Self = Self { major: 1, minor: 0 };
}
impl std::fmt::Display for SymbolVersion {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}", self.major, self.minor)
    }
}
/// Public callable name and exact version mapped to a module-local implementation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FunctionExport {
    pub name: String,
    pub version: SymbolVersion,
    pub target: Id,
    /// Selected when a new source-level import does not specify a version.
    pub default: bool,
    pub asynchronous: bool,
    pub signature: Signature,
}
impl FunctionExport {
    /// Construct the initial export of an ordinary public function.
    pub fn initial(function: &Function) -> Self {
        Self {
            name: function.name.clone(),
            version: SymbolVersion::INITIAL,
            target: function.id,
            default: true,
            asynchronous: function.asynchronous,
            signature: function.signature.clone(),
        }
    }
}
/// Decoded NXBC module before dependency resolution and execution.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Module {
    /// Language profile required by this module.
    pub language: Language,
    /// Whether this module is a linkable library.
    pub library: bool,
    /// JIT flag of the module: the VM translates the functions marked with
    /// `JitMark`. Without it they run in the interpreter.
    pub jit: bool,
    /// Canonical module identity, required for libraries and absent for applications.
    pub identity: Option<String>,
    /// Release version of a library; absent for executables.
    pub library_version: Option<LibraryVersion>,
    /// Recorded minimum versions of the declared dependencies.
    pub dependency_versions: std::collections::BTreeMap<String, LibraryVersion>,
    /// Versioned public callable exports of a library.
    pub function_exports: Vec<FunctionExport>,
    /// Public type contracts exposed to dependents.
    pub type_exports: Vec<type_exports::TypeExport>,
    /// Expected type contracts supplied by dependencies.
    pub type_imports: Vec<type_exports::TypeImport>,
    /// Logical paths of required libraries.
    pub dependencies: Vec<String>,
    /// Static data-context and virtual-stack declarations.
    pub execution: execution::ExecutionDescriptors,
    /// Host function declarations referenced by this module.
    pub hosts: Vec<HostFunction>,
    /// Typed external callable references.
    pub imports: Vec<Import>,
    /// Module and component state declarations.
    pub states: Vec<State>,
    /// Declared executable functions.
    pub functions: Vec<Function>,
    /// Optional declarative UI metadata.
    pub ui: Option<ui::View>,
}

impl Module {
    /// Find the public default selected by new compilations.
    pub fn default_function_export(&self, name: &str) -> Option<&FunctionExport> {
        self.function_exports
            .iter()
            .find(|e| e.name == name && e.default)
    }
}

/// Canonical slash-delimited host and import paths; each segment is an identifier.
///
/// Checks whether `s` (`&str`) consists of slash-separated valid identifiers. Returns `bool`.
pub fn valid_import_path(s: &str) -> bool {
    s.split('/').all(valid_name)
}

/// Validates `s` (`&str`) as an ASCII identifier.
/// Returns `true` for nonempty names beginning with a letter or underscore
/// and containing only ASCII letters, digits, or underscores thereafter.
pub fn valid_name(s: &str) -> bool {
    let mut b = s.bytes();
    b.next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == b'_')
        && b.all(|c| c.is_ascii_alphanumeric() || c == b'_')
}
