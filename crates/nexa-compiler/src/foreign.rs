//! Source-level ScriptRun/VMRun bindings. Native module compilation can
//! embed these bindings in NXBC; the explicit binding API also returns them separately.
use super::*;
use std::{io::Read, path::Path};

use nexa::limits::{
    add_size, count16, size32, MAX_FOREIGN_CONTRACTS as MAX_CONTRACTS, MAX_FOREIGN_FILE_BYTES,
};

use nexa::foreign::relative;
pub use nexa::foreign::{ForeignBinding, ForeignContract, ForeignLanguage};

trait ForeignLanguageFiles {
    fn extension(self) -> &'static str;
    fn source_file(self, path: &str) -> bool;
}
impl ForeignLanguageFiles for ForeignLanguage {
    fn extension(self) -> &'static str {
        match self {
            Self::Python => "py",
            Self::NodeJs => "cjs",
            Self::Php => "php",
            Self::Java => "java",
        }
    }
    fn source_file(self, path: &str) -> bool {
        let ext = Path::new(path).extension().and_then(|v| v.to_str());
        ext == Some(self.extension()) || (self == Self::NodeJs && ext == Some("js"))
    }
}

/// In-memory compiler result; the caller must keep these bindings alongside
/// the verified module. The ordinary NXBC-only API cannot discard them.
#[derive(Clone, Debug)]
pub struct ForeignCompilation {
    pub module: Module,
    pub bindings: Vec<ForeignBinding>,
    pub registry: contracts::Registry,
}

pub(super) struct Block {
    pub name: String,
    language: ForeignLanguage,
    exports: Vec<ForeignContract>,
    callbacks: Vec<String>,
    files: BTreeMap<String, Vec<u8>>,
}

fn parser(text: &str, disabled: &[String]) -> Result<Parser> {
    Ok(Parser {
        t: lex(text)?,
        p: 0,
        instance_handlers: vec![],
        instance_handler_prefix: 0,
        disabled_features: disabled.to_vec(),
        source: 0,
        lines: vec![],
    })
}

fn path_operand(text: &str, disabled: &[String]) -> Result<String> {
    let mut p = parser(text, disabled)?;
    let Tok::Str(path) = p.next() else {
        return Err("expected #file path string".into());
    };
    if p.peek() != &Tok::End {
        return Err("trailing #file operand".into());
    }
    Ok(path)
}

fn insert(files: &mut BTreeMap<String, Vec<u8>>, path: String, data: Vec<u8>) -> Result<()> {
    let path = relative(&path)?;
    let key = path.to_lowercase();
    if files.keys().any(|name| {
        let name = name.to_lowercase();
        name == key || name.starts_with(&format!("{key}/")) || key.starts_with(&format!("{name}/"))
    }) {
        return Err(format!("conflicting foreign file path {path}"));
    }
    count16(add_size(files.len(), 1)?).map_err(|_| "foreign file count overflow")?;
    size32(data.len()).map_err(|_| "foreign file size overflow")?;
    files.insert(path, data);
    Ok(())
}

fn include(files: &mut BTreeMap<String, Vec<u8>>, directory: &Path, path: &str) -> Result<()> {
    let path = relative(path)?;
    let mut source = directory.to_path_buf();
    // Do not follow links anywhere below the source directory, even when an
    // explicitly requested file is reached through an intermediate link.
    for component in path.split('/') {
        source.push(component);
        if std::fs::symlink_metadata(&source)
            .map_err(|e| e.to_string())?
            .file_type()
            .is_symlink()
        {
            return Err("symbolic links are not foreign sources".into());
        }
    }
    let root = std::fs::symlink_metadata(&source).map_err(|e| e.to_string())?;
    let mut pending = vec![(source, if root.is_dir() { String::new() } else { path })];
    while let Some((source, name)) = pending.pop() {
        let metadata = std::fs::symlink_metadata(&source).map_err(|e| e.to_string())?;
        if metadata.is_dir() {
            for entry in std::fs::read_dir(&source).map_err(|e| e.to_string())? {
                let entry = entry.map_err(|e| e.to_string())?;
                let leaf = entry
                    .file_name()
                    .into_string()
                    .map_err(|_| "foreign filename is not UTF-8")?;
                let child = if name.is_empty() {
                    leaf
                } else {
                    format!("{name}/{leaf}")
                };
                relative(&child)?;
                pending.push((entry.path(), child));
            }
        } else if metadata.is_file() {
            if metadata.len() > u64::from(MAX_FOREIGN_FILE_BYTES) {
                return Err("foreign file size overflow".into());
            }
            let mut data = Vec::new();
            std::fs::File::open(&source)
                .map_err(|e| e.to_string())?
                .take(u64::from(MAX_FOREIGN_FILE_BYTES) + 1)
                .read_to_end(&mut data)
                .map_err(|e| e.to_string())?;
            insert(files, name, data)?;
        } else {
            return Err("foreign source must be a regular file or directory".into());
        }
    }
    Ok(())
}

