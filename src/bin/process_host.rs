//! nxvm's provider for `std/process`. The VM has checked every request: the program
//! lies in a shared native folder and the token belongs to the caller. This module
//! starts the programs and moves their bytes. The children run with the rights of
//! the user who started nxvm; they are not sandboxed.
use super::execution_host::ExecutionHost;
use nexa::{
    process_contract::{ProcOp, MAX_RUNNING},
    vm::{Execution, HostRequest, Vm},
    Result, Type, Value,
};
use std::{
    collections::{BTreeMap, VecDeque},
    io::{Read, Write},
    process::{Child, ChildStdin, Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, TryRecvError},
        Arc, Condvar, Mutex, MutexGuard,
    },
    thread::{self, JoinHandle},
    time::Duration,
};

/// Bytes of output kept per stream before the child has to wait for the program.
const BUFFER: usize = 1 << 20;
const TICK: Duration = Duration::from_millis(20);

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Default)]
struct Stream {
    bytes: VecDeque<u8>,
    ended: bool,
}
/// Output and error output of one child, filled by two reader threads.
#[derive(Default)]
struct Pipes {
    streams: Mutex<([Stream; 2], bool)>,
    changed: Condvar,
}
impl Pipes {
    fn fill(self: Arc<Self>, index: usize, mut source: impl Read + Send + 'static) {
        thread::spawn(move || {
            let mut chunk = [0u8; 8192];
            loop {
                let n = match source.read(&mut chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => n,
                };
                let mut state = lock(&self.streams);
                while state.0[index].bytes.len() >= BUFFER && !state.1 {
                    state = self
                        .changed
                        .wait_timeout(state, TICK)
                        .unwrap_or_else(|e| e.into_inner())
                        .0;
                }
                if state.1 {
                    return;
                }
                state.0[index].bytes.extend(&chunk[..n]);
                self.changed.notify_all();
            }
            lock(&self.streams).0[index].ended = true;
            self.changed.notify_all();
        });
    }
    fn take(&self, index: usize, most: usize, cancel: &AtomicBool) -> Result<Vec<u8>> {
        let mut state = lock(&self.streams);
        loop {
            let stream = &mut state.0[index];
            if !stream.bytes.is_empty() || stream.ended {
                let n = most.min(stream.bytes.len());
                let bytes: Vec<u8> = stream.bytes.drain(..n).collect();
                self.changed.notify_all();
                return Ok(bytes);
            }
            if cancel.load(Ordering::Relaxed) {
                return Err("process request cancelled".into());
            }
            state = self
                .changed
                .wait_timeout(state, TICK)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }
    fn close(&self) {
        lock(&self.streams).1 = true;
        self.changed.notify_all();
    }
}

#[derive(Clone)]
struct Handle {
    child: Arc<Mutex<Child>>,
    input: Arc<Mutex<Option<ChildStdin>>>,
    pipes: Arc<Pipes>,
}
impl Handle {
    fn running(&self) -> bool {
        matches!(lock(&self.child).try_wait(), Ok(None))
    }
    fn end(&self) {
        let mut child = lock(&self.child);
        let _ = child.kill();
        let _ = child.wait();
        drop(child);
        self.pipes.close();
    }
}

fn text(value: &Value) -> Result<&str> {
    match value {
        Value::String(s) => Ok(s),
        _ => Err("invalid process request".into()),
    }
}

fn start(args: &[Value]) -> Result<Handle> {
    let [Value::String(path), Value::Sequence(_, arguments), Value::Map(_, environment)] = args
    else {
        return Err("invalid process start request".into());
    };
    let path = std::path::Path::new(path.as_ref());
    let mut command = Command::new(path);
    for argument in arguments.iter() {
        command.arg(text(argument)?);
    }
    command.env_clear();
    for (name, value) in environment.iter() {
        command.env(text(name)?, text(value)?);
    }
    if let Some(folder) = path.parent() {
        command.current_dir(folder);
    }
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("{}: {e}", path.display()))?;
    let pipes = Arc::new(Pipes::default());
    let output = child.stdout.take().ok_or("process output missing")?;
    let error = child.stderr.take().ok_or("process error output missing")?;
    pipes.clone().fill(0, output);
    pipes.clone().fill(1, error);
    Ok(Handle {
        input: Arc::new(Mutex::new(child.stdin.take())),
        child: Arc::new(Mutex::new(child)),
        pipes,
    })
}

