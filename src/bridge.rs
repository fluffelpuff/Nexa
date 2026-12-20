//! Host-side Nexa Bridge Protocol session. Transport and language execution are
//! separate; no peer message is allowed to start an independent VM entry.
pub use crate::binary::bridge::{
    Configuration, Contract, Frame, Message, WireAggregate, WireValue, MAX_ARGUMENTS,
    MAX_CONTRACTS, MAX_PAYLOAD, VERSION,
};
use crate::{
    contracts::check_args,
    vm::{Execution, HostRequest, Vm},
    Id, Result, Value,
};
use std::collections::BTreeMap;
use std::io::{Read, Write};

mod dispatcher;
mod references;
pub use dispatcher::{Dispatch, Dispatcher};
use references::Grants;
type ReferenceCheck<'a> = &'a dyn Fn(u64, &Value) -> Result<()>;

/// Separate reader and writer so an IPC owner can service callbacks while an
/// outgoing call is waiting. The owner must close both endpoints on I/O failure.
pub struct Transport<R, W> {
    reader: R,
    writer: W,
}
impl<R: Read, W: Write> Transport<R, W> {
    pub fn new(reader: R, writer: W) -> Self {
        Self { reader, writer }
    }
    pub fn read(&mut self) -> Result<Frame> {
        Frame::read_from(&mut self.reader)
    }
    pub fn write(&mut self, frame: &Frame) -> Result<()> {
        frame.write_to(&mut self.writer)
    }
    pub fn into_parts(self) -> (R, W) {
        (self.reader, self.writer)
    }
}

