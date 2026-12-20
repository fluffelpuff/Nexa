//! Native host ownership of foreign runtime processes. The Dispatcher remains
//! responsible for NBP contracts, session state and VM-side cancellation.
//! Unix implementation; Windows adapter launch is not implemented here.
#![cfg(unix)]
use nexa::{
    bridge::{self, Frame, Transport},
    Id, Result,
};
use std::{
    collections::BTreeMap,
    env, fs,
    io::Read,
    os::{
        fd::{AsRawFd, OwnedFd},
        unix::{fs::PermissionsExt, net::UnixStream, process::CommandExt},
    },
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    thread,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Language {
    Python,
    NodeJs,
    Php,
    Java,
}
impl Language {
    fn executable(self) -> &'static str {
        match self {
            Self::Python => "python3",
            Self::NodeJs => "node",
            Self::Php => "php",
            Self::Java => "java",
        }
    }
}

/// The host supplies stable identities for its VM stack and foreign block.
/// A manager belongs to exactly one VM. Never use a peer-supplied identity.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct RuntimeKey {
    pub stack: u64,
    pub block: Id,
}

/// Paths point to files already prepared by the trusted host. Extracting and
/// compiling foreign sources is not a responsibility of the process manager.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Entry {
    Python {
        adapter: PathBuf,
        module: PathBuf,
    },
    NodeJs {
        adapter: PathBuf,
        module: PathBuf,
    },
    Php {
        adapter: PathBuf,
        module: PathBuf,
    },
    Java {
        classes: PathBuf,
        export_class: String,
    },
}
impl Entry {
    fn language(&self) -> Language {
        match self {
            Self::Python { .. } => Language::Python,
            Self::NodeJs { .. } => Language::NodeJs,
            Self::Php { .. } => Language::Php,
            Self::Java { .. } => Language::Java,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RuntimeSpec {
    pub executable: Option<PathBuf>,
    pub entry: Entry,
}

fn executable(path: &Path) -> Result<PathBuf> {
    if !path.is_absolute() {
        return Err("runtime executable must be an absolute path".into());
    }
    let metadata = fs::metadata(path).map_err(|e| e.to_string())?;
    if !metadata.is_file() || metadata.permissions().mode() & 0o111 == 0 {
        return Err("runtime path is not an executable file".into());
    }
    // Preserve the launcher name (notably a Python virtualenv symlink).
    Ok(path.to_path_buf())
}

pub fn resolve_runtime(language: Language, explicit: Option<&Path>) -> Result<PathBuf> {
    if let Some(path) = explicit {
        return executable(path);
    }
    let paths = env::var_os("PATH").ok_or("runtime PATH is not set")?;
    for directory in env::split_paths(&paths) {
        // Do not execute a program from an implicit or relative working directory.
        if directory.is_absolute() {
            if let Ok(path) = executable(&directory.join(language.executable())) {
                return Ok(path);
            }
        }
    }
    Err(format!("runtime {} not found", language.executable()))
}

fn checked_file(path: &Path) -> Result<PathBuf> {
    let path = fs::canonicalize(path).map_err(|e| e.to_string())?;
    if !path.is_file() {
        return Err("runtime entry is not a file".into());
    }
    Ok(path)
}

fn wait_until(child: &mut Child, timeout: Duration) -> std::io::Result<Option<ExitStatus>> {
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(Some(status));
        }
        if start.elapsed() >= timeout {
            return Ok(None);
        }
        thread::sleep(Duration::from_millis(10).min(timeout.saturating_sub(start.elapsed())));
    }
}

fn terminate(child: &mut Child) -> Result<()> {
    // Reap the direct child even if it exited between try_wait and kill.
    if child.try_wait().map_err(|e| e.to_string())?.is_some() {
        return Ok(());
    }
    if let Err(error) = child.kill() {
        if child.try_wait().map_err(|e| e.to_string())?.is_none() {
            return Err(error.to_string());
        }
    }
    child.wait().map_err(|e| e.to_string())?;
    Ok(())
}

fn probe(language: Language, path: &Path, timeout: Duration) -> Result<()> {
    let mut command = Command::new(path);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    match language {
        Language::Python => {
            command.args(["-I", "-c", "import sys, asyncio, dataclasses; sys.exit(0 if sys.version_info >= (3, 8) else 1)"]);
        }
        Language::NodeJs => {
            command.args(["-e", "const a = require('node:async_hooks'); process.exit(typeof Object.hasOwn === 'function' && typeof [].at === 'function' && typeof a.AsyncLocalStorage === 'function' ? 0 : 1)"]);
        }
        Language::Php => {
            command.args([
                "-r",
                "exit(PHP_VERSION_ID >= 80100 && PHP_INT_SIZE === 8 ? 0 : 1);",
            ]);
        }
        Language::Java => {
            command.arg("-version").stderr(Stdio::piped());
        }
    }
    let mut child = command.spawn().map_err(|e| e.to_string())?;
    let status = match wait_until(&mut child, timeout) {
        Ok(Some(status)) => status,
        Ok(None) => {
            terminate(&mut child)?;
            return Err("runtime compatibility probe timed out".into());
        }
        Err(error) => {
            let _ = terminate(&mut child);
            return Err(error.to_string());
        }
    };
    if !status.success() {
        return Err("runtime compatibility probe failed".into());
    }
    if language == Language::Java {
        let mut output = String::new();
        child
            .stderr
            .take()
            .ok_or("missing Java version output")?
            .take(4096)
            .read_to_string(&mut output)
            .map_err(|e| e.to_string())?;
        let major = output.lines().find_map(|line| {
            let version = line.split_once("version \"")?.1;
            version
                .split(|c: char| !c.is_ascii_digit())
                .next()?
                .parse::<u32>()
                .ok()
        });
        if !matches!(major, Some(n) if n >= 17) {
            return Err("Java 17 or newer required".into());
        }
    }
    Ok(())
}

type Channel = Transport<UnixStream, UnixStream>;
struct Runtime {
    session: u64,
    spec: RuntimeSpec,
    child: Child,
    channel: Option<Channel>,
}
impl Runtime {
    fn launch(session: u64, spec: RuntimeSpec, timeout: Duration) -> Result<Self> {
        let language = spec.entry.language();
        let path = resolve_runtime(language, spec.executable.as_deref())?;
        probe(language, &path, timeout)?;
        let (transport, peer) = bridge::unix_pair()?;
        let (reader, writer) = transport.into_parts();
        reader
            .set_read_timeout(Some(timeout))
            .map_err(|e| e.to_string())?;
        writer
            .set_write_timeout(Some(timeout))
            .map_err(|e| e.to_string())?;
        let mut command = Command::new(path);
        command
            .stdin(Stdio::null())
            .stderr(Stdio::inherit())
            .stdout(Stdio::inherit());
        match &spec.entry {
            Entry::Python { adapter, module }
            | Entry::NodeJs { adapter, module }
            | Entry::Php { adapter, module } => {
                let fd = peer.as_raw_fd();
                if fd < 3 {
                    return Err("NBP peer descriptor below standard descriptors".into());
                }
                command
                    .arg(checked_file(adapter)?)
                    .arg(fd.to_string())
                    .arg(checked_file(module)?);
                // Clear CLOEXEC in the child only. The parent never exposes an
                // inheritable socket to concurrent, unrelated process launches.
                // SAFETY: the connected peer remains owned until spawn returns;
                // fcntl is async-signal-safe and the closure allocates nothing.
                unsafe {
                    command.pre_exec(move || {
                        let flags = libc::fcntl(fd, libc::F_GETFD);
                        if flags == -1
                            || libc::fcntl(fd, libc::F_SETFD, flags & !libc::FD_CLOEXEC) == -1
                        {
                            return Err(std::io::Error::last_os_error());
                        }
                        Ok(())
                    });
                }
            }
            Entry::Java {
                classes,
                export_class,
            } => {
                let classes = fs::canonicalize(classes).map_err(|e| e.to_string())?;
                if !classes.is_dir()
                    || env::join_paths([&classes])
                        .map_err(|e| e.to_string())?
                        .as_os_str()
                        != classes.as_os_str()
                {
                    return Err("invalid Java class directory".into());
                }
                if export_class.is_empty() || export_class.contains('\0') {
                    return Err("invalid Java export class".into());
                }
                let input: OwnedFd = peer.try_clone().map_err(|e| e.to_string())?.into();
                let output: OwnedFd = peer.try_clone().map_err(|e| e.to_string())?.into();
                command
                    .args(["-cp"])
                    .arg(classes)
                    .args(["nexa.bridge.NexaBridge", export_class.as_str()]);
                command
                    .stdin(Stdio::from(input))
                    .stdout(Stdio::from(output));
            }
        }
        let child = command.spawn().map_err(|e| e.to_string())?;
        drop(command);
        drop(peer);
        Ok(Self {
            session,
            spec,
            child,
            channel: Some(Transport::new(reader, writer)),
        })
    }

