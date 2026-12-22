//! The safe part of an instance: loading, linking, running and UI patches.
use nexa::{
    contracts::Registry,
    embedded,
    launch::Environment,
    limits::with_load_budget,
    linker::Program,
    text_host,
    ui::Patch,
    vm::{Execution, HostCapabilities, HostRequest, Limits, MemoryLimits, Vm},
    Id, Result, Type, Value,
};
use std::{
    collections::BTreeMap,
    ffi::{c_char, c_int, c_void, CString},
};

pub const VOID: c_int = 0;
pub const INT: c_int = 1;
pub const BYTE: c_int = 2;
pub const BOOL: c_int = 3;
pub const FLOAT: c_int = 4;
pub const STRING: c_int = 5;
pub const ERROR: c_int = 6;

pub const CREATE: c_int = 0;
pub const SET: c_int = 1;
pub const LISTEN: c_int = 2;
pub const UNLISTEN: c_int = 3;
pub const REMOVE: c_int = 4;
pub const MOVE: c_int = 5;
pub const CLEAR: c_int = 6;

/// `nexa_value`: one scalar in either direction.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct NexaValue {
    pub kind: c_int,
    pub integer: i64,
    pub number: f64,
    pub text: *const c_char,
    pub length: usize,
}

/// `nexa_patch`: one change of the view.
#[repr(C)]
pub struct NexaPatch {
    pub kind: c_int,
    pub node: u64,
    pub parent: i64,
    pub index: u64,
    pub sensitive: c_int,
    pub component: *const c_char,
    pub name: *const c_char,
    pub value: NexaValue,
}

pub type FunctionFn =
    unsafe extern "C" fn(*mut c_void, *const NexaValue, usize, *mut Reply) -> c_int;
pub type OutputFn = unsafe extern "C" fn(*mut c_void, *const c_char, usize);
pub type PatchFn = unsafe extern "C" fn(*mut c_void, *const NexaPatch);

/// What a host function handed to `nexa_return`.
#[derive(Default)]
pub struct Reply {
    value: Option<Result<Value>>,
}

impl Reply {
    /// Copies `value` before the callback's memory goes away.
    ///
    /// # Safety
    /// A string value must point to `length` readable bytes.
    pub(crate) unsafe fn set(&mut self, value: &NexaValue) {
        self.value = Some(read(value));
    }
}

/// Copies a caller's value into the VM's representation.
///
/// # Safety
/// A string or error value must point to `length` readable bytes.
unsafe fn read(value: &NexaValue) -> Result<Value> {
    let string = || -> Result<&str> {
        std::str::from_utf8(crate::slice(value.text.cast::<u8>(), value.length)?)
            .map_err(|_| "string value is not UTF-8".into())
    };
    Ok(match value.kind {
        INT => Value::Int(value.integer),
        BYTE => Value::Byte(u8::try_from(value.integer).map_err(|_| "byte value out of range")?),
        BOOL => Value::Bool(value.integer != 0),
        FLOAT => Value::float(value.number)?,
        STRING => Value::text(string()?)?,
        ERROR if value.text.is_null() => Value::Error(None),
        ERROR => Value::Error(Some(string()?.into())),
        _ => return Err("unknown value type".into()),
    })
}

/// Converts a VM value for the caller. `storage` owns the string bytes and must
/// outlive every use of the returned value.
fn write(value: Option<&Value>, storage: &mut Vec<Vec<u8>>) -> Result<NexaValue> {
    let mut out = NexaValue {
        kind: VOID,
        integer: 0,
        number: 0.0,
        text: std::ptr::null(),
        length: 0,
    };
    let mut string = |out: &mut NexaValue, s: &str| {
        let mut bytes = s.as_bytes().to_vec();
        out.length = bytes.len();
        bytes.push(0);
        out.text = bytes.as_ptr().cast();
        storage.push(bytes);
    };
    match value {
        None => {}
        Some(Value::Int(n)) => (out.kind, out.integer) = (INT, *n),
        Some(Value::Byte(n)) => (out.kind, out.integer) = (BYTE, i64::from(*n)),
        Some(Value::Bool(b)) => (out.kind, out.integer) = (BOOL, i64::from(*b)),
        Some(Value::Float64(bits)) => (out.kind, out.number) = (FLOAT, f64::from_bits(*bits)),
        Some(Value::String(s)) => {
            out.kind = STRING;
            string(&mut out, s);
        }
        Some(Value::Error(message)) => {
            out.kind = ERROR;
            if let Some(message) = message {
                string(&mut out, message);
            }
        }
        Some(_) => return Err("this value type is not available in the C interface".into()),
    }
    Ok(out)
}

