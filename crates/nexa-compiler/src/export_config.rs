//! Public names and versions that `[version ...]` and `[variants ...]` lines give the
//! exported declarations of a library.
use nexa::{verifier, FunctionExport, Module, Result, SymbolVersion};
use std::collections::{BTreeMap, BTreeSet};

/// The public name, version and default selection of one declaration.
#[derive(Clone, Debug)]
pub(crate) struct ContractBinding {
    pub name: String,
    pub version: SymbolVersion,
    pub default: bool,
}

/// Bindings by the name the declaration has in the source.
#[derive(Default)]
pub(crate) struct ContractConfig {
    pub types: BTreeMap<String, ContractBinding>,
    pub components: BTreeMap<String, ContractBinding>,
    pub interface_variants: BTreeMap<String, Vec<String>>,
    pub functions: BTreeMap<String, ContractBinding>,
}

/// Replaces the exports of the functions in `functions`; other exported functions keep
/// theirs. Leaves `module` unchanged if the result is invalid.
pub(crate) fn apply(
    module: &mut Module,
    functions: &BTreeMap<String, ContractBinding>,
) -> Result<()> {
    if functions.is_empty() {
        return Ok(());
    }
    let exported: BTreeMap<_, _> = module
        .functions
        .iter()
        .filter(|f| f.exported && f.owner.is_none())
        .map(|f| (f.name.as_str(), f))
        .collect();
    let mut replaced = BTreeSet::new();
    let mut configured = Vec::new();
    for (implementation, binding) in functions {
        let function = exported.get(implementation.as_str()).ok_or_else(|| {
            format!("[version] needs an exported module-level function: {implementation}")
        })?;
        replaced.insert(function.id);
        configured.push(FunctionExport {
            name: binding.name.clone(),
            version: binding.version,
            target: function.id,
            default: binding.default,
            asynchronous: function.asynchronous,
            signature: function.signature.clone(),
        });
    }
    let mut candidate = module.clone();
    candidate
        .function_exports
        .retain(|e| !replaced.contains(&e.target));
    candidate.function_exports.extend(configured);
    verifier::verify(&candidate)?;
    module.function_exports = candidate.function_exports;
    Ok(())
}