    fn stop(&mut self, grace: Duration) -> Result<()> {
        // Dispatcher CLOSE must be delivered first if the session is healthy.
        // Closing the transport also unblocks a peer waiting for a message.
        drop(self.channel.take());
        match wait_until(&mut self.child, grace) {
            Ok(Some(_)) => Ok(()),
            Ok(None) => terminate(&mut self.child),
            Err(error) => {
                let _ = terminate(&mut self.child);
                Err(error.to_string())
            }
        }
    }
}
impl Drop for Runtime {
    fn drop(&mut self) {
        drop(self.channel.take());
        let _ = terminate(&mut self.child);
    }
}

/// Owns the processes and their transports. The trusted VM host must route all
/// frames through its existing Dispatcher and disconnect there on every error.
/// No implicit retry of a failed or already executed foreign call occurs here.
pub struct RuntimeManager {
    runtimes: BTreeMap<RuntimeKey, Runtime>,
    next_session: u64,
    timeout: Duration,
    grace: Duration,
}
impl RuntimeManager {
    pub fn new(timeout: Duration, grace: Duration) -> Result<Self> {
        if timeout.is_zero() {
            return Err("runtime IPC timeout must be nonzero".into());
        }
        Ok(Self {
            runtimes: BTreeMap::new(),
            next_session: 1,
            timeout,
            grace,
        })
    }

