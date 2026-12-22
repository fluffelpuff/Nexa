//! Static linking: puts libraries into the binary of the application or library that
//! uses them. Like a C linker with `.a` files, it takes only what is needed: the
//! functions the application, or the functions of the library, can reach. Every library
//! stays a module of its own, with its identity, state and permissions.
use crate::{
    binary, embedded,
    features::{self, CapabilityQuery},
    info::InfoQuery,
    linker::{self, Libraries, Program},
    type_exports, Function, Id, Module, Op, Result,
};
use std::collections::{BTreeMap, BTreeSet};

type Modules = BTreeMap<String, Module>;

/// Start of a static library file (`.nxa`). The format version and the library as an
/// NXBF library follow. The VM loads only NXBF, so it cannot run or load such a file;
/// it is only for building programs and libraries.
pub const ARCHIVE_MAGIC: &[u8; 4] = b"NXAR";
/// Format version of static library files.
pub const ARCHIVE_VERSION: u8 = 1;

/// Encodes `library` as a static library file. Like an `.a` file in C it holds only the
/// library itself: libraries it uses must be given again where it is linked.
///
/// # Errors
///
/// Rejects a module that is not a library and anything the NXBF encoder rejects.
pub fn encode_archive(library: &Module) -> Result<Vec<u8>> {
    if !library.library {
        return Err("a static library must be compiled as a library".into());
    }
    let mut out = ARCHIVE_MAGIC.to_vec();
    out.push(ARCHIVE_VERSION);
    out.extend(binary::nxbf::encode_module(library)?);
    Ok(out)
}

/// Reads a static library file. Returns the library's identity and the library as NXBF,
/// the form [`link`] takes.
///
/// # Errors
///
/// Rejects other files, unknown versions, invalid libraries and libraries that contain
/// others.
pub fn decode_archive(bytes: &[u8]) -> Result<(String, Vec<u8>)> {
    let rest = bytes
        .strip_prefix(ARCHIVE_MAGIC.as_slice())
        .ok_or("not a static library (.nxa)")?;
    let (&version, library) = rest.split_first().ok_or("truncated static library")?;
    if version != ARCHIVE_VERSION {
        return Err(format!("unsupported static library version {version}"));
    }
    let module = binary::decode(library)?;
    if !module.library {
        return Err("static library holds no library".into());
    }
    if !binary::nxbf::contained_libraries(library)?.is_empty() {
        return Err("a static library must not contain other libraries".into());
    }
    let identity = module.identity.ok_or("missing library identity")?;
    Ok((identity, library.to_vec()))
}

/// Encodes `root` together with those of its `libraries` that `contained` names, and the
/// libraries those contain themselves. The other libraries stay external. Libraries that
/// `root` does not need are left out, and of the others only the functions that `root`
/// can reach. For a library root, every function of the root counts as reachable.
///
/// # Errors
///
/// Rejects missing, incompatible and conflicting libraries, and for an application an
/// external library that depends on a contained one.
pub fn link(
    root: &Module,
    libraries: &[(String, Vec<u8>)],
    contained: &BTreeSet<String>,
) -> Result<Vec<u8>> {
    let mut modules = Libraries::collect(Vec::new(), libraries)?.modules;
    let mut paths = contained.clone();
    for (path, bytes) in libraries {
        if contained.contains(path) {
            let inner = binary::nxbf::contained_libraries(bytes)?;
            paths.extend(inner.into_iter().map(|(path, _)| path));
        }
    }
    embedded::complete(&mut modules, &root.dependencies)?;
    let order = linker::dependency_order(root, &modules)?;
    paths.retain(|path| order.contains(path));
    if !paths.is_empty() {
        reduce(root, &mut modules, &order, &paths)?;
        // Removing calls can make a whole library unnecessary.
        let order = linker::dependency_order(root, &modules)?;
        paths.retain(|path| order.contains(path));
    }
    let included = paths
        .iter()
        .map(|path| {
            let module = modules.get(path).ok_or("missing library")?;
            let bytes = binary::encode(module).map_err(|e| format!("{path}: {e}"))?;
            Ok((path.clone(), bytes))
        })
        .collect::<Result<Vec<_>>>()?;
    let bytes = binary::nxbf::encode_with_libraries(root, &included)?;
    let mut external = Vec::new();
    for (path, bytes) in libraries
        .iter()
        .filter(|(path, _)| !contained.contains(path))
    {
        // A file may only be needed for a library it contains.
        let inner = binary::nxbf::contained_libraries(bytes)?;
        let needed = |path: &String| order.contains(path) && !paths.contains(path);
        if needed(path) || inner.iter().any(|(path, _)| needed(path)) {
            external.push((path.clone(), bytes.clone()));
        }
    }
    Program::check_links(&bytes, &external)?;
    Ok(bytes)
}

/// What a function names besides its own values and types.
enum Reference<'a> {
    /// A function, import, host function, event or descriptor of the same module.
    Local(Id),
    Query(CapabilityQuery<'a>),
    /// Any library, by a name only known at run time.
    AnyModule,
}

