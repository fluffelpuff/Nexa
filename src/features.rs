//! Shared wire-level feature and restriction definitions, including compiler-only builds.
use crate::{binary, Result};

/// The reserved feature operation that queries availability of a u16 feature ID.
pub const QUERY: u16 = 0;
/// Queries availability of an exact, authorized NSI function contract.
pub const NSI_AVAILABLE: u16 = 0x5305;
/// Queries a named VM capability or a module/function without exposing numeric IDs.
pub const VM_FEATURE_AVAILABLE: u16 = 0x5306;

/// A trap is strictly stronger than a skip. There is no allow/unrestrict mode.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum RestrictionMode {
    Skip,
    Trap,
}

/// A regular wire opcode or a particular feature operation.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum RestrictionTarget {
    Opcode(u8),
    Feature(u16),
}
impl RestrictionTarget {
    pub(crate) fn validate(self) -> Result<()> {
        match self {
            Self::Opcode(tag) if binary::is_opcode_tag(tag) => Ok(()),
            Self::Opcode(_) => Err("unknown opcode restriction target".into()),
            Self::Feature(_) => Ok(()),
        }
    }
}

/// The immutable feature set shared by native and WASM runtimes.
/// Add executable features here only together with their verifier and dispatcher.
pub fn available(id: u16) -> bool {
    id == QUERY || id == NSI_AVAILABLE || id == VM_FEATURE_AVAILABLE || is_struct_instance(id)
}

pub(crate) fn query_target(operands: &[u8]) -> Result<u16> {
    let bytes: [u8; 2] = operands
        .try_into()
        .map_err(|_| "invalid feature query operands")?;
    Ok(u16::from_le_bytes(bytes))
}

// Instance-event operations use the existing typed feature dispatch. They do
// not add regular opcode tags or modify the payload of existing instructions.
// Operands are little endian: owner group index, then event index when needed,
// then the module-local handler ID for a subscription.
pub const STRUCT_INSTANCE_CREATE: u16 = 0x5300;
pub const STRUCT_INSTANCE_READ: u16 = 0x5301;
pub const STRUCT_INSTANCE_WRITE: u16 = 0x5302;
pub const STRUCT_INSTANCE_SUBSCRIBE: u16 = 0x5303;
pub const STRUCT_INSTANCE_EMIT: u16 = 0x5304;

pub(crate) fn is_struct_instance(id: u16) -> bool {
    matches!(
        id,
        STRUCT_INSTANCE_CREATE
            | STRUCT_INSTANCE_READ
            | STRUCT_INSTANCE_WRITE
            | STRUCT_INSTANCE_SUBSCRIBE
            | STRUCT_INSTANCE_EMIT
    )
}

/// Encodes the operands that [`instance_operands`] reads.
pub fn encode_instance_operands(
    owner: u64,
    event: Option<u64>,
    handler: Option<crate::Id>,
) -> Vec<u8> {
    let indices = [Some(owner), event];
    let wide = indices.iter().flatten().any(|i| u16::try_from(*i).is_err());
    let mut bytes = Vec::new();
    for index in indices.into_iter().flatten() {
        bytes.extend_from_slice(&index.to_le_bytes()[..if wide { 8 } else { 2 }]);
    }
    if let Some(handler) = handler {
        bytes.extend(handler.bytes());
    }
    bytes
}

pub(crate) fn instance_operands(
    id: u16,
    bytes: &[u8],
) -> Result<(usize, Option<usize>, Option<crate::Id>)> {
    let (indices, id_bytes) = match id {
        STRUCT_INSTANCE_CREATE | STRUCT_INSTANCE_READ | STRUCT_INSTANCE_WRITE => (1, 0),
        STRUCT_INSTANCE_EMIT => (2, 0),
        STRUCT_INSTANCE_SUBSCRIBE => (2, 16),
        _ => return Err("unknown struct instance feature".into()),
    };
    // The length tells apart 16-bit and 64-bit indices.
    let width = match bytes.len().checked_sub(id_bytes) {
        Some(n) if n == indices * 2 => 2,
        Some(n) if n == indices * 8 => 8,
        _ => return Err("invalid struct instance feature operands".into()),
    };
    let index = |i: usize| {
        let mut wide = [0; 8];
        wide[..width].copy_from_slice(&bytes[i * width..(i + 1) * width]);
        u64::from_le_bytes(wide)
    };
    let largest = (0..indices).map(index).max().unwrap_or_default();
    if width == 8 && u16::try_from(largest).is_ok() {
        return Err("nonminimal struct instance feature operands".into());
    }
    let owner = crate::limits::position(index(0));
    let event = (indices == 2).then(|| crate::limits::position(index(1)));
    let handler = if id_bytes != 0 {
        Some(crate::Id::new(u128::from_le_bytes(
            bytes[indices * width..]
                .try_into()
                .map_err(|_| "invalid instance handler ID")?,
        ))?)
    } else {
        None
    };
    Ok((owner, event, handler))
}