    /// Called lazily on the first invocation. `true` means the host must open
    /// a new Dispatcher session and deliver HELLO/CONFIG before its first CALL.
    /// A reused process retains its foreign module state.
    pub fn get_or_start(&mut self, key: RuntimeKey, spec: &RuntimeSpec) -> Result<(u64, bool)> {
        if let Some(runtime) = self.runtimes.get_mut(&key) {
            if &runtime.spec != spec {
                return Err("runtime configuration changed during its lifetime".into());
            }
            if runtime
                .child
                .try_wait()
                .map_err(|e| e.to_string())?
                .is_some()
                || runtime.channel.is_none()
            {
                return Err("runtime session failed; disconnect before reuse".into());
            }
            return Ok((runtime.session, false));
        }
        let session = self.next_session;
        self.next_session = session
            .checked_add(1)
            .ok_or("runtime session ID exhausted")?;
        let runtime = Runtime::launch(session, spec.clone(), self.timeout)?;
        self.runtimes.insert(key, runtime);
        Ok((session, true))
    }

    pub fn session(&self, key: RuntimeKey) -> Option<u64> {
        self.runtimes.get(&key).map(|r| r.session)
    }

    fn channel_op<T>(
        &mut self,
        session: u64,
        operation: impl FnOnce(&mut Channel) -> Result<T>,
    ) -> Result<T> {
        let runtime = self
            .runtimes
            .values_mut()
            .find(|r| r.session == session)
            .ok_or("unknown runtime session")?;
        let result = operation(runtime.channel.as_mut().ok_or("runtime transport closed")?);
        if result.is_err() {
            // Fail closed after a partial frame or transport fault. Retain the
            // association until the host disconnects the Dispatcher session.
            drop(runtime.channel.take());
            let _ = terminate(&mut runtime.child);
        }
        result
    }
    pub fn send(&mut self, session: u64, frame: &Frame) -> Result<()> {
        self.channel_op(session, |channel| channel.write(frame))
    }
    pub fn receive(&mut self, session: u64) -> Result<Frame> {
        self.channel_op(session, Channel::read)
    }

    /// The host closes the matching Dispatcher session before calling stop.
    pub fn stop(&mut self, session: u64) -> Result<()> {
        let key = self
            .runtimes
            .iter()
            .find_map(|(key, runtime)| (runtime.session == session).then_some(*key))
            .ok_or("unknown runtime session")?;
        let mut runtime = self
            .runtimes
            .remove(&key)
            .ok_or("unknown runtime session")?;
        runtime.stop(self.grace)
    }

    /// The host uses these IDs to close the Dispatcher sessions of a destroyed
    /// V-stack, then calls stop for each ID. No unrelated stack is affected.
    pub fn stack_sessions(&self, stack: u64) -> Vec<u64> {
        self.runtimes
            .iter()
            .filter_map(|(key, runtime)| (key.stack == stack).then_some(runtime.session))
            .collect()
    }
    pub fn sessions(&self) -> Vec<u64> {
        self.runtimes.values().map(|r| r.session).collect()
    }
}