/// Unnamed, connected, local sockets; no publicly reachable listener is opened.
/// The trusted process launcher must hand the peer endpoint to its own adapter.
#[cfg(unix)]
pub fn unix_pair() -> Result<(
    Transport<std::os::unix::net::UnixStream, std::os::unix::net::UnixStream>,
    std::os::unix::net::UnixStream,
)> {
    use std::os::unix::net::UnixStream;
    let (host, peer) = UnixStream::pair().map_err(|e| e.to_string())?;
    let reader = host.try_clone().map_err(|e| e.to_string())?;
    Ok((Transport::new(reader, host), peer))
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod windows;
#[cfg(windows)]
pub use windows::named_pipe_pair;

/// Connect to a local byte-mode named pipe created by the trusted IPC launcher.
/// For host-created sessions prefer `named_pipe_pair`, which verifies both endpoints.
/// External server identity/ACL checks remain the responsibility of the trusted launcher.
#[cfg(windows)]
pub fn connect_named_pipe(name: &str) -> Result<Transport<std::fs::File, std::fs::File>> {
    let suffix = name
        .strip_prefix(r"\\.\pipe\")
        .ok_or("NBP requires a local named pipe")?;
    if suffix.is_empty() || suffix.chars().any(|c| matches!(c, '\\' | '/' | '\0')) {
        return Err("invalid NBP pipe name".into());
    }
    let pipe = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(name)
        .map_err(|e| e.to_string())?;
    let reader = pipe.try_clone().map_err(|e| e.to_string())?;
    Ok(Transport::new(reader, pipe))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    New,
    WaitingHello,
    Ready,
    Closed,
}
struct Pending {
    sequence: u64,
    function: Id,
}
struct Callback {
    parent: usize,
    function: Id,
    running: bool,
}

/// The sequence is the original VM continuation, never an identity supplied by
/// the foreign process. Callback dispatch must retain its actual VM context.
#[derive(Debug, PartialEq, Eq)]
pub enum Event {
    SendConfig(Frame),
    Returned {
        sequence: u64,
        value: Option<Value>,
    },
    Failed {
        sequence: u64,
        error: String,
    },
    Callback {
        id: usize,
        sequence: u64,
        function: Id,
        args: Vec<Value>,
    },
    CallbackCancelled {
        id: usize,
        sequence: u64,
    },
    Closed {
        sequences: Vec<u64>,
    },
    ReferenceReleased {
        handle: usize,
    },
}

/// Result of a callback step. A suspended step is serviced by the trusted
/// host, then resumed through the same session, never as an ordinary VM entry.
#[derive(Debug, PartialEq, Eq)]
pub enum CallbackProgress {
    Reply(Frame),
    Suspended(Execution),
}

/// One session belongs to one VM and one foreign-language block. The trusted
/// host binds its configured contracts and owns all transport and VM operations.
/// The session never invokes a callback on its own.
pub struct Session {
    config: Configuration,
    state: State,
    next_call: usize,
    last_callback: usize,
    pending: BTreeMap<usize, Pending>,
    callbacks: BTreeMap<usize, Callback>,
    grants: Grants,
}
impl Session {
    pub fn new(config: Configuration) -> Result<Self> {
        config.validate()?;
        // Validate that the whole configuration fits in one protocol message.
        Frame {
            id: 0,
            message: Message::Config(config.clone()),
        }
        .encode()?;
        Ok(Self {
            config,
            state: State::New,
            next_call: 1,
            last_callback: 0,
            pending: BTreeMap::new(),
            callbacks: BTreeMap::new(),
            grants: Grants::new(),
        })
    }
    pub fn hello(&mut self) -> Result<Frame> {
        if self.state != State::New {
            return Err("NBP handshake already started".into());
        }
        self.state = State::WaitingHello;
        Ok(Frame {
            id: 0,
            message: Message::Hello,
        })
    }
    fn ready(&self) -> Result<()> {
        if self.state == State::Ready {
            Ok(())
        } else {
            Err("NBP session not ready".into())
        }
    }
    fn function(&self, id: Id) -> Result<&Contract> {
        self.config
            .functions
            .iter()
            .find(|c| c.id == id)
            .ok_or_else(|| "NBP function not declared".into())
    }
    fn callback(&self, id: Id) -> Result<&Contract> {
        self.config
            .callbacks
            .iter()
            .find(|c| c.id == id)
            .ok_or_else(|| "NBP callback not granted".into())
    }
    fn check_result(c: &Contract, value: &Option<Value>) -> Result<()> {
        if let Some(v) = value {
            v.validate()?;
        }
        if c.signature.result.as_ref() != value.as_ref().map(Value::ty).as_ref() {
            return Err("NBP result type mismatch".into());
        }
        Ok(())
    }
    /// Register a call originating from a verified pending ordinary VM host
    /// request. Only the trusted host may supply the actual HostRequest.
    /// A callback-emitted request can start another call in this or another
    /// session. Route its final result through the enclosing session's
    /// resume_callback, not Vm::resume. The owner must prune all affected
    /// sessions after cancellation or failure.
    pub fn begin_host_call(&mut self, vm: &Vm, request: &HostRequest) -> Result<Frame> {
        let (signature, awaited) = vm.bridge_request_contract(request)?;
        let contract = self.function(request.function)?;
        if contract.signature != signature || contract.asynchronous != awaited {
            return Err("NBP host contract mismatch".into());
        }
        self.begin_call(request.sequence, request.function, &request.args)
    }
    /// Generic host integration point; sequence is a trusted host continuation.
    /// Actual NXVM callers should use begin_host_call.
    pub fn begin_call(&mut self, sequence: u64, function: Id, args: &[Value]) -> Result<Frame> {
        self.begin_call_checked(sequence, function, args, None)
    }
    /// Bridge-only integration point for a trusted dispatcher. Ordinary host
    /// calls still use begin_host_call and cannot carry execution references.
    /// The dispatcher must bind the declared function and original continuation.
    pub fn begin_reference_call(
        &mut self,
        vm: &Vm,
        sequence: u64,
        function: Id,
        args: &[Value],
    ) -> Result<Frame> {
        self.begin_call_checked(
            sequence,
            function,
            args,
            Some(&|s, v| vm.bridge_validate_reference(s, v)),
        )
    }
    fn begin_call_checked(
        &mut self,
        sequence: u64,
        function: Id,
        args: &[Value],
        check: Option<ReferenceCheck<'_>>,
    ) -> Result<Frame> {
        self.ready()?;
        if sequence == 0 || self.pending.values().any(|p| p.sequence == sequence) {
            return Err("invalid or duplicate NBP continuation".into());
        }
        check_args(&self.function(function)?.signature.args, args)?;
        let id = self.next_call;
        let next = id.checked_add(2).ok_or("NBP call identity exhausted")?;
        let (message, grants) = if args.iter().any(|v| v.ty().contains_reference()) {
            let check = check.ok_or("NBP reference transfer requires a VM context")?;
            let mut grants = self.grants.clone();
            let args = args
                .iter()
                .map(|v| {
                    if v.ty().contains_reference() {
                        check(sequence, v)?;
                    }
                    grants.export(id, v)
                })
                .collect::<Result<Vec<_>>>()?;
            (Message::CallWithReferences { function, args }, Some(grants))
        } else {
            (
                Message::Call {
                    function,
                    args: args.to_vec(),
                },
                None,
            )
        };
        let frame = Frame { id, message };
        frame.encode()?;
        if let Some(grants) = grants {
            self.grants = grants;
        }
        self.next_call = next;
        self.pending.insert(id, Pending { sequence, function });
        Ok(frame)
    }
    /// Consume a peer message after framing. Invalid messages never grant a
    /// callback or consume a continuation. The caller should close on violation.
    pub fn receive(&mut self, frame: Frame) -> Result<Event> {
        self.receive_checked(frame, None)
    }
    /// Resolve opaque references only against the original live VM context.
    pub fn receive_with_vm(&mut self, vm: &Vm, frame: Frame) -> Result<Event> {
        self.receive_checked_with_budget(
            frame,
            Some(&|s, v| vm.bridge_validate_reference(s, v)),
            &|sequence| vm.remaining_provider_storage(sequence),
        )
    }
    fn import(
        &self,
        call: usize,
        wire: WireValue,
        check: Option<ReferenceCheck<'_>>,
        remaining: &mut usize,
    ) -> Result<Value> {
        let sequence = self
            .pending
            .get(&call)
            .ok_or("stale NBP reference parent")?
            .sequence;
        let value = self
            .grants
            .import_with_storage_budget(call, wire, remaining)?;
        if value.ty().contains_reference() {
            let check = check.ok_or("NBP reference transfer requires a VM context")?;
            check(sequence, &value)?;
        }
        Ok(value)
    }
    fn receive_checked(
        &mut self,
        frame: Frame,
        check: Option<ReferenceCheck<'_>>,
    ) -> Result<Event> {
        self.receive_checked_with_budget(frame, check, &|_| Ok(usize::MAX))
    }
    fn receive_checked_with_budget(
        &mut self,
        frame: Frame,
        check: Option<ReferenceCheck<'_>>,
        budget: &dyn Fn(u64) -> Result<usize>,
    ) -> Result<Event> {
        frame.encode()?; // also validates directly constructed frames
        if self.state == State::WaitingHello && frame.message == Message::Hello {
            self.state = State::Ready;
            return Ok(Event::SendConfig(Frame {
                id: 0,
                message: Message::Config(self.config.clone()),
            }));
        }
        self.ready()?;
        let id = frame.id;
        let message = match frame.message {
            Message::ReturnReference(v) => {
                let mut remaining =
                    budget(self.pending.get(&id).ok_or("stale NBP return")?.sequence)?;
                Message::Return(Some(self.import(id, v, check, &mut remaining)?))
            }
            Message::CallbackWithReferences {
                parent,
                function,
                args,
            } => {
                let mut remaining = budget(
                    self.pending
                        .get(&parent)
                        .ok_or("stale NBP callback parent")?
                        .sequence,
                )?;
                let args = args
                    .into_iter()
                    .map(|v| self.import(parent, v, check, &mut remaining))
                    .collect::<Result<Vec<_>>>()?;
                Message::Callback {
                    parent,
                    function,
                    args,
                }
            }
            message => message,
        };
        match message {
            Message::Return(value) => {
                let p = self.pending.get(&id).ok_or("stale NBP return")?;
                if self.callbacks.values().any(|c| c.parent == id) {
                    return Err("NBP callback still pending".into());
                }
                Self::check_result(self.function(p.function)?, &value)?;
                let sequence = p.sequence;
                self.pending.remove(&id);
                self.grants.end_call(id);
                Ok(Event::Returned { sequence, value })
            }
            Message::Error(error) => {
                let p = self.pending.get(&id).ok_or("stale NBP error")?;
                if self.callbacks.values().any(|c| c.parent == id) {
                    return Err("NBP callback still pending".into());
                }
                let sequence = p.sequence;
                self.pending.remove(&id);
                self.grants.end_call(id);
                Ok(Event::Failed { sequence, error })
            }
            Message::Callback {
                parent,
                function,
                args,
            } => {
                let sequence = self
                    .pending
                    .get(&parent)
                    .ok_or("stale NBP callback parent")?
                    .sequence;
                if id <= self.last_callback {
                    return Err("replayed NBP callback".into());
                }
                check_args(&self.callback(function)?.signature.args, &args)?;
                self.last_callback = id;
                self.callbacks.insert(
                    id,
                    Callback {
                        parent,
                        function,
                        running: false,
                    },
                );
                Ok(Event::Callback {
                    id,
                    sequence,
                    function,
                    args,
                })
            }
            Message::Cancel => {
                let c = self
                    .callbacks
                    .get(&id)
                    .ok_or("stale NBP callback cancellation")?;
                if c.running {
                    return Err("running NBP callback requires VM cancellation".into());
                }
                let sequence = self
                    .pending
                    .get(&c.parent)
                    .ok_or("stale NBP callback parent")?
                    .sequence;
                self.callbacks.remove(&id);
                Ok(Event::CallbackCancelled { id, sequence })
            }
            Message::Release(handle) => {
                self.grants.release(handle)?;
                Ok(Event::ReferenceReleased { handle })
            }
            Message::Close => Ok(Event::Closed {
                sequences: self.disconnect(),
            }),
            _ => Err("unexpected NBP peer message".into()),
        }
    }
    /// Receive and execute a non-suspending callback in its original VM task.
    /// An awaited parent commits a separate turn without consuming its request.
    /// The host must close the session on Err (including execution traps), and
    /// reject its remaining live continuations. A preflight rejection returns
    /// an ERROR frame without consuming the original host request.
    pub fn dispatch_callback(&mut self, vm: &mut Vm, frame: Frame) -> Result<Frame> {
        match self.dispatch_callback_inner(vm, frame, false, false)? {
            CallbackProgress::Reply(reply) => Ok(reply),
            CallbackProgress::Suspended(_) => Err("unexpected NBP callback suspension".into()),
        }
    }

    /// Permit an asynchronous callback of an awaited parent to suspend on an
    /// ordinary host request or a quantum boundary. The session owns completion;
    /// the host must not feed that request into a generic VM response dispatcher.
    pub fn dispatch_callback_step(
        &mut self,
        vm: &mut Vm,
        frame: Frame,
    ) -> Result<CallbackProgress> {
        self.dispatch_callback_inner(vm, frame, true, false)
    }

    fn dispatch_callback_inner(
        &mut self,
        vm: &mut Vm,
        frame: Frame,
        allow_suspend: bool,
        scheduler: bool,
    ) -> Result<CallbackProgress> {
        if !matches!(
            &frame.message,
            Message::Callback { .. } | Message::CallbackWithReferences { .. }
        ) {
            return Err("expected NBP callback message".into());
        }
        let Event::Callback {
            id,
            sequence,
            function,
            args,
        } = self.receive_with_vm(vm, frame)?
        else {
            return Err("expected NBP callback event".into());
        };
        let callback = self.callbacks.get(&id).ok_or("stale NBP callback")?;
        let parent = self
            .pending
            .get(&callback.parent)
            .ok_or("stale NBP callback parent")?;
        let parent_contract = self.function(parent.function)?;
        let contract = self.callback(function)?;
        let result = vm.bridge_callback(
            sequence,
            parent_contract,
            contract,
            &args,
            allow_suspend,
            scheduler,
        );
        match result {
            Ok(execution) => self.callback_progress(vm, id, sequence, execution),
            Err(error) if vm.pending_requests().contains(&sequence) => {
                self.fail_callback(id, error).map(CallbackProgress::Reply)
            }
            Err(error) => {
                self.cancel(sequence)?;
                Err(error)
            }
        }
    }

    fn callback_progress(
        &mut self,
        vm: &mut Vm,
        id: usize,
        sequence: u64,
        execution: Execution,
    ) -> Result<CallbackProgress> {
        if !vm.pending_requests().contains(&sequence) {
            self.cancel(sequence)?;
            return Err("NBP callback parent ended during execution".into());
        }
        match execution {
            Execution::Completed(value) => {
                self.callbacks
                    .get_mut(&id)
                    .ok_or("stale NBP callback")?
                    .running = false;
                match self.complete_callback_with_vm(vm, id, value) {
                    Ok(frame) => Ok(CallbackProgress::Reply(frame)),
                    Err(error) => {
                        vm.reject(sequence)?;
                        self.cancel(sequence)?;
                        Err(error)
                    }
                }
            }
            step @ (Execution::AwaitingHost(_)
            | Execution::AwaitingNSI(_)
            | Execution::Paused
            | Execution::AwaitingStack)
                if vm.bridge_callback_active(sequence) =>
            {
                self.callbacks
                    .get_mut(&id)
                    .ok_or("stale NBP callback")?
                    .running = true;
                Ok(CallbackProgress::Suspended(step))
            }
            _ => {
                vm.reject(sequence)?;
                self.cancel(sequence)?;
                Err("unsupported NBP callback continuation".into())
            }
        }
    }

    fn running_callback_parent(&self, id: usize) -> Result<u64> {
        self.ready()?;
        let c = self
            .callbacks
            .get(&id)
            .filter(|c| c.running)
            .ok_or("NBP callback not running")?;
        Ok(self
            .pending
            .get(&c.parent)
            .ok_or("stale NBP callback parent")?
            .sequence)
    }

    /// Deliver a response to a host request emitted by a callback, including
    /// the final result of a nested bridge call. Only the innermost active
    /// callback can consume its current request.
    /// Contract failures leave the continuation intact and can be retried.
    pub fn resume_callback(
        &mut self,
        vm: &mut Vm,
        id: usize,
        child: u64,
        value: Option<Value>,
    ) -> Result<CallbackProgress> {
        self.resume_callback_inner(vm, id, Some(child), value, false)
    }

    /// NSI replies retain their separate response channel.
    pub fn resume_callback_nsi(
        &mut self,
        vm: &mut Vm,
        id: usize,
        child: u64,
        value: Option<Value>,
    ) -> Result<CallbackProgress> {
        self.resume_callback_inner(vm, id, Some(child), value, true)
    }

    /// Continue a callback which exhausted its instruction quantum.
    pub fn resume_callback_execution(
        &mut self,
        vm: &mut Vm,
        id: usize,
    ) -> Result<CallbackProgress> {
        self.resume_callback_inner(vm, id, None, None, false)
    }

    fn resume_callback_inner(
        &mut self,
        vm: &mut Vm,
        id: usize,
        child: Option<u64>,
        value: Option<Value>,
        nsi: bool,
    ) -> Result<CallbackProgress> {
        let sequence = self.running_callback_parent(id)?;
        match vm.bridge_resume_callback(sequence, child, value, nsi) {
            Ok(execution) => self.callback_progress(vm, id, sequence, execution),
            Err(error) if vm.bridge_callback_active(sequence) => Err(error),
            Err(error) => {
                self.cancel(sequence)?;
                Err(error)
            }
        }
    }

    /// Consume a peer CANCEL for a running callback. Like a callback trap,
    /// abort its original call as well; previously committed turns survive.
    /// The returned parent CANCEL must be sent to the peer.
    pub fn cancel_running_callback(&mut self, vm: &mut Vm, frame: Frame) -> Result<Frame> {
        frame.encode()?;
        if frame.message != Message::Cancel {
            return Err("expected NBP callback cancellation".into());
        }
        let sequence = self.running_callback_parent(frame.id)?;
        if vm.pending_requests().contains(&sequence) {
            vm.cancel_task(sequence)?;
        }
        self.cancel(sequence)
    }

    pub fn complete_callback(&mut self, id: usize, value: Option<Value>) -> Result<Frame> {
        self.complete_callback_checked(id, value, None)
    }
    pub fn complete_callback_with_vm(
        &mut self,
        vm: &Vm,
        id: usize,
        value: Option<Value>,
    ) -> Result<Frame> {
        self.complete_callback_checked(id, value, Some(&|s, v| vm.bridge_validate_reference(s, v)))
    }
    fn complete_callback_checked(
        &mut self,
        id: usize,
        value: Option<Value>,
        check: Option<ReferenceCheck<'_>>,
    ) -> Result<Frame> {
        self.ready()?;
        let c = self.callbacks.get(&id).ok_or("stale NBP callback")?;
        if c.running {
            return Err("NBP callback still running".into());
        }
        Self::check_result(self.callback(c.function)?, &value)?;
        let (message, grants) =
            if let Some(v) = value.as_ref().filter(|v| v.ty().contains_reference()) {
                let sequence = self
                    .pending
                    .get(&c.parent)
                    .ok_or("stale NBP callback parent")?
                    .sequence;
                let check = check.ok_or("NBP reference transfer requires a VM context")?;
                check(sequence, v)?;
                let mut grants = self.grants.clone();
                (
                    Message::CallbackReturnReference(grants.export(c.parent, v)?),
                    Some(grants),
                )
            } else {
                (Message::CallbackReturn(value), None)
            };
        let frame = Frame { id, message };
        frame.encode()?;
        if let Some(grants) = grants {
            self.grants = grants;
        }
        self.callbacks.remove(&id);
        Ok(frame)
    }
    pub fn fail_callback(&mut self, id: usize, error: String) -> Result<Frame> {
        self.ready()?;
        let c = self.callbacks.get(&id).ok_or("stale NBP callback")?;
        if c.running {
            return Err("NBP callback still running".into());
        }
        let frame = Frame {
            id,
            message: Message::Error(error),
        };
        frame.encode()?;
        self.callbacks.remove(&id);
        Ok(frame)
    }
    /// Cancel an original VM continuation and invalidate its outstanding callbacks.
    pub fn cancel(&mut self, sequence: u64) -> Result<Frame> {
        self.ready()?;
        let id = self
            .pending
            .iter()
            .find(|(_, p)| p.sequence == sequence)
            .map(|(&id, _)| id)
            .ok_or("stale NBP continuation")?;
        self.pending.remove(&id);
        self.grants.end_call(id);
        self.callbacks.retain(|_, c| c.parent != id);
        Ok(Frame {
            id,
            message: Message::Cancel,
        })
    }
    /// Remove calls whose VM continuations have already ended or been revoked.
    /// Returned frames are sent by the host; on I/O failure disconnect instead.
    pub fn prune(&mut self, live_sequences: &[u64]) -> Vec<Frame> {
        let stale: Vec<_> = self
            .pending
            .values()
            .filter(|p| !live_sequences.contains(&p.sequence))
            .map(|p| p.sequence)
            .collect();
        stale
            .into_iter()
            .filter_map(|s| self.cancel(s).ok())
            .collect()
    }
    /// Invalidates all work. The host must reject any still-live VM sequences
    /// and terminate/cancel foreign work; this method does not execute guest code.
    pub fn disconnect(&mut self) -> Vec<u64> {
        self.state = State::Closed;
        self.callbacks.clear();
        self.grants.clear();
        std::mem::take(&mut self.pending)
            .into_values()
            .map(|p| p.sequence)
            .collect()
    }
    pub fn close(&mut self) -> (Frame, Vec<u64>) {
        (
            Frame {
                id: 0,
                message: Message::Close,
            },
            self.disconnect(),
        )
    }
}

#[cfg(test)]
mod reference_tests {
    use super::*;
    use crate::{data::references::ReferenceArena, ReferenceType, Signature, Type};

    #[test]
    fn session_handles_follow_parent_and_callback_lifetime() {
        let mut arena = ReferenceArena::default();
        let live = arena
            .allocate(ReferenceType::TcpConnection, vec![Value::Int(17)])
            .unwrap();
        let foreign = ReferenceArena::default()
            .allocate(ReferenceType::TcpConnection, vec![Value::Int(18)])
            .unwrap();
        let function = Id::new(1).unwrap();
        let callback = Id::new(2).unwrap();
        let ty = Type::Reference(ReferenceType::TcpConnection);
        let signature = Signature {
            args: vec![ty.clone()],
            result: Some(ty),
        };
        let mut s = Session::new(Configuration {
            functions: vec![Contract {
                id: function,
                name: "Use".into(),
                asynchronous: false,
                signature: signature.clone(),
            }],
            callbacks: vec![Contract {
                id: callback,
                name: "Echo".into(),
                asynchronous: false,
                signature,
            }],
        })
        .unwrap();
        let hello = s.hello().unwrap();
        s.receive(hello).unwrap();
        let check = |sequence, v: &Value| {
            if sequence != 7 && sequence != 8 {
                return Err("invalid test continuation".into());
            }
            arena.bridge_validate(v, None)
        };
        assert!(s
            .begin_call_checked(7, function, &[foreign], Some(&check))
            .is_err());
        let first = s
            .begin_call_checked(7, function, &[live.clone()], Some(&check))
            .unwrap();
        let second = s
            .begin_call_checked(8, function, &[live.clone()], Some(&check))
            .unwrap();
        let Message::CallWithReferences { args, .. } = first.message else {
            panic!("expected reference call")
        };
        let wire = args[0].clone();
        let reply = |id, wire| Frame {
            id,
            message: Message::ReturnReference(wire),
        };
        assert!(s
            .receive_checked(reply(second.id, wire.clone()), Some(&check))
            .is_err());
        let cb = Frame {
            id: 2,
            message: Message::CallbackWithReferences {
                parent: first.id,
                function: callback,
                args: vec![wire.clone()],
            },
        };
        assert_eq!(
            s.receive_checked(cb, Some(&check)).unwrap(),
            Event::Callback {
                id: 2,
                sequence: 7,
                function: callback,
                args: vec![live.clone()]
            }
        );
        assert!(s
            .receive_checked(reply(first.id, wire.clone()), Some(&check))
            .is_err());
        assert!(s.complete_callback(2, Some(live.clone())).is_err());
        let response = s
            .complete_callback_checked(2, Some(live.clone()), Some(&check))
            .unwrap();
        let Message::CallbackReturnReference(issued) = response.message else {
            panic!("expected reference result")
        };
        let WireValue::Reference {
            handle: Some(handle),
            ..
        } = wire.clone()
        else {
            panic!("expected handle")
        };
        let release = Frame {
            id: 0,
            message: Message::Release(handle),
        };
        assert_eq!(
            s.receive(release.clone()).unwrap(),
            Event::ReferenceReleased { handle }
        );
        assert!(s.receive(release).is_err());
        assert!(s
            .receive_checked(reply(first.id, wire), Some(&check))
            .is_err());
        assert_eq!(
            s.receive_checked(reply(first.id, issued.clone()), Some(&check))
                .unwrap(),
            Event::Returned {
                sequence: 7,
                value: Some(live)
            }
        );
        assert!(s
            .receive_checked(reply(first.id, issued), Some(&check))
            .is_err());
        s.cancel(8).unwrap();
        let Message::CallWithReferences { args, .. } = second.message else {
            panic!("expected reference call")
        };
        let WireValue::Reference {
            handle: Some(handle),
            ..
        } = &args[0]
        else {
            panic!("expected handle")
        };
        assert!(s
            .receive(Frame {
                id: 0,
                message: Message::Release(*handle)
            })
            .is_err());
    }
}