fn carried(ty: &Type) -> bool {
    matches!(
        ty,
        Type::Int | Type::Byte | Type::Bool | Type::Float64 | Type::String | Type::Error
    )
}

fn c_string(text: &str) -> CString {
    CString::new(text.replace('\0', " ")).unwrap_or_default()
}

#[derive(Clone, Copy)]
struct Callback {
    function: FunctionFn,
    user: *mut c_void,
}

pub(crate) struct Session {
    pub(crate) error: CString,
    pub(crate) poisoned: bool,
    pub(crate) output: Option<(OutputFn, *mut c_void)>,
    patches: Option<(PatchFn, *mut c_void)>,
    app: Option<Vec<u8>>,
    libraries: Vec<(String, Vec<u8>)>,
    functions: BTreeMap<String, Callback>,
    events: Vec<String>,
    components: Vec<String>,
    grants: Vec<String>,
    memory: MemoryLimits,
    max_quanta: u32,
    /// Logical bytes that reading and linking the binaries may use.
    load_budget: Option<u64>,
    /// Program name and arguments, if the host set them.
    arguments: Option<(String, Vec<String>)>,
    environment: Environment,
    offered: Registry,
    vm: Option<Vm>,
    /// Component of every live view node.
    nodes: BTreeMap<u64, Id>,
    generation: u64,
    listing: CString,
    /// Owns the string of the last `nexa_call` result.
    result: Vec<Vec<u8>>,
}

impl Session {
    pub(crate) fn new() -> Self {
        Self {
            error: CString::default(),
            poisoned: false,
            output: None,
            patches: None,
            app: None,
            libraries: vec![],
            functions: BTreeMap::new(),
            events: vec![],
            components: vec![],
            grants: vec![],
            memory: MemoryLimits::default(),
            max_quanta: 0,
            load_budget: None,
            arguments: None,
            environment: Environment::default(),
            offered: Registry::default(),
            vm: None,
            nodes: BTreeMap::new(),
            generation: 0,
            listing: CString::default(),
            result: vec![],
        }
    }

    pub(crate) fn set_error(&mut self, message: &str) {
        self.error = c_string(message);
    }

    fn unlinked(&self) -> Result<()> {
        if self.vm.is_some() {
            return Err("already linked".into());
        }
        Ok(())
    }

    fn vm(&mut self) -> Result<&mut Vm> {
        self.vm.as_mut().ok_or_else(|| "not linked".into())
    }

    pub(crate) fn load(&mut self, app: &[u8]) -> Result<()> {
        self.unlinked()?;
        self.app = Some(app.to_vec());
        Ok(())
    }

    pub(crate) fn add_library(&mut self, path: &str, data: &[u8]) -> Result<()> {
        self.unlinked()?;
        if self.libraries.iter().any(|(name, _)| name == path) {
            return Err(format!("library {path} was already added"));
        }
        self.libraries.push((path.into(), data.to_vec()));
        Ok(())
    }

    fn required(&self) -> Result<Registry> {
        let app = self.app.as_ref().ok_or("no program loaded")?;
        with_load_budget(self.load_budget, || {
            Program::requirements(app, &self.libraries)
        })
    }

    /// The names the program needs from the host, one per line.
    pub(crate) fn requirements(&mut self) -> Result<*const c_char> {
        let required = self.required()?;
        let mut lines: Vec<String> = required
            .functions()
            .filter(|f| !text_host::is_text(f.id))
            .map(|f| format!("function {}::{}", f.alias, f.name))
            .chain(
                required
                    .host_events()
                    .map(|e| format!("event {}::{}", e.alias, e.name)),
            )
            .chain(
                required
                    .components()
                    .map(|c| format!("component {}", c.name)),
            )
            .collect();
        lines.sort();
        self.listing = c_string(&lines.join("\n"));
        Ok(self.listing.as_ptr())
    }

    pub(crate) fn provide_function(
        &mut self,
        name: &str,
        function: FunctionFn,
        user: *mut c_void,
    ) -> Result<()> {
        self.unlinked()?;
        self.functions
            .insert(name.into(), Callback { function, user });
        Ok(())
    }

    pub(crate) fn provide_event(&mut self, name: &str) -> Result<()> {
        self.unlinked()?;
        self.events.push(name.into());
        Ok(())
    }

    pub(crate) fn provide_component(&mut self, name: &str) -> Result<()> {
        self.unlinked()?;
        self.components.push(name.into());
        Ok(())
    }

    pub(crate) fn grant(&mut self, grant: &str) -> Result<()> {
        self.unlinked()?;
        self.grants.push(grant.into());
        Ok(())
    }

