//! Explicit version bindings for public library symbols; no source syntax changes.
use nexa::{valid_name, verifier, FunctionExport, Module, Result, SymbolVersion};
use std::collections::{BTreeMap, BTreeSet};

fn version(text: &str) -> Result<SymbolVersion> {
    fn part(s: &str) -> Result<u64> {
        if s.is_empty()
            || !s.bytes().all(|b| b.is_ascii_digit())
            || (s.len() > 1 && s.starts_with('0'))
        {
            return Err("expected numeric symbol version MAJOR.MINOR".into());
        }
        s.parse()
            .map_err(|_| "symbol version component out of range".into())
    }
    let (major, minor) = text
        .split_once('.')
        .ok_or("expected symbol version MAJOR.MINOR")?;
    Ok(SymbolVersion {
        major: part(major)?,
        minor: part(minor)?,
    })
}

/// A configured public name, version and default selection for one declaration.
#[derive(Clone, Debug)]
pub(crate) struct ContractBinding {
    pub name: String,
    pub version: SymbolVersion,
    pub default: bool,
}

#[derive(Default)]
pub(crate) struct ContractConfig {
    pub types: BTreeMap<String, ContractBinding>,
    pub components: BTreeMap<String, ContractBinding>,
    pub interface_variants: BTreeMap<String, Vec<String>>,
}

impl ContractConfig {
    /// Separates contract directives from the existing callable export syntax.
    pub(crate) fn parse(text: &str) -> Result<(Self, String)> {
        let mut result = Self::default();
        let mut functions = String::new();
        for (index, line) in text.lines().enumerate() {
            let fields: Vec<_> = line
                .split('#')
                .next()
                .unwrap_or("")
                .split_whitespace()
                .collect();
            if fields.first() == Some(&"interface-variants") {
                functions.push('\n');
                if fields.len() < 2 || !valid_name(fields[1]) {
                    return Err(format!("export configuration line {}: expected interface-variants IMPLEMENTATION [TYPE ...]", index + 1));
                }
                let variants: Vec<_> = fields[2..].iter().map(|name| (*name).to_owned()).collect();
                if variants.iter().collect::<BTreeSet<_>>().len() != variants.len()
                    || result
                        .interface_variants
                        .insert(fields[1].to_owned(), variants)
                        .is_some()
                {
                    return Err(format!(
                        "export configuration line {}: duplicate interface variant or directive",
                        index + 1
                    ));
                }
                continue;
            }
            // Preserve a previously valid callable mapping whose public name is
            // literally `type` or `component` and whose second field is a version.
            let contract_line = fields.len() >= 4
                && !(fields.len() == 4 && fields[3] == "default" && version(fields[1]).is_ok());
            let target = match fields.first().copied() {
                Some("type") if contract_line => &mut result.types,
                Some("component") if contract_line => &mut result.components,
                _ => {
                    functions.push_str(line);
                    functions.push('\n');
                    continue;
                }
            };
            // Preserve original line numbering in function-config errors.
            functions.push('\n');
            let error =
                |message: &str| format!("export configuration line {}: {message}", index + 1);
            if !(fields.len() == 4 || (fields.len() == 5 && fields[4] == "default"))
                || !valid_name(fields[1])
                || !valid_name(fields[3])
                || fields[1].starts_with("_nexa_")
                || (fields[0] == "component" && fields[1] == "Main")
            {
                return Err(error(
                    "expected type/component PUBLIC_NAME MAJOR.MINOR IMPLEMENTATION [default]",
                ));
            }
            let binding = ContractBinding {
                name: fields[1].to_owned(),
                version: version(fields[2]).map_err(|e| error(&e))?,
                default: fields.len() == 5,
            };
            if target.insert(fields[3].to_owned(), binding).is_some() {
                return Err(error("duplicate contract implementation"));
            }
        }
        Ok((result, functions))
    }
}

/// Each nonempty line is `PUBLIC_NAME MAJOR.MINOR IMPLEMENTATION [default]`.
/// A `#` starts a comment. Configured implementation names replace their implicit
/// exports; unmentioned implementations retain their existing exports. The optional
/// default marker selects the version visible to new source-level imports.
/// Returns an error without modifying the module if the configuration is invalid.
pub fn apply(module: &mut Module, text: &str) -> Result<()> {
    if !module.library {
        return Err("export configuration requires library output".into());
    }
    verifier::verify(module)?;
    let functions: BTreeMap<_, _> = module
        .functions
        .iter()
        .filter(|f| f.exported && f.owner.is_none())
        .map(|f| (f.name.as_str(), f))
        .collect();
    let mut replaced = BTreeSet::new();
    let mut configured = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let line = line.split('#').next().unwrap_or("");
        let fields: Vec<_> = line.split_whitespace().collect();
        if fields.is_empty() {
            continue;
        }
        let error = |message: &str| format!("export configuration line {}: {message}", index + 1);
        if !(fields.len() == 3 || (fields.len() == 4 && fields[3] == "default")) {
            return Err(error(
                "expected PUBLIC_NAME MAJOR.MINOR IMPLEMENTATION [default]",
            ));
        }
        if !valid_name(fields[0]) || !valid_name(fields[2]) {
            return Err(error("invalid symbol or implementation name"));
        }
        let version = version(fields[1]).map_err(|e| error(&e))?;
        let function = functions
            .get(fields[2])
            .ok_or_else(|| error("implementation must be an exported module-level function"))?;
        replaced.insert(function.id);
        configured.push(FunctionExport {
            name: fields[0].to_owned(),
            version,
            target: function.id,
            default: fields.len() == 4,
            asynchronous: function.asynchronous,
            signature: function.signature.clone(),
        });
    }
    if configured.is_empty() {
        return Ok(());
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
