//! Native embedding integration of the existing NBP dispatcher and process
//! manager. The native host explicitly routes execution outcomes; no runtime
//! is started automatically merely by constructing a VM.
use crate::runtime_manager::{RuntimeKey, RuntimeManager, RuntimeSpec};
use crate::runtime_source::{adapter_source, PreparedRuntime};
use nexa::{
    bridge::{Configuration, Dispatch, Dispatcher, Frame, Message},
    vm::{Execution, HostRequest, Vm},
    Id, Result, Value,
};
use std::{
    collections::{BTreeMap, VecDeque},
    time::Duration,
};

/// Native host opt-in: authorize only the foreign contracts of a verified
/// application and its reachable libraries, and only for language adapters present in this build. All
/// other host contracts and library grants still come from the trusted registry.
/// No process is started during linking.
pub fn link_application(
    bytes: &[u8],
    libraries: &[(String, Vec<u8>)],
    registry: &nexa::contracts::Registry,
) -> Result<nexa::linker::Program> {
    nexa::linker::Program::link_with_foreign_registry(bytes, libraries, registry, |language| {
        adapter_source(language).map(|_| ())
    })
}

struct Binding {
    key: RuntimeKey,
    spec: RuntimeSpec,
    config: Configuration,
}

/// One owner of both the dispatcher and transports for one borrowed VM.
/// Block IDs must be unique across the VM's linked modules and assigned by
/// the trusted host, not by a foreign process. The VM determines stack IDs.
/// The event loop explicitly services receive/poll; this does not add a
/// background scheduler or execute ordinary host/NSI providers itself.
pub struct RuntimeHost<'a> {
    dispatcher: Dispatcher<'a>,
    manager: RuntimeManager,
    bindings: BTreeMap<u64, Binding>,
    deferred: BTreeMap<u64, Frame>,
    prepared: BTreeMap<RuntimeKey, PreparedRuntime>,
}

impl<'a> RuntimeHost<'a> {
    pub fn new(vm: &'a mut Vm, timeout: Duration, grace: Duration) -> Result<Self> {
        Ok(Self {
            dispatcher: Dispatcher::new(vm),
            manager: RuntimeManager::new(timeout, grace)?,
            bindings: BTreeMap::new(),
            deferred: BTreeMap::new(),
            prepared: BTreeMap::new(),
        })
    }
    pub fn vm(&self) -> &Vm {
        self.dispatcher.vm()
    }
    /// For ordinary VM operations. Call reconcile after external steps and
    /// route suspended provider replies through this owner, not Vm::resume.
    pub fn vm_mut(&mut self) -> &mut Vm {
        self.dispatcher.vm_mut()
    }
    pub fn sessions(&self) -> Vec<u64> {
        self.manager.sessions()
    }
    pub fn can_resume_provider(&self, sequence: u64) -> bool {
        self.dispatcher.can_resume_provider(sequence)
    }

    /// Explicit native-host opt-in to a verified NXBC foreign binding. Other
    /// host requests return None and remain available to their usual provider.
    /// The caller still services receive/poll and handles ordinary host events.
    pub fn begin_foreign(
        &mut self,
        request: &HostRequest,
        executable: Option<&std::path::Path>,
    ) -> Result<Option<(u64, Vec<Dispatch>)>> {
        let Some(binding) = self.vm().runtime_foreign_binding(request)? else {
            return Ok(None);
        };
        if !self.can_resume_provider(request.sequence) {
            return Err("runtime request not available".into());
        }
        let (stack, _, _) = self.vm().runtime_request_context(request)?;
        let key = RuntimeKey {
            stack,
            block: binding.block,
        };
        if !self.prepared.contains_key(&key) {
            if self.manager.session(key).is_some() {
                return Err("runtime block already managed by an external provider".into());
            }
            let prepared = PreparedRuntime::new(binding, executable)?;
            self.prepared.insert(key, prepared);
        }
        let prepared = self.prepared.get(&key).ok_or("missing prepared runtime")?;
        if let Some(path) = executable {
            if prepared.spec.executable.as_deref() != Some(path) {
                return Err("runtime executable changed during its lifetime".into());
            }
        }
        let spec = prepared.spec.clone();
        let config = prepared.config.clone();
        let result = self.begin(key.block, &spec, &config, request);
        if self.manager.session(key).is_none() {
            self.prepared.remove(&key);
        }
        result.map(Some)
    }

