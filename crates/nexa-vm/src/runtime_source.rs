//! Materialize verified NXBC sources for the existing native process manager.
use crate::runtime_manager::{resolve_runtime, Entry, Language, RuntimeSpec};
use nexa::{
    bridge::{Configuration, Contract, Frame, Message},
    foreign::{self, ForeignBinding, ForeignContract, ForeignLanguage},
    Result,
};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::atomic::{AtomicU64, Ordering},
};

static NEXT_DIRECTORY: AtomicU64 = AtomicU64::new(1);

struct Workspace(PathBuf);
impl Workspace {
    fn new() -> Result<Self> {
        let parent = std::env::temp_dir();
        #[cfg(unix)]
        let parent = fs::canonicalize(parent).map_err(|e| e.to_string())?;
        if !parent.is_absolute() {
            return Err("foreign workspace root must be absolute".into());
        }
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        loop {
            let next = NEXT_DIRECTORY
                .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
                .map_err(|_| "foreign workspace identity exhausted")?;
            let path = parent.join(format!("nexa-foreign-{}-{next}", std::process::id()));
            match builder.create(&path) {
                Ok(()) => return Ok(Self(path)),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e.to_string()),
            }
        }
    }
}
impl Drop for Workspace {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn write_new(path: &Path, bytes: &[u8]) -> Result<()> {
    fs::create_dir_all(path.parent().ok_or("foreign file has no parent")?)
        .map_err(|e| e.to_string())?;
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .and_then(|mut file| file.write_all(bytes))
        .map_err(|e| e.to_string())
}

fn contract(c: &ForeignContract) -> Contract {
    Contract {
        id: c.id,
        name: c.name.clone(),
        asynchronous: c.asynchronous,
        signature: c.signature.clone(),
    }
}

// Keep each adapter out of native builds that did not opt into its language.
pub(crate) fn adapter_source(language: ForeignLanguage) -> Result<(&'static str, &'static [u8])> {
    if !nexa::foreign_build_features!().supports(language) {
        return Err("foreign runtime not enabled in this native build".into());
    }
    match language {
        #[cfg(feature = "scriptrun-python")]
        ForeignLanguage::Python => Ok((
            "python.py",
            include_bytes!("../../../src/bridge/adapters/python.py"),
        )),
        #[cfg(feature = "scriptrun-nodejs")]
        ForeignLanguage::NodeJs => Ok((
            "nodejs.cjs",
            include_bytes!("../../../src/bridge/adapters/nodejs.cjs"),
        )),
        #[cfg(feature = "scriptrun-php")]
        ForeignLanguage::Php => Ok((
            "php.php",
            include_bytes!("../../../src/bridge/adapters/php.php"),
        )),
        #[cfg(feature = "vmrun-java")]
        ForeignLanguage::Java => Ok((
            "NexaBridge.java",
            include_bytes!("../../../src/bridge/adapters/NexaBridge.java"),
        )),
        #[allow(unreachable_patterns)]
        _ => Err("foreign runtime not enabled in this native build".into()),
    }
}

/// Files live at least as long as their corresponding process and are never
/// shared across V-stacks. Only the trusted host may opt into this execution.
pub(crate) struct PreparedRuntime {
    pub spec: RuntimeSpec,
    pub config: Configuration,
    _workspace: Workspace,
}
impl PreparedRuntime {
    pub fn new(binding: &ForeignBinding, executable: Option<&Path>) -> Result<Self> {
        let (adapter_name, adapter_bytes) = adapter_source(binding.language)?;
        let config = Configuration {
            functions: binding.functions.iter().map(contract).collect(),
            callbacks: binding.callbacks.iter().map(contract).collect(),
        };
        // Reject unrepresentable configurations before creating files or starting tools.
        Frame {
            id: 0,
            message: Message::Config(config.clone()),
        }
        .encode()?;
        let language = match binding.language {
            ForeignLanguage::Python => Language::Python,
            ForeignLanguage::NodeJs => Language::NodeJs,
            ForeignLanguage::Php => Language::Php,
            ForeignLanguage::Java => Language::Java,
        };
        let executable = resolve_runtime(language, executable)?;
        let workspace = Workspace::new()?;
        let sources = workspace.0.join("source");
        let adapters = workspace.0.join("adapter");
        fs::create_dir(&sources).map_err(|e| e.to_string())?;
        fs::create_dir(&adapters).map_err(|e| e.to_string())?;
        for (name, data) in &binding.files {
            if foreign::relative(name)? != *name {
                return Err("noncanonical foreign file path".into());
            }
            write_new(&sources.join(name), data)?;
        }
        let adapter = adapters.join(adapter_name);
        write_new(&adapter, adapter_bytes)?;
        let entry = match binding.language {
            ForeignLanguage::Java => {
                let classes = workspace.0.join("classes");
                fs::create_dir(&classes).map_err(|e| e.to_string())?;
                compile_java(&executable, &sources, &classes, &adapter, binding)?;
                Entry::Java {
                    classes,
                    export_class: binding.entry.clone(),
                }
            }
            language => {
                if foreign::relative(&binding.entry)? != binding.entry
                    || !binding.files.contains_key(&binding.entry)
                {
                    return Err("invalid foreign entry file".into());
                }
                let module = sources.join(&binding.entry);
                match language {
                    ForeignLanguage::Python => Entry::Python { adapter, module },
                    ForeignLanguage::NodeJs => Entry::NodeJs { adapter, module },
                    ForeignLanguage::Php => Entry::Php { adapter, module },
                    ForeignLanguage::Java => unreachable!(),
                }
            }
        };
        Ok(Self {
            spec: RuntimeSpec {
                executable: Some(executable),
                entry,
            },
            config,
            _workspace: workspace,
        })
    }
}

fn compile_java(
    java: &Path,
    sources: &Path,
    classes: &Path,
    adapter: &Path,
    binding: &ForeignBinding,
) -> Result<()> {
    // The JDK must match the selected JVM; never invoke a shell or download tools.
    let name = if cfg!(windows) { "javac.exe" } else { "javac" };
    let direct = java.with_file_name(name);
    let javac = if direct.is_file() {
        direct
    } else {
        fs::canonicalize(java)
            .map_err(|e| e.to_string())?
            .with_file_name(name)
    };
    if !javac.is_file() {
        return Err("Java source provisioning requires the selected runtime's JDK (javac)".into());
    }
    let mut command = Command::new(javac);
    command
        .args([
            "--release",
            "17",
            "-encoding",
            "UTF-8",
            "-proc:none",
            "-classpath",
        ])
        .arg(classes)
        .arg("-d")
        .arg(classes)
        .arg(adapter)
        .env_remove("JDK_JAVAC_OPTIONS")
        .stdin(Stdio::null());
    for path in binding.files.keys().filter(|path| path.ends_with(".java")) {
        command.arg(sources.join(path));
    }
    let status = command.status().map_err(|e| e.to_string())?;
    if !status.success() {
        return Err(format!("foreign Java compilation failed: {status}"));
    }
    Ok(())
}