fn exit_code(status: std::process::ExitStatus) -> i64 {
    if let Some(code) = status.code() {
        return i64::from(code);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(signal) = status.signal() {
            return 128 + i64::from(signal);
        }
    }
    -1
}

/// Runs one request on a started process. May block; `cancel` ends a wait.
fn operate(op: ProcOp, handle: &Handle, args: &[Value], cancel: &AtomicBool) -> Result<Value> {
    match (op, args) {
        (ProcOp::Write, [Value::Sequence(_, bytes)]) => {
            let bytes = bytes
                .iter()
                .map(|b| match b {
                    Value::Byte(n) => Ok(*n),
                    _ => Err("invalid process byte"),
                })
                .collect::<std::result::Result<Vec<u8>, _>>()?;
            let mut input = lock(&handle.input);
            let stdin = input.as_mut().ok_or("the input of the process is closed")?;
            stdin
                .write_all(&bytes)
                .and_then(|()| stdin.flush())
                .map_err(|e| format!("process input: {e}"))?;
            Ok(Value::Int(
                i64::try_from(bytes.len()).map_err(|_| "write too large")?,
            ))
        }
        (ProcOp::CloseInput, []) => {
            lock(&handle.input).take();
            Ok(Value::Bool(true))
        }
        (ProcOp::Read | ProcOp::ReadError, [Value::Int(most)]) => {
            let most = usize::try_from(*most).map_err(|_| "invalid process read length")?;
            let index = usize::from(op == ProcOp::ReadError);
            let bytes = handle.pipes.take(index, most, cancel)?;
            Value::make(
                Type::Slice(Arc::new(Type::Byte)),
                bytes.into_iter().map(Value::Byte).collect(),
            )
        }
        (ProcOp::Wait, []) => loop {
            if let Some(status) = lock(&handle.child)
                .try_wait()
                .map_err(|e| format!("process wait: {e}"))?
            {
                return Ok(Value::Int(exit_code(status)));
            }
            if cancel.load(Ordering::Relaxed) {
                return Err("process request cancelled".into());
            }
            thread::sleep(TICK);
        },
        (ProcOp::Kill, []) => {
            let mut child = lock(&handle.child);
            if matches!(child.try_wait(), Ok(None)) {
                child.kill().map_err(|e| format!("process kill: {e}"))?;
            }
            Ok(Value::Bool(true))
        }
        _ => Err("invalid process request".into()),
    }
}

type Reply = Result<(Value, Option<Handle>)>;

struct Job {
    sequence: u64,
    cancel: Arc<AtomicBool>,
    result: Receiver<Reply>,
    thread: JoinHandle<()>,
    abandoned: bool,
}

