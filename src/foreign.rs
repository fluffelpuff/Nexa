//! Verified foreign-language metadata. This does not start or authorize a runtime.
use crate::*;
use std::collections::{BTreeMap, BTreeSet};

/// Shown by the compiler and the VM whenever VMScript is used without the
/// post-Beta-1 `vmscript` feature.
pub const VMSCRIPT_UNAVAILABLE: &str =
    "VMScript (ScriptRun/VMRun) is not supported by Nexa 1.0.0 Beta 1";

pub(crate) use crate::limits::MAX_FOREIGN_CONTRACTS as MAX_CONTRACTS;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ForeignLanguage {
    Python,
    NodeJs,
    Php,
    Java,
}
impl ForeignLanguage {
    pub const fn build_feature(self) -> &'static str {
        match self {
            Self::Python => "scriptrun-python",
            Self::NodeJs => "scriptrun-nodejs",
            Self::Php => "scriptrun-php",
            Self::Java => "vmrun-java",
        }
    }
    const fn bit(self) -> u8 {
        match self {
            Self::Python => 1,
            Self::NodeJs => 2,
            Self::Php => 4,
            Self::Java => 8,
        }
    }
}

/// The selected native build capabilities, not a guest resource budget.
/// Compiler and VM evaluate their own Cargo features (not Cargo's unified
/// dependency features), so enabling one cannot silently enable the other.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BuildFeatures(u8);
impl BuildFeatures {
    pub const NONE: Self = Self(0);
    pub const ALL: Self = Self(15);
    pub const fn new(python: bool, nodejs: bool, php: bool, java: bool) -> Self {
        Self((python as u8) | ((nodejs as u8) << 1) | ((php as u8) << 2) | ((java as u8) << 3))
    }
    pub const fn bits(self) -> u8 {
        self.0
    }
    pub fn from_bits(bits: u8) -> Result<Self> {
        if bits & !Self::ALL.0 != 0 {
            return Err("invalid foreign build features".into());
        }
        Ok(Self(bits))
    }
    pub const fn supports(self, language: ForeignLanguage) -> bool {
        self.0 & language.bit() != 0
    }
    pub fn require(self, language: ForeignLanguage) -> Result<()> {
        if self.supports(language) {
            Ok(())
        } else if !cfg!(feature = "vmscript") {
            Err(VMSCRIPT_UNAVAILABLE.into())
        } else {
            Err(format!(
                "foreign language not enabled in this build: {}",
                language.build_feature()
            ))
        }
    }
    pub fn verify_module(self, module: &Module) -> Result<()> {
        for binding in &module.execution.foreign_bindings {
            self.require(binding.language)?;
        }
        Ok(())
    }
    pub fn verify_graph(self, module: &Module, libs: &BTreeMap<String, Module>) -> Result<()> {
        self.verify_module(module)?;
        for path in crate::linker::dependency_order(module, libs)? {
            self.verify_module(libs.get(&path).ok_or("missing library")?)
                .map_err(|error| format!("{path}: {error}"))?;
        }
        Ok(())
    }
}

/// Evaluated in the consumer crate, whose physical adapter/ compiler features
/// determine availability. Never enables foreign languages on WASM.
#[macro_export]
macro_rules! foreign_build_features {
    () => {
        $crate::foreign::BuildFeatures::new(
            cfg!(all(
                not(target_arch = "wasm32"),
                feature = "vmscript",
                feature = "scriptrun-python"
            )),
            cfg!(all(
                not(target_arch = "wasm32"),
                feature = "vmscript",
                feature = "scriptrun-nodejs"
            )),
            cfg!(all(
                not(target_arch = "wasm32"),
                feature = "vmscript",
                feature = "scriptrun-php"
            )),
            cfg!(all(
                not(target_arch = "wasm32"),
                feature = "vmscript",
                feature = "vmrun-java"
            )),
        )
    };
}
/// The exact contract consumed by the existing NBP dispatcher. Function IDs
/// are also the host IDs in the compiled module; callback IDs are VM IDs.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ForeignContract {
    pub id: Id,
    pub name: String,
    pub asynchronous: bool,
    pub signature: Signature,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ForeignBinding {
    pub block: Id,
    pub name: String,
    pub namespace: String,
    pub language: ForeignLanguage,
    /// Relative entry file, or fully qualified Java export class.
    pub entry: String,
    /// Source files and generated adapter entry files. No runtime is bundled.
    pub files: BTreeMap<String, Vec<u8>>,
    pub functions: Vec<ForeignContract>,
    pub callbacks: Vec<ForeignContract>,
}

pub fn relative(path: &str) -> Result<String> {
    let path = path.strip_suffix('/').unwrap_or(path);
    if path.is_empty()
        || path.len() > MAX_PATH
        || path.contains('\\')
        || path.contains(':')
        || path.contains('\0')
        || path.split('/').any(|part| {
            part.is_empty()
                || part == "."
                || part == ".."
                || part.ends_with('.')
                || part.ends_with(' ')
                || part
                    .chars()
                    .any(|c| c.is_control() || matches!(c, '<' | '>' | '"' | '|' | '?' | '*'))
                || matches!(
                    part.split('.')
                        .next()
                        .unwrap_or("")
                        .to_ascii_uppercase()
                        .as_str(),
                    "CON"
                        | "PRN"
                        | "AUX"
                        | "NUL"
                        | "COM1"
                        | "COM2"
                        | "COM3"
                        | "COM4"
                        | "COM5"
                        | "COM6"
                        | "COM7"
                        | "COM8"
                        | "COM9"
                        | "LPT1"
                        | "LPT2"
                        | "LPT3"
                        | "LPT4"
                        | "LPT5"
                        | "LPT6"
                        | "LPT7"
                        | "LPT8"
                        | "LPT9"
                )
        })
    {
        return Err("invalid relative foreign file path".into());
    }
    Ok(path.to_owned())
}

