//! Windows native host ownership of foreign runtime processes. This standalone
//! platform counterpart to runtime_manager.rs deliberately uses the existing
//! adapter stdio mode and NBP Dispatcher contract. It is not yet wired into
//! the native VM host.
#![cfg(windows)]
use nexa::{
    bridge::{self, Frame, Transport},
    Id, Result,
};
use std::{
    collections::BTreeMap,
    env, fs,
    io::{self, PipeReader, PipeWriter, Read},
    os::windows::io::{AsRawHandle, RawHandle},
    path::{Path, PathBuf},
    process::{Child, Command, ExitStatus, Stdio},
    sync::mpsc::{self, Sender},
    thread::{self, JoinHandle},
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
    fn windows_executables(self) -> &'static [&'static str] {
        match self {
            Self::Python => &["python3.exe", "python.exe"],
            Self::NodeJs => &["node.exe"],
            Self::Php => &["php.exe"],
            Self::Java => &["java.exe"],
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
    // Never pass a batch file or an implicit extension to Command on Windows.
    if !path
        .extension()
        .and_then(|s| s.to_str())
        .is_some_and(|s| s.eq_ignore_ascii_case("exe"))
    {
        return Err("Windows runtime must be an EXE file".into());
    }
    if !fs::metadata(path).map_err(|e| e.to_string())?.is_file() {
        return Err("runtime path is not a file".into());
    }
    Ok(path.to_path_buf())
}

pub fn resolve_runtime(language: Language, explicit: Option<&Path>) -> Result<PathBuf> {
    if let Some(path) = explicit {
        return executable(path);
    }
    let paths = env::var_os("PATH").ok_or("runtime PATH is not set")?;
    for directory in env::split_paths(&paths) {
        if directory.is_absolute() {
            for name in language.windows_executables() {
                if let Ok(path) = executable(&directory.join(name)) {
                    return Ok(path);
                }
            }
        }
    }
    Err(format!("runtime {} not found", language.executable()))
}

fn checked_file(path: &Path) -> Result<PathBuf> {
    // Keep an ordinary absolute Windows path for the foreign runtimes, rather
    // than introducing a verbatim path prefix by canonicalizing the file.
    let path = std::path::absolute(path).map_err(|e| e.to_string())?;
    if !fs::metadata(&path).map_err(|e| e.to_string())?.is_file() {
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

// Explicit std::io::pipe handles use synchronous anonymous Windows pipes.
// Only the dedicated worker owns the host ends. Bound the caller's wait and
// request cancellation on failure, even if a descendant retains a peer end.
#[link(name = "kernel32")]
extern "system" {
    fn CancelSynchronousIo(thread: RawHandle) -> i32;
}

fn finish_worker(worker: JoinHandle<()>) -> Result<()> {
    let start = Instant::now();
    while !worker.is_finished() {
        // SAFETY: JoinHandle retains the thread handle until after this call.
        // Only this dedicated pipe worker is cancelled. Cancellation may race
        // with entry into a blocking operation, so retry until it has exited.
        unsafe {
            CancelSynchronousIo(worker.as_raw_handle());
        }
        if start.elapsed() >= Duration::from_secs(1) {
            return Err("runtime pipe worker did not exit after cancellation".into());
        }
        thread::sleep(Duration::from_millis(10));
    }
    worker
        .join()
        .map_err(|_| "runtime pipe worker panicked".into())
}

fn probe(language: Language, path: &Path, timeout: Duration) -> Result<()> {
    let mut command = Command::new(path);
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut version_reader = None;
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
            let (reader, writer) = io::pipe().map_err(|e| e.to_string())?;
            command.arg("-version").stderr(Stdio::from(writer));
            version_reader = Some(reader);
        }
    }
    let mut child = command.spawn().map_err(|e| e.to_string())?;
    drop(command); // close the parent's retained copy of the peer end
    let start = Instant::now();
    let java_output = if let Some(stderr) = version_reader {
        let (tx, rx) = mpsc::channel();
        let worker = match thread::Builder::new().spawn(move || {
            let mut output = String::new();
            let result = stderr
                .take(4096)
                .read_to_string(&mut output)
                .map(|_| output)
                .map_err(|e| e.to_string());
            let _ = tx.send(result);
        }) {
            Ok(worker) => worker,
            Err(error) => {
                let _ = terminate(&mut child);
                return Err(error.to_string());
            }
        };
        Some((rx, worker))
    } else {
        None
    };
    let status = match wait_until(&mut child, timeout.saturating_sub(start.elapsed())) {
        Ok(Some(status)) => Ok(status),
        Ok(None) => {
            let _ = terminate(&mut child);
            Err("runtime compatibility probe timed out".to_string())
        }
        Err(error) => {
            let _ = terminate(&mut child);
            Err(error.to_string())
        }
    };
    if let Some((rx, worker)) = java_output {
        let output = if status.as_ref().is_ok_and(|s| s.success()) {
            rx.recv_timeout(timeout.saturating_sub(start.elapsed()))
                .map_err(|e| e.to_string())
                .and_then(|r| r)
        } else {
            Err("Java compatibility probe failed".into())
        };
        finish_worker(worker)?;
        if !status?.success() {
            return Err("runtime compatibility probe failed".into());
        }
        let output = output?;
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
    } else if !status?.success() {
        return Err("runtime compatibility probe failed".into());
    }
    Ok(())
}

enum PipeRequest {
    Write(Frame, Sender<Result<()>>),
    Read(Sender<Result<Frame>>),
}

struct Channel {
    requests: Option<Sender<PipeRequest>>,
    worker: Option<JoinHandle<()>>,
    timeout: Duration,
}
impl Channel {
    fn new(reader: PipeReader, writer: PipeWriter, timeout: Duration) -> Result<Self> {
        let (tx, rx) = mpsc::channel::<PipeRequest>();
        let worker = thread::Builder::new()
            .spawn(move || {
                let mut transport = Transport::new(reader, writer);
                while let Ok(request) = rx.recv() {
                    let failed = match request {
                        PipeRequest::Write(frame, reply) => {
                            let result = transport.write(&frame);
                            let failed = result.is_err();
                            failed | reply.send(result).is_err()
                        }
                        PipeRequest::Read(reply) => {
                            let result = transport.read();
                            let failed = result.is_err();
                            failed | reply.send(result).is_err()
                        }
                    };
                    if failed {
                        break;
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            requests: Some(tx),
            worker: Some(worker),
            timeout,
        })
    }
    fn write(&mut self, frame: &Frame) -> Result<()> {
        let (tx, rx) = mpsc::channel();
        self.requests
            .as_ref()
            .ok_or("runtime transport closed")?
            .send(PipeRequest::Write(frame.clone(), tx))
            .map_err(|e| e.to_string())?;
        rx.recv_timeout(self.timeout)
            .map_err(|e| format!("runtime IPC write: {e}"))?
    }
    fn read(&mut self) -> Result<Frame> {
        let (tx, rx) = mpsc::channel();
        self.requests
            .as_ref()
            .ok_or("runtime transport closed")?
            .send(PipeRequest::Read(tx))
            .map_err(|e| e.to_string())?;
        rx.recv_timeout(self.timeout)
            .map_err(|e| format!("runtime IPC read: {e}"))?
    }
    fn close(&mut self) -> Result<()> {
        drop(self.requests.take());
        if let Some(worker) = self.worker.take() {
            finish_worker(worker)?;
        }
        Ok(())
    }
}
impl Drop for Channel {
    fn drop(&mut self) {
        let _ = self.close();
    }
}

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
        let (peer_reader, writer) = io::pipe().map_err(|e| e.to_string())?;
        let (reader, peer_writer) = io::pipe().map_err(|e| e.to_string())?;
        let mut command = Command::new(path);
        command
            .stdin(Stdio::from(peer_reader))
            .stdout(Stdio::from(peer_writer))
            .stderr(Stdio::inherit());
        match &spec.entry {
            Entry::Python { adapter, module }
            | Entry::NodeJs { adapter, module }
            | Entry::Php { adapter, module } => {
                command
                    .arg(checked_file(adapter)?)
                    .arg("--stdio")
                    .arg(checked_file(module)?);
            }
            Entry::Java {
                classes,
                export_class,
            } => {
                let classes = std::path::absolute(classes).map_err(|e| e.to_string())?;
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
                command
                    .args(["-cp"])
                    .arg(classes)
                    .args(["nexa.bridge.NexaBridge", export_class.as_str()]);
            }
        }
        let mut child = command.spawn().map_err(|e| e.to_string())?;
        drop(command); // the host keeps only its own pipe ends
        match Channel::new(reader, writer, timeout) {
            Ok(channel) => Ok(Self {
                session,
                spec,
                child,
                channel: Some(channel),
            }),
            Err(error) => {
                let _ = terminate(&mut child);
                Err(error)
            }
        }
    }
    fn stop(&mut self, grace: Duration) -> Result<()> {
        // The host sends Dispatcher CLOSE first, then closes the pipe worker.
        let closed = self
            .channel
            .take()
            .map(|mut channel| channel.close())
            .unwrap_or(Ok(()));
        let stopped = match wait_until(&mut self.child, grace) {
            Ok(Some(_)) => Ok(()),
            Ok(None) => terminate(&mut self.child),
            Err(error) => {
                let _ = terminate(&mut self.child);
                Err(error.to_string())
            }
        };
        closed.and(stopped)
    }
}
impl Drop for Runtime {
    fn drop(&mut self) {
        let _ = terminate(&mut self.child);
        drop(self.channel.take());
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
            let stopped = terminate(&mut runtime.child);
            let closed = runtime
                .channel
                .take()
                .map(|mut channel| channel.close())
                .unwrap_or(Ok(()));
            if let Err(cleanup) = closed.and(stopped) {
                return Err(format!(
                    "{}; runtime cleanup: {cleanup}",
                    result.err().unwrap_or_default()
                ));
            }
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