#[derive(Default)]
pub(crate) struct Driver {
    processes: BTreeMap<i64, Handle>,
    jobs: Vec<Job>,
}
impl Driver {
    fn reply(&self, op: ProcOp, token: i64, args: &[Value], cancel: &AtomicBool) -> Reply {
        if op == ProcOp::Start {
            return Ok((Value::Int(token), Some(start(args)?)));
        }
        let handle = self.processes.get(&token).ok_or("unknown process")?;
        operate(op, handle, args, cancel).map(|value| (value, None))
    }
    fn running(&self) -> usize {
        self.processes.values().filter(|h| h.running()).count()
    }
    pub(crate) fn start(
        &mut self,
        vm: &mut dyn ExecutionHost,
        request: &HostRequest,
    ) -> Result<Option<Execution>> {
        let result = (|| {
            let op = ProcOp::from_id(request.function).ok_or("unknown process operation")?;
            let [Value::Bool(awaited), Value::Int(token), args @ ..] = request.args.as_slice()
            else {
                return Err("invalid process request".into());
            };
            self.prune(vm.vm());
            if op == ProcOp::Start && self.running() >= MAX_RUNNING {
                return Err(format!("at most {MAX_RUNNING} processes can run at once"));
            }
            if !awaited {
                let (value, handle) = self.reply(op, *token, args, &AtomicBool::new(false))?;
                if let Some(handle) = handle {
                    self.processes.insert(*token, handle);
                }
                return vm.resume(request.sequence, Some(value));
            }
            let cancel = Arc::new(AtomicBool::new(false));
            let (tx, rx) = mpsc::sync_channel(1);
            let token = *token;
            let args = args.to_vec();
            let handle = self.processes.get(&token).cloned();
            let stop = cancel.clone();
            let thread = thread::Builder::new()
                .name("nexa-process".into())
                .spawn(move || {
                    let reply = if op == ProcOp::Start {
                        start(&args).map(|h| (Value::Int(token), Some(h)))
                    } else {
                        handle
                            .ok_or_else(|| "unknown process".to_string())
                            .and_then(|h| operate(op, &h, &args, &stop))
                            .map(|value| (value, None))
                    };
                    let _ = tx.send(reply);
                })
                .map_err(|e| format!("process worker: {e}"))?;
            self.jobs.push(Job {
                sequence: request.sequence,
                cancel,
                result: rx,
                thread,
                abandoned: false,
            });
            Ok(None)
        })();
        if result.is_err() && vm.vm().pending_requests().contains(&request.sequence) {
            vm.reject(request.sequence)?;
        }
        result
    }
    pub(crate) fn has_pending(&self) -> bool {
        self.jobs.iter().any(|j| !j.abandoned)
    }
    /// Ends the processes that the program can no longer reach and stops work
    /// for requests the VM dropped.
    pub(crate) fn prune(&mut self, vm: &Vm) {
        let live = vm.live_processes();
        self.processes.retain(|token, handle| {
            let keep = live.contains(token);
            if !keep {
                handle.end();
            }
            keep
        });
        let pending = vm.pending_requests();
        for job in &mut self.jobs {
            if !pending.contains(&job.sequence) {
                job.abandoned = true;
                job.cancel.store(true, Ordering::Relaxed);
            }
        }
        self.jobs
            .retain(|job| !(job.abandoned && job.thread.is_finished()));
    }
    pub(crate) fn poll(&mut self, vm: &mut dyn ExecutionHost) -> Result<Option<Execution>> {
        self.prune(vm.vm());
        for i in 0..self.jobs.len() {
            let job = &self.jobs[i];
            if job.abandoned
                || !vm.vm().can_resume_process(job.sequence)
                || !vm.can_resume_provider(job.sequence)
            {
                continue;
            }
            let reply = match job.result.try_recv() {
                Ok(reply) => reply,
                Err(TryRecvError::Empty) => continue,
                Err(TryRecvError::Disconnected) => Err("process worker terminated".into()),
            };
            let job = self.jobs.remove(i);
            let sequence = job.sequence;
            let result = reply.and_then(|(value, handle)| {
                if let (Some(handle), Value::Int(token)) = (handle, &value) {
                    self.processes.insert(*token, handle);
                }
                vm.resume(sequence, Some(value))
            });
            if result.is_err() && vm.vm().pending_requests().contains(&sequence) {
                vm.reject(sequence)?;
            }
            return result;
        }
        Ok(None)
    }
}
impl Drop for Driver {
    fn drop(&mut self) {
        for job in &self.jobs {
            job.cancel.store(true, Ordering::Relaxed);
        }
        for handle in self.processes.values() {
            handle.end();
        }
    }
}
