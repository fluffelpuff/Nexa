//! Trusted native NSI providers. Guest code cannot select paths or grant rights.
use super::execution_host::ExecutionHost;
use nexa::{
    binary,
    contracts::{self, HostEvent, NsiEvent, NsiFunction, Registry},
    linker::Program,
    vm::{Execution, HostRequest, NsiRequest, SystemEvent, Vm},
    Op, Result, Value,
};
use std::{
    ffi::c_void,
    path::{Path, PathBuf},
    ptr, thread,
    time::Duration,
};

const MANIFEST: u32 = 0;
const CALL: u32 = 1;
const POLL_CALL: u32 = 2;
const CANCEL: u32 = 3;
const SUBSCRIBE: u32 = 4;
const UNSUBSCRIBE: u32 = 5;
const POLL_EVENT: u32 = 6;
const SHUTDOWN: u32 = 7;
const WAIT: Duration = Duration::from_millis(10);
type Dispatch = unsafe extern "C" fn(
    u32,
    u64,
    *const u8,
    usize,
    *const u8,
    usize,
    *mut *const u8,
    *mut usize,
) -> i32;

#[cfg(unix)]
pub(super) mod platform {
    use super::*;
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    pub fn open(path: &Path) -> Result<*mut c_void> {
        let name = CString::new(path.as_os_str().as_bytes()).map_err(|_| "invalid NSI path")?;
        let handle = unsafe { libc::dlopen(name.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
        if handle.is_null() {
            Err(format!("cannot load NSI library {}", path.display()))
        } else {
            Ok(handle)
        }
    }
    pub unsafe fn symbol(handle: *mut c_void, name: &std::ffi::CStr) -> *mut c_void {
        libc::dlsym(handle, name.as_ptr())
    }
    pub unsafe fn close(handle: *mut c_void) {
        libc::dlclose(handle);
    }
    pub fn extension() -> &'static str {
        if cfg!(target_os = "macos") {
            "dylib"
        } else {
            "so"
        }
    }
}
#[cfg(windows)]
pub(super) mod platform {
    use super::*;
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    extern "system" {
        fn LoadLibraryExW(name: *const u16, file: *mut c_void, flags: u32) -> *mut c_void;
        fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
        fn FreeLibrary(module: *mut c_void) -> i32;
    }
    pub fn open(path: &Path) -> Result<*mut c_void> {
        let mut name: Vec<u16> = path.as_os_str().encode_wide().collect();
        if name.contains(&0) {
            return Err("invalid NSI path".into());
        }
        name.push(0);
        // Search only the DLL directory and System32 for dependent DLLs.
        let handle = unsafe { LoadLibraryExW(name.as_ptr(), ptr::null_mut(), 0x100 | 0x800) };
        if handle.is_null() {
            Err(format!("cannot load NSI library {}", path.display()))
        } else {
            Ok(handle)
        }
    }
    pub unsafe fn symbol(handle: *mut c_void, name: &std::ffi::CStr) -> *mut c_void {
        GetProcAddress(handle, name.as_ptr().cast())
    }
    pub unsafe fn close(handle: *mut c_void) {
        FreeLibrary(handle);
    }
    pub fn extension() -> &'static str {
        "dll"
    }
}
#[cfg(not(any(unix, windows)))]
pub(super) mod platform {
    use super::*;
    pub fn open(_: &Path) -> Result<*mut c_void> {
        Err("native NSI loading unsupported on this platform".into())
    }
    pub unsafe fn symbol(_: *mut c_void, _: &std::ffi::CStr) -> *mut c_void {
        ptr::null_mut()
    }
    pub unsafe fn close(_: *mut c_void) {}
    pub fn extension() -> &'static str {
        "unsupported"
    }
}

// Providers linked into nxvm with NEXA_EMBED_NSI (see crates/nexa-vm/build.rs).
include!(concat!(env!("OUT_DIR"), "/embedded_nsi.rs"));