/// Build exclusions shared by the compiler and both VM targets.
pub const BUILD_DISABLED_CAPABILITIES: &[&str] = &[
    #[cfg(feature = "without-info")]
    "info",
    #[cfg(feature = "without-fs")]
    "fs",
    #[cfg(feature = "without-network")]
    "network",
    #[cfg(feature = "without-fetch")]
    "fetch",
    #[cfg(feature = "without-dns")]
    "dns",
    #[cfg(feature = "without-tcp")]
    "tcp",
    #[cfg(feature = "without-udp")]
    "udp",
    #[cfg(feature = "without-webrtc")]
    "webrtc",
    #[cfg(feature = "without-ssh")]
    "ssh",
    #[cfg(feature = "without-websocket")]
    "websocket",
    #[cfg(feature = "without-tls")]
    "tls",
    #[cfg(feature = "without-assembly")]
    "assembly",
    #[cfg(feature = "without-resources")]
    "resources",
    #[cfg(feature = "without-viewnml")]
    "viewnml",
    #[cfg(feature = "without-viewnxdart")]
    "viewnxdart",
    #[cfg(feature = "without-loop-for")]
    "loop.for",
    #[cfg(feature = "without-loop-conditional")]
    "loop.conditional",
    #[cfg(feature = "without-loop-unlimited")]
    "loop.unlimited",
    #[cfg(feature = "without-loop-range")]
    "loop.range",
    #[cfg(feature = "without-nsi")]
    "nsi",
    #[cfg(feature = "without-int")]
    "int",
    #[cfg(feature = "without-byte")]
    "byte",
    #[cfg(feature = "without-float64")]
    "float64",
    #[cfg(feature = "without-float8")]
    "float8",
    #[cfg(feature = "without-float16")]
    "float16",
    #[cfg(feature = "without-float32")]
    "float32",
    #[cfg(feature = "without-float128")]
    "float128",
    #[cfg(feature = "without-float256")]
    "float256",
    #[cfg(feature = "without-float512")]
    "float512",
    #[cfg(feature = "without-bool")]
    "bool",
    #[cfg(feature = "without-string")]
    "string",
    #[cfg(feature = "without-error")]
    "error",
    #[cfg(feature = "without-array")]
    "array",
    #[cfg(feature = "without-slice")]
    "slice",
    #[cfg(feature = "without-map")]
    "map",
    #[cfg(feature = "without-tuple")]
    "tuple",
    #[cfg(feature = "without-optional")]
    "optional",
    #[cfg(feature = "without-struct")]
    "struct",
    #[cfg(feature = "without-enum")]
    "enum",
    #[cfg(feature = "without-reference")]
    "reference",
    #[cfg(feature = "without-generics")]
    "generics",
    #[cfg(feature = "without-interfaces")]
    "interfaces",
    #[cfg(feature = "without-methods")]
    "methods",
    #[cfg(feature = "without-events")]
    "events",
    #[cfg(feature = "without-events-struct")]
    "events.struct",
    #[cfg(feature = "without-components")]
    "components",
    #[cfg(feature = "without-nxsharp")]
    "nxsharp",
    #[cfg(feature = "without-await")]
    "await",
    #[cfg(feature = "without-async")]
    "async",
    #[cfg(feature = "without-ndi")]
    "ndi",
    #[cfg(feature = "without-dynlibs")]
    "dynlibs",
];

