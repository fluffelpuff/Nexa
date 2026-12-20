//! Trusted host routing for one VM. IPC ownership and process launch stay outside
//! the dispatcher; the caller delivers frames and services non-bridge requests.
use super::*;
use std::collections::BTreeSet;

/// The host must deliver Send frames in order, and feed Deferred frames back
/// once the VM is available (without reordering frames within a session).
#[derive(Debug, PartialEq, Eq)]
pub enum Dispatch {
    Send(u64, Frame),
    Deferred(u64, Frame),
    Execution(Execution),
    CallbackPaused,
    /// Session was invalidated; close its transport.
    Fault(u64, String),
    /// A peer returned an error for this VM sequence.
    Failed(u64, String),
    Closed(u64),
}

/// Binds sessions to one VM for their entire lifetime. Session ids are strictly
/// increasing, assigned by the trusted host and not part of the wire format.
/// The host must close all transports. Blocked VM cancellation survives this
/// dispatcher and is retried at the end of the unrelated exclusive turn.
pub struct Dispatcher<'a> {
    vm: &'a mut Vm,
    sessions: BTreeMap<u64, Session>,
    callbacks: BTreeMap<u64, (u64, usize)>,
    cancelled: BTreeSet<u64>,
    last_session: u64,
}
impl<'a> Dispatcher<'a> {
    pub fn new(vm: &'a mut Vm) -> Self {
        Self {
            vm,
            sessions: BTreeMap::new(),
            callbacks: BTreeMap::new(),
            cancelled: BTreeSet::new(),
            last_session: 0,
        }
    }
    pub fn vm(&self) -> &Vm {
        self.vm
    }
    /// For existing scheduler, UI and provider operations. Bridge-owned replies
    /// must always be delivered through this dispatcher.
    pub fn vm_mut(&mut self) -> &mut Vm {
        self.vm
    }
    pub fn open(&mut self, session: u64, config: Configuration) -> Result<Dispatch> {
        if session <= self.last_session {
            return Err("invalid or duplicate NBP session".into());
        }
        let mut state = Session::new(config)?;
        let frame = state.hello()?;
        self.sessions.insert(session, state);
        self.last_session = session;
        Ok(Dispatch::Send(session, frame))
    }
    /// Route an actual ordinary host request to its explicitly selected adapter.
    pub fn begin(&mut self, session: u64, request: &HostRequest) -> Result<Dispatch> {
        if self.cancelled.contains(&request.sequence)
            || self.owns(request.sequence)
            || self
                .vm
                .bridge_has_cancelled_parent(Some(request.sequence), &self.cancelled)
        {
            return Err("NBP request already routed or cancelled".into());
        }
        let s = self
            .sessions
            .get_mut(&session)
            .ok_or("unknown NBP session")?;
        Ok(Dispatch::Send(
            session,
            s.begin_host_call(self.vm, request)?,
        ))
    }
    fn owns(&self, sequence: u64) -> bool {
        self.sessions
            .values()
            .any(|s| s.pending.values().any(|p| p.sequence == sequence))
    }
    fn progress(
        &mut self,
        session: u64,
        id: usize,
        parent: u64,
        step: CallbackProgress,
        out: &mut Vec<Dispatch>,
    ) {
        match step {
            CallbackProgress::Reply(frame) => {
                self.callbacks.remove(&parent);
                out.push(Dispatch::Send(session, frame));
            }
            CallbackProgress::Suspended(execution) => {
                self.callbacks.insert(parent, (session, id));
                out.push(if execution == Execution::Paused {
                    Dispatch::CallbackPaused
                } else {
                    Dispatch::Execution(execution)
                });
            }
        }
    }
    fn response(
        &mut self,
        sequence: u64,
        value: Option<Value>,
        nsi: bool,
        out: &mut Vec<Dispatch>,
    ) -> Result<()> {
        if let Some(parent) = self.vm.bridge_current_parent(Some(sequence)) {
            let (session, id) = *self.callbacks.get(&parent).ok_or("unrouted NBP callback")?;
            let s = self
                .sessions
                .get_mut(&session)
                .ok_or("unknown NBP session")?;
            let result = if nsi {
                s.resume_callback_nsi(self.vm, id, sequence, value)
            } else {
                s.resume_callback(self.vm, id, sequence, value)
            };
            match result {
                Ok(step) => self.progress(session, id, parent, step, out),
                Err(error) if !self.vm.bridge_callback_active(parent) => {
                    self.cancelled.insert(parent);
                    self.disconnect_inner(session);
                    out.push(Dispatch::Fault(session, error));
                }
                Err(error) => return Err(error),
            }
        } else {
            out.push(Dispatch::Execution(if nsi {
                self.vm.resume_nsi(sequence, value)?
            } else {
                self.vm.resume(sequence, value)?
            }));
        }
        Ok(())
    }
    /// Readiness check before consuming a one-shot provider reply. The actual
    /// response channel, grant and result type are checked by VM resume.
    pub fn can_resume_provider(&self, sequence: u64) -> bool {
        !self.owns(sequence)
            && !self.cancelled.contains(&sequence)
            && !self
                .vm
                .bridge_has_cancelled_parent(Some(sequence), &self.cancelled)
            && self.vm.bridge_request_ready(sequence)
    }
    /// A native host may read a peer response only when a live call in this
    /// session can receive it. A suspended callback must first be serviced by
    /// the scheduler or its provider (a nested call is independently eligible).
    /// A deferred frame is retried only for its own original continuation.
    pub fn can_receive(&self, session: u64, deferred: Option<&Frame>) -> bool {
        let Some(s) = self.sessions.get(&session) else {
            return false;
        };
        let ready = |sequence| {
            !self.cancelled.contains(&sequence)
                && !self
                    .vm
                    .bridge_has_cancelled_parent(Some(sequence), &self.cancelled)
                && !self.vm.bridge_callback_active(sequence)
                && self.vm.bridge_request_ready(sequence)
        };
        if let Some(frame) = deferred {
            let pending = match &frame.message {
                Message::Callback { parent, .. }
                | Message::CallbackWithReferences { parent, .. } => s.pending.get(parent),
                Message::Return(_) | Message::ReturnReference(_) | Message::Error(_) => {
                    s.pending.get(&frame.id)
                }
                _ => None,
            };
            return pending.is_some_and(|p| ready(p.sequence));
        }
        s.pending.values().any(|p| ready(p.sequence))
    }