fn references(function: &Function) -> Result<Vec<Reference<'_>>> {
    let mut out = Vec::new();
    for op in &function.code {
        match op {
            Op::ScheduleTimer(id)
            | Op::CancelTimer(id)
            | Op::CancelTask(id)
            | Op::Emit(id)
            | Op::Call(id)
            | Op::CallImport(id)
            | Op::CallHost(id)
            | Op::AwaitCall(id)
            | Op::AwaitHost(id)
            | Op::AwaitImport(id)
            | Op::DeferCall(id)
            | Op::DeferImport(id)
            | Op::ContextCreate(id)
            | Op::FunctionRef(id)
            | Op::FunctionRefImport(id)
            | Op::ContextFunctionRef(id)
            | Op::CallContext(id)
            | Op::AwaitContext(id)
            | Op::VStackCreate(id)
            | Op::VStackFunctionRef(id)
            | Op::SubscribeHost(_, id)
            | Op::SubscribeNSI(_, id) => out.push(Reference::Local(*id)),
            Op::Feature(features::VM_FEATURE_AVAILABLE, operands) => {
                out.push(Reference::Query(features::capability_query(operands)?))
            }
            Op::Info(InfoQuery::FeatureAvailable) => out.push(Reference::AnyModule),
            Op::Feature(id, operands) if features::is_struct_instance(*id) => {
                let (_, _, handler) = features::instance_operands(*id, operands)?;
                out.extend(handler.map(Reference::Local));
            }
            _ => {}
        }
    }
    Ok(out)
}

/// Functions the VM can enter without a call in the bytecode, and those that public
/// contracts of the module promise.
fn entry_points(m: &Module) -> BTreeSet<Id> {
    let mut out: BTreeSet<Id> = m
        .functions
        .iter()
        .filter(|f| f.owner.is_some())
        .map(|f| f.id)
        .collect();
    let execution = &m.execution;
    out.extend(execution.events.iter().flat_map(|e| e.handlers.clone()));
    for context in &execution.contexts {
        out.extend(context.members.iter().map(|member| member.target));
    }
    for stack in &execution.vstacks {
        out.insert(stack.entry);
        out.extend(stack.members.iter().map(|member| member.target));
    }
    for binding in &execution.foreign_bindings {
        out.extend(binding.callbacks.iter().map(|callback| callback.id));
    }
    for export in m.type_exports.iter().filter(|export| export.interface) {
        if let crate::Type::Struct(owner, _) = &export.ty {
            for (method, _) in &export.methods {
                let name = type_exports::method_name(owner, method);
                out.extend(m.default_function_export(&name).map(|e| e.target));
            }
        }
    }
    if let Some(view) = &m.ui {
        let hooks = view.hooks.iter().flatten().copied();
        out.extend(hooks.chain(view.computed.iter().copied()));
        out.extend(view.timers.iter().map(|timer| timer.handler));
        for component in &view.components {
            out.extend(component.hooks.iter().flatten().copied());
            out.extend(component.computed.iter().copied());
            out.extend(component.timers.iter().map(|timer| timer.handler));
            out.extend(component.initializers.iter().map(|i| i.function));
        }
    }
    out
}

/// Positions of the functions and imports of a module by ID.
struct Index {
    functions: BTreeMap<Id, usize>,
    imports: BTreeMap<Id, usize>,
}

impl Index {
    fn new(m: &Module) -> Self {
        let functions = m.functions.iter().enumerate();
        let imports = m.imports.iter().enumerate();
        Self {
            functions: functions.map(|(n, f)| (f.id, n)).collect(),
            imports: imports.map(|(n, i)| (i.id, n)).collect(),
        }
    }
}

#[derive(Default)]
struct Reachable {
    functions: BTreeSet<(String, Id)>,
    pending: Vec<(String, Id)>,
    /// Paths a reachable function asks `vm_feature_available` about.
    queried: BTreeSet<String>,
    /// A name only known at run time may be any library or host module.
    any_queried: bool,
}

impl Reachable {
    fn add(&mut self, path: &str, id: Id) {
        if self.functions.insert((path.to_owned(), id)) {
            self.pending.push((path.to_owned(), id));
        }
    }

    fn keep_exports(&mut self, path: &str, modules: &Modules, contained: &BTreeSet<String>) {
        self.queried.insert(path.to_owned());
        if let Some(m) = modules.get(path).filter(|_| contained.contains(path)) {
            for export in &m.function_exports {
                self.add(path, export.target);
            }
        }
    }