fn export(text: &str, disabled: &[String]) -> Result<ForeignContract> {
    let mut p = parser(text, disabled)?;
    let asynchronous = p.word("async");
    if asynchronous {
        p.require_feature("async")?;
    }
    if !p.word("fn") {
        return Err("expected #export [async] fn".into());
    }
    let name = p.name()?;
    let params = p.params()?;
    let mut names = BTreeSet::new();
    if params.len() > MAX_CONTRACTS || params.iter().any(|(n, _)| !names.insert(n.clone())) {
        return Err("invalid foreign parameter list".into());
    }
    let result = if p.peek() == &Tok::Sym(";") || p.word("void") {
        None
    } else {
        Some(p.ty()?)
    };
    p.expect(";")?;
    if p.peek() != &Tok::End {
        return Err("trailing #export declaration".into());
    }
    Ok(ForeignContract {
        id: Id::symbol("foreign-unresolved", &name),
        name,
        asynchronous,
        signature: Signature {
            args: params.into_iter().map(|(_, t)| t).collect(),
            result,
        },
    })
}

pub(super) fn directive_language(kind: &str, name: &str) -> Result<ForeignLanguage> {
    match (kind, name) {
        ("scriptrun", "python") => Ok(ForeignLanguage::Python),
        ("scriptrun", "nodejs") => Ok(ForeignLanguage::NodeJs),
        ("scriptrun", "php") => Ok(ForeignLanguage::Php),
        ("vmrun", "java") => Ok(ForeignLanguage::Java),
        _ => Err("unsupported foreign language directive".into()),
    }
}