/// Public symbolic catalogue. A name in this catalogue is not a promise that
/// a platform has implemented it. Keep the existing executable feature IDs separate.
pub const CAPABILITIES: &[(&str, bool)] = &[
    ("info", !cfg!(feature = "without-info")),
    ("fs", !cfg!(feature = "without-fs")),
    ("fs.full", !cfg!(feature = "without-fs")),
    ("network", !cfg!(feature = "without-network")),
    ("network.full", !cfg!(feature = "without-network")),
    (
        "fetch",
        !cfg!(any(feature = "without-network", feature = "without-fetch")),
    ),
    (
        "websocket",
        !cfg!(any(
            feature = "without-network",
            feature = "without-websocket",
            feature = "without-reference"
        )),
    ),
    (
        "webrtc",
        !cfg!(any(
            feature = "without-network",
            feature = "without-webrtc",
            feature = "without-reference"
        )),
    ),
    (
        "tcp",
        !cfg!(any(
            feature = "without-network",
            feature = "without-tcp",
            feature = "without-reference"
        )),
    ),
    (
        "udp",
        !cfg!(any(
            feature = "without-network",
            feature = "without-udp",
            feature = "without-reference"
        )),
    ),
    (
        "tls",
        !cfg!(any(
            feature = "without-network",
            feature = "without-tls",
            feature = "without-reference"
        )),
    ),
    (
        "ssh",
        !cfg!(any(
            feature = "without-network",
            feature = "without-ssh",
            feature = "without-reference"
        )),
    ),
    (
        "dns",
        !cfg!(any(feature = "without-network", feature = "without-dns")),
    ),
    ("nsi", !cfg!(feature = "without-nsi")),
    ("process", !cfg!(feature = "without-reference")),
    ("ndi", true),
    (
        "jit",
        cfg!(all(
            feature = "jit",
            target_arch = "aarch64",
            target_os = "macos"
        )),
    ),
    ("native", false),
    ("scriptrun", false),
    ("vmrun", false),
    ("vm", true),
    ("int", true),
    ("byte", true),
    ("float8", true),
    ("float16", true),
    ("float32", true),
    ("float64", true),
    ("float128", true),
    ("float256", true),
    ("float512", true),
    ("bool", true),
    ("string", true),
    ("error", true),
    ("struct", true),
    ("array", true),
    ("slice", true),
    ("map", true),
    ("tuple", true),
    ("optional", true),
    ("reference", true),
    ("enum", true),
    ("loop.for", true),
    ("loop.conditional", true),
    ("loop.unlimited", true),
    ("loop.range", true),
    ("generics", true),
    ("interfaces", true),
    ("methods", true),
    ("events", true),
    ("events.struct", true),
    ("async", true),
    ("await", true),
    ("dynlibs", true),
    ("assembly", true),
    ("resources", true),
    ("nxsharp", true),
    ("components", true),
    ("viewnml", true),
    ("viewnxdart", true),
];

pub fn capability(name: &str) -> Option<bool> {
    CAPABILITIES
        .iter()
        .find(|(key, _)| *key == name)
        .map(|(_, implemented)| *implemented)
        .or_else(|| {
            crate::network_contract::OPERATIONS
                .iter()
                .find(|op| op.policy() == name)
                .map(|op| op.build_enabled())
        })
        .or_else(|| {
            crate::info::QUERIES
                .iter()
                .any(|q| q.policy() == name)
                .then_some(!cfg!(feature = "without-info"))
        })
}