    /// Execute a registered direct override exactly once and route its result
    /// through the owning callback (if any). A failed handler or invalid result
    /// cancels its task instead of allowing the external work to be repeated.
    /// None means no override is registered; use the normal provider path.
    pub fn dispatch_host_override(
        &mut self,
        request: &HostRequest,
    ) -> Result<Option<Vec<Dispatch>>> {
        let sequence = request.sequence;
        if !self.can_resume_provider(sequence) {
            return Err("NBP override request not available".into());
        }
        let parent = self.vm.bridge_current_parent(Some(sequence));
        let Some(response) = self.vm.bridge_host_override(request)? else {
            return Ok(None);
        };
        let mut out = Vec::new();
        if let Err(error) =
            response.and_then(|value| self.response(sequence, value, false, &mut out))
        {
            self.cancelled.insert(sequence);
            self.cancelled.extend(parent);
            out.push(Dispatch::Failed(sequence, error));
        }
        out.extend(self.reconcile());
        Ok(Some(out))
    }
    /// Complete a non-bridge ordinary host request emitted by a callback (or
    /// an ordinary VM task). A bridge session's own result cannot bypass it.
    pub fn resume_host(&mut self, sequence: u64, value: Option<Value>) -> Result<Vec<Dispatch>> {
        self.resume_provider(sequence, value, false)
    }
    /// Complete a provider's NSI reply without accepting ordinary host replies.
    pub fn resume_nsi(&mut self, sequence: u64, value: Option<Value>) -> Result<Vec<Dispatch>> {
        self.resume_provider(sequence, value, true)
    }
    fn resume_provider(
        &mut self,
        sequence: u64,
        value: Option<Value>,
        nsi: bool,
    ) -> Result<Vec<Dispatch>> {
        if self.owns(sequence)
            || self.cancelled.contains(&sequence)
            || self
                .vm
                .bridge_has_cancelled_parent(Some(sequence), &self.cancelled)
        {
            return Err("NBP response belongs to its session or was cancelled".into());
        }
        let mut out = Vec::new();
        self.response(sequence, value, nsi, &mut out)?;
        out.extend(self.reconcile());
        Ok(out)
    }
    pub fn resume_paused(&mut self) -> Result<Vec<Dispatch>> {
        let mut out = Vec::new();
        if let Some(parent) = self.vm.bridge_current_parent(None) {
            if self.vm.bridge_has_cancelled_parent(None, &self.cancelled) {
                return Err("NBP callback cancelled".into());
            }
            let (session, id) = *self.callbacks.get(&parent).ok_or("unrouted NBP callback")?;
            let result = self
                .sessions
                .get_mut(&session)
                .ok_or("unknown NBP session")?
                .resume_callback_execution(self.vm, id);
            match result {
                Ok(step) => self.progress(session, id, parent, step, &mut out),
                Err(error) if !self.vm.bridge_callback_active(parent) => {
                    self.cancelled.insert(parent);
                    self.disconnect_inner(session);
                    out.push(Dispatch::Fault(session, error));
                }
                Err(error) => return Err(error),
            }
        } else {
            out.push(Dispatch::Execution(self.vm.resume_execution()?));
        }
        out.extend(self.reconcile());
        Ok(out)
    }
    /// Route peer messages, including nested results and callbacks. An exclusive
    /// turn belonging to a different task must not consume a valid peer reply.
    pub fn receive(&mut self, session: u64, frame: Frame) -> Result<Vec<Dispatch>> {
        let s = self.sessions.get(&session).ok_or("unknown NBP session")?;
        let before: Vec<_> = s.pending.values().map(|p| p.sequence).collect();
        let parent = match &frame.message {
            Message::Callback { parent, .. } | Message::CallbackWithReferences { parent, .. } => {
                s.pending.get(parent).map(|p| p.sequence)
            }
            Message::Return(_) | Message::ReturnReference(_) | Message::Error(_) => {
                s.pending.get(&frame.id).map(|p| p.sequence)
            }
            _ => None,
        };
        if let Some(sequence) = parent {
            if self.cancelled.contains(&sequence)
                || self
                    .vm
                    .bridge_has_cancelled_parent(Some(sequence), &self.cancelled)
            {
                return Err("NBP continuation cancelled".into());
            }
            // A response to an active ancestor is a protocol violation, not a
            // deferred reply. Session validation below rejects it.
            if !self.vm.bridge_callback_active(sequence)
                && self.vm.pending_requests().contains(&sequence)
                && !self.vm.bridge_request_ready(sequence)
            {
                return Ok(vec![Dispatch::Deferred(session, frame)]);
            }
        }
        let mut out = Vec::new();
        let result = self.receive_inner(session, frame, parent, &mut out);
        if let Err(error) = result {
            self.cancelled.extend(before);
            self.disconnect_inner(session);
            out.push(Dispatch::Fault(session, error));
        }
        out.extend(self.reconcile());
        Ok(out)
    }
    fn receive_inner(
        &mut self,
        session: u64,
        frame: Frame,
        parent: Option<u64>,
        out: &mut Vec<Dispatch>,
    ) -> Result<()> {
        let s = self
            .sessions
            .get_mut(&session)
            .ok_or("unknown NBP session")?;
        let id = frame.id;
        match &frame.message {
            Message::Callback { .. } | Message::CallbackWithReferences { .. } => {
                let parent = parent.ok_or("unknown NBP callback parent")?;
                if self.callbacks.contains_key(&parent) {
                    return Err("NBP callback parent already active".into());
                }
                let step = s.dispatch_callback_inner(self.vm, frame, true, true)?;
                self.progress(session, id, parent, step, out);
                return Ok(());
            }
            Message::Cancel if s.callbacks.get(&id).is_some_and(|c| c.running) => {
                let sequence = s.running_callback_parent(id)?;
                // Cancellation may be blocked by another task's exclusive turn.
                // Invalidate the wire call now and retry VM cancellation later.
                frame.encode()?;
                self.cancelled.insert(sequence);
                out.push(Dispatch::Send(session, s.cancel(sequence)?));
                return Ok(());
            }
            _ => {}
        }
        match s.receive_with_vm(self.vm, frame)? {
            Event::SendConfig(frame) => out.push(Dispatch::Send(session, frame)),
            Event::Returned { sequence, value } => self.response(sequence, value, false, out)?,
            Event::Failed { sequence, error } => {
                self.cancelled.insert(sequence);
                out.push(Dispatch::Failed(sequence, error));
            }
            Event::Closed { sequences } => {
                self.cancelled.extend(sequences);
                self.sessions.remove(&session);
                out.push(Dispatch::Closed(session));
            }
            Event::ReferenceReleased { .. } | Event::CallbackCancelled { .. } => {}
            Event::Callback { .. } => return Err("unrouted NBP callback".into()),
        }
        Ok(())
    }
    fn disconnect_inner(&mut self, session: u64) {
        if let Some(mut s) = self.sessions.remove(&session) {
            self.cancelled.extend(s.disconnect());
        }
    }
    /// On EOF or transport error, the owner closes the IPC endpoints and calls
    /// this method. No peer can cause a different session to be disconnected.
    pub fn disconnect(&mut self, session: u64) -> Vec<Dispatch> {
        self.disconnect_inner(session);
        let mut out = vec![Dispatch::Closed(session)];
        out.extend(self.reconcile());
        out
    }
    /// Cancel a live request, including a retained parent or a provider child.
    /// When another task owns an exclusive turn, wire grants are invalidated
    /// immediately and VM cancellation is retried by reconcile.
    pub fn cancel(&mut self, sequence: u64) -> Result<Vec<Dispatch>> {
        if !self.vm.pending_requests().contains(&sequence) {
            return Err("stale NBP cancellation".into());
        }
        self.cancelled.insert(sequence);
        Ok(self.reconcile())
    }
    /// Close a session from the host side, releasing all of its wire grants.
    pub fn close(&mut self, session: u64) -> Result<Vec<Dispatch>> {
        let mut state = self
            .sessions
            .remove(&session)
            .ok_or("unknown NBP session")?;
        let (frame, sequences) = state.close();
        self.cancelled.extend(sequences);
        let mut out = vec![Dispatch::Send(session, frame), Dispatch::Closed(session)];
        out.extend(self.reconcile());
        Ok(out)
    }
    /// Close every session in deterministic order. The host delivers CLOSE
    /// before releasing each transport. Blocked VM cleanup is retained by the VM.
    pub fn close_all(&mut self) -> Vec<Dispatch> {
        let mut out = Vec::new();
        for session in self.sessions.keys().copied().collect::<Vec<_>>() {
            // Every id was obtained from this map; closing is infallible.
            if let Some(mut state) = self.sessions.remove(&session) {
                let (frame, sequences) = state.close();
                self.cancelled.extend(sequences);
                out.push(Dispatch::Send(session, frame));
                out.push(Dispatch::Closed(session));
            }
        }
        out.extend(self.reconcile());
        out
    }
    pub fn cleanup_pending(&self) -> bool {
        self.vm
            .pending_requests()
            .iter()
            .any(|sequence| self.cancelled.contains(sequence))
    }
    /// Poll the existing VM scheduler without consuming a bridge-owned pause.
    /// Publish pending cancellation frames before starting another VM turn.
    pub fn poll(&mut self) -> Result<Vec<Dispatch>> {
        let mut out = self.reconcile();
        if !out.is_empty() || !self.vm.can_poll() {
            return Ok(out);
        }
        let parents = self
            .callbacks
            .keys()
            .filter(|parent| !self.cancelled.contains(*parent))
            .copied()
            .collect();
        let (parent, execution) = self.vm.bridge_poll(&parents);
        if let Some(parent) = parent {
            let (session, id) = *self
                .callbacks
                .get(&parent)
                .ok_or("unrouted NBP scheduled callback")?;
            let result = execution.and_then(|execution| {
                let execution = execution.ok_or("missing NBP scheduled callback outcome")?;
                self.sessions
                    .get_mut(&session)
                    .ok_or("unknown NBP session")?
                    .callback_progress(self.vm, id, parent, execution)
            });
            match result {
                Ok(step) => self.progress(session, id, parent, step, &mut out),
                Err(error) if !self.vm.bridge_callback_active(parent) => {
                    self.cancelled.insert(parent);
                    self.disconnect_inner(session);
                    out.push(Dispatch::Fault(session, error));
                }
                Err(error) => return Err(error),
            }
        } else if let Some(execution) = execution? {
            out.push(Dispatch::Execution(execution));
        }
        out.extend(self.reconcile());
        Ok(out)
    }
    /// Run after external scheduler steps or cancellation. Retry cancellation
    /// when the VM has left an unrelated exclusive turn; prune every session.
    pub fn reconcile(&mut self) -> Vec<Dispatch> {
        let affected = self.vm.bridge_cancelled_sequences(&self.cancelled);
        self.cancelled.extend(affected);
        for sequence in self.cancelled.iter().copied().collect::<Vec<_>>() {
            if self.vm.pending_requests().contains(&sequence) {
                let _ = self.vm.cancel_task(sequence);
            }
        }
        let live = self.vm.pending_requests();
        self.cancelled.retain(|sequence| live.contains(sequence));
        self.vm.bridge_defer_cancelled(&self.cancelled);
        let active: Vec<_> = live
            .into_iter()
            .filter(|sequence| !self.cancelled.contains(sequence))
            .collect();
        self.callbacks.retain(|parent, _| active.contains(parent));
        let mut out = Vec::new();
        for (&session, s) in &mut self.sessions {
            out.extend(
                s.prune(&active)
                    .into_iter()
                    .map(|frame| Dispatch::Send(session, frame)),
            );
        }
        out
    }
}

impl Drop for Dispatcher<'_> {
    fn drop(&mut self) {
        for session in self.sessions.keys().copied().collect::<Vec<_>>() {
            self.disconnect_inner(session);
        }
        // No transport is owned here; the host must already have closed it.
        // Reconcile transfers any blocked cancellation to the VM itself.
        let _ = self.reconcile();
    }
}
