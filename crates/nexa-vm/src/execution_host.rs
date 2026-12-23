//! Shared native execution path for embedding, command-line and display hosts.
//! A trusted SDK host links with `link_application`, creates a `Vm`, and keeps
//! one `NativeHost` alive for its execution session. Service ordinary provider
//! requests and UI patches in the caller, then use the methods on `ExecutionHost`
//! to resume and poll. `None` may indicate progress without a VM outcome.
//! Enable `scriptrun-python`, `scriptrun-nodejs`, `scriptrun-php` or `vmrun-java`
//! when building this crate. The corresponding runtime must be installed on
//! the host (Java source provisioning currently requires JDK 17+). Linking
//! opts into trusted foreign code; it does not start a process. Runtime
//! initialization is internal and occurs on the first verified foreign call.
#[cfg(feature = "vmscript")]
pub use crate::runtime_host::link_application;
#[cfg(feature = "vmscript")]
use crate::runtime_host::RuntimeHost;
#[cfg(feature = "vmscript")]
use nexa::{
    bridge::Dispatch,
    limits::{DEFAULT_RUNTIME_IPC_TIMEOUT_MS, DEFAULT_RUNTIME_SHUTDOWN_GRACE_MS},
};
use nexa::{
    vm::{Execution, Vm},
    Id, Result, Value,
};
#[cfg(feature = "vmscript")]
use std::time::Duration;

/// Beta 2 links without any foreign-language opt-in; VMScript modules are
/// rejected by the verifier.
#[cfg(not(feature = "vmscript"))]
pub fn link_application(
    bytes: &[u8],
    libraries: &[(String, Vec<u8>)],
    registry: &nexa::contracts::Registry,
) -> Result<nexa::linker::Program> {
    nexa::linker::Program::link_with_registry(bytes, libraries, registry)
}

// Provider completion must pass through the dispatcher when a bridge owns
// the continuation. Plain VM hosts retain their existing behavior.
pub trait ExecutionHost {
    fn vm(&self) -> &Vm;
    fn vm_mut(&mut self) -> &mut Vm;
    fn start(&mut self, id: Id, args: &[Value]) -> Result<Option<Execution>> {
        self.vm_mut().start(id, args).map(Some)
    }
    fn poll(&mut self) -> Result<Option<Execution>> {
        self.vm_mut().poll()
    }
    fn resume(&mut self, seq: u64, value: Option<Value>) -> Result<Option<Execution>> {
        self.vm_mut().resume(seq, value).map(Some)
    }
    fn resume_nsi(&mut self, seq: u64, value: Option<Value>) -> Result<Option<Execution>> {
        self.vm_mut().resume_nsi(seq, value).map(Some)
    }
    fn resume_execution(&mut self) -> Result<Option<Execution>> {
        self.vm_mut().resume_execution().map(Some)
    }
    fn reject(&mut self, seq: u64) -> Result<()> {
        self.vm_mut().reject(seq)
    }
    fn reject_nsi(&mut self, seq: u64) -> Result<()> {
        self.vm_mut().reject_nsi(seq)
    }
    fn can_resume_provider(&self, _: u64) -> bool {
        true
    }
    fn take_progress(&mut self) -> bool {
        false
    }
    fn forward(&mut self, turn: Execution) -> Result<Option<Execution>> {
        Ok(Some(turn))
    }
}
impl ExecutionHost for Vm {
    fn vm(&self) -> &Vm {
        self
    }
    fn vm_mut(&mut self) -> &mut Vm {
        self
    }
}

