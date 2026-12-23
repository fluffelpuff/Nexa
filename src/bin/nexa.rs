//! Shared command-line interface for the Nexa compiler and NexaVM runtime.

#[cfg(feature = "runtime-cli")]
use nexa_vm::execution_host;
#[cfg(feature = "runtime-cli")]
#[path = "console/mod.rs"]
mod console;
#[cfg(feature = "runtime-cli")]
#[path = "dynamic_loader.rs"]
mod dynamic_loader;
#[cfg(all(feature = "runtime-cli", not(feature = "without-ndi")))]
#[path = "ndi_loader.rs"]
mod ndi_loader;
#[cfg(feature = "runtime-cli")]
#[path = "network_host.rs"]
mod network_host;
#[cfg(feature = "runtime-cli")]
#[path = "nsi_loader.rs"]
mod nsi_loader;
#[cfg(feature = "runtime-cli")]
#[path = "process_host.rs"]
mod process_host;
#[cfg(all(feature = "runtime-cli", feature = "without-ndi"))]
mod ndi_loader {
    use super::nsi_loader::Providers;
    use nexa::{contracts::Registry, Result};
    use std::path::{Path, PathBuf};
    pub(super) struct Display;
    impl Display {
        pub(super) fn load(_: &Path, _: &[PathBuf], _: &mut Registry) -> Result<Self> {
            Err("feature disabled by VM profile: ndi".into())
        }
        pub(super) fn run(
            self,
            _: &mut dyn super::execution_host::ExecutionHost,
            _: &mut Providers,
        ) -> Result<()> {
            Err("feature disabled by VM profile: ndi".into())
        }
    }
}
#[cfg(feature = "runtime-cli")]
use nexa::vm::{HostCapabilities, Limits, Vm};
use nexa::{linker::Program, *};
#[cfg(feature = "compiler-cli")]
use nexa_compiler::compiler;
use std::{fs, path::Path};
#[cfg(feature = "compiler-cli")]
#[path = "project.rs"]
mod project;
#[cfg(any(feature = "compiler-cli", feature = "payload-cli"))]
#[path = "standalone_elf.rs"]
mod standalone_elf;
#[cfg(any(
    feature = "compiler-cli",
    all(feature = "payload-cli", target_os = "macos")
))]
#[path = "standalone_macho.rs"]
mod standalone_macho;
#[cfg(any(
    feature = "compiler-cli",
    all(feature = "payload-cli", target_os = "windows")
))]
#[path = "standalone_pe.rs"]
mod standalone_pe;
/// Supply discovered bytecode to the existing linker; host authorization stays there.
#[cfg(feature = "runtime-cli")]
fn load_dynamic_libraries(
    root_path: &Path,
    bytes: &[u8],
    explicit: dynamic_loader::Libraries,
) -> Result<dynamic_loader::Libraries> {
    let root = binary::read_linking_metadata(bytes)?;
    if root.1 {
        return Err("root must be an app".into());
    }
    let contained = binary::nxbf::contained_libraries(bytes)?;
    let result = dynamic_loader::resolve(root_path, &root, &contained, explicit)?;
    if let Some((name, reason)) = result.missing.iter().next() {
        return Err(format!("missing library: {name}: {reason}"));
    }
    if let Some(error) = result.errors.first() {
        return Err(error.clone());
    }
    Ok(result.libraries)
}

/// Runs the native command-line entry point. Takes no parameters and returns `()` on success.
/// On failure, writes the error to standard error and terminates the process with exit status
/// 1.
pub fn main() {
    #[cfg(all(feature = "runtime-cli", not(feature = "payload-cli")))]
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("ldd")) {
        std::process::exit(dynamic_loader::ldd(std::env::args_os().skip(2)));
    }
    if let Err(e) = run() {
        eprintln!("{}: {e}", env!("CARGO_PKG_NAME"));
        std::process::exit(1);
    }
}

/// Builds the host registry of a command line runner from what the application and
/// its libraries declare. Host events are granted to the application; everything else
/// that needs permission comes from `--grant MODULE=SYMBOL`, where MODULE is `@app`
/// or a library path and SYMBOL is `alias::name` or `manufacturer:namespace:name@version`.
#[cfg(any(feature = "compiler-cli", feature = "runtime-cli"))]
fn declared_host(
    app: &[u8],
    libs: &[(String, Vec<u8>)],
    grants: &[String],
) -> Result<contracts::Registry> {
    let mut r = Program::requirements(app, libs)?;
    let events: Vec<_> = r.host_events().map(|e| e.id).collect();
    for id in events {
        r.grant_host_event(contracts::ModuleIdentity::Application, id)?;
    }
    for grant in grants {
        r.grant_named(grant)?;
    }
    Ok(r)
}

