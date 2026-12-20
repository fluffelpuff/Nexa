//! Native CLI-only library discovery and dependency inspection. No guest execution.
use nexa::{
    binary::{self, LinkingMetadata},
    embedded,
    linker::Program,
    stdlib, valid_import_path, Language, Module, Result,
};
use std::{
    collections::{BTreeMap, VecDeque},
    env, fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};

pub(super) type Header = (Language, bool, LinkingMetadata);
pub(super) type Libraries = Vec<(String, Vec<u8>)>;

struct Found {
    location: String,
    header: Header,
}
pub(super) struct Resolution {
    pub(super) libraries: Libraries,
    found: BTreeMap<String, Found>,
    pub(super) missing: BTreeMap<String, String>,
    pub(super) errors: Vec<String>,
}

/// Resolve relative paths against the program, not the current working directory.
#[cfg(not(feature = "without-dynlibs"))]
fn search_paths(root: &Path) -> Result<Vec<PathBuf>> {
    let absolute = std::path::absolute(root).map_err(|e| e.to_string())?;
    let parent = absolute.parent().ok_or("binary has no parent directory")?;
    let mut paths = vec![parent.to_path_buf(), parent.join("libs")];
    if let Some(value) = env::var_os("NEXA_LIBRARY_PATH") {
        for path in env::split_paths(&value).filter(|p| !p.as_os_str().is_empty()) {
            paths.push(parent.join(path));
        }
    }
    let executable = env::current_exe().map_err(|e| e.to_string())?;
    paths.push(
        executable
            .parent()
            .ok_or("executable has no parent directory")?
            .join("libs"),
    );
    Ok(paths)
}

/// A canonical import path consists only of slash-separated identifiers.
fn library_file(name: &str) -> Result<PathBuf> {
    if !valid_import_path(name) || stdlib::reserved_path(name) {
        return Err(format!("invalid library path: {name}"));
    }
    let mut path = PathBuf::new();
    for segment in name.split('/') {
        path.push(segment);
    }
    path.set_extension("nxdynlb");
    Ok(path)
}

fn library_header(name: &str, bytes: &[u8]) -> Result<Header> {
    let header = binary::read_linking_metadata(bytes)?;
    if !header.1 || header.2.identity.as_deref() != Some(name) {
        return Err(format!("invalid library identity: {name}"));
    }
    if header.2.library_version.is_none() {
        return Err(format!("missing library version: {name}"));
    }
    Ok(header)
}

