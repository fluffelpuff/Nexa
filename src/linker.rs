//! Link explicitly supplied and embedded modules using effective host contracts.
use crate::*;
use std::collections::{BTreeMap, BTreeSet};
/// Resolved function location within the linked module graph.
#[cfg(feature = "runtime")]
#[derive(Clone, Copy, Debug)]
pub(crate) struct Target {
    /// Index of the defining module.
    pub module: usize,
    /// Index of the function within that module.
    pub function: usize,
}
/// A resolved import is either guest bytecode or a trusted native standard function.
#[cfg(feature = "runtime")]
#[derive(Clone, Debug)]
pub(crate) enum ImportTarget {
    Bytecode(Target),
    Native { id: Id, ty: Option<Type> },
}
/// Verified linked module graph with resolved imports and effective host contracts.
pub struct Program {
    /// Root module followed by linked dependencies.
    pub(crate) modules: Vec<Module>,
    // Principals assigned from verified launch inputs, not guest aliases.
    module_identities: Vec<ModuleIdentity>,
    /// Whether each module is a library that came from outside the application binary.
    #[cfg(feature = "runtime")]
    pub(crate) external: Vec<bool>,
    /// Per-module mapping from import IDs to executable targets.
    #[cfg(feature = "runtime")]
    pub(crate) imports: Vec<BTreeMap<Id, ImportTarget>>,
    /// Per-module mapping from callable IDs to executable targets.
    #[cfg(feature = "runtime")]
    pub(crate) functions: Vec<BTreeMap<Id, Target>>,
    /// Module-relative event IDs resolve to the declaration's module and event ID.
    #[cfg(feature = "runtime")]
    pub(crate) event_sources: Vec<BTreeMap<Id, (usize, Id)>>,
    /// Static subscribers of each verified event, in deterministic delivery order.
    #[cfg(feature = "runtime")]
    pub(crate) event_handlers: BTreeMap<(usize, Id), Vec<Target>>,
    /// Per-module mapping of imported components to their defining module and ID.
    #[cfg(feature = "runtime")]
    pub(crate) component_imports: Vec<BTreeMap<Id, (usize, Id)>>,
    /// Effective contract definitions and host grants used for linking.
    pub(crate) registry: contracts::Registry,
    /// The application's dynamic data section, if it has one.
    #[cfg(feature = "runtime")]
    pub(crate) dynamic: Option<binary::dynamic_section::DynamicData>,
}

/// Resolve the declared graph before linking any executable symbol. Paths are
/// identities in the trusted launch manifest, not per-module source aliases.
///
/// Computes dependency order for `root` (`&Module`) using the supplied
/// `libs` (`&BTreeMap<String, Module>`). Returns library paths (`Vec<String>`)
/// in dependency-first order, without linking executable symbols.
///
/// # Errors
///
/// Rejects missing dependencies, cycles, and incompatible language profiles.
#[doc(hidden)]
pub fn dependency_order(root: &Module, libs: &BTreeMap<String, Module>) -> Result<Vec<String>> {
    let mut done = BTreeSet::new();
    let mut active = BTreeSet::new();
    if let Some(path) = &root.identity {
        active.insert(path.clone());
    }
    let mut out = vec![];
    for p in &root.dependencies {
        check_dependency(
            root,
            p,
            libs.get(p).ok_or_else(|| format!("missing library: {p}"))?,
        )?;
        if done.contains(p) {
            continue;
        }
        if !active.insert(p.clone()) {
            return Err(format!("cyclic library dependency: {p}"));
        }
        // Explicit DFS frames preserve dependency-first order without recursive calls.
        let mut stack = vec![(p.clone(), 0usize)];
        while let Some((path, next)) = stack.last_mut() {
            let module = libs
                .get(path)
                .ok_or_else(|| format!("missing library: {path}"))?;
            if let Some(dep) = module.dependencies.get(*next) {
                *next += 1;
                check_dependency(
                    module,
                    dep,
                    libs.get(dep)
                        .ok_or_else(|| format!("missing library: {dep}"))?,
                )?;
                if done.contains(dep) {
                    continue;
                }
                if !active.insert(dep.clone()) {
                    return Err(format!("cyclic library dependency: {dep}"));
                }
                stack.push((dep.clone(), 0));
            } else {
                let (finished, _) = stack.pop().ok_or("dependency traversal stack")?;
                active.remove(&finished);
                done.insert(finished.clone());
                out.push(finished);
            }
        }
    }
    Ok(out)
}

/// Libraries by identity, as an application or library binary and separate library
/// files bring them along.
#[derive(Default)]
pub(crate) struct Libraries {
    pub modules: BTreeMap<String, Module>,
    /// Identities the root binary contains.
    pub contained: BTreeSet<String>,
}