    /// Follows everything `function` of module `m`, contained as `path`, refers to.
    fn follow(
        &mut self,
        path: Option<&str>,
        (m, index): (&Module, &Index),
        function: &Function,
        modules: &Modules,
        contained: &BTreeSet<String>,
    ) -> Result<()> {
        for reference in references(function)? {
            match reference {
                Reference::Local(id) => {
                    if let Some(path) = path.filter(|_| index.functions.contains_key(&id)) {
                        self.add(path, id);
                    }
                    let import = index.imports.get(&id).map(|n| &m.imports[*n]);
                    if let Some(i) = import.filter(|i| contained.contains(&i.alias)) {
                        let provider = modules.get(&i.alias).ok_or("missing library")?;
                        let export = provider
                            .function_exports
                            .iter()
                            .find(|e| e.name == i.symbol && Some(e.version) == i.symbol_version)
                            .ok_or_else(|| {
                                format!("missing library export: {}.{}", i.alias, i.symbol)
                            })?;
                        self.add(&i.alias, export.target);
                    }
                }
                // The answer must not depend on what linking left out.
                Reference::Query(CapabilityQuery::Module(asked)) => {
                    self.keep_exports(asked, modules, contained);
                }
                Reference::AnyModule => {
                    self.any_queried = true;
                    for path in contained {
                        self.keep_exports(path, modules, contained);
                    }
                }
                Reference::Query(CapabilityQuery::Function(asked, name)) => {
                    self.queried.insert(asked.to_owned());
                    if let Some(m) = modules.get(asked).filter(|_| contained.contains(asked)) {
                        if let Some(export) = m.default_function_export(name) {
                            self.add(asked, export.target);
                        }
                    }
                }
                Reference::Query(CapabilityQuery::Named(_)) => {}
            }
        }
        Ok(())
    }
}

/// Whether loading `path` has an effect without a call: it, or a library it needs,
/// handles events of another module.
fn handles_foreign_events(path: &str, modules: &Modules) -> bool {
    let mut pending = vec![path];
    let mut visited = BTreeSet::new();
    while let Some(path) = pending.pop() {
        if !visited.insert(path) {
            continue;
        }
        let Some(m) = modules.get(path) else {
            return true;
        };
        let mut events = m.execution.events.iter();
        if events.any(|e| e.source.is_some() && !e.handlers.is_empty()) {
            return true;
        }
        pending.extend(m.dependencies.iter().map(String::as_str));
    }
    false
}

/// Removes unreachable functions, and what only they used, from the contained libraries.
/// States, types, components and resources stay complete.
fn reduce(
    app: &Module,
    modules: &mut Modules,
    order: &[String],
    contained: &BTreeSet<String>,
) -> Result<()> {
    let mut reachable = Reachable::default();
    let external = order.iter().filter(|path| !contained.contains(*path));
    for m in std::iter::once(app).chain(external.filter_map(|path| modules.get(path))) {
        let index = Index::new(m);
        for function in &m.functions {
            reachable.follow(None, (m, &index), function, modules, contained)?;
        }
    }
    for path in contained {
        for id in entry_points(modules.get(path).ok_or("missing library")?) {
            reachable.add(path, id);
        }
    }
    let mut indices = BTreeMap::new();
    for path in contained {
        let m = modules.get(path).ok_or("missing library")?;
        indices.insert(path.as_str(), Index::new(m));
    }
    while let Some((path, id)) = reachable.pending.pop() {
        let m = modules.get(&path).ok_or("missing library")?;
        let index = indices.get(path.as_str()).ok_or("missing library")?;
        // Host functions of a foreign block share this ID space.
        if let Some(n) = index.functions.get(&id) {
            reachable.follow(
                Some(&path),
                (m, index),
                &m.functions[*n],
                modules,
                contained,
            )?;
        }
    }
    let removable: BTreeSet<String> = contained
        .iter()
        .filter(|path| !handles_foreign_events(path, modules))
        .cloned()
        .collect();
    for path in contained {
        let m = modules.get_mut(path).ok_or("missing library")?;
        let kept = |id: Id| reachable.functions.contains(&(path.clone(), id));
        m.functions.retain(|f| kept(f.id));
        m.function_exports.retain(|e| kept(e.target));
        m.execution.loop_regions.retain(|r| kept(r.function));
        let mut used = BTreeSet::new();
        for function in &m.functions {
            for reference in references(function)? {
                if let Reference::Local(id) = reference {
                    used.insert(id);
                }
            }
        }
        m.imports.retain(|i| used.contains(&i.id));
        for binding in &m.execution.foreign_bindings {
            used.extend(binding.functions.iter().map(|f| f.id));
        }
        m.hosts.retain(|h| {
            used.contains(&h.id) || reachable.any_queried || reachable.queried.contains(&h.alias)
        });
        let mut needed: BTreeSet<&str> = m.imports.iter().map(|i| i.alias.as_str()).collect();
        needed.extend(m.type_imports.iter().map(|i| i.path.as_str()));
        needed.extend(
            m.execution
                .events
                .iter()
                .filter_map(|e| e.source.as_deref()),
        );
        let descriptors = m.execution.imports.iter();
        needed.extend(descriptors.filter_map(|d| d.identity.module.as_deref()));
        let components = m.ui.iter().flat_map(|view| &view.components);
        needed.extend(components.filter_map(|c| Some(c.external.as_ref()?.0.as_str())));
        let unnecessary: BTreeSet<String> = m
            .dependencies
            .iter()
            .filter(|d| {
                removable.contains(*d)
                    && !needed.contains(d.as_str())
                    && !reachable.queried.contains(*d)
            })
            .cloned()
            .collect();
        m.dependencies.retain(|d| !unnecessary.contains(d));
        m.dependency_versions
            .retain(|d, _| !unnecessary.contains(d));
    }
    Ok(())
}