#[cfg(feature = "vmscript")]
/// One bridge owner for the entire native application, including UI events.
/// No processes are started until a verified foreign function is called.
pub struct NativeHost<'a> {
    runtime: RuntimeHost<'a>,
    progressed: bool,
}
#[cfg(feature = "vmscript")]
impl<'a> NativeHost<'a> {
    pub fn new(vm: &'a mut Vm) -> Result<Self> {
        // Same transport timeout as the existing native network provider;
        // this is not a guest execution or resource budget.
        Self::with_transport_timeouts(
            vm,
            Duration::from_millis(DEFAULT_RUNTIME_IPC_TIMEOUT_MS),
            Duration::from_millis(DEFAULT_RUNTIME_SHUTDOWN_GRACE_MS),
        )
    }
    /// Use host-selected transport timeouts instead of the native CLI defaults.
    pub fn with_transport_timeouts(
        vm: &'a mut Vm,
        timeout: Duration,
        grace: Duration,
    ) -> Result<Self> {
        Ok(Self {
            runtime: RuntimeHost::new(vm, timeout, grace)?,
            progressed: false,
        })
    }
    fn outcome(&mut self, events: Vec<Dispatch>) -> Result<Option<Execution>> {
        let mut turn = None;
        for event in events {
            let execution = match event {
                Dispatch::Execution(execution) => execution,
                Dispatch::CallbackPaused => Execution::Paused,
                Dispatch::Fault(_, error) | Dispatch::Failed(_, error) => return Err(error),
                Dispatch::Closed(_) | Dispatch::Deferred(_, _) => continue,
                Dispatch::Send(..) => return Err("unrouted native bridge frame".into()),
            };
            if turn.replace(execution).is_some() {
                return Err("multiple native execution outcomes".into());
            }
        }
        Ok(turn)
    }
    /// A UI commit can temporarily prevent routing an otherwise valid call.
    /// Existing hosts flush patches before asking for the route again.
    fn route(&mut self, events: Vec<Dispatch>) -> Result<Option<Execution>> {
        let events = self.runtime.forward_automatic(events)?;
        self.outcome(events)
    }
}
#[cfg(feature = "vmscript")]
impl ExecutionHost for NativeHost<'_> {
    fn vm(&self) -> &Vm {
        self.runtime.vm()
    }
    fn vm_mut(&mut self) -> &mut Vm {
        self.runtime.vm_mut()
    }
    fn start(&mut self, id: Id, args: &[Value]) -> Result<Option<Execution>> {
        let events = self.runtime.start_automatic(id, args)?;
        self.outcome(events)
    }
    fn poll(&mut self) -> Result<Option<Execution>> {
        // Return even when a frame only sends a callback reply: the native
        // event loop must be able to flush patches and service other providers.
        let events = match self.runtime.poll_automatic()? {
            Some(events) => Some(events),
            None => self.runtime.receive_automatic()?,
        };
        match events {
            Some(events) => {
                self.progressed = true;
                self.outcome(events)
            }
            None => Ok(None),
        }
    }
    fn resume(&mut self, seq: u64, value: Option<Value>) -> Result<Option<Execution>> {
        let events = self.runtime.resume_host_automatic(seq, value)?;
        self.progressed = true;
        self.outcome(events)
    }
    fn resume_nsi(&mut self, seq: u64, value: Option<Value>) -> Result<Option<Execution>> {
        let events = self.runtime.resume_nsi_automatic(seq, value)?;
        self.progressed = true;
        self.outcome(events)
    }
    fn resume_execution(&mut self) -> Result<Option<Execution>> {
        let events = self.runtime.resume_paused_automatic()?;
        self.outcome(events)
    }
    fn reject(&mut self, seq: u64) -> Result<()> {
        if seq == 0 {
            self.vm_mut().reject(0)?;
            let events = self.runtime.reconcile();
            self.outcome(events)?;
        } else {
            let events = self.runtime.cancel(seq)?;
            self.outcome(events)?;
        }
        Ok(())
    }
    fn reject_nsi(&mut self, seq: u64) -> Result<()> {
        self.reject(seq)
    }
    fn can_resume_provider(&self, seq: u64) -> bool {
        self.runtime.can_resume_provider(seq)
    }
    fn take_progress(&mut self) -> bool {
        std::mem::take(&mut self.progressed)
    }
    fn forward(&mut self, turn: Execution) -> Result<Option<Execution>> {
        self.route(vec![Dispatch::Execution(turn)])
    }
}