    /// Automatically forward newly emitted VM outcomes (including callback
    /// outcomes) to their verified foreign binding. Ordinary host/NSI requests,
    /// pauses and completions remain host events. If UI patches block a request,
    /// return it intact; the host drains its patches and forwards it again.
    /// The caller opts into foreign execution by using this method.
    pub fn forward_automatic(&mut self, events: Vec<Dispatch>) -> Result<Vec<Dispatch>> {
        let mut queue: VecDeque<_> = events.into();
        let mut out = Vec::new();
        while let Some(event) = queue.pop_front() {
            if let Dispatch::Execution(Execution::AwaitingHost(request)) = &event {
                if self.vm().runtime_foreign_binding(request)?.is_some()
                    && self.can_resume_provider(request.sequence)
                {
                    match self.begin_foreign(request, None) {
                        Ok(Some((_, events))) => queue.extend(events),
                        Ok(None) => return Err("foreign binding disappeared".into()),
                        Err(error) => {
                            // Failed preparation/launch must not leave a live
                            // request that the host could accidentally retry.
                            out.push(Dispatch::Failed(request.sequence, error));
                            if self.vm().pending_requests().contains(&request.sequence) {
                                queue.extend(self.cancel(request.sequence)?);
                            }
                        }
                    }
                    continue;
                }
            }
            out.push(event);
        }
        Ok(out)
    }

    /// Start an ordinary VM entry and automatically route its first outcome.
    pub fn start_automatic(&mut self, function: Id, args: &[Value]) -> Result<Vec<Dispatch>> {
        let turn = self.vm_mut().start(function, args)?;
        self.forward_automatic(vec![Dispatch::Execution(turn)])
    }

    /// Service one eligible foreign frame, never read an idle process or an
    /// ancestor waiting for its callback. Some(empty) means progress (e.g. a
    /// callback reply was sent), None means no session is currently eligible.
    /// Transport reads retain the host-configured timeout and can block.
    pub fn receive_automatic(&mut self) -> Result<Option<Vec<Dispatch>>> {
        let events = self.reconcile();
        if !events.is_empty() {
            return self.forward_automatic(events).map(Some);
        }
        let session = self
            .bindings
            .keys()
            .copied()
            .find(|id| self.dispatcher.can_receive(*id, self.deferred.get(id)));
        let Some(session) = session else {
            return Ok(None);
        };
        let events = self.receive(session)?;
        self.forward_automatic(events).map(Some)
    }

    /// Service one existing scheduler turn and forward any foreign call. The
    /// host chooses when to receive peer frames and when to poll providers.
    /// Preserve progress even when a scheduler callback only sends a wire reply.
    pub fn poll_automatic(&mut self) -> Result<Option<Vec<Dispatch>>> {
        // As in poll(), clean up ended stacks before starting another turn.
        let events = self.dispatcher.reconcile();
        let progressed = !events.is_empty();
        let events = self.route(events);
        if progressed || !events.is_empty() {
            return self.forward_automatic(events).map(Some);
        }
        let events = self.dispatcher.poll()?;
        let progressed = !events.is_empty();
        let events = self.route(events);
        if !progressed && events.is_empty() {
            return Ok(None);
        }
        self.forward_automatic(events).map(Some)
    }

    /// Ordinary provider replies may resume a callback rather than an entry.
    /// Always keep them under the owning dispatcher, then route the next step.
    pub fn resume_host_automatic(
        &mut self,
        sequence: u64,
        value: Option<Value>,
    ) -> Result<Vec<Dispatch>> {
        let events = self.resume_host(sequence, value)?;
        self.forward_automatic(events)
    }
    pub fn resume_nsi_automatic(
        &mut self,
        sequence: u64,
        value: Option<Value>,
    ) -> Result<Vec<Dispatch>> {
        let events = self.resume_nsi(sequence, value)?;
        self.forward_automatic(events)
    }
    pub fn resume_paused_automatic(&mut self) -> Result<Vec<Dispatch>> {
        let events = self.resume_paused()?;
        self.forward_automatic(events)
    }
    pub fn dispatch_host_override_automatic(
        &mut self,
        request: &HostRequest,
    ) -> Result<Option<Vec<Dispatch>>> {
        match self.dispatch_host_override(request)? {
            Some(events) => self.forward_automatic(events).map(Some),
            None => Ok(None),
        }
    }