/// Preserve explicitly supplied libraries, then search for missing dependencies.
/// The first existing candidate wins; malformed/incompatible files fail closed.
#[cfg(feature = "without-dynlibs")]
pub(super) fn resolve(root_path: &Path, root: &Header, explicit: Libraries) -> Result<Resolution> {
    if !explicit.is_empty() || !root.2.dependencies.is_empty() {
        return Err("feature disabled by VM profile: dynlibs".into());
    }
    Ok(Resolution {
        libraries: explicit,
        found: BTreeMap::new(),
        missing: BTreeMap::new(),
        errors: vec![],
    })
}
#[cfg(not(feature = "without-dynlibs"))]
pub(super) fn resolve(root_path: &Path, root: &Header, explicit: Libraries) -> Result<Resolution> {
    let paths = search_paths(root_path)?;
    let mut result = Resolution {
        libraries: explicit,
        found: BTreeMap::new(),
        missing: BTreeMap::new(),
        errors: vec![],
    };
    for (name, bytes) in &result.libraries {
        library_file(name)?;
        if embedded::contains(name) || result.found.contains_key(name) {
            return Err(format!("invalid/duplicate library: {name}"));
        }
        result.found.insert(
            name.clone(),
            Found {
                location: "explicitly supplied".into(),
                header: library_header(name, bytes)?,
            },
        );
    }
    let mut pending = VecDeque::from([root.clone()]);
    let mut visited = std::collections::BTreeSet::new();
    // Iterate the graph without recursive filesystem calls or a new depth limit.
    while let Some(parent) = pending.pop_front() {
        for name in &parent.2.dependencies {
            let file = library_file(name)?;
            if root.2.identity.as_ref() == Some(name) {
                result
                    .errors
                    .push(format!("cyclic library dependency: {name}"));
                continue;
            }
            if !result.found.contains_key(name) && !result.missing.contains_key(name) {
                #[allow(clippy::type_complexity)]
                let load = || -> Result<Option<(String, Header, Option<Vec<u8>>)>> {
                    if let Some((_, bytes)) = embedded::catalog()
                        .iter()
                        .find(|(path, _)| *path == name.as_str())
                    {
                        return Ok(Some((
                            "embedded".into(),
                            library_header(name, bytes)?,
                            None,
                        )));
                    }
                    for dir in &paths {
                        let path = dir.join(&file);
                        match fs::metadata(&path) {
                            Ok(meta) if meta.is_file() => {}
                            Ok(_) => {
                                return Err(format!(
                                    "{}: expected a regular library file",
                                    path.display()
                                ))
                            }
                            Err(e) if e.kind() == ErrorKind::NotFound => continue,
                            Err(e) => return Err(format!("{}: {e}", path.display())),
                        }
                        let bytes =
                            fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
                        let header = library_header(name, &bytes)
                            .map_err(|e| format!("{}: {e}", path.display()))?;
                        return Ok(Some((path.display().to_string(), header, Some(bytes))));
                    }
                    Ok(None)
                };
                match load() {
                    Ok(Some((location, header, bytes))) => {
                        if let Some(bytes) = bytes {
                            result.libraries.push((name.clone(), bytes));
                        }
                        result
                            .found
                            .insert(name.clone(), Found { location, header });
                    }
                    Ok(None) => {
                        result.missing.insert(name.clone(), "not found".into());
                    }
                    Err(e) => {
                        result.missing.insert(name.clone(), e);
                    }
                }
            }
            if let Some(found) = result.found.get(name) {
                let required = parent
                    .2
                    .dependency_versions
                    .get(name)
                    .ok_or_else(|| format!("missing dependency version: {name}"))?;
                let actual = found
                    .header
                    .2
                    .library_version
                    .ok_or("missing library version")?;
                if !actual.satisfies(*required) {
                    result.errors.push(format!(
                        "library version mismatch: {name} requires {required}, found {actual}"
                    ));
                }
                if parent.0 == Language::PlusPlus && found.header.0 != Language::PlusPlus {
                    result
                        .errors
                        .push(format!("NX++ profile cannot depend on NX# modules: {name}"));
                }
                if visited.insert(name.clone()) {
                    pending.push_back(found.header.clone());
                }
            }
        }
    }
    Ok(result)
}

fn print_versions(label: &str, metadata: &LinkingMetadata, result: &Resolution) {
    println!("\n    {label}:");
    for name in &metadata.dependencies {
        let required = metadata.dependency_versions.get(name);
        let actual = result
            .found
            .get(name)
            .and_then(|f| f.header.2.library_version);
        let required = required
            .map(|v| v.to_string())
            .unwrap_or_else(|| "?".into());
        let actual = actual
            .map(|v| v.to_string())
            .unwrap_or_else(|| "not found".into());
        println!("        {name} (requires {required}) => {actual}");
    }
    for i in &metadata.imports {
        let Some(version) = i.symbol_version else {
            continue;
        };
        let present = result.found.get(&i.alias).is_some_and(|f| {
            f.header.2.function_exports.iter().any(|e| {
                e.name == i.symbol
                    && e.version == version
                    && binary::qualify_signature(&e.signature, Some(&i.alias))
                        .ok()
                        .zip(
                            binary::qualify_signature(&i.signature, metadata.identity.as_deref())
                                .ok(),
                        )
                        .is_some_and(|(a, b)| a == b)
                    && e.asynchronous == i.asynchronous
            })
        });
        println!(
            "        {}.{}@{version} => {}",
            i.alias,
            i.symbol,
            if present {
                "matched"
            } else {
                "not found or incompatible"
            }
        );
    }
    for c in &metadata.descriptor_imports {
        let Some(path) = &c.identity.module else {
            continue;
        };
        let present = result
            .found
            .get(path)
            .is_some_and(|f| f.header.2.descriptor_exports.contains(c));
        println!(
            "        {path}.{}@{} (execution descriptor) => {}",
            c.identity.name,
            c.identity.version,
            if present {
                "matched"
            } else {
                "not found or incompatible"
            }
        );
    }
    for i in &metadata.type_imports {
        let present = result.found.get(&i.path).is_some_and(|f| {
            f.header
                .2
                .type_exports
                .iter()
                .any(|c| c.matches_contract(&i.contract))
        });
        println!(
            "        {}.{}@{} (type) => {}",
            i.path,
            i.contract.name,
            i.contract.version,
            if present {
                "matched"
            } else {
                "not found or incompatible"
            }
        );
    }
}