/// Parses process arguments and executes the selected compiler, verification, inspection,
/// linking, preview or runtime command. Takes no explicit parameters.
///
/// Returns `Result<()>`; errors include invalid arguments, unsupported source formats, resource
/// limits, file I/O, contract violations and VM failures. Depending on the command, reads
/// source or binary files, writes a new compiled file, prints results or starts the interactive
/// console. Output files or terminal output may remain after a failure.
fn run() -> Result<()> {
    let mut args = std::env::args_os()
        .skip(1)
        .map(|a| {
            a.into_string()
                .map_err(|a| format!("argument is not valid UTF-8: {}", a.to_string_lossy()))
        })
        .collect::<Result<Vec<_>>>()?
        .into_iter();
    #[cfg(feature = "compiler-cli")]
    let usage =
        "usage: nexac compile|build|update|fmt|verify|disasm|link-check|exports|std-list|bundle-list ...";
    #[cfg(feature = "runtime-cli")]
    let usage = "usage: nxvm verify|run|disasm|link-check|exports|ui-preview|console|ldd|std-list|bundle-list ...";
    #[cfg(not(feature = "payload-cli"))]
    let command = args.next().ok_or(usage)?;
    #[cfg(feature = "payload-cli")]
    let command = "run".to_owned();
    if matches!(command.as_str(), "--help" | "-h") {
        #[cfg(feature = "compiler-cli")]
        println!("Nexa Compiler: NX# (.nxsh), NX++ (.nxpp) and NexaAssembly (.nxasm) to NXBF (.nxb / .nxdynlb) and static libraries (.nxa)");
        #[cfg(feature = "runtime-cli")]
        println!("NexaVM: native NXBF (.nxb) runtime");
        println!("{usage}");
        return Ok(());
    }
    if command == "--version" {
        println!("{} {}", env!("CARGO_PKG_NAME"), env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    let mut positional = vec![];
    #[cfg(feature = "compiler-cli")]
    let mut definitions = Vec::<String>::new();
    let mut disabled_features = Vec::<String>::new();
    let mut fs_mode: Option<String> = None;
    let mut net_mode: Option<String> = None;
    #[cfg(feature = "runtime-cli")]
    let mut env_mode: Option<String> = None;
    #[cfg(feature = "runtime-cli")]
    let mut env_names = Vec::<String>::new();
    #[cfg(feature = "runtime-cli")]
    let mut program_arguments = Vec::<String>::new();
    #[cfg(feature = "runtime-cli")]
    let mut net_permissions = Vec::<String>::new();
    #[cfg(feature = "runtime-cli")]
    let mut fs_shares: Vec<(bool, String)> = vec![];
    #[cfg(feature = "runtime-cli")]
    let mut fs_resources: Option<String> = None;
    let mut libs = vec![];
    let mut output = None;
    let mut library = false;
    #[cfg(feature = "compiler-cli")]
    let mut static_libs = std::collections::BTreeSet::new();
    #[cfg(feature = "compiler-cli")]
    let mut static_library = false;
    #[cfg(feature = "compiler-cli")]
    let mut dynamic_data: Option<u64> = None;
    #[cfg(feature = "compiler-cli")]
    let mut standalone = false;
    #[cfg(feature = "compiler-cli")]
    let mut standalone_target: Option<String> = None;
    #[cfg(feature = "compiler-cli")]
    let mut locked = false;
    let mut module_path: Option<String> = None;
    #[cfg(feature = "compiler-cli")]
    let mut library_version: Option<LibraryVersion> = None;
    let mut entry = "Main".to_owned();
    let mut explicit_entry = false;
    let mut values = vec![];
    #[cfg_attr(
        not(any(feature = "compiler-cli", feature = "runtime-cli")),
        allow(unused_mut)
    )]
    let mut registry = contracts::Registry::default();
    #[cfg(any(feature = "compiler-cli", feature = "runtime-cli"))]
    let mut grants = Vec::<String>::new();
    let mut event = None;
    let mut demo_host = false;
    #[cfg(feature = "runtime-cli")]
    let mut host = HostCapabilities::default();
    #[cfg(feature = "runtime-cli")]
    let mut nsi_dir: Option<std::path::PathBuf> = None;
    #[cfg(feature = "runtime-cli")]
    let mut ndi_trusted = Vec::<std::path::PathBuf>::new();
    // Parse shared command options before dispatch so all commands use the same validated inputs.
    while let Some(a) = args.next() {
        match a.as_str() {
            #[cfg(any(feature = "compiler-cli", feature = "runtime-cli"))]
            "--grant" => {
                if !matches!(command.as_str(), "run" | "console" | "link-check") {
                    return Err("--grant is only valid for run, console and link-check".into());
                }
                grants.push(args.next().ok_or("--grant needs MODULE=SYMBOL")?);
            }
            "--demo-host" => demo_host = true,
            #[cfg(feature = "runtime-cli")]
            "--nsi-dir" => {
                if !matches!(command.as_str(), "run" | "console") || nsi_dir.is_some() {
                    return Err("--nsi-dir is only valid once for run or console".into());
                }
                nsi_dir = Some(args.next().ok_or("missing trusted NSI directory")?.into());
            }
            #[cfg(feature = "runtime-cli")]
            "--ndi-trust-dir" => {
                if command != "run" {
                    return Err("--ndi-trust-dir is only valid for run".into());
                }
                ndi_trusted.push(args.next().ok_or("missing trusted NDI directory")?.into());
            }
            #[cfg(feature = "runtime-cli")]
            "--no-text-input" => host.text_input_enabled = false,
            #[cfg(feature = "runtime-cli")]
            "--no-text-output" => host.text_output_enabled = false,
            #[cfg(feature = "runtime-cli")]
            "--trust-source-metadata" => {
                if !matches!(command.as_str(), "run" | "console" | "ui-preview") {
                    return Err("--trust-source-metadata is only valid for execution".into());
                }
                host.trusted_source_metadata = true;
            }
            #[cfg(feature = "compiler-cli")]
            "--standalone" => {
                if !matches!(command.as_str(), "compile" | "build") || standalone {
                    return Err("--standalone is only valid once for compile and build".into());
                }
                standalone = true;
            }
            #[cfg(feature = "compiler-cli")]
            "--target" => {
                if !matches!(command.as_str(), "compile" | "build") || standalone_target.is_some() {
                    return Err("--target is only valid once for compile and build".into());
                }
                standalone_target = Some(args.next().ok_or("missing target")?);
            }
            #[cfg(feature = "compiler-cli")]
            "--locked" => {
                if !matches!(command.as_str(), "build" | "update") || locked {
                    return Err("--locked is only valid once for build".into());
                }
                locked = true;
            }
            "--library" => library = true,
            #[cfg(feature = "compiler-cli")]
            "--dynamic-data" => {
                if command != "compile" || dynamic_data.is_some() {
                    return Err("--dynamic-data is only valid once for compile".into());
                }
                let size = args.next().ok_or("missing dynamic data size")?;
                dynamic_data = Some(
                    size.parse()
                        .map_err(|_| format!("invalid dynamic data size: {size}"))?,
                );
            }
            #[cfg(feature = "compiler-cli")]
            "--static-library" => {
                if command != "compile" || static_library {
                    return Err("--static-library is only valid once for compile".into());
                }
                static_library = true;
            }
            "--module" => {
                if module_path.is_some() {
                    return Err("duplicate module identity".into());
                }
                module_path = Some(args.next().ok_or("missing module path")?);
            }
            #[cfg(feature = "compiler-cli")]
            "--library-version" => {
                if command != "compile" || library_version.is_some() {
                    return Err("--library-version is only valid once for compile --library".into());
                }
                library_version = Some(args.next().ok_or("missing library version")?.parse()?);
            }
            "--disable-feature" => {
                #[cfg(feature = "compiler-cli")]
                if !matches!(command.as_str(), "compile" | "build") {
                    return Err("--disable-feature is only valid for compile and build".into());
                }
                #[cfg(feature = "runtime-cli")]
                if !matches!(command.as_str(), "run" | "ui-preview" | "console") {
                    return Err("--disable-feature requires run or ui-preview".into());
                }
                disabled_features.push(args.next().ok_or("missing feature name")?);
            }
            "--net-mode" => {
                let mode = args.next().ok_or("missing network mode")?;
                if !matches!(mode.as_str(), "full" | "restricted" | "disabled")
                    || net_mode.is_some()
                {
                    return Err("invalid or duplicate network mode".into());
                }
                #[cfg(feature = "compiler-cli")]
                if !matches!(command.as_str(), "compile" | "build") {
                    return Err("--net-mode requires compile or build".into());
                }
                #[cfg(feature = "runtime-cli")]
                if !matches!(command.as_str(), "run" | "ui-preview" | "console") {
                    return Err("--net-mode requires run or ui-preview".into());
                }
                net_mode = Some(mode);
            }
            #[cfg(feature = "runtime-cli")]
            "--" => {
                if !matches!(command.as_str(), "run" | "ui-preview" | "console") {
                    return Err("program arguments require run, console or ui-preview".into());
                }
                program_arguments = args.by_ref().collect();
            }
            #[cfg(feature = "runtime-cli")]
            "--env-mode" => {
                let mode = args.next().ok_or("missing environment mode")?;
                if !matches!(command.as_str(), "run" | "ui-preview" | "console") {
                    return Err("--env-mode requires run, console or ui-preview".into());
                }
                if !matches!(mode.as_str(), "full" | "restricted" | "disabled")
                    || env_mode.is_some()
                {
                    return Err("invalid or duplicate environment mode".into());
                }
                env_mode = Some(mode);
            }
            #[cfg(feature = "runtime-cli")]
            "--env" => {
                if !matches!(command.as_str(), "run" | "ui-preview" | "console") {
                    return Err("--env requires run, console or ui-preview".into());
                }
                let name = args.next().ok_or("missing environment variable name")?;
                if name.is_empty() || name.contains('=') {
                    return Err("--env expects the name of a variable".into());
                }
                env_names.push(name);
            }
            #[cfg(feature = "runtime-cli")]
            "--allow-connect" => {
                if !matches!(command.as_str(), "run" | "ui-preview" | "console") {
                    return Err("--allow-connect requires run or ui-preview".into());
                }
                net_permissions.push(args.next().ok_or("missing network permission")?);
            }
            "--fs-mode" => {
                let mode = args.next().ok_or("missing filesystem mode")?;
                if !matches!(mode.as_str(), "full" | "restricted" | "disabled") || fs_mode.is_some()
                {
                    return Err("invalid or duplicate filesystem mode".into());
                }
                #[cfg(feature = "compiler-cli")]
                if !matches!(command.as_str(), "compile" | "build") {
                    return Err("--fs-mode requires compile or build".into());
                }
                #[cfg(feature = "runtime-cli")]
                if !matches!(command.as_str(), "run" | "ui-preview" | "console") {
                    return Err("--fs-mode requires run or ui-preview".into());
                }
                fs_mode = Some(mode);
            }
            #[cfg(feature = "runtime-cli")]
            "--share-resources" => {
                if !matches!(command.as_str(), "run" | "ui-preview" | "console")
                    || fs_resources.is_some()
                {
                    return Err("invalid resource mount option".into());
                }
                fs_resources = Some(args.next().ok_or("missing virtual resource path")?);
            }
            #[cfg(feature = "runtime-cli")]
            "--share-file" | "--share-dir" => {
                if !matches!(command.as_str(), "run" | "ui-preview" | "console") {
                    return Err("filesystem share requires run or ui-preview".into());
                }
                fs_shares.push((
                    a == "--share-file",
                    args.next().ok_or("missing filesystem share")?,
                ));
            }
            "--out" => output = Some(args.next().ok_or("missing output")?),
            #[cfg(feature = "payload-cli")]
            "--lib" => return Err("payload VM uses only embedded Nexa libraries".into()),
            #[cfg(not(feature = "payload-cli"))]
            option @ ("--lib" | "--static-lib") => {
                #[cfg(feature = "compiler-cli")]
                {
                    let contained = option == "--static-lib";
                    if contained && !matches!(command.as_str(), "compile") {
                        return Err("--static-lib requires compile".into());
                    }
                    let expected = if contained { "nxa" } else { "nxdynlb" };
                    let path = args
                        .next()
                        .ok_or_else(|| format!("missing .{expected} path"))?;
                    if Path::new(&path).extension().and_then(|s| s.to_str()) != Some(expected) {
                        return Err(format!(
                            "{option} expects a .{expected} file, not alias=path"
                        ));
                    }
                    let bytes = fs::read(&path).map_err(|e| format!("{path}: {e}"))?;
                    let (identity, bytes) = if contained {
                        nexa::static_link::decode_archive(&bytes)
                            .map_err(|e| format!("{path}: {e}"))?
                    } else {
                        let module = binary::decode(&bytes)?;
                        if !module.library {
                            return Err(format!("{path}: expected a library"));
                        }
                        let identity = module
                            .identity
                            .ok_or_else(|| format!("{path}: missing library identity"))?;
                        (identity, bytes)
                    };
                    if !valid_import_path(&identity)
                        || libs.iter().any(|(name, _)| name == &identity)
                    {
                        return Err(format!(
                            "{path}: invalid or duplicate library identity {identity}"
                        ));
                    }
                    if contained {
                        static_libs.insert(identity.clone());
                    }
                    libs.push((identity, bytes));
                }
                #[cfg(not(feature = "compiler-cli"))]
                {
                    if option != "--lib" {
                        return Err("--static-lib requires nexac compile".into());
                    }
                    let path = args.next().ok_or("missing .nxdynlb path")?;
                    if Path::new(&path).extension().and_then(|s| s.to_str()) != Some("nxdynlb") {
                        return Err(format!("{option} expects a .nxdynlb file, not alias=path"));
                    }
                    let bytes = fs::read(&path).map_err(|e| format!("{path}: {e}"))?;
                    let identity = binary::read_linking_metadata(&bytes)?
                        .2
                        .identity
                        .ok_or("missing library identity")?;
                    libs.push((identity, bytes));
                }
            }
            "--event" => {
                let s = args.next().ok_or("missing node:event")?;
                let (n, id) = s.split_once(':').ok_or("expected node:event")?;
                event = Some((
                    n.parse::<u64>().map_err(|_| "invalid node")?,
                    Id::parse(id)?,
                ));
            }
            "--string" => values.push(Value::text(&args.next().ok_or("missing string")?)?),
            "--entry" => {
                entry = args.next().ok_or("missing entry")?;
                explicit_entry = true;
            }
            "--byte" => values.push(Value::Byte(
                args.next()
                    .ok_or("missing byte")?
                    .parse()
                    .map_err(|_| "invalid byte")?,
            )),
            "--float" | "--float64" => values.push(Value::float(
                args.next()
                    .ok_or("missing float64")?
                    .parse()
                    .map_err(|_| "invalid float64")?,
            )?),
            flag if flag
                .strip_prefix("--")
                .and_then(FloatWidth::named)
                .is_some() =>
            {
                let width = FloatWidth::named(&flag[2..]).unwrap();
                values.push(nexa::float::parse(
                    &Type::Float(width),
                    &args.next().ok_or("missing float value")?,
                )?);
            }
            "--arg" => {
                let a = args.next().ok_or("missing value")?;
                values.push(match a.as_str() {
                    "true" => Value::Bool(true),
                    "false" => Value::Bool(false),
                    _ => Value::Int(a.parse().map_err(|_| "expected int or bool")?),
                });
            }
            #[cfg(feature = "compiler-cli")]
            _ if a.starts_with("-D") => {
                let value = if a == "-D" {
                    args.next().ok_or("missing compiler definition")?
                } else {
                    a[2..].to_owned()
                };
                definitions.push(value);
            }
            _ if a.starts_with('-') => return Err(format!("unknown option {a}")),
            _ => positional.push(a),
        }
    }
    #[cfg(feature = "compiler-cli")]
    if let Some(mode) = fs_mode.as_deref() {
        match mode {
            "restricted" => disabled_features.push("fs.full".into()),
            "disabled" => disabled_features.push("fs".into()),
            _ => {}
        }
    }
    #[cfg(feature = "compiler-cli")]
    if let Some(mode) = net_mode.as_deref() {
        match mode {
            "restricted" => disabled_features.push("network.full".into()),
            "disabled" => disabled_features.push("network".into()),
            _ => {}
        }
    }
    #[cfg(feature = "runtime-cli")]
    if !env_names.is_empty() && env_mode.as_deref() != Some("restricted") {
        return Err("--env requires --env-mode restricted".into());
    }
    #[cfg(feature = "runtime-cli")]
    let configure_vm = |vm: &mut Vm, program: &str, standalone: bool| -> Result<()> {
        use nexa::launch::Environment;
        vm.disable_features(&disabled_features)?;
        vm.set_arguments(program, &program_arguments)?;
        vm.set_environment(match env_mode.as_deref() {
            Some("disabled") => None,
            Some("restricted") => Some(Environment::of_process(|name| {
                env_names.iter().any(|n| {
                    if cfg!(windows) {
                        n.to_uppercase() == name.to_uppercase()
                    } else {
                        n == name
                    }
                })
            })?),
            _ => Some(Environment::of_process(|_| true)?),
        })?;
        network_host::register(vm)?;
        vm.register_process_provider(true);
        if let Some(mode) = &net_mode {
            vm.set_network_mode(nexa::network::NetworkMode::parse(mode)?)?;
        }
        for target in &net_permissions {
            vm.allow_connection(target)?;
        }
        #[cfg(not(feature = "without-fs"))]
        {
            use nexa::filesystem::FsMode;
            if standalone {
                vm.enable_standalone_filesystem();
            }
            if let Some(mode) = &fs_mode {
                vm.set_fs_mode(FsMode::parse(mode)?)?;
            }
            if let Some(path) = &fs_resources {
                vm.share_resources(path)?;
            }
            for (file, spec) in &fs_shares {
                let (paths, rights) = spec.rsplit_once(':').ok_or("expected host:virtual:ro|rw")?;
                let (source, target) = paths
                    .rsplit_once(':')
                    .ok_or("expected host:virtual:ro|rw")?;
                let writable = match rights {
                    "ro" => false,
                    "rw" => true,
                    _ => return Err("invalid filesystem share rights".into()),
                };
                vm.share_native_path(target, Path::new(source), writable, *file)?;
            }
        }
        #[cfg(feature = "without-fs")]
        if !fs_shares.is_empty()
            || fs_resources.is_some()
            || fs_mode.as_deref().is_some_and(|m| m != "disabled")
        {
            return Err("filesystem disabled by build profile".into());
        }
        Ok(())
    };
    #[cfg(feature = "payload-cli")]
    {
        if !positional.is_empty() || output.is_some() || library || module_path.is_some() {
            return Err("payload VM accepts runtime options, not external programs".into());
        }
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        positional.push(
            exe.into_os_string()
                .into_string()
                .map_err(|_| "non-UTF8 executable path")?,
        );
    }
    // Keep shared option parsing unchanged; each executable ignores the other role's values.
    #[cfg(feature = "runtime-cli")]
    drop((output, library));
    #[cfg(feature = "compiler-cli")]
    drop((entry, explicit_entry, event, demo_host, values));
    match command.as_str() {
        #[cfg(feature = "compiler-cli")]
        "fmt" => {
            if positional.is_empty() {
                return Err("fmt requires NX source files".into());
            }
            // Prepare every result first; formatting errors never leave half a batch rewritten.
            let mut formatted = Vec::new();
            for path in &positional {
                if !matches!(
                    Path::new(path).extension().and_then(|s| s.to_str()),
                    Some("nxsh" | "nxpp")
                ) {
                    return Err("fmt requires NX++ or NX# source".into());
                }
                let source = fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
                formatted.push(compiler::formatter::format(&source).map_err(|e| {
                    if e.starts_with("line ") {
                        compiler::name_sources(&e, &[path])
                    } else {
                        format!("{path}: {e}")
                    }
                })?);
            }
            for (path, text) in positional.iter().zip(formatted) {
                fs::write(path, text).map_err(|e| format!("{path}: {e}"))?;
            }
        }
        "bundle-list" => {
            if !positional.is_empty() {
                return Err("bundle-list takes no positional arguments".into());
            }
            for (path, bytes) in embedded::catalog() {
                println!("{path} {} bytes", bytes.len());
            }
        }
        "std-list" => {
            if !positional.is_empty() {
                return Err("std-list takes no positional arguments".into());
            }
            // `core` holds what system functions such as LoadLib use; it is no package.
            for (path, name, id, sig) in stdlib::catalog().filter(|e| !e.0.starts_with("core/")) {
                println!("{path}.{name} {id} {sig:?}");
            }
            for (path, name, id, sig) in stdlib::typed_catalog() {
                println!("{path}.{name} {id} {sig}");
            }
        }
        #[cfg(feature = "compiler-cli")]
        "build" | "update" => {
            if positional.len() > 1 {
                return Err(format!("{command} takes at most one project directory"));
            }
            if library
                || static_library
                || module_path.is_some()
                || library_version.is_some()
                || !libs.is_empty()
            {
                return Err(format!(
                    "{command} takes its libraries and settings from nexa.toml"
                ));
            }
            let dir = Path::new(positional.first().map_or(".", String::as_str));
            if command == "update" {
                if output.is_some()
                    || !definitions.is_empty()
                    || !disabled_features.is_empty()
                    || locked
                    || standalone
                    || standalone_target.is_some()
                {
                    return Err("update takes only a project directory".into());
                }
                project::update(dir)?;
            } else {
                let out = project::build(
                    dir,
                    &project::BuildOptions {
                        out: output.as_deref(),
                        definitions: &definitions,
                        disabled: &disabled_features,
                        locked,
                        target: standalone_target.as_deref(),
                        standalone,
                    },
                )?;
                println!("{}", out.display());
            }
        }
        #[cfg(feature = "compiler-cli")]
        "compile" => {
            if positional.is_empty() {
                return Err("expected source files".into());
            }
            let out = output.ok_or("--out required")?;
            if static_library && (library || standalone || standalone_target.is_some()) {
                return Err(
                    "--static-library cannot be combined with --library, --standalone or --target"
                        .into(),
                );
            }
            // A static library is compiled like a library but contains no others: like
            // an `.a` file in C, its own static libraries are only known to the compiler.
            if static_library {
                static_libs.clear();
            }
            let output_extension = if static_library { "nxa" } else { "nxdynlb" };
            let library = library || static_library;
            let extension = if library { output_extension } else { "nxb" };
            let wasm_target = standalone_target.as_deref() == Some("wasm32-unknown-unknown");
            if (standalone && (wasm_target || standalone_target.is_none() || library))
                || (!standalone && standalone_target.is_some() && !wasm_target)
            {
                return Err(
                    "standalone requires --standalone --target TARGET and an application".into(),
                );
            }
            if !standalone
                && Path::new(&out).extension().and_then(|s| s.to_str()) != Some(extension)
            {
                return Err(format!("output must end in .{extension}"));
            }
            if library && module_path.is_none() {
                return Err("--library and --static-library require --module LIBRARY_PATH".into());
            }
            if !library && library_version.is_some() {
                return Err("--library-version requires --library".into());
            }
            let mut sources = vec![];
            let mut language = None;
            let mut assembly = None;
            for p in &positional {
                let source_extension = Path::new(p).extension().and_then(|s| s.to_str());
                let is_assembly = source_extension == Some("nxasm");
                if assembly.is_some_and(|previous| previous != is_assembly) {
                    return Err("cannot mix NexaAssembly and NX source files in one module".into());
                }
                assembly = Some(is_assembly);
                let profile = match source_extension {
                    Some("nxpp" | "nxasm") => Language::PlusPlus,
                    Some("nxsh") => Language::Sharp,
                    Some("nxb" | "nxdynlb") => {
                        return Err("NXBF binary files are not Nexa sources".into())
                    }
                    Some("nxa") => {
                        return Err(format!(
                            "{p}: a static library is no source; give it with --static-lib"
                        ))
                    }
                    _ => return Err(format!("{p}: source must end in .nxsh or .nxpp or .nxasm")),
                };
                if language.is_some_and(|previous| previous != profile) {
                    return Err("cannot mix NX# and NX++ source files in one module".into());
                }
                language = Some(profile);
                let b = fs::read(p).map_err(|e| format!("{p}: {e}"))?;
                sources.push(String::from_utf8(b).map_err(|_| "source utf8")?);
            }
            let refs: Vec<_> = sources.iter().map(String::as_str).collect();
            // The compiler needs every library by name, also those inside others.
            let known_libs = nexa::linker::with_contained(&libs)?;
            // Contained libraries are no dynamic ones. The linker below checks the rest,
            // so the compiler must not reject them for this feature.
            let checked_features: Vec<String> = disabled_features
                .iter()
                .filter(|name| library || static_libs.is_empty() || *name != "dynlibs")
                .cloned()
                .collect();
            let language = language.ok_or("expected source files")?;
            let mut m = if assembly == Some(true) {
                let disabled = compiler::compiler_profile(&disabled_features)?;
                features::require_compiler_feature(&disabled, "assembly")?;
                if !definitions.is_empty() {
                    return Err("-D is only supported for NX++ and NX#".into());
                }
                let mut m = compiler::assembly::compile_for_target(
                    &refs,
                    library,
                    module_path.as_deref(),
                    &known_libs,
                    &registry,
                    library_version,
                    wasm_target,
                )
                .map_err(|e| compiler::name_sources(&e, &positional))?;
                m.execution.disabled_features = disabled;
                m
            } else {
                let directories = positional
                    .iter()
                    .map(|p| {
                        Path::new(p)
                            .parent()
                            .unwrap_or(Path::new("."))
                            .to_path_buf()
                    })
                    .collect::<Vec<_>>();
                let compiled = if wasm_target {
                    compiler::compile_for_wasm(
                        &refs,
                        library,
                        module_path.as_deref(),
                        &known_libs,
                        &registry,
                        language,
                        library_version,
                        &definitions,
                        &directories,
                        &checked_features,
                    )
                } else if !library && !standalone && module_path.is_none() {
                    compiler::compile_application_binary(
                        &refs,
                        &known_libs,
                        &registry,
                        language,
                        &definitions,
                        &directories,
                        &checked_features,
                    )
                } else {
                    compiler::compile_with_feature_profile(
                        &refs,
                        library,
                        module_path.as_deref(),
                        &known_libs,
                        &registry,
                        language,
                        library_version,
                        &definitions,
                        &directories,
                        &checked_features,
                    )
                };
                compiled.map_err(|e| compiler::name_sources(&e, &positional))?
            };
            // Assembly already carries the whole profile.
            m.execution.disabled_features = compiler::compiler_profile(&disabled_features)?;
            let bytes = if static_library {
                nexa::static_link::encode_archive(&m)?
            } else if static_libs.is_empty() {
                binary::nxbf::encode_module(&m)?
            } else {
                nexa::static_link::link(&m, &libs, &static_libs)?
            };
            let bytes = match dynamic_data {
                Some(_) if library => {
                    return Err("--dynamic-data is only valid for programs".into())
                }
                Some(size) => binary::dynamic_section::enable(&bytes, size)?,
                None => bytes,
            };
            let bytes = if let Some(target) = standalone_target.as_deref().filter(|_| standalone) {
                libs.retain(|(path, _)| !static_libs.contains(path));
                standalone_elf::compile(target, &bytes, &libs)?
            } else {
                bytes
            };
            // Use exclusive creation to avoid overwriting an existing compiled artifact.
            let mut options = fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            if standalone {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o755);
            }
            let mut f = options.open(&out).map_err(|e| format!("{out}: {e}"))?;
            use std::io::Write;
            f.write_all(&bytes).map_err(|e| e.to_string())?;
        }
        "verify" | "disasm" | "run" | "link-check" | "exports" | "ui-preview" | "console" => {
            if positional.len() != 1 {
                return Err("expected one binary".into());
            }
            #[cfg(not(feature = "payload-cli"))]
            let bytes = fs::read(&positional[0]).map_err(|e| format!("{}: {e}", positional[0]))?;
            #[cfg(feature = "payload-cli")]
            let bytes = {
                #[cfg(target_os = "windows")]
                let (root, embedded_libraries) = standalone_pe::load(Path::new(&positional[0]))?;
                #[cfg(target_os = "macos")]
                let (root, embedded_libraries) = standalone_macho::load(Path::new(&positional[0]))?;
                #[cfg(not(any(target_os = "windows", target_os = "macos")))]
                let (root, embedded_libraries) = standalone_elf::load(Path::new(&positional[0]))?;
                libs = embedded_libraries;
                root
            };
            #[cfg(all(feature = "runtime-cli", not(feature = "payload-cli")))]
            if matches!(
                command.as_str(),
                "run" | "console" | "ui-preview" | "link-check"
            ) {
                libs = load_dynamic_libraries(Path::new(&positional[0]), &bytes, libs)?;
            }
            // A runner offers what the program declares; permissions stay explicit.
            #[cfg(any(feature = "compiler-cli", feature = "runtime-cli"))]
            if matches!(
                command.as_str(),
                "run" | "console" | "ui-preview" | "link-check"
            ) {
                registry = declared_host(&bytes, &libs, &grants)?;
            }
            match command.as_str() {
                "verify" => {
                    let (m, contained) = binary::nxbf::decode_with_libraries(&bytes)?;
                    print!("valid NXBF: {} functions", m.functions.len());
                    if !contained.is_empty() {
                        print!(", {} contained libraries", contained.len());
                    }
                    println!();
                }
                "link-check" => {
                    #[cfg(feature = "runtime-cli")]
                    execution_host::link_application(&bytes, &libs, &registry)?;
                    #[cfg(not(feature = "runtime-cli"))]
                    Program::link_with_registry(&bytes, &libs, &registry)?;
                    println!("valid linked program");
                }
                "exports" => {
                    #[cfg(feature = "compiler-cli")]
                    let m = binary::nxbf::decode_verified(&bytes)?;
                    #[cfg(not(feature = "compiler-cli"))]
                    let m = binary::decode(&bytes)?;
                    if m.library {
                        for e in &m.function_exports {
                            println!(
                                "{} {}@{}{} {:?}",
                                e.target,
                                e.name,
                                e.version,
                                if e.default { " (default)" } else { "" },
                                e.signature
                            );
                        }
                    } else {
                        for f in m.functions.iter().filter(|f| f.exported) {
                            println!("{} {} {:?}", f.id, f.name, f.signature);
                        }
                    }
                    for c in &m.type_exports {
                        println!(
                            "{} {}@{}{} type {:?}",
                            nexa::type_exports::nominal_id(
                                m.identity.as_deref().unwrap_or(""),
                                &c.name,
                                c.version
                            ),
                            c.name,
                            c.version,
                            if c.default { " (default)" } else { "" },
                            c.ty
                        );
                    }
                    if let Some(view) = &m.ui {
                        for c in view.components.iter().filter(|c| c.exported) {
                            if m.library {
                                println!(
                                    "{} {}@{}{} component props={:?} slots={:?} events={:?}",
                                    c.id,
                                    c.name,
                                    c.version,
                                    if c.default { " (default)" } else { "" },
                                    c.prop_names,
                                    c.slot_names,
                                    c.events
                                );
                            } else {
                                println!(
                                    "{} {} component props={:?} slots={:?} events={:?}",
                                    c.id, c.name, c.prop_names, c.slot_names, c.events
                                );
                            }
                        }
                    }
                }
                "disasm" => {
                    let (m, contained) = binary::nxbf::decode_with_libraries(&bytes)?;
                    println!("{m:#?}");
                    for (_, library) in contained {
                        println!("{library:#?}");
                    }
                }
                #[cfg(feature = "runtime-cli")]
                "console" => {
                    let mut providers =
                        nsi_loader::Providers::load(nsi_dir.as_deref(), &mut registry)?;
                    // A standalone program has no program file of its own to change.
                    #[cfg(not(feature = "payload-cli"))]
                    providers.set_program_file(Path::new(&positional[0]));
                    console::run(
                        &bytes,
                        &libs,
                        &registry,
                        demo_host,
                        &entry,
                        &values,
                        explicit_entry,
                        host,
                        &mut providers,
                        |vm| configure_vm(vm, &positional[0], true),
                    )?;
                }
                #[cfg(feature = "runtime-cli")]
                "ui-preview" => {
                    let mut vm = Vm::new_with_capabilities(
                        Program::link_with_registry(&bytes, &libs, &registry)?,
                        Limits::default(),
                        HostCapabilities {
                            ui_enabled: true,
                            ..host
                        },
                    )?;
                    configure_vm(&mut vm, &positional[0], false)?;
                    vm.set_nsi_providers(vec![])?;
                    vm.mount()?;
                    let batch = vm.take_patches();
                    println!("{batch:#?}");
                    if let Some((node, id)) = event {
                        let outcome = vm.dispatch(batch.generation, node, id, &values)?;
                        match outcome {
                            vm::Execution::Completed(_) => println!("{:#?}", vm.take_patches()),
                            vm::Execution::Paused => {
                                return Err("ui-preview execution paused".into())
                            }
                            vm::Execution::AwaitingStack => {
                                return Err(
                                    "ui-preview requires scheduler polling for a pending join"
                                        .into(),
                                )
                            }
                            vm::Execution::AwaitingHost(_) => {
                                return Err("ui-preview cannot execute host requests".into())
                            }
                            vm::Execution::AwaitingNSI(request) => {
                                vm.reject_nsi(request.sequence)?;
                                return Err("ui-preview cannot execute NSI requests".into());
                            }
                        }
                    }
                }
                #[cfg(feature = "runtime-cli")]
                "run" => {
                    let module = binary::decode(&bytes)?;
                    let component_entry = module.language == Language::Sharp && !explicit_entry;
                    let virtual_root =
                        component_entry && module.ui.as_ref().is_some_and(|v| v.virtual_root);
                    let graphical = component_entry && !virtual_root;
                    if component_entry && !values.is_empty() {
                        return Err("NX# view entry takes no arguments".into());
                    }
                    if !graphical && !ndi_trusted.is_empty() {
                        return Err("--ndi-trust-dir requires an NX# view entry".into());
                    }
                    let display = if graphical {
                        Some(ndi_loader::Display::load(
                            Path::new(&positional[0]),
                            &ndi_trusted,
                            &mut registry,
                        )?)
                    } else {
                        None
                    };
                    let mut providers =
                        nsi_loader::Providers::load(nsi_dir.as_deref(), &mut registry)?;
                    // A standalone program has no program file of its own to change.
                    #[cfg(not(feature = "payload-cli"))]
                    providers.set_program_file(Path::new(&positional[0]));
                    let program = execution_host::link_application(&bytes, &libs, &registry)?;
                    #[cfg(feature = "vmscript")]
                    let foreign = program.has_foreign_bindings();
                    providers.check_program(&program)?;
                    let mut vm = Vm::new_with_capabilities(
                        program,
                        Limits::default(),
                        HostCapabilities {
                            ui_enabled: graphical,
                            ..host
                        },
                    )?;
                    configure_vm(&mut vm, &positional[0], true)?;
                    providers.configure_vm(&mut vm)?;
                    // Keep the original execution path for applications without foreign bindings.
                    #[cfg(feature = "vmscript")]
                    let mut runtime;
                    #[cfg(feature = "vmscript")]
                    let execution: &mut dyn execution_host::ExecutionHost = if foreign {
                        runtime = execution_host::NativeHost::new(&mut vm)?;
                        &mut runtime
                    } else {
                        &mut vm
                    };
                    #[cfg(not(feature = "vmscript"))]
                    let execution: &mut dyn execution_host::ExecutionHost = &mut vm;
                    if let Some(display) = display {
                        return display.run(execution, &mut providers);
                    }
                    if virtual_root {
                        return console::run_virtual(execution, &mut providers);
                    }
                    // Return values are not guest text output.
                    let _ =
                        console::invoke_text(execution, &bytes, &entry, &values, &mut providers)?;
                }
                _ => return Err("command is not supported by this executable".into()),
            }
        }
        _ => return Err("unknown command".into()),
    }
    Ok(())
}