pub(super) fn parse(
    kind: &str,
    header: &str,
    lines: &[String],
    directory: Option<&Path>,
    disabled: &[String],
) -> Result<Block> {
    let mut p = parser(header, disabled)?;
    let language = directive_language(kind, &p.name()?)?;
    let name = p.name()?;
    let mut callbacks = Vec::new();
    if p.word("callbacks") {
        p.expect("(")?;
        if !p.sym(")") {
            loop {
                let n = p.name()?;
                if callbacks.contains(&n) || callbacks.len() >= MAX_CONTRACTS {
                    return Err("invalid foreign callback list".into());
                }
                callbacks.push(n);
                if p.sym(")") {
                    break;
                }
                p.expect(",")?;
            }
        }
    }
    if p.peek() != &Tok::End {
        return Err("trailing foreign block header".into());
    }
    let mut files = BTreeMap::new();
    let mut exports = Vec::<ForeignContract>::new();
    let mut inline: Option<(String, Vec<u8>)> = None;
    let mut explicit = false;
    let finish = |files: &mut BTreeMap<String, Vec<u8>>,
                  inline: &mut Option<(String, Vec<u8>)>|
     -> Result<()> {
        if let Some((path, mut data)) = inline.take() {
            if language == ForeignLanguage::Php
                && language.source_file(&path)
                && !data.as_slice().trim_ascii_start().starts_with(b"<?php")
            {
                let mut tagged = b"<?php\n".to_vec();
                tagged.extend_from_slice(&data);
                data = tagged;
            }
            insert(files, path, data)?;
        }
        Ok(())
    };
    for line in lines {
        let (word, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
        match word {
            "#export" => {
                let c = export(rest.trim(), disabled)?;
                if exports.iter().any(|x| x.name == c.name) || exports.len() >= MAX_CONTRACTS {
                    return Err("invalid foreign export list".into());
                }
                exports.push(c);
            }
            "#file" => {
                finish(&mut files, &mut inline)?;
                explicit = true;
                let rest = rest.trim();
                if let Some(rest) = rest
                    .strip_prefix("from")
                    .filter(|s| s.starts_with(char::is_whitespace))
                {
                    include(
                        &mut files,
                        directory.ok_or("#file from requires a source directory")?,
                        &path_operand(rest.trim(), disabled)?,
                    )?;
                } else {
                    let path = relative(&path_operand(rest, disabled)?)?;
                    inline = Some((path, Vec::new()));
                }
            }
            "#scriptrun" | "#vmrun" => return Err("nested foreign-language block".into()),
            _ => {
                if inline.is_none() {
                    if line.trim().is_empty() {
                        continue;
                    }
                    if explicit {
                        return Err(
                            "foreign source after #file from requires an inline #file".into()
                        );
                    }
                    inline = Some((format!("{name}.{}", language.extension()), Vec::new()));
                }
                let data = &mut inline.as_mut().unwrap().1;
                let len = add_size(add_size(data.len(), line.len())?, 1)?;
                size32(len).map_err(|_| "foreign file size overflow")?;
                data.extend_from_slice(line.as_bytes());
                data.push(b'\n');
            }
        }
    }
    finish(&mut files, &mut inline)?;
    if exports.is_empty() || files.is_empty() {
        return Err("foreign block requires exports and source files".into());
    }
    Ok(Block {
        name,
        language,
        exports,
        callbacks,
        files,
    })
}

impl Block {
    pub(super) fn namespace(&self, identity: Option<&str>) -> String {
        nexa::foreign::namespace(identity, &self.name)
    }

    pub(super) fn bind(
        mut self,
        identity: Option<&str>,
        types: &BTreeMap<String, Type>,
        registry: &mut contracts::Registry,
    ) -> Result<ForeignBinding> {
        let namespace = self.namespace(identity);
        let candidates: Vec<_> = self
            .files
            .keys()
            .filter(|path| self.language.source_file(path))
            .cloned()
            .collect();
        let named: Vec<_> = candidates
            .iter()
            .filter(|path| {
                Path::new(path.as_str())
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .is_some_and(|s| s.eq_ignore_ascii_case(&self.name))
            })
            .collect();
        let source = if named.len() == 1 {
            (*named[0]).clone()
        } else if named.is_empty() && candidates.len() == 1 {
            candidates[0].clone()
        } else {
            return Err(format!(
                "ambiguous or missing foreign entry file for {}",
                self.name
            ));
        };
        let mut functions = Vec::new();
        for mut c in self.exports {
            c.id = Id::symbol(&namespace, &c.name);
            c.signature = Signature {
                args: c
                    .signature
                    .args
                    .iter()
                    .map(|t| resolve_type(t, types, &mut vec![]))
                    .collect::<Result<_>>()?,
                result: c
                    .signature
                    .result
                    .as_ref()
                    .map(|t| resolve_type(t, types, &mut vec![]))
                    .transpose()?,
            };
            if c.signature
                .args
                .iter()
                .chain(c.signature.result.iter())
                .any(Type::contains_reference)
            {
                return Err(
                    "foreign reference contracts require the reference-capable VM call path".into(),
                );
            }
            registry.register_function(HostFunction {
                id: c.id,
                alias: namespace.clone(),
                name: c.name.clone(),
                signature: c.signature.clone(),
            })?;
            functions.push(c);
        }
        let entry = match self.language {
            ForeignLanguage::Python => source,
            ForeignLanguage::NodeJs => {
                // The original CommonJS module supplies the implementations.
                // Do not wrap the functions themselves (arity/async must survive).
                let entry = "__nexa_binding.cjs".to_owned();
                let mut wrapper = format!(
                    "const source = require({});\nmodule.exports = Object.create(null);\n",
                    quoted(&format!("./{source}"))
                );
                for c in &functions {
                    wrapper.push_str(&format!(
                        "module.exports[\"{0}\"] = source[\"{0}\"];\n",
                        c.name
                    ));
                }
                insert(&mut self.files, entry.clone(), wrapper.into_bytes())?;
                entry
            }
            ForeignLanguage::Php => {
                // Explicit PHP return maps remain untouched; named functions
                // are a fallback. Only inline source can omit the opening tag.
                let entry = "__nexa_binding.php".to_owned();
                let mut wrapper = format!(
                    "<?php\n$__nexa_source = require __DIR__ . {};\nreturn [\n",
                    php_quote(&format!("/{source}"))
                );
                for c in &functions {
                    wrapper.push_str(&format!("    '{0}' => is_array($__nexa_source) ? ($__nexa_source['{0}'] ?? null) : \\Closure::fromCallable('{0}'),\n", c.name));
                }
                wrapper.push_str("];\n");
                insert(&mut self.files, entry.clone(), wrapper.into_bytes())?;
                entry
            }
            ForeignLanguage::Java => {
                // Java entry class follows its package-relative file path.
                let class = source
                    .strip_suffix(".java")
                    .ok_or("invalid Java entry")?
                    .replace('/', ".");
                if !class.split('.').all(valid_name) {
                    return Err("invalid Java export class".into());
                }
                class
            }
        };
        // Callback signatures are filled from the final verified Nexa module,
        // not from foreign source or names supplied by a peer.
        let callbacks = self
            .callbacks
            .into_iter()
            .map(|name| ForeignContract {
                id: Id::symbol("function", &name),
                name,
                asynchronous: false,
                signature: Signature {
                    args: vec![],
                    result: None,
                },
            })
            .collect();
        Ok(ForeignBinding {
            block: Id::symbol("foreign-block", &namespace),
            name: self.name,
            namespace,
            language: self.language,
            entry,
            files: self.files,
            functions,
            callbacks,
        })
    }
}

fn quoted(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}
fn php_quote(text: &str) -> String {
    format!("'{}'", text.replace('\\', "\\\\").replace('\'', "\\'"))
}

pub(super) fn finalize(bindings: &mut [ForeignBinding], module: &Module) -> Result<()> {
    for binding in bindings {
        for callback in &mut binding.callbacks {
            let f = module
                .functions
                .iter()
                .find(|f| f.id == callback.id && f.name == callback.name && f.owner.is_none())
                .ok_or_else(|| format!("unknown foreign callback {}", callback.name))?;
            if module.execution.vstacks.iter().any(|d| d.entry == f.id) {
                return Err("foreign callback cannot be a V-Stack entry".into());
            }
            if f.signature.args.len() > MAX_CONTRACTS {
                return Err("foreign callback argument limit".into());
            }
            callback.signature = f.signature.clone();
            callback.asynchronous = f.asynchronous;
        }
        for f in &module.functions {
            for op in &f.code {
                if let Op::CallHost(id) | Op::AwaitHost(id) = op {
                    if let Some(c) = binding.functions.iter().find(|c| c.id == *id) {
                        if c.asynchronous != matches!(op, Op::AwaitHost(_)) {
                            return Err(format!("foreign execution mode mismatch: {}", c.name));
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

// VMScript is not part of Beta 1; run with `--features vmscript`.
#[cfg(all(test, feature = "vmscript"))]
mod tests {
    use super::*;

    fn compile(src: &str) -> Result<ForeignCompilation> {
        compile_foreign_bindings(
            &[src],
            &[],
            &contracts::Registry::default(),
            Language::PlusPlus,
            &[],
            &[],
            &[],
            nexa::foreign::BuildFeatures::ALL,
        )
    }

    #[test]
    fn inline_python_and_callback_contract() {
        let source = concat!(
            "#scriptrun python Calculator callbacks(Double)\n",
            "\t#export fn Add(int a, int b) int;\n",
            "\tdef Add(a, b):\n",
            "\t    # This is Python, not a Nexa directive.\n",
            "\t    return nexa.Double(a + b)\n",
            "#end\n",
            "fn Double(int v) int {\n\treturn v * 2;\n}\n",
            "fn Main() {\n\tint v = Calculator::Add(20, 22);\n}\n"
        );
        assert_eq!(formatter::format(source).unwrap(), source);
        let result = compile(source).unwrap();
        let binding = &result.bindings[0];
        assert_eq!(binding.language, ForeignLanguage::Python);
        assert_eq!(binding.entry, "Calculator.py");
        assert_eq!(
            binding.functions[0].signature,
            Signature {
                args: vec![Type::Int, Type::Int],
                result: Some(Type::Int)
            }
        );
        assert_eq!(
            binding.callbacks[0].signature,
            Signature {
                args: vec![Type::Int],
                result: Some(Type::Int)
            }
        );
        assert_eq!(binding.callbacks[0].id, Id::symbol("function", "Double"));
        assert!(result
            .module
            .functions
            .iter()
            .flat_map(|f| f.code.iter())
            .any(|op| matches!(op, Op::CallHost(id) if *id == binding.functions[0].id)));
        assert!(result.registry.function(binding.functions[0].id).is_some());
        assert!(String::from_utf8_lossy(&binding.files["Calculator.py"])
            .contains("\n    return nexa.Double"));
        assert_eq!(
            compile_named_for_language(
                &[source],
                false,
                None,
                &[],
                &contracts::Registry::default(),
                Language::PlusPlus
            )
            .is_ok(),
            nexa::foreign_build_features!().supports(ForeignLanguage::Python)
        );
    }

    #[test]
    fn foreign_binary_roundtrip_and_contract_validation() {
        let source = concat!(
            "#scriptrun python Calculator callbacks(Double)\n",
            "\t#export fn Add(int a, int b) int;\n",
            "\tdef Add(a, b):\n\t\treturn nexa.Double(a + b)\n#end\n",
            "fn Double(int v) int {\n\treturn v * 2;\n}\n",
            "fn Main() {\n\tint v = Calculator::Add(20, 22);\n}\n"
        );
        let result = compile(source).unwrap();
        let mut module = result.module;
        module.execution.foreign_bindings = result.bindings;
        let bytes = binary::encode(&module).unwrap();
        assert_eq!(binary::decode(&bytes).unwrap(), module);
        assert_eq!(
            binary::encode(&binary::decode(&bytes).unwrap()).unwrap(),
            bytes
        );
        assert!(binary::decode(&bytes[..bytes.len() - 1]).is_err());
        let mut tampered = bytes.clone();
        let entry = b"Calculator.py";
        let path = tampered
            .windows(entry.len())
            .rposition(|window| window == entry)
            .unwrap();
        tampered[path..path + entry.len()].copy_from_slice(b"../badfile.py");
        assert!(binary::decode(&tampered).is_err());
        let mut invalid = module.clone();
        invalid.execution.foreign_bindings[0].callbacks[0].asynchronous = true;
        assert!(binary::encode(&invalid).is_err());
        let mut invalid = module.clone();
        invalid.execution.foreign_bindings[0].functions[0].asynchronous = true;
        assert!(binary::encode(&invalid).is_err());
        let mut invalid = module.clone();
        invalid.execution.foreign_bindings[0]
            .files
            .insert("../bad.py".into(), vec![1]);
        assert!(binary::encode(&invalid).is_err());
        let mut invalid = module;
        invalid.execution.foreign_bindings[0].entry = "missing.py".into();
        assert!(binary::encode(&invalid).is_err());
    }

    #[test]
    fn application_binary_keeps_plain_output_and_respects_build_feature() {
        let registry = contracts::Registry::default();
        let source = "fn Main() {}\n";
        let old =
            compile_named_for_language(&[source], false, None, &[], &registry, Language::PlusPlus)
                .unwrap();
        let new = compile_application_binary(
            &[source],
            &[],
            &registry,
            Language::PlusPlus,
            &[],
            &[],
            &[],
        )
        .unwrap();
        assert_eq!(binary::encode(&old).unwrap(), binary::encode(&new).unwrap());
        let source = concat!(
            "#scriptrun python Calculator\n\t#export fn Add(int a, int b) int;\n",
            "\tdef Add(a, b):\n\t\treturn a + b\n#end\nfn Main() {}\n"
        );
        let result = compile_application_binary(
            &[source],
            &[],
            &registry,
            Language::PlusPlus,
            &[],
            &[],
            &[],
        );
        if cfg!(all(
            feature = "scriptrun-python",
            not(target_arch = "wasm32")
        )) {
            let module = result.unwrap();
            assert_eq!(
                binary::decode(&binary::encode(&module).unwrap())
                    .unwrap()
                    .execution
                    .foreign_bindings
                    .len(),
                1
            );
        } else {
            assert!(result.is_err());
        }
    }

    #[test]
    #[cfg(not(feature = "without-dynlibs"))]
    fn dynlib_foreign_exports_stay_internal_and_wasm_rejects_dependencies() {
        let registry = contracts::Registry::default();
        let source = concat!(
            "#scriptrun python Calculator callbacks(Callback)\n",
            "\t#export fn Next() int;\n\tdef Next(): return nexa.Callback()\n#end\n",
            "fn Callback() int {\n\treturn 42;\n}\n",
            "export fn Run() int {\n\treturn Calculator::Next();\n}\n"
        );
        let compile_lib = |path| {
            compile_with_feature_profile(
                &[source],
                true,
                Some(path),
                &[],
                &registry,
                Language::PlusPlus,
                None,
                Some("PublicRun 1.0 Run default"),
                &[],
                &[],
                &[],
            )
        };
        let first = compile_lib("demo/first");
        if !cfg!(all(
            feature = "scriptrun-python",
            not(target_arch = "wasm32")
        )) {
            assert!(first.is_err());
            return;
        }
        let first = first.unwrap();
        let second = compile_lib("demo/second").unwrap();
        let binding = &first.execution.foreign_bindings[0];
        assert_eq!(binding.namespace, "nexa_foreign/demo/first/Calculator");
        assert_ne!(binding.block, second.execution.foreign_bindings[0].block);
        assert_ne!(
            binding.functions[0].id,
            second.execution.foreign_bindings[0].functions[0].id
        );
        assert_eq!(binding.callbacks[0].name, "Callback");
        assert_eq!(first.function_exports.len(), 1);
        assert_eq!(first.function_exports[0].name, "PublicRun");
        let bytes = binary::encode(&first).unwrap();
        assert_eq!(binary::decode(&bytes).unwrap(), first);
        let mut wrong_owner = first.clone();
        wrong_owner.identity = Some("demo/second".into());
        assert!(binary::encode(&wrong_owner).is_err());
        let mut libs = vec![("demo/first".into(), bytes)];
        let middle =
            "@use demo::first\nexport fn Forward() int {\n\treturn first::PublicRun();\n}\n";
        let app = "@use demo::middle\nfn Main() {\n\tint n = middle::Forward();\n}\n";
        let direct = "@use demo::first\nfn Main() {\n\tint n = first::PublicRun();\n}\n";
        let hidden = "@use demo::first\nfn Main() {\n\tint n = first::Next();\n}\n";
        let err = compile_for_wasm(
            &[direct],
            false,
            None,
            &libs,
            &registry,
            Language::PlusPlus,
            None,
            None,
            &[],
            &[],
            &[],
        )
        .unwrap_err();
        assert!(
            err.contains("not supported for the WebAssembly target"),
            "{err}"
        );
        assert!(compile_application_binary(
            &[hidden],
            &libs,
            &registry,
            Language::PlusPlus,
            &[],
            &[],
            &[]
        )
        .is_err());
        let err = compile_for_wasm(
            &[middle],
            true,
            Some("demo/middle"),
            &libs,
            &registry,
            Language::PlusPlus,
            None,
            None,
            &[],
            &[],
            &[],
        )
        .unwrap_err();
        assert!(
            err.contains("not supported for the WebAssembly target"),
            "{err}"
        );
        let middle = compile_named_for_language(
            &[middle],
            true,
            Some("demo/middle"),
            &libs,
            &registry,
            Language::PlusPlus,
        )
        .unwrap();
        assert!(middle.execution.foreign_bindings.is_empty());
        libs.push(("demo/middle".into(), binary::encode(&middle).unwrap()));
        let native =
            compile_application_binary(&[app], &libs, &registry, Language::PlusPlus, &[], &[], &[])
                .unwrap();
        assert!(native.execution.foreign_bindings.is_empty());
        let err = compile_for_wasm(
            &[app],
            false,
            None,
            &libs,
            &registry,
            Language::PlusPlus,
            None,
            None,
            &[],
            &[],
            &[],
        )
        .unwrap_err();
        assert!(err.contains("demo/first: foreign binary sections"), "{err}");
        // Unused supplied libraries do not enter the compiled dependency graph.
        assert!(compile_for_wasm(
            &["fn Main() {}\n"],
            false,
            None,
            &libs,
            &registry,
            Language::PlusPlus,
            None,
            None,
            &[],
            &[],
            &[]
        )
        .is_ok());
    }

    #[test]
    #[cfg(not(feature = "without-dynlibs"))]
    fn dynlib_language_build_features() {
        let registry = contracts::Registry::default();
        for (header, implementation, enabled) in [
            (
                "#scriptrun python",
                "def Next(): return 42",
                cfg!(feature = "scriptrun-python"),
            ),
            (
                "#scriptrun nodejs",
                "exports.Next = () => 42n;",
                cfg!(feature = "scriptrun-nodejs"),
            ),
            (
                "#scriptrun php",
                "function Next() { return 42; }",
                cfg!(feature = "scriptrun-php"),
            ),
            (
                "#vmrun java",
                "public class Calculator { public static long Next() { return 42; } }",
                cfg!(feature = "vmrun-java"),
            ),
        ] {
            let source = format!("{header} Calculator\n\t#export fn Next() int;\n\t{implementation}\n#end\nexport fn Run() int {{\n\treturn Calculator::Next();\n}}\n");
            let result = compile_named_for_language(
                &[&source],
                true,
                Some("demo/calculator"),
                &[],
                &registry,
                Language::PlusPlus,
            );
            assert_eq!(
                result.is_ok(),
                enabled && !cfg!(target_arch = "wasm32"),
                "{header}: {result:?}"
            );
            if let Ok(module) = result {
                assert_eq!(module.execution.foreign_bindings.len(), 1);
                assert_eq!(
                    binary::decode(&binary::encode(&module).unwrap()).unwrap(),
                    module
                );
            }
        }
    }

    #[test]
    fn native_compiler_apis_enforce_selected_languages() {
        let registry = contracts::Registry::default();
        let build = nexa::foreign_build_features!();
        for (header, implementation, language) in [
            (
                "#scriptrun python",
                "def Next(): return 42",
                ForeignLanguage::Python,
            ),
            (
                "#scriptrun nodejs",
                "exports.Next = () => 42n;",
                ForeignLanguage::NodeJs,
            ),
            (
                "#scriptrun php",
                "function Next() { return 42; }",
                ForeignLanguage::Php,
            ),
            (
                "#vmrun java",
                "public class Calculator { public static long Next() { return 42; } }",
                ForeignLanguage::Java,
            ),
        ] {
            let source = format!("{header} Calculator\n\t#export fn Next() int;\n\t{implementation}\n#end\nfn Main() {{}}\n");
            let result = compile_application_binary(
                &[&source],
                &[],
                &registry,
                Language::PlusPlus,
                &[],
                &[],
                &[],
            );
            let explicit = compile_with_foreign_bindings(
                &[&source],
                &[],
                &registry,
                Language::PlusPlus,
                &[],
                &[],
                &[],
            );
            assert_eq!(
                result.is_ok(),
                build.supports(language),
                "{header}: {result:?}"
            );
            assert_eq!(
                explicit.is_ok(),
                build.supports(language),
                "{header}: {explicit:?}"
            );
            if !build.supports(language) && !cfg!(target_arch = "wasm32") {
                let missing = format!("{header} Calculator\n\t#export fn Next() int;\n\t#file from \"unavailable.file\"\n#end\nfn Main() {{}}\n");
                let err = compile_application_binary(
                    &[&missing],
                    &[],
                    &registry,
                    Language::PlusPlus,
                    &[],
                    &[],
                    &[],
                )
                .unwrap_err();
                assert!(err.contains(language.build_feature()), "{err}");
            }
        }
    }

    #[test]
    #[cfg(all(not(feature = "without-dynlibs"), not(target_arch = "wasm32")))]
    fn build_features_cover_transitive_dynlibs_and_standalone_templates() {
        use nexa::foreign::BuildFeatures;
        let registry = contracts::Registry::default();
        // Construct fixtures with a known build profile independently of the
        // tested compiler's actual feature selection.
        let build_fixture = |source: &str, identity: Option<&str>, libs: &[(String, Vec<u8>)]| {
            let mut output = (Vec::new(), registry.clone());
            let mut module = compile_with_contract_config(
                &[source],
                identity.is_some(),
                identity,
                libs,
                &registry,
                Language::PlusPlus,
                None,
                &crate::export_config::ContractConfig::default(),
                &[],
                &[],
                &[],
                Some(&mut output),
                false,
                BuildFeatures::ALL,
            )
            .unwrap();
            attach_foreign_bindings(&mut module, output.0).unwrap();
            binary::nxbf::encode_module(&module).unwrap()
        };
        let source = "#scriptrun python Calculator\n\t#export fn Next() int;\n\tdef Next(): return 42\n#end\nexport fn Run() int {\n\treturn Calculator::Next();\n}\n";
        let mut libs = vec![(
            "demo/first".into(),
            build_fixture(source, Some("demo/first"), &[]),
        )];
        let middle = build_fixture(
            "@use demo::first\nexport fn Forward() int {\n\treturn first::Run();\n}\n",
            Some("demo/middle"),
            &libs,
        );
        libs.push(("demo/middle".into(), middle));
        let app = "@use demo::middle\nfn Main() {\n\tint n = middle::Forward();\n}\n";
        let result =
            compile_application_binary(&[app], &libs, &registry, Language::PlusPlus, &[], &[], &[]);
        assert_eq!(
            result.is_ok(),
            nexa::foreign_build_features!().supports(ForeignLanguage::Python),
            "{result:?}"
        );
        if let Err(error) = result {
            assert!(
                error.contains("demo/first") && error.contains("scriptrun-python"),
                "{error}"
            );
        }
        let bytes = build_fixture(app, None, &libs);
        let error =
            nexa::standalone::pack_for_build(&bytes, &libs, BuildFeatures::NONE).unwrap_err();
        assert!(
            error.contains("demo/first") && error.contains("scriptrun-python"),
            "{error}"
        );
        let payload = nexa::standalone::pack_for_build(
            &bytes,
            &libs,
            BuildFeatures::new(true, false, false, false),
        )
        .unwrap();
        let (root, included) = nexa::standalone::unpack(&payload).unwrap();
        assert_eq!(root, bytes);
        assert_eq!(included, libs);
        let foreign = binary::nxbf::decode(&included[0].1).unwrap();
        assert!(foreign.sections.contains_key(binary::nxbf::FOREIGN));
        assert!(foreign.sections.contains_key(binary::nxbf::FILES));
        let plain = build_fixture("fn Main() {}\n", None, &[]);
        assert!(nexa::standalone::pack_for_build(&plain, &libs, BuildFeatures::NONE).is_ok());
    }

    #[test]
    fn inline_files_keep_relative_indentation() {
        let source = concat!(
            "#scriptrun python Calculation\n\t#export fn Add(int a, int b) int;\n",
            "\t#file \"helpers.py\"\n\tdef add(a, b):\n\t\treturn a + b\n",
            "\t#file \"calculation.py\"\n\tfrom helpers import add\n\tdef Add(a, b):\n\t\treturn add(a, b)\n#end\n",
            "fn Main() {}\n");
        let result = compile(source).unwrap();
        let b = &result.bindings[0];
        assert_eq!(b.entry, "calculation.py");
        assert_eq!(
            b.files["helpers.py"].as_slice(),
            b"def add(a, b):\n\treturn a + b\n"
        );
        assert!(b.files.contains_key("calculation.py"));
    }

    #[test]
    fn external_directory_and_single_file() {
        // A private test directory, not the current source tree.
        let root = std::env::temp_dir().join(format!(
            "nexa-foreign-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&root).unwrap();
        struct Cleanup(std::path::PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(root.clone());
        std::fs::create_dir_all(root.join("java/pkg")).unwrap();
        std::fs::write(root.join("java/pkg/Processing.java"), b"package pkg; public class Processing { public static long Process(long v) { return v; } }").unwrap();
        std::fs::write(root.join("extra.txt"), b"data").unwrap();
        let source = concat!(
            "#vmrun java Processing\n\t#export fn Process(int value) int;\n",
            "\t#file from \"java/\"\n\t#file from \"extra.txt\"\n#end\nfn Main() {}\n"
        );
        let result = compile_foreign_bindings(
            &[source],
            &[],
            &contracts::Registry::default(),
            Language::PlusPlus,
            &[],
            &[root],
            &[],
            nexa::foreign::BuildFeatures::ALL,
        )
        .unwrap();
        let b = &result.bindings[0];
        assert_eq!(b.entry, "pkg.Processing");
        assert_eq!(b.files["extra.txt"].as_slice(), b"data");
        assert!(b.files.contains_key("pkg/Processing.java"));
    }

    #[test]
    fn foreign_file_and_byte_counts_follow_wire_widths() {
        let root = std::env::temp_dir().join(format!(
            "nexa-foreign-counts-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&root).unwrap();
        struct Cleanup(std::path::PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(root.clone());
        std::fs::create_dir(root.join("sources")).unwrap();
        std::fs::write(root.join("sources/Calculator.py"), b"def F(): return 1\n").unwrap();
        for i in 0..1024 {
            std::fs::write(root.join(format!("sources/data{i}.bin")), b"").unwrap();
        }
        let size = 64 * 1024 * 1024 + 1;
        std::fs::File::create(root.join("sources/large.bin"))
            .unwrap()
            .set_len(size as u64)
            .unwrap();
        let source = concat!(
            "#scriptrun python Calculator\n\t#export fn F() int;\n",
            "\t#file from \"sources/\"\n#end\nfn Main() {}\n"
        );
        let result = compile_foreign_bindings(
            &[source],
            &[],
            &contracts::Registry::default(),
            Language::PlusPlus,
            &[],
            &[root],
            &[],
            nexa::foreign::BuildFeatures::ALL,
        )
        .unwrap();
        let mut module = result.module;
        module.execution.foreign_bindings = result.bindings;
        let binding = &module.execution.foreign_bindings[0];
        assert_eq!(binding.files.len(), 1026);
        assert_eq!(binding.files["large.bin"].len(), size);
        let bytes = binary::encode(&module).unwrap();
        assert_eq!(binary::decode(&bytes).unwrap(), module);
    }

    #[test]
    fn foreign_block_count_follows_wire_width() {
        let mut source = String::new();
        for i in 0..257 {
            source.push_str(&format!(
                "#scriptrun python Block{i}\n\t#export fn F() int;\n\tdef F(): return 1\n#end\n"
            ));
        }
        source.push_str("fn Main() {}\n");
        let result = compile(&source).unwrap();
        let mut module = result.module;
        module.execution.foreign_bindings = result.bindings;
        assert_eq!(module.execution.foreign_bindings.len(), 257);
        let bytes = binary::encode(&module).unwrap();
        assert_eq!(binary::decode(&bytes).unwrap(), module);
    }

    #[test]
    fn generated_node_and_php_bindings() {
        let source = concat!(
            "#scriptrun nodejs NodeCalc\n\t#export fn Add(int a, int b) int;\n",
            "\texports.Add = (a, b) => a + b;\n#end\n",
            "#scriptrun php PhpCalc\n\t#export fn Add(int a, int b) int;\n",
            "\tfunction Add($a, $b) { return $a + $b; }\n#end\nfn Main() {}\n"
        );
        let result = compile(source).unwrap();
        assert_eq!(result.bindings.len(), 2);
        let node = &result.bindings[0];
        let php = &result.bindings[1];
        assert_eq!(node.entry, "__nexa_binding.cjs");
        assert!(String::from_utf8_lossy(&node.files[&node.entry]).contains("source[\"Add\"]"));
        assert_eq!(php.entry, "__nexa_binding.php");
        assert!(String::from_utf8_lossy(&php.files[&php.entry])
            .contains("Closure::fromCallable('Add')"));
        assert!(php.files["PhpCalc.php"].starts_with(b"<?php\n"));
        assert_ne!(node.functions[0].id, php.functions[0].id);
    }

    #[test]
    fn inactive_foreign_block_does_not_read_files() {
        let source = concat!(
            "#if false\n\t#scriptrun python Missing\n\t\t#export fn F() int;\n",
            "\t\t#file from \"unavailable.py\"\n\t#end\n#end\nfn Main() {}\n"
        );
        assert!(compile(source).unwrap().bindings.is_empty());
    }

    #[test]
    fn wasm_target_rejects_active_foreign_directives_before_reading_files() {
        let registry = contracts::Registry::default();
        for header in [
            "#scriptrun python",
            "#scriptrun nodejs",
            "#scriptrun php",
            "#vmrun java",
        ] {
            let block = format!("{header} Missing\n\t#export fn F() int;\n\t#file from \"unavailable.file\"\n#end\n");
            let source = format!("{block}fn Main() {{}}\n");
            let error = compile_for_wasm(
                &[&source],
                false,
                None,
                &[],
                &registry,
                Language::PlusPlus,
                None,
                None,
                &[],
                &[],
                &[],
            )
            .unwrap_err();
            assert!(
                error.contains("not supported for the WebAssembly target"),
                "{error}"
            );
            let conditional = format!(
                "#if false\n{}#end\nfn Main() {{}}\n",
                block
                    .lines()
                    .map(|line| format!("\t{line}\n"))
                    .collect::<String>()
            );
            let module = compile_for_wasm(
                &[&conditional],
                false,
                None,
                &[],
                &registry,
                Language::PlusPlus,
                None,
                None,
                &[],
                &[],
                &[],
            )
            .unwrap();
            assert!(module.execution.foreign_bindings.is_empty());
            let plain = compile_for_wasm(
                &["fn Main() {}\n"],
                false,
                None,
                &[],
                &registry,
                Language::PlusPlus,
                None,
                None,
                &[],
                &[],
                &[],
            )
            .unwrap();
            assert_eq!(
                binary::encode(&module).unwrap(),
                binary::encode(&plain).unwrap()
            );
        }
    }

    #[test]
    fn rejects_invalid_foreign_declarations_and_paths() {
        for source in [
            "#vmrun python Calc\n\t#export fn F() int;\n\tdef F(): return 1\n#end\nfn Main() {}\n",
            "#scriptrun python Calc\n\t#export fn F() int;\n\t#file \"../escape.py\"\n\tdef F(): return 1\n#end\nfn Main() {}\n",
            "#scriptrun python Calc callbacks(Missing)\n\t#export fn F() int;\n\tdef F(): return 1\n#end\nfn Main() {}\n",
            "#scriptrun python Calc\n\t#export fn F() int;\n\t#export fn F() int;\n\tdef F(): return 1\n#end\nfn Main() {}\n",
            "#scriptrun python Calc\n\t#export async fn F() int;\n\tasync def F(): return 1\n#end\nfn Main() {\n\tint v = Calc::F();\n}\n",
        ] { assert!(compile(source).is_err(), "accepted invalid source: {source}"); }
    }
}