    /// Lazily launch and handshake, or reuse the process belonging to the
    /// actual VM stack and selected block. No failed call is retried.
    /// Before dispatch, errors leave the request with its host. Once a session
    /// is launched, failures are reported through the returned dispatch events.
    pub fn begin(
        &mut self,
        block: Id,
        spec: &RuntimeSpec,
        config: &Configuration,
        request: &HostRequest,
    ) -> Result<(u64, Vec<Dispatch>)> {
        if !self.dispatcher.can_resume_provider(request.sequence) {
            return Err("runtime request not available".into());
        }
        let (stack, signature, asynchronous) = self.vm().runtime_request_context(request)?;
        config.validate()?;
        Frame {
            id: 0,
            message: Message::Config(config.clone()),
        }
        .encode()?;
        let contract = config
            .functions
            .iter()
            .find(|c| c.id == request.function)
            .ok_or("runtime function not declared")?;
        if contract.signature != signature || contract.asynchronous != asynchronous {
            return Err("runtime host contract mismatch".into());
        }
        let key = RuntimeKey { stack, block };
        let existing = self.manager.session(key);
        if let Some(session) = existing {
            let binding = self
                .bindings
                .get(&session)
                .ok_or("missing runtime binding")?;
            if &binding.spec != spec || &binding.config != config {
                return Err("runtime configuration changed during its lifetime".into());
            }
        }
        let (session, fresh) = match self.manager.get_or_start(key, spec) {
            Ok(value) => value,
            Err(error) => {
                let Some(session) = existing else {
                    return Err(error);
                };
                let events = self.transport_fault(session, error.clone());
                let mut out = self.route(events);
                self.fail_unrouted(request.sequence, error, &mut out);
                return Ok((session, out));
            }
        };
        let mut out = Vec::new();
        if fresh {
            self.bindings.insert(
                session,
                Binding {
                    key,
                    spec: spec.clone(),
                    config: config.clone(),
                },
            );
            let hello = match self.dispatcher.open(session, config.clone()) {
                Ok(event) => event,
                Err(error) => {
                    let events = self.transport_fault(session, error.clone());
                    out.extend(self.route(events));
                    self.fail_unrouted(request.sequence, error, &mut out);
                    return Ok((session, out));
                }
            };
            out.extend(self.route(vec![hello]));
            if self.bindings.contains_key(&session) {
                // HELLO is the only expected peer frame until CONFIG is sent.
                let events = match self.manager.receive(session) {
                    Ok(frame)
                        if frame
                            == (Frame {
                                id: 0,
                                message: Message::Hello,
                            }) =>
                    {
                        match self.dispatcher.receive(session, frame) {
                            Ok(events) => events,
                            Err(error) => self.transport_fault(session, error),
                        }
                    }
                    Ok(_) => self.transport_fault(session, "invalid runtime HELLO".into()),
                    Err(error) => self.transport_fault(session, error),
                };
                out.extend(self.route(events));
            }
            if !self.bindings.contains_key(&session) {
                self.fail_unrouted(
                    request.sequence,
                    "runtime handshake failed".into(),
                    &mut out,
                );
                return Ok((session, out));
            }
        }
        match self.dispatcher.begin(session, request) {
            Ok(event) => out.extend(self.route(vec![event])),
            Err(error) => {
                // The new call was not admitted. Keep an existing session's
                // other calls untouched; a fresh session has no pending work.
                if fresh {
                    let events = self.dispatcher.close(session)?;
                    out.extend(self.route(events));
                }
                self.fail_unrouted(request.sequence, error, &mut out);
            }
        }
        Ok((session, out))
    }