pub fn datatype(name: &str) -> bool {
    matches!(
        name,
        "int"
            | "byte"
            | "float8"
            | "float16"
            | "float32"
            | "float64"
            | "float128"
            | "float256"
            | "float512"
            | "bool"
            | "string"
            | "error"
            | "struct"
            | "array"
            | "slice"
            | "map"
            | "tuple"
            | "optional"
            | "reference"
            | "enum"
    )
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CapabilityQuery<'a> {
    Named(&'a str),
    Module(&'a str),
    Function(&'a str, &'a str),
}

impl CapabilityQuery<'_> {
    pub fn encode(self) -> Result<Vec<u8>> {
        let mut bytes = Vec::new();
        match self {
            Self::Named(name) => {
                bytes.push(0);
                bytes.extend_from_slice(name.as_bytes());
            }
            Self::Module(path) => {
                bytes.push(1);
                bytes.extend_from_slice(path.as_bytes());
            }
            Self::Function(path, name) => {
                bytes.push(2);
                bytes.extend_from_slice(path.as_bytes());
                bytes.push(0);
                bytes.extend_from_slice(name.as_bytes());
            }
        }
        capability_query(&bytes)?;
        Ok(bytes)
    }
}

pub fn capability_query(bytes: &[u8]) -> Result<CapabilityQuery<'_>> {
    let (&tag, payload) = bytes.split_first().ok_or("missing feature query operand")?;
    let text = std::str::from_utf8(payload).map_err(|_| "invalid feature query UTF-8")?;
    match tag {
        0 if capability(text).is_some() => Ok(CapabilityQuery::Named(text)),
        1 if crate::valid_import_path(text) => Ok(CapabilityQuery::Module(text)),
        2 => {
            let (path, name) = text
                .split_once('\0')
                .ok_or("missing feature function name")?;
            if !crate::valid_import_path(path) || !crate::valid_name(name) {
                return Err("invalid feature function name".into());
            }
            Ok(CapabilityQuery::Function(path, name))
        }
        _ => Err("invalid feature query operand".into()),
    }
}

/// Named compiler-profile capabilities. Unimplemented future capabilities have
/// no executable paths; a profile may still explicitly exclude them.
pub fn compiler_profile_capability(name: &str) -> bool {
    capability(name).is_some() && name != "vm"
}

pub fn compiler_profile(disabled: &[String]) -> Result<Vec<String>> {
    for name in disabled {
        if !compiler_profile_capability(name) {
            return Err(format!("unsupported compiler profile feature: {name}"));
        }
    }
    let mut names = disabled.to_vec();
    names.sort();
    names.dedup();
    Ok(names)
}

pub fn require_compiler_feature(disabled: &[String], name: &str) -> Result<()> {
    if disabled.iter().any(|entry| entry == name) {
        return Err(format!("feature disabled by compiler profile: {name}"));
    }
    Ok(())
}

/// Source-only capabilities recorded by the compiler at module granularity.
pub const SOURCE_ASSEMBLY: u8 = 1;
pub const SOURCE_RESOURCES: u8 = 2;
pub const SOURCE_VIEWNML: u8 = 4;
pub const SOURCE_VIEWNXDART: u8 = 8;
pub(crate) const SOURCE_FEATURE_MASK: u8 =
    SOURCE_ASSEMBLY | SOURCE_RESOURCES | SOURCE_VIEWNML | SOURCE_VIEWNXDART;

/// With a source restriction, reject legacy modules whose provenance is unknown.
/// Source metadata is a compiler declaration, not proof of source provenance.
pub(crate) fn restricted_source_feature(disabled: &[String], used: Option<u8>) -> Option<&str> {
    disabled
        .iter()
        .find(|name| {
            let bit = match name.as_str() {
                "assembly" => SOURCE_ASSEMBLY,
                "resources" => SOURCE_RESOURCES,
                "viewnml" => SOURCE_VIEWNML,
                "viewnxdart" => SOURCE_VIEWNXDART,
                _ => return false,
            };
            used.is_none_or(|mask| mask & bit != 0)
        })
        .map(String::as_str)
}

/// Runtime profile entries whose execution paths are currently enforced.
pub fn runtime_profile_capability(name: &str) -> bool {
    compiler_profile_capability(name)
}

/// Existing data types whose use can be checked in verified bytecode.
#[cfg(feature = "runtime")]
pub(crate) fn runtime_datatype(name: &str) -> bool {
    datatype(name) && capability(name) == Some(true)
}

#[cfg(feature = "runtime")]
pub(crate) fn runtime_profile_type(name: &str) -> bool {
    runtime_datatype(name) || matches!(name, "generics" | "interfaces" | "async")
}

pub(crate) fn loop_feature(name: &str) -> bool {
    matches!(
        name,
        "loop.for" | "loop.conditional" | "loop.unlimited" | "loop.range"
    )
}

/// The named network capabilities share the aggregate network exclusion.
pub fn network_module(path: &str) -> bool {
    matches!(
        path.strip_prefix("std/").unwrap_or(path),
        "fetch" | "websocket" | "webrtc" | "tcp" | "udp" | "tls" | "ssh" | "dns"
    )
}