    pub(crate) fn on_patch(&mut self, sink: Option<(PatchFn, *mut c_void)>) -> Result<()> {
        // Linking decides from this whether the program may show a view.
        self.unlinked()?;
        self.patches = sink;
        Ok(())
    }

    pub(crate) fn set_limits(&mut self, state: usize, task: usize, max_quanta: u32) -> Result<()> {
        self.unlinked()?;
        let memory = MemoryLimits {
            state: if state == 0 { usize::MAX } else { state },
            task: if task == 0 { usize::MAX } else { task },
        };
        memory.validate()?;
        self.memory = memory;
        self.max_quanta = max_quanta;
        Ok(())
    }

    pub(crate) fn set_load_budget(&mut self, bytes: u64) -> Result<()> {
        self.unlinked()?;
        self.load_budget = (bytes != 0).then_some(bytes);
        Ok(())
    }

    pub(crate) fn set_arguments(&mut self, program: &str, arguments: Vec<String>) -> Result<()> {
        self.unlinked()?;
        self.arguments = Some((program.into(), arguments));
        Ok(())
    }

    pub(crate) fn set_environment(&mut self, name: &str, value: &str) -> Result<()> {
        self.unlinked()?;
        self.environment.set(name, value)
    }

    pub(crate) fn link(&mut self) -> Result<()> {
        self.unlinked()?;
        let required = self.required()?;
        let functions: Vec<_> = self.functions.keys().map(String::as_str).collect();
        let components: Vec<_> = self.components.iter().map(String::as_str).collect();
        let events: Vec<_> = self.events.iter().map(String::as_str).collect();
        let mut offered = required.offer(&functions, &components, &events)?;
        let builtin = embedded::builtin_registry()?;
        for f in required.functions() {
            if offered.function(f.id).is_none() && builtin.function(f.id).is_none() {
                return Err(format!(
                    "the host does not provide function {}::{}",
                    f.alias, f.name
                ));
            }
        }
        for e in required.host_events() {
            if offered.named_host_event(&e.alias, &e.name).is_none() {
                return Err(format!(
                    "the host does not provide event {}::{}",
                    e.alias, e.name
                ));
            }
        }
        for c in required.components() {
            if offered.component(c.id).is_none() {
                return Err(format!("the host does not provide component {}", c.name));
            }
        }
        for grant in &self.grants {
            offered.grant_named(grant)?;
        }
        Self::check_types(&offered)?;
        let app = self.app.as_ref().ok_or("no program loaded")?;
        let program = with_load_budget(self.load_budget, || {
            Program::link_with_registry(app, &self.libraries, &offered)
        })?;
        let mut vm = Vm::new_with_capabilities(
            program,
            Limits {
                memory: self.memory,
                ..Limits::default()
            },
            HostCapabilities {
                text_input_enabled: false,
                ui_enabled: self.patches.is_some(),
                ..HostCapabilities::default()
            },
        )?;
        if let Some((program, arguments)) = &self.arguments {
            vm.set_arguments(program, arguments)?;
        }
        vm.set_environment(Some(self.environment.clone()))?;
        self.vm = Some(vm);
        self.offered = offered;
        Ok(())
    }

    /// Rejects declarations whose values `nexa_value` cannot carry.
    fn check_types(offered: &Registry) -> Result<()> {
        let check = |ok: bool, what: String| {
            if ok {
                Ok(())
            } else {
                Err(format!(
                    "{what} uses a type the C interface does not carry (int, byte, bool, float, string, error)"
                ))
            }
        };
        for f in offered.functions() {
            check(
                f.signature
                    .args
                    .iter()
                    .chain(&f.signature.result)
                    .all(carried),
                format!("function {}::{}", f.alias, f.name),
            )?;
        }
        for e in offered.host_events() {
            check(
                e.args.iter().all(carried),
                format!("event {}::{}", e.alias, e.name),
            )?;
        }
        for c in offered.components() {
            check(
                c.properties.iter().all(|p| carried(&p.ty))
                    && c.events.iter().all(|e| e.args.iter().all(carried)),
                format!("component {}", c.name),
            )?;
        }
        Ok(())
    }

    pub(crate) fn call(&mut self, name: &str, args: &[NexaValue]) -> Result<NexaValue> {
        // Safety: the caller passed `args` as valid values.
        let args = args
            .iter()
            .map(|a| unsafe { read(a) })
            .collect::<Result<Vec<_>>>()?;
        let vm = self.vm()?;
        let entry = vm
            .entry(name)
            .ok_or_else(|| format!("the program does not export {name}"))?;
        let step = vm.start(entry, &args)?;
        let value = self.drive(step)?;
        let mut storage = vec![];
        let out = write(value.as_ref(), &mut storage)?;
        self.result = storage;
        Ok(out)
    }