/// Internal foreign host aliases include the defining library's identity.
/// The application retains its own namespace, distinct from every library.
pub fn namespace(identity: Option<&str>, name: &str) -> String {
    match identity {
        Some(path) => format!("nexa_foreign/{path}/{name}"),
        None => format!("nexa_foreign/{name}"),
    }
}

/// Reject native runtime metadata for WebAssembly, regardless of build host.
pub fn verify_wasm_target(m: &Module) -> Result<()> {
    if !m.execution.foreign_bindings.is_empty() {
        return Err("foreign binary sections are not supported for the WebAssembly target".into());
    }
    Ok(())
}

/// Apply the same target restriction to every reachable dependency.
pub fn verify_wasm_graph(m: &Module, libs: &BTreeMap<String, Module>) -> Result<()> {
    verify_wasm_target(m)?;
    for path in crate::linker::dependency_order(m, libs)? {
        verify_wasm_target(libs.get(&path).ok_or("missing library")?)
            .map_err(|error| format!("{path}: {error}"))?;
    }
    Ok(())
}

pub(crate) fn verify(m: &Module) -> Result<()> {
    if cfg!(target_arch = "wasm32") {
        verify_wasm_target(m)?;
    }
    let bindings = &m.execution.foreign_bindings;
    if bindings.is_empty() {
        return Ok(());
    }
    // The verifier runs for every decoded or linked module, so this rejects
    // precompiled VMScript on all VM entry points.
    if !cfg!(feature = "vmscript") {
        return Err(VMSCRIPT_UNAVAILABLE.into());
    }
    if m.execution.source_features.is_none() || (m.library && m.identity.is_none()) {
        return Err("foreign binary sections require a native source module".into());
    }
    limits::count16(bindings.len()).map_err(|_| "foreign block count overflow")?;
    let mut blocks = BTreeSet::new();
    let mut registry = contracts::Registry::default();
    let mut total = 0usize;
    for b in bindings {
        if !valid_name(&b.name)
            || b.namespace != namespace(m.identity.as_deref(), &b.name)
            || !valid_import_path(&b.namespace)
            || b.block != Id::symbol("foreign-block", &b.namespace)
            || !blocks.insert(b.block)
            || b.files.is_empty()
            || limits::count16(b.files.len()).is_err()
            || b.functions.is_empty()
            || b.functions.len() > MAX_CONTRACTS
            || b.callbacks.len() > MAX_CONTRACTS
        {
            return Err("invalid foreign binding".into());
        }
        let entry = match b.language {
            ForeignLanguage::Java => {
                if !b.entry.split('.').all(valid_name) {
                    return Err("invalid foreign Java class".into());
                }
                format!("{}.java", b.entry.replace('.', "/"))
            }
            _ => b.entry.clone(),
        };
        if !b.files.contains_key(&entry) {
            return Err("missing foreign entry file".into());
        }
        let mut paths = BTreeSet::new();
        let mut bytes = 0usize;
        for (path, data) in &b.files {
            if relative(path)? != *path {
                return Err("noncanonical foreign file path".into());
            }
            let key = path.to_lowercase();
            if paths.iter().any(|name: &String| {
                name == &key
                    || name.starts_with(&format!("{key}/"))
                    || key.starts_with(&format!("{name}/"))
            }) {
                return Err("conflicting foreign file path".into());
            }
            paths.insert(key);
            limits::size32(data.len()).map_err(|_| "foreign file size overflow")?;
            bytes =
                limits::add_size(bytes, data.len()).map_err(|_| "foreign source size overflow")?;
        }
        total = limits::add_size(total, bytes).map_err(|_| "foreign source size overflow")?;
        for c in &b.functions {
            if c.id != Id::symbol(&b.namespace, &c.name) || c.signature.args.len() > MAX_CONTRACTS {
                return Err("invalid foreign export contract".into());
            }
            registry.register_function(HostFunction {
                id: c.id,
                alias: b.namespace.clone(),
                name: c.name.clone(),
                signature: c.signature.clone(),
            })?;
        }
        for h in m
            .hosts
            .iter()
            .filter(|h| h.alias == b.namespace || b.functions.iter().any(|c| c.id == h.id))
        {
            if h.alias != b.namespace
                || !b
                    .functions
                    .iter()
                    .any(|c| c.id == h.id && c.name == h.name && c.signature == h.signature)
            {
                return Err("foreign host contract mismatch".into());
            }
        }
        let mut callbacks = BTreeSet::new();
        for c in &b.callbacks {
            if !callbacks.insert(c.id)
                || c.signature.args.len() > MAX_CONTRACTS
                || !m.functions.iter().any(|f| {
                    f.id == c.id
                        && f.name == c.name
                        && f.owner.is_none()
                        && f.signature == c.signature
                        && f.asynchronous == c.asynchronous
                })
                || m.execution.vstacks.iter().any(|d| d.entry == c.id)
            {
                return Err("invalid foreign callback contract".into());
            }
        }
        for op in m.functions.iter().flat_map(|f| &f.code) {
            if let Op::CallHost(id) | Op::AwaitHost(id) = op {
                if let Some(c) = b.functions.iter().find(|c| c.id == *id) {
                    if c.asynchronous != matches!(op, Op::AwaitHost(_)) {
                        return Err("foreign call mode mismatch".into());
                    }
                }
            }
        }
    }
    Ok(())
}