    /// Receive one frame, or retry the original deferred frame first. A host
    /// must wait for VM readiness before retrying a Deferred notification.
    /// No subsequent peer frame is read while that session is deferred.
    pub fn receive(&mut self, session: u64) -> Result<Vec<Dispatch>> {
        if !self.bindings.contains_key(&session) {
            return Err("unknown runtime session".into());
        }
        let frame = match self.deferred.remove(&session) {
            Some(frame) => Ok(frame),
            None => self.manager.receive(session),
        };
        let events = match frame.and_then(|frame| self.dispatcher.receive(session, frame)) {
            Ok(events) => events,
            Err(error) => self.transport_fault(session, error),
        };
        Ok(self.route(events))
    }
    pub fn poll(&mut self) -> Result<Vec<Dispatch>> {
        // Clean up externally ended stacks before starting another VM turn.
        let mut out = self.reconcile();
        if out.is_empty() {
            let events = self.dispatcher.poll()?;
            out.extend(self.route(events));
        }
        Ok(out)
    }
    pub fn resume_host(&mut self, sequence: u64, value: Option<Value>) -> Result<Vec<Dispatch>> {
        let events = self.dispatcher.resume_host(sequence, value)?;
        Ok(self.route(events))
    }
    pub fn resume_nsi(&mut self, sequence: u64, value: Option<Value>) -> Result<Vec<Dispatch>> {
        let events = self.dispatcher.resume_nsi(sequence, value)?;
        Ok(self.route(events))
    }
    pub fn resume_paused(&mut self) -> Result<Vec<Dispatch>> {
        let events = self.dispatcher.resume_paused()?;
        Ok(self.route(events))
    }
    pub fn dispatch_host_override(
        &mut self,
        request: &HostRequest,
    ) -> Result<Option<Vec<Dispatch>>> {
        let events = self.dispatcher.dispatch_host_override(request)?;
        Ok(events.map(|events| self.route(events)))
    }
    pub fn cancel(&mut self, sequence: u64) -> Result<Vec<Dispatch>> {
        let events = self.dispatcher.cancel(sequence)?;
        Ok(self.route(events))
    }
    pub fn reconcile(&mut self) -> Vec<Dispatch> {
        let events = self.dispatcher.reconcile();
        self.route(events)
    }
    pub fn close(&mut self, session: u64) -> Result<Vec<Dispatch>> {
        let events = self.dispatcher.close(session)?;
        Ok(self.route(events))
    }
    pub fn close_all(&mut self) -> Vec<Dispatch> {
        let events = self.dispatcher.close_all();
        self.route(events)
    }

    fn fail_unrouted(&mut self, sequence: u64, error: String, out: &mut Vec<Dispatch>) {
        out.push(Dispatch::Failed(sequence, error));
        if self.vm().pending_requests().contains(&sequence) {
            if let Ok(events) = self.dispatcher.cancel(sequence) {
                out.extend(self.route(events));
            }
        }
    }
    fn transport_fault(&mut self, session: u64, error: String) -> Vec<Dispatch> {
        let mut events = vec![Dispatch::Fault(session, error)];
        events.extend(self.dispatcher.disconnect(session));
        events
    }
    fn stop(&mut self, session: u64, out: &mut Vec<Dispatch>) {
        self.deferred.remove(&session);
        if let Some(binding) = self.bindings.remove(&session) {
            if let Err(error) = self.manager.stop(session) {
                out.push(Dispatch::Fault(session, error));
            }
            self.prepared.remove(&binding.key);
        }
    }
    /// Deliver wire actions in dispatcher order. Return only host-side events.
    /// On a transport fault, invalidate the dispatcher before stopping the
    /// process; no other session's grants or queued actions are discarded.
    fn route(&mut self, events: Vec<Dispatch>) -> Vec<Dispatch> {
        let mut queue: VecDeque<_> = events.into();
        let mut out = Vec::new();
        loop {
            while let Some(event) = queue.pop_front() {
                match event {
                    Dispatch::Send(session, frame) => {
                        if !self.bindings.contains_key(&session) {
                            continue;
                        }
                        if let Err(error) = self.manager.send(session, &frame) {
                            // Disconnect this session immediately. Append
                            // reconciliation actions behind already-issued
                            // actions for other sessions to preserve ordering.
                            let fault = self.transport_fault(session, error.clone());
                            out.push(Dispatch::Fault(session, error));
                            self.stop(session, &mut out);
                            queue.extend(fault.into_iter().skip(1));
                        }
                    }
                    Dispatch::Deferred(session, frame) => {
                        if self.bindings.contains_key(&session) {
                            self.deferred.insert(session, frame.clone());
                            out.push(Dispatch::Deferred(session, frame));
                        }
                    }
                    Dispatch::Fault(session, error) => {
                        out.push(Dispatch::Fault(session, error));
                        self.stop(session, &mut out);
                    }
                    Dispatch::Closed(session) => {
                        self.stop(session, &mut out);
                        out.push(Dispatch::Closed(session));
                    }
                    event => out.push(event),
                }
            }
            let ended: Vec<_> = self
                .bindings
                .iter()
                .filter_map(|(&session, binding)| {
                    self.vm()
                        .runtime_stack_ended(binding.key.stack)
                        .then_some(session)
                })
                .collect();
            if ended.is_empty() {
                break;
            }
            for session in ended {
                match self.dispatcher.close(session) {
                    Ok(events) => queue.extend(events),
                    Err(error) => queue.extend(self.transport_fault(session, error)),
                }
            }
        }
        out
    }
}

impl Drop for RuntimeHost<'_> {
    fn drop(&mut self) {
        let _ = self.close_all();
    }
}