/// The platform capabilities use their existing standard module namespaces.
pub fn module_feature(path: &str) -> Option<&str> {
    if path == "std/info" {
        return Some("info");
    }
    let name = path.strip_prefix("std/").unwrap_or(path);
    matches!(
        name,
        "fs" | "fetch" | "websocket" | "webrtc" | "tcp" | "udp" | "tls" | "ssh" | "dns" | "process"
    )
    .then_some(name)
}

fn internal_slice_spread(f: &crate::Function) -> bool {
    use crate::{Op::*, Type, Value};
    let [source, other] = f.signature.args.as_slice() else {
        return false;
    };
    if f.exported
        || f.asynchronous
        || f.owner.is_some()
        || !matches!(source, Type::Slice(_))
        || source != other
        || f.signature.result.as_ref() != Some(source)
        || f.locals.as_slice() != &[(*source).clone(), (*source).clone(), Type::Int][..]
    {
        return false;
    }
    let name = format!(
        "_nexa_append_spread_{}",
        crate::Id::symbol(
            "append_spread",
            &binary::type_key(std::slice::from_ref(source))
        )
    );
    if f.name != name || f.id != crate::Id::symbol("function", &name) {
        return false;
    }
    f.code.as_slice()
        == &[
            Const(Value::Int(0)),
            StoreLocal(2),
            LoopEnter,
            LoadLocal(2),
            LoadLocal(1),
            Len,
            Lt(Type::Int),
            JumpFalse(19),
            LoadLocal(0),
            LoadLocal(1),
            LoadLocal(2),
            Index,
            Append,
            StoreLocal(0),
            LoadLocal(2),
            Const(Value::Int(1)),
            Add(Type::Int),
            StoreLocal(2),
            LoopBack(2),
            LoadLocal(0),
            Return,
        ][..]
}

pub(crate) fn loop_regions(
    m: &crate::Module,
    f: &crate::Function,
) -> Vec<(usize, usize, Option<crate::execution::LoopKind>)> {
    use std::collections::BTreeMap;
    // Do not disable slice append spread merely because its existing private
    // implementation uses a loop. The exception requires the exact helper body.
    if internal_slice_spread(f) {
        return Vec::new();
    }
    let regions = &m.execution.loop_regions;
    let first = regions.partition_point(|r| r.function < f.id);
    let last = regions.partition_point(|r| r.function <= f.id);
    let declared: BTreeMap<_, _> = regions[first..last]
        .iter()
        .map(|r| (crate::limits::position(r.entry), r))
        .collect();
    let ends: BTreeMap<_, _> = f
        .code
        .iter()
        .enumerate()
        .filter_map(|(pc, op)| {
            if let crate::Op::LoopBack(entry) = op {
                Some((crate::limits::position(*entry), pc + 1))
            } else {
                None
            }
        })
        .collect();
    f.code
        .iter()
        .enumerate()
        .filter_map(|(pc, op)| {
            if !matches!(op, crate::Op::LoopEnter) {
                return None;
            }
            Some(if let Some(region) = declared.get(&pc) {
                (pc, crate::limits::position(region.end), Some(region.kind))
            } else {
                (pc, ends.get(&pc).copied().unwrap_or(pc + 1), None)
            })
        })
        .collect()
}

/// An old or assembly-produced loop without a source classification cannot
/// be assumed to belong to an allowed class under a restricted profile.
pub(crate) fn restricted_loop(
    disabled: &[String],
    kind: Option<crate::execution::LoopKind>,
) -> Option<&str> {
    disabled
        .iter()
        .find(|name| loop_feature(name) && kind.is_none_or(|kind| kind.feature() == name.as_str()))
        .map(String::as_str)
}

/// Profile checks for operations that retain their capability identity in NXBC.
/// The query operations are deliberately not gated by their query target.
pub fn require_profile_operation(disabled: &[String], op: &crate::Op) -> Result<()> {
    use crate::Op::*;
    match op {
        AwaitCall(_) | AwaitHost(_) | AwaitImport(_) | AwaitIndirect | AwaitContext(_)
        | AwaitNSI(_) => {
            require_compiler_feature(disabled, "async")?;
            require_compiler_feature(disabled, "await")?;
        }
        _ => {}
    }
    match op {
        CallNSI(_) | AwaitNSI(_) | SubscribeNSI(_, _) | UnsubscribeNSI => {
            require_compiler_feature(disabled, "nsi")
        }
        Emit(_) => require_compiler_feature(disabled, "events"),
        Feature(id, _) if is_struct_instance(*id) => {
            require_compiler_feature(disabled, "events.struct")
        }
        Info(query) => {
            require_compiler_feature(disabled, "info")?;
            require_compiler_feature(disabled, query.policy())
        }
        _ => Ok(()),
    }
}

