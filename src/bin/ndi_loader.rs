//! Trusted native display backend for the existing NX# renderer protocol.
use super::{
    console,
    nsi_loader::{platform, Providers},
};
use nexa::{
    binary,
    contracts::{self, Component, Registry},
    ui,
    vm::{Execution, Vm},
    Id, Result,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    env,
    ffi::c_void,
    fs, io,
    path::{Path, PathBuf},
    ptr,
    time::{Duration, Instant},
};

const MANIFEST: u32 = 0;
const APPLY: u32 = 1;
const POLL: u32 = 2;
const ROOTS: u32 = 3;
const SHUTDOWN: u32 = 4;
type Dispatch = unsafe extern "C" fn(u32, *const u8, usize, *mut *const u8, *mut usize) -> i32;

fn filename() -> &'static str {
    if cfg!(windows) {
        "nxdisplay.dll"
    } else if cfg!(target_os = "macos") {
        "libnxdisplay.dylib"
    } else {
        "libnxdisplay.so"
    }
}

fn user_directory() -> Option<PathBuf> {
    if cfg!(windows) {
        env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join("Nexa"))
    } else if cfg!(target_os = "macos") {
        env::var_os("HOME").map(|p| PathBuf::from(p).join("Library/Application Support/Nexa"))
    } else {
        env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| env::var_os("HOME").map(|p| PathBuf::from(p).join(".local/share")))
            .map(|p| p.join("nexa"))
    }
}
fn system_directory() -> Option<PathBuf> {
    if cfg!(windows) {
        env::var_os("ProgramFiles").map(|p| PathBuf::from(p).join("Nexa"))
    } else {
        Some(PathBuf::from("/usr/local/lib/nexa"))
    }
}