struct Library {
    /// None for a provider linked into this binary.
    handle: Option<*mut c_void>,
    dispatch: Dispatch,
}
impl Library {
    fn embedded(dispatch: Dispatch) -> Self {
        Self {
            handle: None,
            dispatch,
        }
    }
    fn open(path: &Path) -> Result<Self> {
        let handle = platform::open(path)?;
        let symbol = unsafe { platform::symbol(handle, c"nexa_nsi_v1") };
        if symbol.is_null() {
            unsafe {
                platform::close(handle);
            }
            return Err(format!("{}: missing nexa_nsi_v1", path.display()));
        }
        // The trusted library must implement the exact C signature in nsi.h.
        let dispatch = unsafe { std::mem::transmute::<*mut c_void, Dispatch>(symbol) };
        Ok(Self {
            handle: Some(handle),
            dispatch,
        })
    }
    // None means pending/no event; Some(empty) means successful void response.
    fn invoke(&self, op: u32, token: u64, row: &str, input: &[u8]) -> Result<Option<Vec<u8>>> {
        let mut output = ptr::null();
        let mut len = 0usize;
        let status = unsafe {
            (self.dispatch)(
                op,
                token,
                row.as_ptr(),
                row.len(),
                input.as_ptr(),
                input.len(),
                &mut output,
                &mut len,
            )
        };
        match status {
            0 => {
                if len == 0 {
                    return Ok(Some(vec![]));
                }
                if output.is_null() || len > isize::MAX as usize {
                    return Err("invalid NSI output buffer".into());
                }
                // Provider owns the buffer until the next dispatch; never free it in Rust.
                Ok(Some(
                    unsafe { std::slice::from_raw_parts(output, len) }.to_vec(),
                ))
            }
            1 if len == 0 => Ok(None),
            _ => Err(format!(
                "native NSI operation {op} failed (status {status})"
            )),
        }
    }
    fn control(&self, op: u32, token: u64, row: &str) -> Result<()> {
        match self.invoke(op, token, row, &[])? {
            Some(v) if v.is_empty() => Ok(()),
            _ => Err("invalid NSI control response".into()),
        }
    }
}
impl Drop for Library {
    fn drop(&mut self) {
        // A provider must stop and join all its work before acknowledging shutdown.
        // If it cannot, intentionally retain the mapping until process exit.
        if self.control(SHUTDOWN, 0, "").is_ok() {
            if let Some(handle) = self.handle {
                unsafe {
                    platform::close(handle);
                }
            }
        }
    }
}

struct Endpoint<T> {
    contract: T,
    library: usize,
    row: String,
}
struct PendingCall {
    sequence: u64,
    endpoint: usize,
}
struct Subscription {
    handle: Value,
    event: SystemEvent,
    library: usize,
    row: String,
    token: u64,
}
#[derive(Default)]
pub(super) struct Providers {
    libraries: Vec<Library>,
    functions: Vec<Endpoint<NsiFunction>>,
    events: Vec<Endpoint<NsiEvent>>,
    host_events: Vec<Endpoint<HostEvent>>,
    subscriptions: Vec<Subscription>,
    pending_calls: Vec<PendingCall>,
    network: super::network_host::Driver,
    process: super::process_host::Driver,
    last_token: u64,
    /// File of the running program, which `WriteChunk` and `DeleteChunk` change.
    program_file: Option<PathBuf>,
}