impl Libraries {
    /// `contained` comes with the root, `files` are library binaries by identity, which
    /// may contain further libraries. Files may share a library if their copies are equal.
    pub fn collect(contained: Vec<(String, Module)>, files: &[(String, Vec<u8>)]) -> Result<Self> {
        let mut out = Self::default();
        for (path, module) in contained {
            out.contained.insert(path.clone());
            out.add(path, module, "the program")?;
        }
        let mut named = BTreeSet::new();
        for (path, bytes) in files {
            let (module, inner) = binary::nxbf::decode_with_libraries(bytes)?;
            if !module.library
                || module.identity.as_deref() != Some(path.as_str())
                || !named.insert(path)
            {
                return Err(format!("invalid or duplicate library: {path}"));
            }
            out.add(path.clone(), module, path)?;
            for (name, module) in inner {
                out.add(name, module, path)?;
            }
        }
        Ok(out)
    }

    fn add(&mut self, path: String, module: Module, source: &str) -> Result<()> {
        if !valid_import_path(&path) || stdlib::reserved_path(&path) || embedded::contains(&path) {
            return Err(format!("invalid library path: {path}"));
        }
        match self.modules.get(&path) {
            None => {
                self.modules.insert(path, module);
                Ok(())
            }
            // Every library exists once per program, so that all its users share its
            // state and types. A copy in a program may lack functions others need.
            Some(_) if self.contained.contains(&path) => Err(format!(
                "library {path} is part of the program and also of {source}"
            )),
            Some(known) if *known == module => Ok(()),
            // Libraries keep only the parts of a static library they need, so two of
            // them may hold different parts of it.
            Some(_) => Err(format!(
                "library {path} in {source} differs from the {path} of another library: \
                 each holds the parts it needs or another version; give {path} to them \
                 with --lib instead, or link all of them into the program as static libraries"
            )),
        }
    }

    /// Checks the rules between contained and external libraries. `order` lists every
    /// library `root` needs.
    fn check(&self, root: &Module, order: &[String]) -> Result<()> {
        if let Some(path) = self.contained.iter().find(|path| !order.contains(path)) {
            return Err(format!("contained library is not used: {path}"));
        }
        for path in order.iter().filter(|path| !self.contained.contains(*path)) {
            features::require_compiler_feature(&root.execution.disabled_features, "dynlibs")?;
            let module = self.modules.get(path).ok_or("missing library")?;
            let mut needed = module.dependencies.iter();
            // Only a program leaves out unused functions, which this library may expect.
            if let Some(needed) = needed.find(|d| !root.library && self.contained.contains(*d)) {
                return Err(format!(
                    "dynamic library {path} cannot use the statically linked library {needed}"
                ));
            }
        }
        Ok(())
    }
}

/// `files` followed by the libraries they contain, for a compiler that needs every
/// library by its identity.
pub fn with_contained(files: &[(String, Vec<u8>)]) -> Result<Vec<(String, Vec<u8>)>> {
    let mut out = files.to_vec();
    for (_, bytes) in files {
        for (path, bytes) in binary::nxbf::contained_libraries(bytes)? {
            if !out.iter().any(|(known, _)| *known == path) {
                out.push((path, bytes));
            }
        }
    }
    Ok(out)
}

/// Checks that `parent` and `child` (`&Module`) have compatible profiles.
/// Returns `Ok(())` for permitted dependencies.
///
/// # Errors
///
/// Rejects an NX++ module depending on an NX# module.
fn check_profile(parent: &Module, child: &Module) -> Result<()> {
    if parent.language == Language::PlusPlus && child.language != Language::PlusPlus {
        return Err("NX++ profile cannot depend on NX# modules".into());
    }
    Ok(())
}
/// Validate each edge, not merely the first visit to a shared dependency.
fn check_dependency(parent: &Module, path: &str, child: &Module) -> Result<()> {
    check_profile(parent, child)?;
    if !child.library || child.identity.as_deref() != Some(path) {
        return Err(format!("invalid library identity: {path}"));
    }
    let required = *parent
        .dependency_versions
        .get(path)
        .ok_or_else(|| format!("missing dependency version: {path}"))?;
    let actual = child
        .library_version
        .ok_or_else(|| format!("missing library version: {path}"))?;
    if !actual.satisfies(required) {
        return Err(format!(
            "library version mismatch: {path} requires {required}, found {actual}"
        ));
    }
    Ok(())
}

impl Program {
    /// Returns the trusted principal of a linked module. Module indices are
    /// internal graph positions; guest code cannot supply or alter them.
    pub fn module_identity(&self, module: usize) -> Result<&ModuleIdentity> {
        self.module_identities
            .get(module)
            .ok_or_else(|| "unknown linked module".into())
    }