// Only the installed runtime directory is implicitly trusted. All other
// candidates must be explicitly approved by the operator, never by NXBC.
fn discover(app: &Path, approved: &[PathBuf]) -> Result<PathBuf> {
    let app = fs::canonicalize(app).map_err(|e| e.to_string())?;
    let runtime = fs::canonicalize(env::current_exe().map_err(|e| e.to_string())?)
        .map_err(|e| e.to_string())?;
    let runtime_dir = runtime
        .parent()
        .ok_or("runtime has no parent directory")?
        .to_path_buf();
    let mut trusted = BTreeSet::from([runtime_dir.clone()]);
    for dir in approved {
        let canonical = fs::canonicalize(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        if !canonical.is_dir() {
            return Err("trusted NDI path must be a directory".into());
        }
        trusted.insert(canonical);
    }
    let mut candidates = vec![
        app.parent()
            .ok_or("application has no parent directory")?
            .to_path_buf(),
        runtime_dir,
    ];
    candidates.extend(user_directory());
    candidates.extend(system_directory());
    for dir in candidates {
        let dir = match fs::canonicalize(&dir) {
            Ok(dir) => dir,
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(format!("{}: {e}", dir.display())),
        };
        if !trusted.contains(&dir) {
            continue;
        }
        let path = dir.join(filename());
        match fs::symlink_metadata(&path) {
            Ok(meta) if meta.is_file() => return Ok(path),
            Ok(_) => {
                return Err(format!(
                    "{}: NDI library must be a regular file, not a symlink",
                    path.display()
                ))
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            Err(e) => return Err(format!("{}: {e}", path.display())),
        }
    }
    Err("UI host required: no trusted NDI display library found".into())
}

pub(super) struct Display {
    handle: *mut c_void,
    dispatch: Dispatch,
    components: BTreeSet<Id>,
    /// The provider numbers its contracts itself; the VM derives its IDs from names.
    to_provider: BTreeMap<Id, Id>,
    from_provider: BTreeMap<Id, Id>,
}
impl Display {
    pub(super) fn load(app: &Path, approved: &[PathBuf], registry: &mut Registry) -> Result<Self> {
        let path = discover(app, approved)?;
        let handle = platform::open(&path)
            .map_err(|error| format!("NDI display {}: {error}", path.display()))?;
        let symbol = unsafe { platform::symbol(handle, c"nexa_ndi_v1") };
        if symbol.is_null() {
            unsafe {
                platform::close(handle);
            }
            return Err(format!("{}: missing nexa_ndi_v1", path.display()));
        }
        let dispatch = unsafe { std::mem::transmute::<*mut c_void, Dispatch>(symbol) };
        let mut display = Self {
            handle,
            dispatch,
            components: BTreeSet::new(),
            to_provider: BTreeMap::new(),
            from_provider: BTreeMap::new(),
        };
        let bytes = display
            .call(MANIFEST, &[])?
            .ok_or("NDI manifest cannot be pending")?;
        let manifest = std::str::from_utf8(&bytes).map_err(|_| "NDI manifest must be UTF-8")?;
        for line in manifest.lines() {
            if let Some(kind) = line
                .split('#')
                .next()
                .unwrap_or("")
                .split_whitespace()
                .next()
            {
                if !matches!(kind, "component" | "property" | "event" | "slot") {
                    return Err("NDI manifest may contain only component contracts".into());
                }
            }
        }
        let definitions = contracts::parse(manifest)?;
        for provided in definitions.components() {
            display.adopt(provided, registry)?;
        }
        Ok(display)
    }

    /// Registers a provider component under its name-derived IDs, remembers the
    /// provider's own numbers and checks what the program declares against it.
    fn adopt(&mut self, provided: &Component, registry: &mut Registry) -> Result<()> {
        let name = provided.name.as_str();
        let mut derived = Component::named(name);
        for p in &provided.properties {
            derived = derived.property(&p.name, p.ty.clone());
        }
        for e in &provided.events {
            derived = derived.event(&e.name, &e.args);
        }
        for x in &provided.slots {
            derived = derived.slot(&x.name);
        }
        let pairs = std::iter::once((derived.id, provided.id))
            .chain(
                derived
                    .properties
                    .iter()
                    .map(|p| p.id)
                    .zip(provided.properties.iter().map(|p| p.id)),
            )
            .chain(
                derived
                    .events
                    .iter()
                    .map(|e| e.id)
                    .zip(provided.events.iter().map(|e| e.id)),
            )
            .chain(
                derived
                    .slots
                    .iter()
                    .map(|x| x.id)
                    .zip(provided.slots.iter().map(|x| x.id)),
            );
        for (ours, theirs) in pairs {
            self.to_provider.insert(ours, theirs);
            self.from_provider.insert(theirs, ours);
        }
        self.components.insert(derived.id);
        match registry.component(derived.id) {
            Some(declared) => {
                let compatible = declared
                    .properties
                    .iter()
                    .all(|p| derived.properties.contains(p))
                    && declared.events.iter().all(|e| derived.events.contains(e))
                    && declared.slots.iter().all(|x| derived.slots.contains(x));
                if !compatible {
                    return Err(format!(
                        "NDI component {name} does not offer what the program declares"
                    ));
                }
                Ok(())
            }
            None => registry.merge_component(derived),
        }
    }

    /// Replaces the VM's IDs in `batch` by the provider's.
    fn translate(&self, batch: &mut ui::Batch) {
        let theirs = |id: &mut Id| {
            if let Some(known) = self.to_provider.get(id) {
                *id = *known;
            }
        };
        for patch in &mut batch.patches {
            match patch {
                ui::Patch::Create {
                    component, slot, ..
                } => {
                    theirs(component);
                    if let Some(slot) = slot {
                        theirs(slot);
                    }
                }
                ui::Patch::Set { property, .. } => theirs(property),
                ui::Patch::Listen { event, .. } | ui::Patch::Unlisten { event, .. } => {
                    theirs(event)
                }
                ui::Patch::Remove { .. } | ui::Patch::Move { .. } | ui::Patch::Clear => {}
            }
        }
    }

    fn call(&self, op: u32, input: &[u8]) -> Result<Option<Vec<u8>>> {
        let mut output = ptr::null();
        let mut len = 0usize;
        let status =
            unsafe { (self.dispatch)(op, input.as_ptr(), input.len(), &mut output, &mut len) };
        match status {
            0 if len == 0 => Ok(Some(Vec::new())),
            0 if !output.is_null() && len <= isize::MAX as usize => Ok(Some(
                unsafe { std::slice::from_raw_parts(output, len) }.to_vec(),
            )),
            1 if op == POLL && len == 0 => Ok(None),
            _ => Err(format!("NDI operation {op} failed (status {status})")),
        }
    }
    fn control(&self, op: u32, input: &[u8]) -> Result<()> {
        match self.call(op, input)? {
            Some(v) if v.is_empty() => Ok(()),
            _ => Err("invalid NDI control response".into()),
        }
    }
    fn flush(&self, vm: &mut Vm) -> Result<()> {
        let mut batch = vm.take_patches();
        if batch.patches.is_empty() {
            return Ok(());
        }
        for patch in &batch.patches {
            if let ui::Patch::Create { component, .. } = patch {
                if !self.components.contains(component) {
                    return Err(format!("NDI component unavailable: {component}"));
                }
            }
        }
        self.translate(&mut batch);
        self.control(APPLY, &ui::encode_batch(&batch))?;
        let mut roots = batch.generation.to_le_bytes().to_vec();
        for (window, node) in vm.view_roots() {
            roots.extend(window.to_le_bytes());
            roots.extend(node.to_le_bytes());
        }
        self.control(ROOTS, &roots)
    }

    fn finish(
        &self,
        vm: &mut dyn super::execution_host::ExecutionHost,
        mut turn: Execution,
        providers: &mut Providers,
    ) -> Result<()> {
        loop {
            // Await operations can commit UI changes before a response arrives.
            self.flush(vm.vm_mut())?;
            let Some(next) = vm.forward(turn)? else {
                return Ok(());
            };
            turn = match next {
                Execution::Completed(_) | Execution::AwaitingStack => return Ok(()),
                Execution::Paused => match vm.resume_execution()? {
                    Some(next) => next,
                    None => return Ok(()),
                },
                Execution::AwaitingNSI(request) => match providers.start_request(vm, &request)? {
                    Some(next) => next,
                    None => return Ok(()),
                },
                Execution::AwaitingHost(request) => {
                    let response = if nexa::text_host::is_text(request.function) {
                        console::text_response(
                            &request,
                            &mut io::stdin().lock(),
                            &mut io::stdout().lock(),
                        )
                    } else if nexa::network_contract::NetOp::from_id(request.function).is_some() {
                        match providers.start_network(vm, &request)? {
                            Some(next) => {
                                turn = next;
                                continue;
                            }
                            None => return Ok(()),
                        }
                    } else {
                        Err("NDI has no handler for this host function".into())
                    };
                    match response {
                        Ok(value) => match vm.resume(request.sequence, value)? {
                            Some(next) => next,
                            None => return Ok(()),
                        },
                        Err(error) => {
                            vm.reject(request.sequence)?;
                            return Err(error);
                        }
                    }
                }
            };
        }
    }

    pub(super) fn run(
        self,
        vm: &mut dyn super::execution_host::ExecutionHost,
        providers: &mut Providers,
    ) -> Result<()> {
        vm.vm_mut().mount()?;
        let result = self.event_loop(vm, providers);
        // Normal close runs existing lifecycle hooks and publishes Clear. On a
        // fatal error, drop the VM and shut down the provider even if unmount fails.
        let cleanup = (|| -> Result<()> {
            self.flush(vm.vm_mut())?;
            vm.vm_mut().unmount()?;
            providers.prune_calls(vm.vm())?;
            self.flush(vm.vm_mut())?;
            providers.poll_events(vm.vm_mut())?;
            Ok(())
        })();
        result.and(cleanup)
    }
    fn event_loop(
        &self,
        vm: &mut dyn super::execution_host::ExecutionHost,
        providers: &mut Providers,
    ) -> Result<()> {
        self.flush(vm.vm_mut())?;
        let mut clock = Instant::now();
        loop {
            let elapsed = clock.elapsed().as_millis().min(u32::MAX as u128) as u32;
            if elapsed != 0 {
                clock += Duration::from_millis(elapsed.into());
                vm.vm_mut().advance_time(elapsed)?;
            }
            let message = self.call(POLL, &[])?;
            let received = message.is_some();
            if let Some(bytes) = message {
                match bytes.split_first() {
                    Some((&0, rest)) if rest.len() >= 32 => {
                        let generation = u64::from_le_bytes(rest[..8].try_into().unwrap());
                        let node = u64::from_le_bytes(rest[8..16].try_into().unwrap());
                        let event = Id::new(u128::from_le_bytes(rest[16..32].try_into().unwrap()))?;
                        let args = binary::read_values(&rest[32..])?;
                        let event = *self.from_provider.get(&event).unwrap_or(&event);
                        vm.vm_mut().enqueue_event(generation, node, event, &args)?;
                    }
                    Some((&1, [])) => return Ok(()),
                    Some((&2, rest)) if rest.len() == 16 => {
                        vm.vm_mut()
                            .open_view(Id::new(u128::from_le_bytes(rest.try_into().unwrap()))?)?;
                        self.flush(vm.vm_mut())?;
                    }
                    Some((&3, rest)) if rest.len() == 8 => {
                        let handle = u64::from_le_bytes(rest.try_into().unwrap());
                        if handle == 0 {
                            return Ok(());
                        }
                        vm.vm_mut().close_view(handle)?;
                        self.flush(vm.vm_mut())?;
                    }
                    _ => return Err("invalid NDI event packet".into()),
                }
            }
            providers.poll_events(vm.vm_mut())?;
            let mut progressed = received;
            if let Some(turn) = vm.poll()? {
                self.finish(vm, turn, providers)?;
                progressed = true;
            }
            if vm.take_progress() {
                self.flush(vm.vm_mut())?;
                progressed = true;
            }
            // Give the scheduler a turn before checking asynchronous results.
            // A provider returning PENDING must not block UI input or timers.
            if let Some(turn) = providers.poll_requests(vm)? {
                self.finish(vm, turn, providers)?;
                progressed = true;
            }
            if vm.take_progress() {
                self.flush(vm.vm_mut())?;
                progressed = true;
            }
            if !progressed {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }
}
impl Drop for Display {
    fn drop(&mut self) {
        // Never unload code that may still have active native threads.
        if self.control(SHUTDOWN, &[]).is_ok() {
            unsafe {
                platform::close(self.handle);
            }
        }
    }
}