    pub(crate) fn emit(&mut self, event: &str, args: &[NexaValue]) -> Result<()> {
        let (alias, name) = event.rsplit_once("::").ok_or("expected alias::event")?;
        if self.vm.is_some() && !self.events.iter().any(|e| e == event) {
            return Err(format!("event {alias}::{name} was not provided"));
        }
        // Safety: the caller passed `args` as valid values.
        let args = args
            .iter()
            .map(|a| unsafe { read(a) })
            .collect::<Result<Vec<_>>>()?;
        self.vm()?.emit_host_event(event, &args)?;
        Ok(())
    }

    pub(crate) fn run_pending(&mut self) -> Result<()> {
        self.deliver_patches()?;
        while let Some(step) = self.vm()?.poll()? {
            self.drive(step)?;
        }
        self.deliver_patches()
    }

    pub(crate) fn advance_time(&mut self, milliseconds: u32) -> Result<()> {
        self.vm()?.advance_time(milliseconds)?;
        self.run_pending()
    }

    pub(crate) fn mount(&mut self) -> Result<()> {
        if self.patches.is_none() {
            return Err("call nexa_on_patch before linking to show a view".into());
        }
        self.vm()?.mount()?;
        self.run_pending()
    }

    pub(crate) fn unmount(&mut self) -> Result<()> {
        self.vm()?.unmount()?;
        self.run_pending()
    }

    pub(crate) fn dispatch(&mut self, node: u64, event: &str, args: &[NexaValue]) -> Result<()> {
        // Safety: the caller passed `args` as valid values.
        let args = args
            .iter()
            .map(|a| unsafe { read(a) })
            .collect::<Result<Vec<_>>>()?;
        let component = self.nodes.get(&node).ok_or("unknown node")?;
        let id = self
            .offered
            .component(*component)
            .and_then(|c| c.events.iter().find(|e| e.name == event))
            .ok_or_else(|| format!("unknown component event {event}"))?
            .id;
        let generation = self.generation;
        let step = self.vm()?.dispatch(generation, node, id, &args)?;
        self.drive(step)?;
        self.run_pending()
    }

    /// Runs one execution to its end, answering host calls on the way.
    fn drive(&mut self, mut step: Execution) -> Result<Option<Value>> {
        let mut quanta = 0u32;
        loop {
            self.deliver_patches()?;
            step = match step {
                Execution::Completed(value) => return Ok(value),
                Execution::AwaitingStack => return Ok(None),
                Execution::Paused => {
                    quanta = quanta.saturating_add(1);
                    if self.max_quanta != 0 && quanta >= self.max_quanta {
                        self.vm()?.reject(0)?;
                        return Err("execution step limit reached".into());
                    }
                    self.vm()?.resume_execution()?
                }
                Execution::AwaitingHost(request) => match self.perform(&request) {
                    Ok(value) => self.vm()?.resume(request.sequence, value)?,
                    Err(error) => {
                        self.vm()?.reject(request.sequence)?;
                        return Err(error);
                    }
                },
                Execution::AwaitingNSI(request) => {
                    self.vm()?.reject_nsi(request.sequence)?;
                    return Err("the C interface provides no native system interface".into());
                }
            };
        }
    }

    /// Answers one host call: the text console or a provided function.
    fn perform(&mut self, request: &HostRequest) -> Result<Option<Value>> {
        if text_host::is_text(request.function) {
            return self.write_text(request);
        }
        let function = self
            .offered
            .function(request.function)
            .ok_or("the program called a function the host does not provide")?;
        let name = format!("{}::{}", function.alias, function.name);
        let expected = function.signature.result.clone();
        let callback = *self
            .functions
            .get(&name)
            .ok_or_else(|| format!("no implementation for {name}"))?;
        let mut storage = vec![];
        let args = request
            .args
            .iter()
            .map(|a| write(Some(a), &mut storage))
            .collect::<Result<Vec<_>>>()?;
        let mut reply = Reply::default();
        // Safety: the host registered this function with this signature; the
        // arguments live until it returns.
        let status =
            unsafe { (callback.function)(callback.user, args.as_ptr(), args.len(), &mut reply) };
        let reply = reply.value.transpose()?;
        if status != 0 {
            return Err(match reply {
                Some(Value::String(message)) => format!("{name} failed: {message}"),
                _ => format!("{name} failed"),
            });
        }
        match expected {
            None => Ok(None),
            Some(ty) => match reply {
                Some(value) if value.ty() == ty => Ok(Some(value)),
                _ => Err(format!(
                    "{name} did not return a value of its declared type"
                )),
            },
        }
    }