/// `0x4E58:0x0001 WriteChunk@1.0 (int, byte[]) -> error` (`write`) and
/// `0x4E58:0x0001 DeleteChunk@1.0 (int) -> error`: nxvm's own service that
/// changes the dynamic data section of the running program file.
fn chunk_service(write: bool) -> NsiFunction {
    use nexa::{NsiSymbol, Signature, SymbolVersion, Type};
    let mut args = vec![Type::Int];
    if write {
        args.push(Type::Slice(std::sync::Arc::new(Type::Byte)));
    }
    NsiFunction {
        symbol: NsiSymbol {
            manufacturer: nexa::Id::new(0x4E58).expect("nonzero"),
            namespace: nexa::Id::new(0x0001).expect("nonzero"),
            name: if write { "WriteChunk" } else { "DeleteChunk" }.into(),
            version: SymbolVersion { major: 1, minor: 0 },
        },
        signature: Signature {
            args,
            result: Some(Type::Error),
        },
        asynchronous: false,
    }
}
impl Providers {
    /// Providers linked into nxvm come first. Automatic discovery is restricted
    /// to the executable's nsi directory; an operator may explicitly select
    /// another trusted directory instead.
    pub(super) fn load(directory: Option<&Path>, registry: &mut Registry) -> Result<Self> {
        Self::load_with(EMBEDDED, directory, registry)
    }
    fn load_with(
        embedded: &[(&str, Dispatch)],
        directory: Option<&Path>,
        registry: &mut Registry,
    ) -> Result<Self> {
        let mut providers = Self::default();
        let mut effective = registry.clone();
        for write in [true, false] {
            let contract = chunk_service(write);
            if effective.nsi_function(&contract).is_none() {
                effective.register_nsi_function(contract)?;
            }
        }
        for (name, dispatch) in embedded {
            providers
                .add(Library::embedded(*dispatch), &mut effective)
                .map_err(|e| format!("embedded NSI {name}: {e}"))?;
        }
        let explicit = directory.is_some();
        let default;
        let directory = if let Some(dir) = directory {
            dir
        } else {
            default = std::env::current_exe()
                .map_err(|e| e.to_string())?
                .parent()
                .ok_or("runtime path has no parent")?
                .join("nsi");
            &default
        };
        let directory = match directory.canonicalize() {
            Ok(path) => path,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && !explicit => {
                // Missing automatic directory is normal; explicit missing paths fail.
                *registry = effective;
                return Ok(providers);
            }
            Err(e) => return Err(format!("{}: {e}", directory.display())),
        };
        let mut paths = Vec::<PathBuf>::new();
        for entry in std::fs::read_dir(&directory).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            if entry.path().extension().and_then(|s| s.to_str()) != Some(platform::extension()) {
                continue;
            }
            // Do not follow symlinks out of the selected trusted directory.
            if !entry.file_type().map_err(|e| e.to_string())?.is_file() {
                return Err(format!(
                    "invalid NSI library entry: {}",
                    entry.path().display()
                ));
            }
            paths.push(entry.path());
        }
        paths.sort();
        for path in paths {
            providers
                .add(Library::open(&path)?, &mut effective)
                .map_err(|e| format!("{}: {e}", path.display()))?;
        }
        *registry = effective;
        Ok(providers)
    }
    fn add(&mut self, library: Library, registry: &mut Registry) -> Result<()> {
        let bytes = library
            .invoke(MANIFEST, 0, "", &[])?
            .ok_or("NSI manifest cannot be pending")?;
        let manifest = std::str::from_utf8(&bytes).map_err(|_| "NSI manifest must be UTF-8")?;
        let index = self.libraries.len();
        for line in manifest.lines() {
            let row = line.trim();
            if row.is_empty() || row.starts_with('#') {
                continue;
            }
            let kind = row.split_whitespace().next().unwrap_or("");
            // Only declarations are accepted. Provider input never supplies grants.
            if !matches!(kind, "nsi-function" | "nsi-event" | "host-event") {
                return Err("invalid NSI provider manifest row".into());
            }
            let parsed = contracts::parse(row)?;
            if let Some(contract) = parsed.nsi_functions().next() {
                if self.functions.iter().any(|e| &e.contract == contract) {
                    return Err("duplicate native NSI function provider".into());
                }
                if registry.nsi_function(contract).is_none() {
                    registry.register_nsi_function(contract.clone())?;
                }
                self.functions.push(Endpoint {
                    contract: contract.clone(),
                    library: index,
                    row: row.to_owned(),
                });
            } else if let Some(contract) = parsed.nsi_events().next() {
                if self.events.iter().any(|e| &e.contract == contract) {
                    return Err("duplicate native NSI event provider".into());
                }
                if registry.nsi_event(contract).is_none() {
                    registry.register_nsi_event(contract.clone())?;
                }
                self.events.push(Endpoint {
                    contract: contract.clone(),
                    library: index,
                    row: row.to_owned(),
                });
            } else if let Some(provided) = parsed.host_events().next() {
                // Providers number their events themselves; programs derive the ID from
                // the name, so the registry holds the derived one.
                let contract = &contracts::derived_event(provided);
                if self
                    .host_events
                    .iter()
                    .any(|e| e.contract.id == contract.id)
                {
                    return Err("duplicate native host event provider".into());
                }
                if registry.host_event(contract.id) != Some(contract) {
                    registry.register_host_event(contract.clone())?;
                }
                self.host_events.push(Endpoint {
                    contract: contract.clone(),
                    library: index,
                    row: row.to_owned(),
                });
            } else {
                return Err("empty NSI manifest declaration".into());
            };
        }
        self.libraries.push(library);
        Ok(())
    }
    pub(super) fn configure_vm(&self, vm: &mut Vm) -> Result<()> {
        vm.set_nsi_providers(
            self.functions
                .iter()
                .map(|e| e.contract.clone())
                .chain([chunk_service(true), chunk_service(false)])
                .collect(),
        )
    }
    /// The program file that `WriteChunk` and `DeleteChunk` rewrite. Without one
    /// (a standalone program) they return an error.
    pub(super) fn set_program_file(&mut self, path: &Path) {
        self.program_file = Some(path.to_path_buf());
    }
    /// Changes the dynamic data in memory and in the program file. The file is
    /// replaced as a whole, so a failed write leaves it as it was.
    fn change_chunk(&self, vm: &mut dyn ExecutionHost, write: bool, args: &[Value]) -> Result<()> {
        let Some(Value::Int(id)) = args.first() else {
            return Err("chunk id must be an int".into());
        };
        let mut data = vm
            .vm()
            .dynamic_data()
            .cloned()
            .ok_or("the program has no dynamic data section")?;
        if write {
            let Some(Value::Sequence(_, items)) = args.get(1) else {
                return Err("chunk data must be a byte[]".into());
            };
            let bytes = items
                .iter()
                .map(|v| match v {
                    Value::Byte(b) => Ok(*b),
                    _ => Err("chunk data must be a byte[]".to_string()),
                })
                .collect::<Result<Vec<u8>>>()?;
            data.write(*id, &bytes)?;
        } else {
            data.delete(*id)?;
        }
        let path = self
            .program_file
            .as_ref()
            .ok_or("this program file cannot be changed")?;
        let file = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let changed = binary::dynamic_section::replace(&file, &data)?;
        let temporary = path.with_extension("nxb.tmp");
        let written = std::fs::write(&temporary, &changed)
            .and_then(|_| {
                let permissions = std::fs::metadata(path)?.permissions();
                std::fs::set_permissions(&temporary, permissions)
            })
            .and_then(|_| std::fs::rename(&temporary, path));
        if let Err(e) = written {
            let _ = std::fs::remove_file(&temporary);
            return Err(format!("{}: {e}", path.display()));
        }
        vm.vm_mut().set_dynamic_data(data)
    }
    pub(super) fn check_program(&self, program: &Program) -> Result<()> {
        for op in program.system_instructions() {
            match op {
                Op::SubscribeNSI(e, _) if !self.events.iter().any(|p| &p.contract == e) => {
                    return Err(format!("native NSI event unavailable: {}", e.symbol.name))
                }
                Op::SubscribeHost(e, _) if !self.host_events.iter().any(|p| &p.contract == e) => {
                    return Err(format!("native host event unavailable: {}", e.name))
                }
                _ => {}
            }
        }
        Ok(())
    }
    fn begin_call(&self, request: &NsiRequest) -> Result<(usize, Option<Vec<u8>>)> {
        let index = self
            .functions
            .iter()
            .position(|e| e.contract == request.function)
            .ok_or("native NSI function unavailable")?;
        let endpoint = &self.functions[index];
        contracts::check_args(&request.function.signature.args, &request.args)?;
        let mut bytes = vec![];
        for value in &request.args {
            binary::append_native_value(&mut bytes, value);
        }
        let library = &self.libraries[endpoint.library];
        let result = library
            .invoke(CALL, request.sequence, &endpoint.row, &bytes)
            .and_then(|result| {
                if result.is_none() && !request.function.asynchronous {
                    Err("synchronous NSI call returned pending".into())
                } else {
                    Ok(result)
                }
            });
        if result.is_err() {
            let _ = library.control(CANCEL, request.sequence, &endpoint.row);
        }
        Ok((index, result?))
    }
    fn decode_response(&self, index: usize, bytes: &[u8]) -> Result<Option<Value>> {
        let mut values = binary::read_native_values(bytes)?;
        match (
            self.functions[index].contract.signature.result.as_ref(),
            values.len(),
        ) {
            (None, 0) => Ok(None),
            (Some(ty), 1) if &values[0].ty() == ty => {
                values[0].validate()?;
                Ok(values.pop())
            }
            _ => Err("invalid native NSI result type or arity".into()),
        }
    }
    fn cancel_call(&self, sequence: u64, index: usize) -> Result<()> {
        let endpoint = &self.functions[index];
        self.libraries[endpoint.library].control(CANCEL, sequence, &endpoint.row)
    }
    fn poll_call(&self, sequence: u64, index: usize) -> Result<Option<Vec<u8>>> {
        let endpoint = &self.functions[index];
        self.libraries[endpoint.library].invoke(POLL_CALL, sequence, &endpoint.row, &[])
    }
    #[cfg(test)]
    pub(super) fn response(&self, request: &NsiRequest) -> Result<Option<Value>> {
        let (index, mut result) = self.begin_call(request)?;
        let response = (|| {
            while result.is_none() {
                thread::sleep(WAIT);
                result = self.poll_call(request.sequence, index)?;
            }
            self.decode_response(index, &result.unwrap())
        })();
        if response.is_err() {
            let _ = self.cancel_call(request.sequence, index);
        }
        response
    }
    /// Start a native request once. Pending asynchronous work is retained by
    /// sequence so an event-loop host can continue running other VM turns.
    pub(super) fn start_request(
        &mut self,
        vm: &mut dyn ExecutionHost,
        request: &NsiRequest,
    ) -> Result<Option<Execution>> {
        if self
            .pending_calls
            .iter()
            .any(|p| p.sequence == request.sequence)
        {
            return Err("native NSI request already started".into());
        }
        for write in [true, false] {
            if request.function == chunk_service(write) {
                let error = self.change_chunk(vm, write, &request.args).err();
                return vm.resume_nsi(request.sequence, Some(Value::Error(error.map(Into::into))));
            }
        }
        let result = (|| {
            self.prune_calls(vm.vm())?;
            self.sync_subscriptions(vm.vm())?;
            let (index, response) = self.begin_call(request)?;
            match response {
                Some(bytes) => {
                    let result = self
                        .decode_response(index, &bytes)
                        .and_then(|value| vm.resume_nsi(request.sequence, value));
                    if result.is_err() {
                        let _ = self.cancel_call(request.sequence, index);
                    }
                    result
                }
                None => {
                    self.pending_calls.push(PendingCall {
                        sequence: request.sequence,
                        endpoint: index,
                    });
                    Ok(None)
                }
            }
        })();
        if result.is_err() && vm.vm().pending_requests().contains(&request.sequence) {
            vm.reject_nsi(request.sequence)?;
        }
        result
    }
    pub(super) fn start_network(
        &mut self,
        vm: &mut dyn ExecutionHost,
        request: &HostRequest,
    ) -> Result<Option<Execution>> {
        if nexa::process_contract::ProcOp::from_id(request.function).is_some() {
            return self.process.start(vm, request);
        }
        self.network.start(vm, request)
    }
    pub(super) fn has_pending_calls(&self) -> bool {
        !self.pending_calls.is_empty() || self.network.has_pending() || self.process.has_pending()
    }

    /// Cancel work whose continuation was removed by the VM (e.g. on close).
    pub(super) fn prune_calls(&mut self, vm: &Vm) -> Result<()> {
        self.network.prune(vm);
        self.process.prune(vm);
        let live = vm.pending_requests();
        let mut i = 0;
        while i < self.pending_calls.len() {
            let p = &self.pending_calls[i];
            if live.contains(&p.sequence) {
                i += 1;
                continue;
            }
            self.cancel_call(p.sequence, p.endpoint)?;
            self.pending_calls.remove(i);
        }
        Ok(())
    }
    /// Poll each eligible provider at most once per pass, returning at most
    /// one VM continuation. No sleep and no repeated CALL are needed here.
    pub(super) fn poll_requests(
        &mut self,
        vm: &mut dyn ExecutionHost,
    ) -> Result<Option<Execution>> {
        self.prune_calls(vm.vm())?;
        if !vm.vm().can_poll() {
            return Ok(None);
        }
        for i in 0..self.pending_calls.len() {
            let p = &self.pending_calls[i];
            let sequence = p.sequence;
            let index = p.endpoint;
            if !vm.vm().can_resume_nsi(sequence) || !vm.can_resume_provider(sequence) {
                continue;
            }
            let response = match self.poll_call(sequence, index) {
                Ok(None) => continue,
                Ok(Some(bytes)) => self.decode_response(index, &bytes),
                Err(error) => Err(error),
            };
            let result = response.and_then(|value| vm.resume_nsi(sequence, value));
            self.pending_calls.remove(i);
            if result.is_err() {
                let _ = self.cancel_call(sequence, index);
                if vm.vm().pending_requests().contains(&sequence) {
                    vm.reject_nsi(sequence)?;
                }
            }
            return result;
        }
        if let Some(next) = self.network.poll(vm)? {
            return Ok(Some(next));
        }
        self.process.poll(vm)
    }
    /// Only confirmed subscriptions are visible to native providers. Reconcile
    /// them before a call as well as at scheduler polling boundaries.
    fn sync_subscriptions(&mut self, vm: &Vm) -> Result<()> {
        let committed: Vec<_> = vm
            .system_subscriptions()
            .map(|(h, e)| (h.clone(), e.clone()))
            .collect();
        let mut i = 0;
        while i < self.subscriptions.len() {
            let s = &self.subscriptions[i];
            if !committed
                .iter()
                .any(|(h, e)| h == &s.handle && e == &s.event)
            {
                self.libraries[s.library].control(UNSUBSCRIBE, s.token, &s.row)?;
                self.subscriptions.remove(i);
            } else {
                i += 1;
            }
        }
        for (handle, event) in committed {
            if self.subscriptions.iter().any(|s| s.handle == handle) {
                continue;
            }
            let (library, row) = match &event {
                SystemEvent::Nsi(contract) => self
                    .events
                    .iter()
                    .find(|e| &e.contract == contract)
                    .map(|e| (e.library, &e.row)),
                SystemEvent::Host(contract) => self
                    .host_events
                    .iter()
                    .find(|e| &e.contract == contract)
                    .map(|e| (e.library, &e.row)),
            }
            .ok_or("native system event provider unavailable")?;
            self.last_token = self
                .last_token
                .checked_add(1)
                .ok_or("native subscription token exhausted")?;
            let token = self.last_token;
            self.libraries[library].control(SUBSCRIBE, token, row)?;
            self.subscriptions.push(Subscription {
                handle,
                event,
                library,
                row: row.clone(),
                token,
            });
        }
        Ok(())
    }
    #[cfg(test)]
    pub(super) fn service_request(
        &mut self,
        vm: &mut Vm,
        request: &NsiRequest,
    ) -> Result<Execution> {
        let response = self
            .sync_subscriptions(vm)
            .and_then(|_| self.response(request));
        let result = response.and_then(|value| vm.resume_nsi(request.sequence, value));
        // Validation errors may leave the pending request live. Never strand a
        // synchronous task in the interactive console after a transport failure.
        if result.is_err() && vm.pending_requests().contains(&request.sequence) {
            vm.reject_nsi(request.sequence)?;
        }
        result
    }
    /// Deliver at most one event per subscription in each polling pass, through
    /// the existing VM queue and its authorization and memory checks.
    pub(super) fn poll_events(&mut self, vm: &mut Vm) -> Result<bool> {
        self.sync_subscriptions(vm)?;
        if vm.can_poll() {
            for s in &self.subscriptions {
                if let Some(bytes) =
                    self.libraries[s.library].invoke(POLL_EVENT, s.token, &s.row, &[])?
                {
                    let args = binary::read_native_values(&bytes)?;
                    vm.enqueue_system_event(&s.handle, &s.event, &args)?;
                }
            }
        }
        Ok(!self.subscriptions.is_empty())
    }
    pub(super) fn wait_for_event() {
        thread::sleep(WAIT);
    }
}
impl Drop for Providers {
    fn drop(&mut self) {
        for p in &self.pending_calls {
            let _ = self.cancel_call(p.sequence, p.endpoint);
        }
        for s in &self.subscriptions {
            let _ = self.libraries[s.library].control(UNSUBSCRIBE, s.token, &s.row);
        }
        // Library::drop performs shutdown before unloading, even after errors.
    }
}