    /// Resolve and authorize an exact NSI function for the executing module.
    pub fn resolve_nsi_function(
        &self,
        module: usize,
        contract: &NsiFunction,
    ) -> Result<&NsiFunction> {
        let identity = self.module_identity(module)?;
        let function = self
            .registry
            .nsi_function(contract)
            .ok_or("NSI function unavailable or contract mismatch")?;
        if !self.registry.nsi_function_allowed(identity, function) {
            return Err("NSI function not granted to module".into());
        }
        Ok(function)
    }

    /// Resolve and authorize an exact NSI event for the subscribing module.
    pub fn resolve_nsi_event(&self, module: usize, contract: &NsiEvent) -> Result<&NsiEvent> {
        let identity = self.module_identity(module)?;
        let event = self
            .registry
            .nsi_event(contract)
            .ok_or("NSI event unavailable or contract mismatch")?;
        if !self.registry.nsi_event_allowed(identity, event) {
            return Err("NSI event not granted to module".into());
        }
        Ok(event)
    }

    /// Resolve and authorize a host event for the subscribing module.
    pub fn resolve_host_event(&self, module: usize, contract: &HostEvent) -> Result<&HostEvent> {
        let identity = self.module_identity(module)?;
        let event = self
            .registry
            .host_event(contract.id)
            .filter(|event| *event == contract)
            .ok_or("host event unavailable or contract mismatch")?;
        if !self.registry.host_event_allowed(identity, event.id) {
            return Err("host event not granted to module".into());
        }
        Ok(event)
    }

    /// Hosts use the actual linked instructions to check provider availability.
    #[doc(hidden)]
    pub fn system_instructions(&self) -> impl Iterator<Item = &Op> {
        self.modules
            .iter()
            .flat_map(|m| m.functions.iter())
            .flat_map(|f| f.code.iter())
            .filter(|op| {
                matches!(
                    op,
                    Op::CallNSI(_)
                        | Op::AwaitNSI(_)
                        | Op::SubscribeNSI(_, _)
                        | Op::SubscribeHost(_, _)
                )
            })
    }

    /// Whether any reachable module contains verified native foreign bindings.
    pub fn has_foreign_bindings(&self) -> bool {
        self.modules
            .iter()
            .any(|m| !m.execution.foreign_bindings.is_empty())
    }

    /// Returns host functions required by the reachable linked modules.
    /// The iterator borrows the program and may contain repeated identical contracts.
    /// Hosts must register actual handlers independently of this catalog.
    pub fn required_host_functions(&self) -> impl Iterator<Item = &HostFunction> {
        self.modules.iter().flat_map(|module| module.hosts.iter())
    }

    /// Returns the root application's `Language` profile. A linked program
    /// contains its root module at index zero.
    pub fn language(&self) -> Language {
        self.modules[0].language
    }

    /// Links an application and enforces the requested language profile.
    ///
    /// `app` (`&[u8]`) contains application bytecode; `libs` (`&[(String, Vec<u8>)]`)
    /// contains path/bytecode pairs; `registry` (`&contracts::Registry`) supplies
    /// trusted host contracts; `expected` (`Language`) is the required profile.
    /// Returns the linked `Program`.
    ///
    /// # Errors
    ///
    /// Propagates linking errors and rejects a root profile mismatch.
    pub fn link_as(
        app: &[u8],
        libs: &[(String, Vec<u8>)],
        registry: &contracts::Registry,
        expected: Language,
    ) -> Result<Self> {
        let p = Self::link_with_registry(app, libs, registry)?;
        if p.language() != expected {
            return Err("NXBC language profile mismatch".into());
        }
        Ok(p)
    }

    /// Links `app` (`&[u8]`) with `libs` (`&[(String, Vec<u8>)]`) using an empty
    /// host registry. Returns the linked `Program`.
    ///
    /// # Errors
    ///
    /// Propagates bytecode, dependency, symbol, and contract validation errors.
    pub fn link(app: &[u8], libs: &[(String, Vec<u8>)]) -> Result<Self> {
        Self::link_with_registry(app, libs, &contracts::Registry::default())
    }