fn print_components(module: &Module) {
    if let Some(view) = &module.ui {
        for c in &view.components {
            if let Some((path, _)) = &c.external {
                println!(
                    "        {path}.{}@{} (component required)",
                    c.name, c.version
                );
            }
        }
    }
}

/// Both nxldd and nxvm ldd call this entry point. Returns the documented exit code.
pub fn ldd(args: impl IntoIterator<Item = std::ffi::OsString>) -> i32 {
    let mut verbose = false;
    let mut path = None;
    for arg in args {
        if arg == "--help" || arg == "-h" {
            println!("usage: nxldd [--verbose] FILE.nxb|FILE.nxdynlb");
            return 0;
        } else if arg == "--version" {
            println!("nxldd {}", env!("CARGO_PKG_VERSION"));
            return 0;
        } else if arg == "--verbose" {
            verbose = true;
        } else if arg.to_string_lossy().starts_with('-') || path.is_some() {
            eprintln!("usage: nxldd [--verbose] FILE.nxb|FILE.nxdynlb");
            return 2;
        } else {
            path = Some(PathBuf::from(arg));
        }
    }
    let Some(path) = path else {
        eprintln!("usage: nxldd [--verbose] FILE.nxb|FILE.nxdynlb");
        return 2;
    };
    let input = fs::read(&path)
        .map_err(|e| e.to_string())
        .and_then(|bytes| {
            let module = binary::decode(&bytes)?;
            let header = binary::read_linking_metadata(&bytes)?;
            Ok((bytes, module, header))
        });
    let (bytes, module, header) = match input {
        Ok(input) => input,
        Err(e) => {
            eprintln!("{}: {e}", path.display());
            return 2;
        }
    };
    let result = match resolve(&path, &header, vec![]) {
        Ok(result) => result,
        Err(e) => {
            eprintln!("{}: {e}", path.display());
            return 1;
        }
    };
    println!("{}:", path.display());
    for (name, found) in &result.found {
        if verbose {
            println!(
                "    {name}.nxdynlb ({}) => {}",
                found.header.2.library_version.unwrap(),
                found.location
            );
        } else {
            println!("    {name}.nxdynlb => {}", found.location);
        }
    }
    for (name, reason) in &result.missing {
        println!("    {name}.nxdynlb => {reason}");
    }
    if result.found.is_empty() && result.missing.is_empty() && result.errors.is_empty() {
        println!("    no dynamic dependencies");
    }
    if verbose {
        println!("\nVersion information:");
        print_versions(&path.display().to_string(), &header.2, &result);
        print_components(&module);
        for (name, found) in &result.found {
            print_versions(name, &found.header.2, &result);
            let bytes = result
                .libraries
                .iter()
                .find(|(p, _)| p == name)
                .map(|(_, b)| b.as_slice())
                .or_else(|| {
                    embedded::catalog()
                        .iter()
                        .find(|(p, _)| *p == name.as_str())
                        .map(|(_, b)| *b)
                });
            if let Some(Ok(module)) = bytes.map(binary::decode) {
                print_components(&module);
            }
        }
    }
    for error in &result.errors {
        eprintln!("{error}");
    }
    if !result.missing.is_empty() || !result.errors.is_empty() {
        return 1;
    }
    // Full validation uses the same linker, including component/type contracts,
    // but does not confer or require execution-time host grants.
    match Program::check_links(&bytes, &result.libraries) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("{e}");
            1
        }
    }
}