#[cfg(all(test, any(target_os = "linux", target_os = "macos")))]
mod tests {
    use super::*;
    use nexa::{
        vm::Limits, Function, Id, Language, Module, ModuleIdentity, ReferenceType, Signature,
        State, Storage, Type,
    };
    use std::{
        fs,
        process::Command,
        time::{SystemTime, UNIX_EPOCH},
    };

    #[test]
    fn native_provider_through_vm() {
        let cc = std::env::var_os("CC").unwrap_or_else(|| "cc".into());
        if Command::new(&cc).arg("--version").output().is_err() {
            eprintln!("skipped native provider integration: C compiler missing");
            return;
        }
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let directory = std::env::temp_dir().join(format!(
            "nexa-nsi-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&directory).unwrap();
        struct Cleanup(PathBuf);
        impl Drop for Cleanup {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let _cleanup = Cleanup(directory.clone());
        let path = directory.join(format!("fixture.{}", platform::extension()));
        assert!(Command::new(cc)
            .args([
                "-std=c11",
                "-fPIC",
                if cfg!(target_os = "macos") {
                    "-dynamiclib"
                } else {
                    "-shared"
                },
                "-I"
            ])
            .arg(root.join("include"))
            .arg(root.join("tests/fixtures/nsi_provider.c"))
            .arg("-o")
            .arg(&path)
            .status()
            .unwrap()
            .success());
        let mut registry = Registry::default();
        let mut providers = Providers::load_with(&[], Some(&directory), &mut registry).unwrap();
        let echo = registry
            .nsi_functions()
            .find(|f| f.symbol.name == "Echo")
            .unwrap()
            .clone();
        let later = registry
            .nsi_functions()
            .find(|f| f.symbol.name == "Later")
            .unwrap()
            .clone();
        let event = registry.nsi_events().next().unwrap().clone();
        assert!(!registry.nsi_function_allowed(&ModuleIdentity::Application, &echo));
        assert!(!registry.nsi_event_allowed(&ModuleIdentity::Application, &event));
        let host_event = registry
            .host_events()
            .find(|e| e.alias == "demo" && e.name == "Ready")
            .unwrap()
            .clone();
        assert!(!registry.host_event_allowed(&ModuleIdentity::Application, host_event.id));
        let handler = Id::symbol("fn", "Handle");
        let function =
            |name: &str, exported, asynchronous, args: Vec<Type>, result, code| Function {
                id: Id::symbol("fn", name),
                name: name.into(),
                exported,
                asynchronous,
                owner: None,
                locals: args.clone(),
                signature: Signature { args, result },
                code,
            };
        let module = Module {
            jit: false,
            language: Language::PlusPlus,
            library: false,
            identity: None,
            library_version: None,
            dependency_versions: Default::default(),
            dependencies: vec![],
            function_exports: vec![],
            type_exports: vec![],
            type_imports: vec![],
            execution: Default::default(),
            hosts: vec![],
            imports: vec![],
            ui: None,
            states: vec![
                State {
                    name: "sub".into(),
                    initial: Value::NullReference(ReferenceType::NsiSubscription),
                    storage: Storage::State,
                },
                State {
                    name: "count".into(),
                    initial: Value::Int(0),
                    storage: Storage::State,
                },
                State {
                    name: "hostsub".into(),
                    initial: Value::NullReference(ReferenceType::HostSubscription),
                    storage: Storage::State,
                },
            ],
            functions: vec![
                function("Main", true, false, vec![], None, vec![Op::Return]),
                function(
                    "Sync",
                    true,
                    false,
                    vec![],
                    Some(Type::Int),
                    vec![
                        Op::Const(Value::Int(17)),
                        Op::CallNSI(echo.clone()),
                        Op::Return,
                    ],
                ),
                function(
                    "Async",
                    true,
                    true,
                    vec![],
                    Some(Type::Int),
                    vec![
                        Op::Const(Value::Int(19)),
                        Op::AwaitNSI(later.clone()),
                        Op::Return,
                    ],
                ),
                function(
                    "Run",
                    true,
                    true,
                    vec![],
                    Some(Type::Int),
                    vec![
                        Op::SubscribeNSI(event.clone(), handler),
                        Op::StoreState(0),
                        Op::Const(Value::Int(19)),
                        Op::AwaitNSI(later.clone()),
                        Op::LoadState(1),
                        Op::Add(Type::Int),
                        Op::Return,
                    ],
                ),
                function(
                    "Listen",
                    true,
                    false,
                    vec![],
                    None,
                    vec![
                        Op::SubscribeNSI(event.clone(), handler),
                        Op::StoreState(0),
                        Op::Return,
                    ],
                ),
                function(
                    "Current",
                    true,
                    false,
                    vec![],
                    Some(Type::Int),
                    vec![Op::LoadState(1), Op::Return],
                ),
                function(
                    "Handle",
                    false,
                    false,
                    vec![Type::Int],
                    None,
                    vec![
                        Op::LoadLocal(0),
                        Op::StoreState(1),
                        Op::LoadState(0),
                        Op::UnsubscribeNSI,
                        Op::Return,
                    ],
                ),
                function(
                    "ListenHost",
                    true,
                    false,
                    vec![],
                    None,
                    vec![
                        Op::SubscribeHost(host_event.clone(), Id::symbol("fn", "HandleHost")),
                        Op::StoreState(2),
                        Op::Return,
                    ],
                ),
                function(
                    "HandleHost",
                    false,
                    false,
                    vec![Type::Int],
                    None,
                    vec![
                        Op::LoadLocal(0),
                        Op::StoreState(1),
                        Op::LoadState(2),
                        Op::UnsubscribeHost,
                        Op::Return,
                    ],
                ),
            ],
        };
        let bytes = binary::nxbf::encode_module(&module).unwrap();
        assert!(Program::link_with_registry(&bytes, &[], &registry).is_err());
        registry
            .grant_nsi_function(ModuleIdentity::Application, &echo)
            .unwrap();
        registry
            .grant_nsi_function(ModuleIdentity::Application, &later)
            .unwrap();
        registry
            .grant_nsi_event(ModuleIdentity::Application, &event)
            .unwrap();
        assert!(Program::link_with_registry(&bytes, &[], &registry).is_err());
        registry
            .grant_host_event(ModuleIdentity::Application, host_event.id)
            .unwrap();
        let program = Program::link_with_registry(&bytes, &[], &registry).unwrap();
        assert!(Providers::default().check_program(&program).is_err());
        // All NSI endpoints and grants exist; only the HostEvent provider is missing.
        let host_events = std::mem::take(&mut providers.host_events);
        assert_eq!(
            providers.check_program(&program).unwrap_err(),
            "native host event unavailable: Ready"
        );
        providers.host_events = host_events;
        providers.check_program(&program).unwrap();
        let mut vm = Vm::new(program, Limits::default()).unwrap();
        // The real console driver must not confuse the event handler's void
        // completion with the explicit entry, and the handler must run before
        // the async provider response continues the entry.
        assert_eq!(
            super::super::console::invoke_text(&mut vm, &bytes, "Run", &[], &mut providers)
                .unwrap(),
            Some(Value::Int(61))
        );
        assert!(vm.pending_requests().is_empty());
        assert!(vm.system_subscriptions().next().is_none());
        assert_eq!(vm.invoke("Current", &[]).unwrap(), Some(Value::Int(42)));
        for (name, value) in [("Sync", 17), ("Async", 19)] {
            let Execution::AwaitingNSI(request) = vm.start(Id::symbol("fn", name), &[]).unwrap()
            else {
                panic!("expected NSI request")
            };
            assert_eq!(
                providers.service_request(&mut vm, &request).unwrap(),
                Execution::Completed(Some(Value::Int(value)))
            );
        }
        // The asynchronous CALL is issued once, then the scheduler can run
        // a different event before the provider's response is consumed.
        let Execution::AwaitingNSI(request) = vm.start(Id::symbol("fn", "Async"), &[]).unwrap()
        else {
            panic!("expected NSI request")
        };
        assert_eq!(providers.start_request(&mut vm, &request).unwrap(), None);
        assert!(vm.can_resume_nsi(request.sequence));
        assert!(providers.start_request(&mut vm, &request).is_err());
        vm.invoke("Listen", &[]).unwrap();
        assert!(providers.poll_events(&mut vm).unwrap());
        assert_eq!(vm.poll().unwrap(), Some(Execution::Completed(None)));
        assert_eq!(vm.invoke("Current", &[]).unwrap(), Some(Value::Int(42)));
        assert!(!providers.poll_events(&mut vm).unwrap());
        assert!(vm.system_subscriptions().next().is_none());
        assert_eq!(
            providers.poll_requests(&mut vm).unwrap(),
            Some(Execution::Completed(Some(Value::Int(19))))
        );
        assert!(vm.pending_requests().is_empty());
        assert_eq!(providers.poll_requests(&mut vm).unwrap(), None);
        // A cancelled VM continuation must cancel native work too. The
        // fixture accepts only one outstanding asynchronous CALL at a time.
        let Execution::AwaitingNSI(request) = vm.start(Id::symbol("fn", "Async"), &[]).unwrap()
        else {
            panic!("expected NSI request")
        };
        assert_eq!(providers.start_request(&mut vm, &request).unwrap(), None);
        vm.reject_nsi(request.sequence).unwrap();
        assert_eq!(providers.poll_requests(&mut vm).unwrap(), None);
        let Execution::AwaitingNSI(next) = vm.start(Id::symbol("fn", "Async"), &[]).unwrap() else {
            panic!("expected NSI request")
        };
        assert_eq!(providers.start_request(&mut vm, &next).unwrap(), None);
        assert_eq!(
            providers.poll_requests(&mut vm).unwrap(),
            Some(Execution::Completed(Some(Value::Int(19))))
        );
        assert_eq!(vm.invoke("ListenHost", &[]).unwrap(), None);
        assert!(providers.poll_events(&mut vm).unwrap());
        assert_eq!(vm.poll().unwrap(), Some(Execution::Completed(None)));
        assert_eq!(vm.invoke("Current", &[]).unwrap(), Some(Value::Int(43)));
        assert!(!providers.poll_events(&mut vm).unwrap());
        assert!(vm.system_subscriptions().next().is_none());
    }

    /// Runs with a provider linked in, e.g.
    /// NEXA_EMBED_NSI=fixture=tests/fixtures/nsi_provider.c (see test-native.sh).
    #[test]
    fn embedded_providers_register_like_loaded_ones() {
        let Some(&first) = EMBEDDED.first() else {
            eprintln!("skipped embedded NSI check: NEXA_EMBED_NSI was empty at build time");
            return;
        };
        let directory =
            std::env::temp_dir().join(format!("nexa-nsi-embedded-{}", std::process::id()));
        fs::create_dir_all(&directory).unwrap();
        let mut registry = Registry::default();
        let providers = Providers::load(Some(&directory), &mut registry).unwrap();
        let _ = fs::remove_dir(&directory);
        assert!(registry.nsi_functions().any(|f| f.symbol.name == "Echo"));
        assert!(!providers.functions.is_empty());
        assert!(providers.libraries.iter().all(|l| l.handle.is_none()));
        let error = Providers::load_with(&[first, first], None, &mut Registry::default())
            .err()
            .unwrap();
        assert!(
            error.contains("duplicate native NSI function provider"),
            "{error}"
        );
    }
}