    /// Collects what an application and its libraries declare about their host:
    /// functions, host components, host events and native service contracts. A host
    /// uses this to see what it has to provide; see `Registry::offer`. It grants
    /// nothing. Parameters: app (&[u8]) and libs (&[(String, Vec<u8>)]) as for
    /// `link_with_registry`. Returns the declarations or a decoding or conflict error.
    pub fn requirements(app: &[u8], libs: &[(String, Vec<u8>)]) -> Result<contracts::Registry> {
        let mut required = contracts::Registry::default();
        let (root, contained) = binary::nxbf::decode_with_libraries(app)?;
        let mut modules = Libraries::collect(contained, libs)?.modules;
        // Libraries built into this toolchain take part like supplied ones.
        let roots: Vec<String> = root
            .dependencies
            .iter()
            .chain(modules.values().flat_map(|m| &m.dependencies))
            .cloned()
            .collect();
        embedded::complete(&mut modules, &roots)?;
        for m in std::iter::once(&root).chain(modules.values()) {
            // Functions of a foreign block are provided by the block itself.
            for h in m.hosts.iter().filter(|h| {
                !m.execution
                    .foreign_bindings
                    .iter()
                    .any(|b| b.functions.iter().any(|f| f.id == h.id))
            }) {
                required.merge_function(h.clone())?;
            }
            for c in m.ui.iter().flat_map(|v| &v.host) {
                required.merge_component(c.clone())?;
            }
            for op in m.functions.iter().flat_map(|f| &f.code) {
                match op {
                    Op::SubscribeHost(event, _) => required.merge_host_event(event.clone())?,
                    Op::SubscribeNSI(event, _) if required.nsi_event(event).is_none() => {
                        required.register_nsi_event(event.clone())?
                    }
                    Op::CallNSI(f) | Op::AwaitNSI(f) if required.nsi_function(f).is_none() => {
                        required.register_nsi_function(f.clone())?
                    }
                    _ => {}
                }
            }
        }
        Ok(required)
    }

    /// Links explicitly supplied application and library bytecode with trusted
    /// host contracts, resolving executable, type, and component imports.
    ///
    /// `app` (`&[u8]`) contains the root application binary.
    /// `libs` (`&[(String, Vec<u8>)]`) supplies library paths and binaries.
    /// `registry` (`&contracts::Registry`) supplies host contracts and grants.
    /// Returns a `Program` with resolved targets and a cloned registry.
    ///
    /// # Errors
    ///
    /// Rejects invalid bytecode, resource-limit violations, duplicate or invalid
    /// libraries, incompatible profiles, missing imports, signature or component
    /// contract mismatches, and unavailable or unauthorized host functions.
    pub fn link_with_registry(
        app: &[u8],
        libs: &[(String, Vec<u8>)],
        registry: &contracts::Registry,
    ) -> Result<Self> {
        let effective = embedded::effective_registry(registry)?;
        Self::resolve(app, libs, Some(&effective), None)
    }

