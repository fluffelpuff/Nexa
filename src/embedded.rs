//! Build-time NXBC library catalog. Embedded code does not confer host privileges.

use crate::{binary, contracts, stdlib, Module, Result};
use std::collections::{BTreeMap, BTreeSet};

// The bootstrap compiler uses an empty catalog; distribution builds use verified NXBC.
include!(concat!(env!("OUT_DIR"), "/embedded_libraries.rs"));

/// Returns the immutable module path/bytecode pairs compiled into this build.
/// The slice is empty for a bootstrap or plain Cargo build; no I/O is performed.
pub fn catalog() -> &'static [(&'static str, &'static [u8])] {
    EMBEDDED_LIBRARIES
}

/// The declarations every program may use without writing them: the text console.
pub fn builtin_registry() -> Result<contracts::Registry> {
    contracts::parse(crate::text_host::CONTRACT)
}

/// `registry` together with the built-in declarations.
pub fn effective_registry(registry: &contracts::Registry) -> Result<contracts::Registry> {
    registry.with_definitions(&builtin_registry()?)
}

/// Parses declarations exchanged with a host binding, on top of the built-in ones.
pub fn parse_declarations(text: &str) -> Result<contracts::Registry> {
    contracts::parse_with_base(text, &builtin_registry()?)
}

/// Returns whether `path` (`&str`) is reserved by the embedded catalog.
/// An explicitly supplied library may not replace an embedded module.
pub fn contains(path: &str) -> bool {
    catalog().iter().any(|(name, _)| *name == path)
}

/// Adds reachable embedded modules to `modules`, starting from `roots` (import paths).
/// Rejects invalid embedded identities.
/// Existing modules are never overwritten. On failure, the local map may be incomplete.
/// Missing paths are left for the caller's normal dependency/host resolution checks.
#[doc(hidden)]
pub fn complete<'a>(
    modules: &mut BTreeMap<String, Module>,
    roots: impl IntoIterator<Item = &'a String>,
) -> Result<()> {
    let mut pending: Vec<String> = roots.into_iter().cloned().collect();
    let mut visited = BTreeSet::new();
    // Follow only reachable dependencies, visiting each module at most once.
    while let Some(path) = pending.pop() {
        if !visited.insert(path.clone()) {
            continue;
        }
        if let Some(module) = modules.get(&path) {
            pending.extend(module.dependencies.iter().cloned());
            continue;
        }
        let Some((_, bytes)) = catalog().iter().find(|(name, _)| *name == path.as_str()) else {
            continue;
        };
        let module = binary::decode(bytes)?;
        if !module.library
            || module.identity.as_deref() != Some(path.as_str())
            || stdlib::reserved_path(&path)
        {
            return Err("invalid embedded library identity".into());
        }
        pending.extend(module.dependencies.iter().cloned());
        modules.insert(path, module);
    }
    Ok(())
}