/// Check data types against a compiler profile, including nested element types.
/// Struct names can also denote unresolved generic parameters or interfaces;
/// their own feature classification is intentionally not inferred here.
pub fn require_profile_type(disabled: &[String], ty: &crate::Type) -> Result<()> {
    check_profile_type(disabled, ty, false)
}

/// The verifier sees resolved descriptors, not parser placeholders. Distinguish
/// actual record types from the existing interface and generic representations.
pub fn require_resolved_profile_type(disabled: &[String], ty: &crate::Type) -> Result<()> {
    check_profile_type(disabled, ty, true)
}

pub(crate) fn profile_checks_types(disabled: &[String]) -> bool {
    disabled
        .iter()
        .any(|name| datatype(name) || matches!(name.as_str(), "generics" | "interfaces" | "async"))
}

fn check_profile_type(disabled: &[String], ty: &crate::Type, resolved: bool) -> Result<()> {
    use crate::{ReferenceType, Type};
    if !profile_checks_types(disabled) {
        return Ok(());
    }
    let mut pending = vec![(ty, resolved)];
    while let Some((ty, resolved)) = pending.pop() {
        let name = match ty {
            Type::Int => "int",
            Type::Byte => "byte",
            Type::Float64 => "float64",
            Type::Float(w) => w.name(),
            Type::Bool => "bool",
            Type::String => "string",
            Type::Error => "error",
            Type::Enum(_, base, _) => {
                require_compiler_feature(
                    disabled,
                    if *base == crate::EnumBase::Byte {
                        "byte"
                    } else {
                        "int"
                    },
                )?;
                "enum"
            }
            Type::Array(_, element) => {
                pending.push((element.as_ref(), resolved));
                "array"
            }
            Type::Slice(element) => {
                pending.push((element.as_ref(), resolved));
                "slice"
            }
            Type::Map(key, value) => {
                pending.push((key.as_ref(), resolved));
                pending.push((value.as_ref(), resolved));
                "map"
            }
            Type::Tuple(items) => {
                pending.extend(items.iter().map(|ty| (ty, resolved)));
                "tuple"
            }
            Type::Optional(element) => {
                pending.push((element.as_ref(), resolved));
                "optional"
            }
            Type::Struct(name, fields) => {
                // Generic templates may contain unresolved parameter and constraint names.
                let template = crate::type_exports::is_template(ty);
                let application = fields
                    .first()
                    .is_some_and(|(field, _)| field.starts_with("_nexa_arg_"));
                if template || application || (resolved && name.starts_with("_nexa_instance_")) {
                    require_compiler_feature(disabled, "generics")?;
                }
                if resolved && !application {
                    let interface = fields
                        .first()
                        .is_some_and(|(field, t)| field == "_nexa_iface_tag" && *t == Type::Int);
                    require_compiler_feature(
                        disabled,
                        if interface { "interfaces" } else { "struct" },
                    )?;
                }
                pending.extend(
                    fields
                        .iter()
                        .map(|(_, ty)| (ty, resolved && !template && !application)),
                );
                continue;
            }
            Type::Reference(reference) => {
                match reference {
                    ReferenceType::Callable {
                        signature,
                        asynchronous,
                    } => {
                        if *asynchronous {
                            require_compiler_feature(disabled, "async")?;
                        }
                        pending.extend(signature.args.iter().map(|ty| (ty, resolved)));
                        pending.extend(signature.result.iter().map(|ty| (ty, resolved)));
                    }
                    ReferenceType::StructInstance(owner) => {
                        pending.push((owner.as_ref(), resolved))
                    }
                    _ => {}
                }
                "reference"
            }
        };
        require_compiler_feature(disabled, name)?;
    }
    Ok(())
}