    /// Trusted native hosts explicitly opt into foreign code. The adapter check
    /// must confirm support for every reachable module before authorization.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn link_with_foreign_registry(
        app: &[u8],
        libs: &[(String, Vec<u8>)],
        registry: &contracts::Registry,
        mut adapter: impl FnMut(crate::foreign::ForeignLanguage) -> Result<()>,
    ) -> Result<Self> {
        let effective = embedded::effective_registry(registry)?;
        Self::resolve(app, libs, Some(&effective), Some(&mut adapter))
    }

    /// Check the same dependency and symbol contracts as execution, without
    /// authorizing host calls or constructing a VM. A library may be the root.
    /// No executable Program is exposed by this inspection API.
    #[doc(hidden)]
    pub fn check_links(app: &[u8], libs: &[(String, Vec<u8>)]) -> Result<()> {
        Self::resolve(app, libs, None, None).map(|_| ())
    }

    /// Identities of the libraries this program has linked.
    #[cfg(feature = "runtime")]
    pub(crate) fn library_identities(&self) -> BTreeSet<String> {
        self.module_identities
            .iter()
            .filter_map(|m| match m {
                ModuleIdentity::Library(path) => Some(path.clone()),
                ModuleIdentity::Application => None,
            })
            .collect()
    }

    /// Links library files into a copy of this running program. `files` holds identity
    /// and NXBF bytes, the library asked for first. A library the program already has is
    /// used as it is, and must have the version a file brings. Returns the new program, or
    /// `None` if the library asked for is already linked, and the library's position. The
    /// positions of all modules the program had stay as they are.
    #[cfg(feature = "runtime")]
    pub(crate) fn extend(&self, files: &[(String, Vec<u8>)]) -> Result<(Option<Self>, usize)> {
        let (path, _) = files.first().ok_or("missing library")?;
        let path = path.clone();
        let mut libraries = Libraries::collect(Vec::new(), files)?;
        let mut aliases = BTreeMap::new();
        for (index, identity) in self.module_identities.iter().enumerate() {
            let ModuleIdentity::Library(identity) = identity else {
                continue;
            };
            let linked = &self.modules[index];
            if let Some(copy) = libraries.modules.get(identity) {
                if copy.library_version != linked.library_version {
                    return Err(format!(
                        "library {identity} is already loaded in another version"
                    ));
                }
            }
            aliases.insert(identity.clone(), index);
            libraries.modules.insert(identity.clone(), linked.clone());
        }
        if let Some(index) = aliases.get(&path) {
            return Ok((None, *index));
        }
        let root = libraries.modules.remove(&path).ok_or("missing library")?;
        let roots: Vec<String> = root
            .dependencies
            .iter()
            .chain(libraries.modules.values().flat_map(|m| &m.dependencies))
            .cloned()
            .collect();
        embedded::complete(&mut libraries.modules, &roots)?;
        let order = dependency_order(&root, &libraries.modules)?;
        features::require_compiler_feature(
            &self.modules[0].execution.disabled_features,
            "dynlibs",
        )?;
        let linked = self.modules.len();
        let mut modules = self.modules.clone();
        let mut module_identities = self.module_identities.clone();
        let mut external = self.external.clone();
        let mut root = Some(root);
        for name in order.iter().chain(std::iter::once(&path)) {
            if aliases.contains_key(name) {
                continue;
            }
            let module = if *name == path {
                root.take().ok_or("missing library")?
            } else {
                libraries.modules.remove(name).ok_or("missing library")?
            };
            // A library of the program holds only what the program needs.
            if let Some(needed) = module.dependencies.iter().find(|d| {
                aliases
                    .get(*d)
                    .is_some_and(|i| *i < linked && !self.external[*i])
            }) {
                return Err(format!(
                    "dynamic library {name} cannot use the statically linked library {needed}"
                ));
            }
            aliases.insert(name.clone(), modules.len());
            module_identities.push(ModuleIdentity::Library(name.clone()));
            external.push(true);
            modules.push(module);
        }
        let index = *aliases.get(&path).ok_or("missing library")?;
        let mut program = Self::finish(
            modules,
            module_identities,
            &aliases,
            external,
            Some(&self.registry),
            None,
            linked,
        )?;
        program.dynamic = self.dynamic.clone();
        Ok((Some(program), index))
    }

    fn resolve(
        app: &[u8],
        libs: &[(String, Vec<u8>)],
        registry: Option<&contracts::Registry>,
        adapter: Option<&mut dyn FnMut(crate::foreign::ForeignLanguage) -> Result<()>>,
    ) -> Result<Self> {
        let (root, included) = binary::nxbf::decode_with_libraries(app)?;
        if root.library && registry.is_some() {
            return Err("root must be an app".into());
        }
        let mut libraries = Libraries::collect(included, libs)?;
        embedded::complete(&mut libraries.modules, &root.dependencies)?;
        // Resolve only libraries reachable from the declared dependency graph.
        let order = dependency_order(&root, &libraries.modules)?;
        libraries.check(&root, &order)?;
        let Libraries {
            modules: mut supplied,
            contained,
        } = libraries;
        #[cfg(not(feature = "runtime"))]
        drop(contained);
        #[cfg(feature = "runtime")]
        let external = std::iter::once(false)
            .chain(order.iter().map(|path| !contained.contains(path)))
            .collect();
        let mut modules = vec![root];
        let mut module_identities = vec![ModuleIdentity::Application];
        let mut aliases = BTreeMap::new();
        for path in order {
            aliases.insert(path.clone(), modules.len());
            module_identities.push(ModuleIdentity::Library(path.clone()));
            modules.push(supplied.remove(&path).ok_or("missing library")?);
        }
        #[cfg_attr(not(feature = "runtime"), allow(unused_mut))]
        let mut program = Self::finish(
            modules,
            module_identities,
            &aliases,
            #[cfg(feature = "runtime")]
            external,
            registry,
            adapter,
            0,
        )?;
        #[cfg(feature = "runtime")]
        {
            program.dynamic = binary::dynamic_section::read(app)?;
        }
        Ok(program)
    }

    /// Links `modules`. Their first `linked` entries were linked and qualified before,
    /// as part of a running program; `aliases` gives the position of each library.
    fn finish(
        mut modules: Vec<Module>,
        module_identities: Vec<ModuleIdentity>,
        aliases: &BTreeMap<String, usize>,
        #[cfg(feature = "runtime")] external: Vec<bool>,
        registry: Option<&contracts::Registry>,
        adapter: Option<&mut dyn FnMut(crate::foreign::ForeignLanguage) -> Result<()>>,
        linked: usize,
    ) -> Result<Self> {
        // Bind foreign contracts to their defining module, never to an import
        // alias chosen by the caller. Reject cross-module ID claims.
        let mut foreign_owners = BTreeMap::new();
        let mut foreign_blocks = BTreeSet::new();
        for (mi, m) in modules.iter().enumerate() {
            for b in &m.execution.foreign_bindings {
                if !foreign_blocks.insert(b.block) {
                    return Err("duplicate linked foreign block ID".into());
                }
                for c in &b.functions {
                    if foreign_owners.insert(c.id, mi).is_some() {
                        return Err("duplicate linked foreign contract ID".into());
                    }
                }
            }
        }
        for (mi, m) in modules.iter().enumerate() {
            if m.hosts
                .iter()
                .any(|h| foreign_owners.get(&h.id).is_some_and(|owner| *owner != mi))
            {
                return Err("foreign host contract belongs to another module".into());
            }
        }
        // Augment the registry only in the trusted native opt-in path and only
        // for reachable bindings. No grants for ordinary hosts are synthesized.
        let mut foreign_registry = None;
        if let Some(adapter) = adapter {
            let mut effective = registry.ok_or("missing native host registry")?.clone();
            for m in &modules {
                for b in &m.execution.foreign_bindings {
                    adapter(b.language)?;
                    for h in m
                        .hosts
                        .iter()
                        .filter(|h| b.functions.iter().any(|c| c.id == h.id))
                    {
                        if effective.function(h.id) != Some(h) {
                            effective.register_function(h.clone())?;
                        }
                        if let Some(path) = m.identity.as_deref() {
                            if !effective.library_host_allowed(path, h.id) {
                                effective.grant_library_host(path, h.id)?;
                            }
                        }
                    }
                }
            }
            foreign_registry = Some(effective);
        }
        let registry = foreign_registry.as_ref().or(registry);
        // Resolve event contracts before execution. An import can never attach to
        // a private event or reinterpret the provider's payload types.
        #[cfg(feature = "runtime")]
        let mut event_sources = Vec::new();
        #[cfg(feature = "runtime")]
        let mut event_handlers = BTreeMap::<(usize, Id), Vec<Target>>::new();
        for (mi, m) in modules.iter().enumerate() {
            #[cfg(feature = "runtime")]
            let mut sources = BTreeMap::new();
            for event in &m.execution.events {
                let key = if let Some(path) = &event.source {
                    let provider = *aliases.get(path).ok_or("missing event library")?;
                    let actual = modules[provider]
                        .execution
                        .events
                        .iter()
                        .find(|actual| {
                            actual.source.is_none() && actual.exported && actual.name == event.name
                        })
                        .ok_or("missing public library event")?;
                    let actual_sig = Signature {
                        args: actual.args.clone(),
                        result: None,
                    };
                    let expected_sig = Signature {
                        args: event.args.clone(),
                        result: None,
                    };
                    if binary::qualify_signature(
                        &actual_sig,
                        modules[provider].identity.as_deref(),
                    )? != binary::qualify_signature(&expected_sig, m.identity.as_deref())?
                    {
                        return Err(format!(
                            "library event signature mismatch: {path}.{}",
                            event.name
                        ));
                    }
                    (provider, actual.id)
                } else {
                    (mi, event.id)
                };
                #[cfg(feature = "runtime")]
                sources.insert(event.id, key);
                #[cfg(not(feature = "runtime"))]
                let _ = key;
            }
            #[cfg(feature = "runtime")]
            event_sources.push(sources);
        }
        // Match every expected descriptor contract against the independently
        // verified declaration in its defining library, including visibility.
        let descriptor_exports = modules
            .iter()
            .map(execution::descriptor_exports)
            .collect::<Result<Vec<_>>>()?;
        for m in &modules {
            for expected in &m.execution.imports {
                let path = expected
                    .identity
                    .module
                    .as_ref()
                    .ok_or("missing descriptor module")?;
                let module = *aliases.get(path).ok_or("missing descriptor library")?;
                if !descriptor_exports[module].contains(expected) {
                    return Err(format!(
                        "library execution descriptor contract mismatch: {path}.{}@{}",
                        expected.identity.name, expected.identity.version
                    ));
                }
            }
        }
        #[cfg(feature = "runtime")]
        let mut imports = Vec::new();
        #[cfg(feature = "runtime")]
        let mut functions = Vec::<BTreeMap<Id, Target>>::new();
        for (mi, m) in modules.iter().enumerate() {
            if let Some(registry) = registry {
                ui::verify_registry(m, registry)?;
                for op in m.functions.iter().flat_map(|f| &f.code) {
                    match op {
                        // NSI functions are resolved and authorized at the actual call.
                        Op::SubscribeNSI(contract, _) => {
                            let actual = registry
                                .nsi_event(contract)
                                .ok_or("NSI event unavailable or contract mismatch")?;
                            if !registry.nsi_event_allowed(&module_identities[mi], actual) {
                                return Err("NSI event not granted to module".into());
                            }
                        }
                        Op::SubscribeHost(contract, _) => {
                            let actual = registry
                                .host_event(contract.id)
                                .filter(|event| *event == contract)
                                .ok_or("host event unavailable or contract mismatch")?;
                            if !registry.host_event_allowed(&module_identities[mi], actual.id) {
                                return Err("host event not granted to module".into());
                            }
                        }
                        _ => {}
                    }
                }
                for h in &m.hosts {
                    if registry.function(h.id) != Some(h) {
                        return Err(format!(
                            "host function unavailable or contract mismatch: {}",
                            h.id
                        ));
                    }
                    if let ModuleIdentity::Library(path) = &module_identities[mi] {
                        if !registry.library_host_allowed(path, h.id) {
                            return Err(format!("library host function not granted: {}", h.id));
                        }
                    }
                }
            }
            #[cfg(feature = "runtime")]
            let mut targets = BTreeMap::new();
            for i in &m.imports {
                if stdlib::reserved_path(&i.alias) {
                    let ty = stdlib::resolve_import(i)?;
                    #[cfg(not(feature = "runtime"))]
                    let _ = ty;
                    #[cfg(feature = "runtime")]
                    targets.insert(i.id, ImportTarget::Native { id: i.target, ty });
                    continue;
                }
                let module = *aliases.get(&i.alias).ok_or("missing library")?;
                let version = i.symbol_version.ok_or("missing imported symbol version")?;
                let export = modules[module]
                    .function_exports
                    .iter()
                    .find(|e| e.name == i.symbol && e.version == version)
                    .ok_or_else(|| {
                        format!("missing library export: {}.{}@{version}", i.alias, i.symbol)
                    })?;
                if binary::qualify_signature(
                    &export.signature,
                    modules[module].identity.as_deref(),
                )? != binary::qualify_signature(&i.signature, m.identity.as_deref())?
                    || export.asynchronous != i.asynchronous
                {
                    return Err("library signature mismatch".into());
                }
                let function = modules[module]
                    .functions
                    .iter()
                    .position(|f| f.id == export.target)
                    .ok_or("missing library export target")?;
                #[cfg(not(feature = "runtime"))]
                let _ = function;
                #[cfg(feature = "runtime")]
                targets.insert(i.id, ImportTarget::Bytecode(Target { module, function }));
            }
            #[cfg(feature = "runtime")]
            imports.push(targets);
            #[cfg(feature = "runtime")]
            functions.push(
                m.functions
                    .iter()
                    .enumerate()
                    .map(|(function, f)| {
                        (
                            f.id,
                            Target {
                                module: mi,
                                function,
                            },
                        )
                    })
                    .collect(),
            );
        }
        // Provider-local handlers precede imported handlers. The remaining
        // subscribers follow the existing deterministic linked-module order.
        #[cfg(feature = "runtime")]
        for imported in [false, true] {
            for (mi, m) in modules.iter().enumerate() {
                for event in m
                    .execution
                    .events
                    .iter()
                    .filter(|event| event.source.is_some() == imported)
                {
                    let key = *event_sources[mi]
                        .get(&event.id)
                        .ok_or("missing linked event")?;
                    let targets = event_handlers.entry(key).or_default();
                    for id in &event.handlers {
                        targets.push(*functions[mi].get(id).ok_or("missing event handler")?);
                    }
                }
            }
        }
        // Type imports must match the exact exported library contract.
        for m in &modules {
            for i in &m.type_imports {
                let module = *aliases.get(&i.path).ok_or("missing type library")?;
                if !modules[module]
                    .type_exports
                    .iter()
                    .any(|c| c.matches_contract(&i.contract))
                {
                    return Err(format!(
                        "library type contract mismatch: {}.{}",
                        i.path, i.contract.name
                    ));
                }
            }
        }
        // The importing module's feature operands index its own public view of
        // the event group. Match every declaration to the exact provider before
        // any bytecode runs. Private event names never enter imported metadata.
        let mut public_specializations = BTreeMap::new();
        for (mi, m) in modules.iter().enumerate() {
            for group in &m.execution.struct_events {
                if group.specialization.is_some()
                    && execution::struct_event_group_is_public(m, group)
                {
                    let Type::Struct(name, _) = &group.owner else {
                        return Err("invalid generic struct event owner".into());
                    };
                    if public_specializations.insert(name.clone(), mi).is_some() {
                        return Err("duplicate public generic struct event identity".into());
                    }
                }
            }
        }
        for (mi, m) in modules.iter().enumerate() {
            for group in &m.execution.struct_events {
                let imported = execution::struct_event_group_import(m, group);
                let Type::Struct(name, _) = &group.owner else {
                    return Err("invalid struct event owner".into());
                };
                // A forged concrete descriptor cannot claim a linked public generic
                // specialization as local by omitting the template provenance.
                if imported.is_none()
                    && public_specializations
                        .get(name.as_str())
                        .is_some_and(|provider| *provider != mi)
                {
                    return Err("missing imported generic struct event contract".into());
                }
                let Some(imported) = imported else {
                    continue;
                };
                let provider = *aliases
                    .get(&imported.path)
                    .ok_or("missing struct event library")?;
                let actual = modules[provider]
                    .execution
                    .struct_events
                    .iter()
                    .find(|candidate| {
                        candidate.owner == group.owner
                            && candidate.specialization == group.specialization
                            && execution::struct_event_group_import(&modules[provider], candidate)
                                .is_none()
                    })
                    .ok_or("missing library struct event owner")?;
                let public: Vec<_> = actual
                    .events
                    .iter()
                    .filter(|event| event.exported)
                    .collect();
                if public.len() != group.events.len() {
                    return Err("library struct event contract mismatch".into());
                }
                for (expected, actual) in group.events.iter().zip(public) {
                    if expected.name != actual.name
                        || !expected.exported
                        || binary::qualify_signature(
                            &Signature {
                                args: expected.args.clone(),
                                result: None,
                            },
                            m.identity.as_deref(),
                        )? != binary::qualify_signature(
                            &Signature {
                                args: actual.args.clone(),
                                result: None,
                            },
                            modules[provider].identity.as_deref(),
                        )?
                    {
                        return Err("library struct event contract mismatch".into());
                    }
                }
            }
        }
        #[cfg(feature = "runtime")]
        let mut component_imports = Vec::new();
        for m in &modules {
            #[cfg(feature = "runtime")]
            let mut map = BTreeMap::new();
            if let Some(view) = &m.ui {
                for c in &view.components {
                    if let Some((path, id)) = &c.external {
                        let module = *aliases.get(path).ok_or("missing component library")?;
                        let lib = &modules[module];
                        let actual = lib
                            .ui
                            .as_ref()
                            .and_then(|v| v.component(*id))
                            .filter(|x| x.exported && x.external.is_none())
                            .ok_or("missing exported component")?;
                        if c.version != actual.version
                            || c.virtual_component != actual.virtual_component
                            || c.prop_names != actual.prop_names
                            || c.slot_names != actual.slot_names
                            || c.events != actual.events
                            || c.slots != actual.slots
                            || c.props.len() != actual.props.len()
                            || c.props.iter().zip(&actual.props).any(|(a, b)| {
                                a.id != b.id
                                    || m.states[crate::limits::position(a.state)].initial.ty()
                                        != lib.states[crate::limits::position(b.state)].initial.ty()
                            })
                        {
                            return Err("library component contract mismatch".into());
                        }
                        #[cfg(feature = "runtime")]
                        map.insert(c.id, (module, *id));
                    }
                }
            }
            #[cfg(feature = "runtime")]
            component_imports.push(map);
        }
        // Wire descriptors use module-relative types. After all independent
        // verification and link checks, normalize only runtime copies to the
        // defining library's identity. Live values never need rebasing.
        if registry.is_some() {
            for m in modules.iter_mut().skip(linked) {
                let Some(path) = m.identity.as_deref() else {
                    continue;
                };
                for d in &mut m.execution.contexts {
                    for slot in &mut d.slots {
                        slot.ty = binary::qualify_type(&slot.ty, Some(path))?;
                    }
                }
                for event in &mut m.execution.events {
                    for ty in &mut event.args {
                        *ty = binary::qualify_type(ty, Some(path))?;
                    }
                }
                for group in &mut m.execution.struct_events {
                    group.owner = binary::qualify_type(&group.owner, Some(path))?;
                    for event in &mut group.events {
                        for ty in &mut event.args {
                            *ty = binary::qualify_type(ty, Some(path))?;
                        }
                    }
                }
                for state in &mut m.states {
                    state.initial = binary::qualify_literal(&state.initial, Some(path))?;
                }
                for import in &mut m.imports {
                    import.signature = binary::qualify_signature(&import.signature, Some(path))?;
                }
                for binding in &mut m.execution.foreign_bindings {
                    for callback in &mut binding.callbacks {
                        callback.signature =
                            binary::qualify_signature(&callback.signature, Some(path))?;
                    }
                }
                for f in &mut m.functions {
                    f.signature = binary::qualify_signature(&f.signature, Some(path))?;
                    for ty in &mut f.locals {
                        *ty = binary::qualify_type(ty, Some(path))?;
                    }
                    for op in &mut f.code {
                        match op {
                            Op::Const(v) if v.ty().contains_reference() => {
                                *v = binary::qualify_literal(v, Some(path))?
                            }
                            Op::Make(ty, _) | Op::Convert(ty) if ty.contains_reference() => {
                                *ty = binary::qualify_type(ty, Some(path))?
                            }
                            _ => {}
                        }
                    }
                }
            }
        }
        Ok(Self {
            modules,
            module_identities,
            #[cfg(feature = "runtime")]
            external,
            #[cfg(feature = "runtime")]
            imports,
            #[cfg(feature = "runtime")]
            functions,
            #[cfg(feature = "runtime")]
            component_imports,
            #[cfg(feature = "runtime")]
            event_sources,
            #[cfg(feature = "runtime")]
            event_handlers,
            registry: registry.cloned().unwrap_or_default(),
            #[cfg(feature = "runtime")]
            dynamic: None,
        })
    }
}