    fn write_text(&mut self, request: &HostRequest) -> Result<Option<Value>> {
        let (text, end) = match (request.function.get(), request.args.as_slice()) {
            (text_host::PRINT, [Value::String(text)]) => (text, ""),
            (text_host::PRINT_LINE, [Value::String(text)]) => (text, "\n"),
            _ => return Err("the C interface provides no text input".into()),
        };
        let text = format!("{text}{end}");
        match self.output {
            // Safety: the pointer and length describe `text`, which is alive.
            Some((function, user)) => unsafe { function(user, text.as_ptr().cast(), text.len()) },
            None => {
                use std::io::Write;
                let mut out = std::io::stdout().lock();
                out.write_all(text.as_bytes())
                    .and_then(|()| out.flush())
                    .map_err(|e| e.to_string())?;
            }
        }
        Ok(None)
    }

    fn event_name(&self, node: u64, event: Id) -> Result<&str> {
        self.nodes
            .get(&node)
            .and_then(|c| self.offered.component(*c))
            .and_then(|c| c.events.iter().find(|e| e.id == event))
            .map(|e| e.name.as_str())
            .ok_or_else(|| "view uses an unknown event".into())
    }

    /// Hands pending view changes to the host; without a sink they are dropped.
    fn deliver_patches(&mut self) -> Result<()> {
        let Some(vm) = self.vm.as_mut() else {
            return Ok(());
        };
        let batch = vm.take_patches();
        if batch.patches.is_empty() {
            return Ok(());
        }
        self.generation = batch.generation;
        let Some((sink, user)) = self.patches else {
            return Ok(());
        };
        for patch in batch.patches {
            let mut storage = vec![];
            let mut names: Vec<CString> = vec![];
            let mut name = |text: &str| {
                let owned = c_string(text);
                let pointer = owned.as_ptr();
                names.push(owned);
                pointer
            };
            let mut out = NexaPatch {
                kind: CLEAR,
                node: 0,
                parent: -1,
                index: 0,
                sensitive: 0,
                component: std::ptr::null(),
                name: std::ptr::null(),
                value: write(None, &mut storage)?,
            };
            match patch {
                Patch::Create {
                    node,
                    component,
                    parent,
                    slot,
                    sensitive,
                } => {
                    let definition = self
                        .offered
                        .component(component)
                        .ok_or("view uses an unknown component")?;
                    out.kind = CREATE;
                    out.node = node;
                    out.parent = match parent {
                        Some(parent) => i64::try_from(parent).map_err(|_| "node out of range")?,
                        None => -1,
                    };
                    out.sensitive = sensitive.into();
                    out.component = name(&definition.name);
                    // A slot belongs to the parent's component.
                    if let Some(slot) = slot {
                        let parent = parent.and_then(|p| self.nodes.get(&p));
                        let slot = parent
                            .and_then(|c| self.offered.component(*c))
                            .and_then(|c| c.slots.iter().find(|s| s.id == slot))
                            .ok_or("view uses an unknown slot")?;
                        out.name = name(&slot.name);
                    }
                    self.nodes.insert(node, component);
                }
                Patch::Set {
                    node,
                    property,
                    value,
                } => {
                    out.kind = SET;
                    out.node = node;
                    let property = self
                        .nodes
                        .get(&node)
                        .and_then(|c| self.offered.component(*c))
                        .and_then(|c| c.properties.iter().find(|p| p.id == property))
                        .ok_or("view uses an unknown property")?;
                    out.name = name(&property.name);
                    out.value = write(Some(&value), &mut storage)?;
                }
                Patch::Listen { node, event } => {
                    out.kind = LISTEN;
                    out.node = node;
                    out.name = name(self.event_name(node, event)?);
                }
                Patch::Unlisten { node, event } => {
                    out.kind = UNLISTEN;
                    out.node = node;
                    out.name = name(self.event_name(node, event)?);
                }
                Patch::Remove { node } => {
                    out.kind = REMOVE;
                    out.node = node;
                    self.nodes.remove(&node);
                }
                Patch::Move { node, index } => {
                    out.kind = MOVE;
                    out.node = node;
                    out.index = index;
                }
                Patch::Clear => self.nodes.clear(),
            }
            // Safety: every pointer in `out` is owned by `names` or `storage`.
            unsafe { sink(user, &out) };
        }
        Ok(())
    }
}
