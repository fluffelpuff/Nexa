//! Verified declarative UI templates. Host IDs never resolve to app-defined code.
pub use crate::limits::{
    MAX_BINDINGS, MAX_COMPONENTS, MAX_EVENTS, MAX_EVENT_ARGS, MAX_NODES, MAX_TEMPLATE_NODES,
};
use crate::*;
use std::collections::{BTreeMap, BTreeSet};
/// Property binding evaluated by a guest function.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Binding {
    /// Host property identifier.
    pub property: Id,
    /// Function computing the bound value.
    pub function: Id,
}
/// Declarative event route and optional argument expressions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listener {
    /// Host or component event identifier.
    pub event: Id,
    /// Guest handler function identifier.
    pub handler: Id,
    /// Optional functions computing explicit handler arguments.
    pub arguments: Option<Vec<Id>>,
    /// Conditional predicates and required truth values.
    pub guards: Vec<(Id, bool)>,
}
/// Template node category controlling rendering and component expansion.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NodeKind {
    Host,
    Custom,
    If(Id),
    Else,
    For { source: Id, key: Id },
    Outlet(Id),
}
/// Verified declarative node in a UI template.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Node {
    /// Component identifier associated with this node.
    pub component: Id,
    /// Whether rendered content is marked sensitive.
    pub sensitive: bool,
    /// Parent template index, or `None` for a root.
    pub parent: Option<u16>,
    /// Optional parent slot identifier.
    pub slot: Option<Id>,
    /// Property bindings evaluated during rendering.
    pub bindings: Vec<Binding>,
    /// Declared event routes.
    pub listeners: Vec<Listener>,
    /// Rendering category and associated metadata.
    pub kind: NodeKind,
}
/// Component property mapped to an internal state slot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PropDef {
    /// Component property identifier.
    pub id: Id,
    /// State slot receiving the property value.
    pub state: u16,
}
/// Function used to initialize a component state slot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Initializer {
    /// Target state slot index.
    pub state: u16,
    /// Initializer function identifier.
    pub function: Id,
}
// Hook slots have a fixed order in the NXBC binary: mount, unmount, suspend, resume, privacy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lifecycle {
    Mount,
    Unmount,
    Suspend,
    Resume,
    Privacy,
}
impl Lifecycle {
    /// Returns the fixed `usize` hook-array index for this lifecycle event. The order is
    /// part of the binary representation.
    pub fn index(self) -> usize {
        match self {
            Self::Mount => 0,
            Self::Unmount => 1,
            Self::Suspend => 2,
            Self::Resume => 3,
            Self::Privacy => 4,
        }
    }
}
pub type Hooks = [Option<Id>; 5];
pub use crate::limits::{MAX_TEMPLATE_TIMERS, MAX_TIMER_MS};
/// Declarative component or root timer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TimerDef {
    /// Function invoked when the timer fires.
    pub handler: Id,
    /// Timer interval in milliseconds.
    pub interval_ms: u32,
    /// Whether the timer is recurring.
    pub repeat: bool,
}
/// Event exposed by a custom component.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EventDef {
    /// Component event identifier.
    pub id: Id,
    /// Declared event name.
    pub name: String,
    /// Ordered argument types.
    pub args: Vec<Type>,
}
/// Component template, public members and lifecycle metadata.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ComponentDef {
    /// A component without a renderer template.
    pub virtual_component: bool,
    /// Module-scoped component identifier.
    pub id: Id,
    /// Declared component name.
    pub name: String,
    /// Whether the component is available to dependent modules.
    pub exported: bool,
    /// Exact component contract version, copied by importing modules.
    pub version: SymbolVersion,
    /// Selected for new source-level imports of exported components.
    pub default: bool,
    /// Optional library path and target component ID.
    pub external: Option<(String, Id)>,
    /// Property names in declaration order.
    pub prop_names: Vec<String>,
    /// Slot names in declaration order.
    pub slot_names: Vec<String>,
    /// Declared component events.
    pub events: Vec<EventDef>,
    /// Property-to-state mappings.
    pub props: Vec<PropDef>,
    /// Declared slot identifiers.
    pub slots: Vec<Id>,
    /// State initialization functions.
    pub initializers: Vec<Initializer>,
    /// Computed evaluation function identifiers.
    pub computed: Vec<Id>,
    /// Component template nodes.
    pub nodes: Vec<Node>,
    /// Lifecycle handlers in fixed wire order.
    pub hooks: Hooks,
    /// Declarative timers.
    pub timers: Vec<TimerDef>,
}
/// Stable public component key; version 1.0 retains the original member IDs.
#[doc(hidden)]
pub fn versioned_component_key(name: &str, version: SymbolVersion) -> String {
    if version == SymbolVersion::INITIAL {
        name.to_owned()
    } else {
        format!("{name}@{version}")
    }
}
/// Root UI template and its associated component declarations.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct View {
    /// A headless Main component, not a missing or invalid visual template.
    pub virtual_root: bool,
    /// Root template nodes.
    pub nodes: Vec<Node>,
    /// Root computed evaluation functions.
    pub computed: Vec<Id>,
    /// Available custom component definitions.
    pub components: Vec<ComponentDef>,
    /// Root lifecycle handlers in fixed wire order.
    pub hooks: Hooks,
    /// Root declarative timers.
    pub timers: Vec<TimerDef>,
    /// Declarations of the host components this module's templates use.
    pub host: Vec<contracts::Component>,
}
impl View {
    /// Looks up custom component identifier `id` (`Id`) in this view. Returns
    /// `Option<&ComponentDef>`; unknown identifiers return `None`.
    pub fn component(&self, id: Id) -> Option<&ComponentDef> {
        self.components.iter().find(|c| c.id == id)
    }

    /// Returns the root or component node slice for `owner` (`Option<Id>`). Returns
    /// `Result<&[Node]>`; an unknown component owner is rejected.
    #[cfg(feature = "runtime")]
    pub(crate) fn nodes(&self, owner: Option<Id>) -> Result<&[Node]> {
        match owner {
            None => Ok(&self.nodes),
            Some(id) => Ok(&self
                .component(id)
                .ok_or("unknown component template")?
                .nodes),
        }
    }
}
/// Incremental renderer operation emitted by the runtime.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Patch {
    Create {
        node: u16,
        component: Id,
        parent: Option<u16>,
        slot: Option<Id>,
        sensitive: bool,
    },
    Set {
        node: u16,
        property: Id,
        value: Value,
    },
    Listen {
        node: u16,
        event: Id,
    },
    Unlisten {
        node: u16,
        event: Id,
    },
    Remove {
        node: u16,
    },
    Move {
        node: u16,
        index: u16,
    },
    Clear,
}
/// Ordered renderer updates associated with a UI generation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Batch {
    /// Generation used to reject stale renderer events.
    pub generation: u64,
    /// Ordered changes to apply to the host renderer.
    pub patches: Vec<Patch>,
}
#[cfg(feature = "runtime")]
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum KeyPart {
    Node(u16),
    Int(i64),
    Byte(u8),
    Bool(bool),
    Text(std::sync::Arc<str>),
    Projection(Id),
    Window(u64),
}
#[cfg(feature = "runtime")]
pub(crate) type Path = Vec<KeyPart>;

#[cfg(feature = "runtime")]
pub(crate) fn path_bytes(path: &Path) -> usize {
    path.iter().fold(0usize, |n, part| {
        n.saturating_add(32).saturating_add(match part {
            KeyPart::Text(s) => s.len(),
            _ => 0,
        })
    })
}

#[cfg(feature = "runtime")]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct EventRoute {
    pub module: usize,
    pub handler: Id,
    pub scope: Option<Path>,
    pub arguments: Option<Vec<Id>>,
    pub context: Vec<Value>,
}
#[cfg(feature = "runtime")]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RouteKey {
    module: usize,
    handler: Id,
    scope: Option<Path>,
    arguments: Option<Vec<Id>>,
}
#[cfg(feature = "runtime")]
impl RouteKey {
    #[cfg(feature = "runtime")]
    pub(crate) fn account_memory(
        &self,
        account: &mut crate::vm::memory::MemoryAccount,
    ) -> Result<()> {
        account.add(128)?;
        account.scope(self.scope.as_ref())?;
        account.slots(self.arguments.as_ref().map_or(0, Vec::len), 16)
    }

    pub(crate) fn logical_size(&self) -> usize {
        128usize
            .saturating_add(self.scope.as_ref().map_or(0, path_bytes))
            .saturating_add(
                self.arguments
                    .as_ref()
                    .map_or(0, |a| a.len().saturating_mul(16)),
            )
    }
}
#[cfg(feature = "runtime")]
impl EventRoute {
    /// Creates the `RouteKey` identifying this event route by module, handler, scope and
    /// argument bindings. Runtime context values are deliberately excluded.
    pub(crate) fn key(&self) -> RouteKey {
        RouteKey {
            module: self.module,
            handler: self.handler,
            scope: self.scope.clone(),
            arguments: self.arguments.clone(),
        }
    }

    /// Compares this event route with `other` (`&Self`). Returns `bool` based on module,
    /// handler, scope and argument bindings, ignoring captured context values.
    pub(crate) fn same_binding(&self, other: &Self) -> bool {
        self.module == other.module
            && self.handler == other.handler
            && self.scope == other.scope
            && self.arguments == other.arguments
    }
}
#[cfg(feature = "runtime")]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Instance {
    pub module: usize,
    pub owner: Id,
    pub values: BTreeMap<u16, Value>,
    pub listeners: BTreeMap<Id, EventRoute>,
}
#[cfg(feature = "runtime")]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Rendered {
    pub path: Path,
    pub sensitive: bool,
    pub component: Id,
    pub parent: Option<u16>,
    pub slot: Option<Id>,
    pub values: Vec<(Id, Value)>,
    pub listeners: Vec<(Id, EventRoute)>,
}
#[cfg(feature = "runtime")]
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct EvalKey {
    pub module: usize,
    pub path: Path,
    pub function: Id,
}
#[cfg(feature = "runtime")]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum DependencyStep {
    Field(u16),
    Index(Value),
}
#[cfg(feature = "runtime")]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Dependency {
    pub state: u16,
    pub path: Vec<DependencyStep>,
    pub value: Value,
}
#[cfg(feature = "runtime")]
#[derive(Clone)]
pub(crate) struct Cached {
    pub args: Vec<Value>,
    pub inputs: Vec<Dependency>,
    pub value: Value,
}
#[cfg(feature = "runtime")]
#[derive(Default)]
pub(crate) struct Reactive {
    pub generation: u64,
    pub mounted: bool,
    pub nodes: Vec<Rendered>,
    pub ids: Vec<u16>,
    pub cache: BTreeMap<EvalKey, Cached>,
    pub patches: Vec<Patch>,
}

/// Resolves UI function `id` (`Id`) in module `m` (`&Module`). Returns `Result<&Function>`;
/// an unknown identifier is rejected.
fn function(m: &Module, id: Id) -> Result<&Function> {
    if m.execution.contains_member(id) {
        return Err("execution member cannot be a UI callback".into());
    }
    m.functions
        .iter()
        .find(|f| f.id == id)
        .ok_or("unknown UI function".into())
}

/// Each state slot belongs to exactly one custom component, or to the module.
/// The boolean distinguishes read-only props from mutable state.
///
/// Validates component descriptors in module `m` (`&Module`) and returns
/// `Result<BTreeMap<u16, (Id, bool)>>` mapping state slots to component owners and
/// read-only flags. Rejects invalid or duplicate declarations, invalid imported
/// descriptors, state slots, types and resource limits.
pub(crate) fn scopes(m: &Module) -> Result<BTreeMap<u16, (Id, bool)>> {
    let mut out = BTreeMap::new();
    let Some(v) = &m.ui else { return Ok(out) };
    let mut ids = BTreeSet::new();
    let mut names = BTreeSet::new();
    let mut exported_names = BTreeSet::new();
    let mut defaults = BTreeSet::new();
    let mut private_names = BTreeSet::new();
    if v.components.len() > MAX_COMPONENTS {
        return Err("component limit".into());
    }
    for c in &v.components {
        if !valid_name(&c.name)
            || c.name == "Main"
            || !ids.insert(c.id)
            || !names.insert((&c.name, c.version))
            || (c.default && (!c.exported || !defaults.insert(&c.name)))
            || (c.exported
                && (private_names.contains(&c.name)
                    || c.id
                        != Id::symbol("component", &versioned_component_key(&c.name, c.version))))
            || (!c.exported && (exported_names.contains(&c.name) || !private_names.insert(&c.name)))
            || c.props.len() > MAX_LOCALS
            || c.initializers.len() > MAX_LOCALS
            || c.slots.len() > MAX_LOCALS
            || (c.virtual_component && !c.slots.is_empty())
            || (c.external.is_none() && c.virtual_component != c.nodes.is_empty())
        {
            return Err("invalid component declaration".into());
        }
        if c.exported {
            exported_names.insert(&c.name);
        }
        if c.prop_names.len() != c.props.len() || c.slot_names.len() != c.slots.len() {
            return Err("component member name count".into());
        }
        let mut member_names = BTreeSet::new();
        for n in c.prop_names.iter().chain(&c.slot_names) {
            if !valid_name(n) || !member_names.insert(n) {
                return Err("invalid or duplicate component member name".into());
            }
        }
        if let Some((path, _)) = &c.external {
            if c.exported
                || !m.dependencies.contains(path)
                || !c.nodes.is_empty()
                || !c.initializers.is_empty()
                || !c.computed.is_empty()
                || !c.timers.is_empty()
                || c.hooks.iter().any(Option::is_some)
            {
                return Err("invalid imported component descriptor".into());
            }
        }
        let mut members = BTreeSet::new();
        for p in &c.props {
            if !members.insert(p.id)
                || m.states.get(p.state as usize).is_none()
                || out.insert(p.state, (c.id, true)).is_some()
            {
                return Err("invalid component prop slot".into());
            }
            if m.states[p.state as usize].initial.ty().contains_reference() {
                return Err(
                    "component execution reference contracts are not yet verifiable".into(),
                );
            }
        }
        for &s in &c.slots {
            if !members.insert(s) {
                return Err("duplicate component slot ID".into());
            }
        }
        if c.events.len() > MAX_LOCALS {
            return Err("component event count limit".into());
        }
        for event in &c.events {
            if !valid_name(&event.name)
                || !member_names.insert(&event.name)
                || !members.insert(event.id)
                || event.args.len() > MAX_EVENT_ARGS
            {
                return Err("invalid component event".into());
            }
            for t in &event.args {
                t.validate()?;
                if t.contains_reference() {
                    return Err(
                        "component execution reference contracts are not yet verifiable".into(),
                    );
                }
            }
        }
        for p in &c.initializers {
            if m.states.get(p.state as usize).is_none()
                || out.insert(p.state, (c.id, false)).is_some()
            {
                return Err("invalid component state slot".into());
            }
        }
    }
    Ok(out)
}

// Permit only the exact, state-free slice helper bodies emitted by the compiler.
// A name or ID alone is not evidence of purity in untrusted NXBC. The ordinary
// verifier checks types and control flow; the interpreter charges every helper
// instruction and its live frame/values to the existing shared execution budget.
fn reactive_slice_helper(f: &Function) -> bool {
    use Op::*;
    if f.exported || f.asynchronous || f.owner.is_some() {
        return false;
    }
    match f.signature.args.as_slice() {
        [source, Type::Int] => {
            let Ok(element) = source.element() else {
                return false;
            };
            f.signature.result.as_ref() == Some(&Type::Slice(std::sync::Arc::new(element)))
                && f.locals == f.signature.args
                && f.code.as_slice()
                    == [LoadLocal(0), LoadLocal(1), LoadLocal(0), Len, Slice, Return]
        }
        [dest @ Type::Slice(_), source] if dest == source => {
            f.signature.result.as_ref() == Some(dest)
                && f.locals.as_slice() == [dest.clone(), source.clone(), Type::Int]
                && f.code.as_slice()
                    == [
                        Const(Value::Int(0)),
                        StoreLocal(2),
                        LoopEnter,
                        LoadLocal(2),
                        LoadLocal(1),
                        Len,
                        Lt(Type::Int),
                        JumpFalse(19),
                        LoadLocal(0),
                        LoadLocal(1),
                        LoadLocal(2),
                        Index,
                        Append,
                        StoreLocal(0),
                        LoadLocal(2),
                        Const(Value::Int(1)),
                        Add(Type::Int),
                        StoreLocal(2),
                        LoopBack(2),
                        LoadLocal(0),
                        Return,
                    ]
        }
        _ => false,
    }
}

/// Collects state slots read by reactive binding `id` (`Id`) in module `m` (`&Module`).
/// Returns `Result<BTreeSet<u16>>`; rejects unknown functions, invalid signatures and
/// instructions outside the allowed reactive subset.
pub(crate) fn dependencies(m: &Module, id: Id) -> Result<BTreeSet<u16>> {
    let f = function(m, id)?;
    if f.exported || f.asynchronous || f.signature.result.is_none() || f.locals != f.signature.args
    {
        return Err("invalid binding signature".into());
    }
    let mut result = BTreeSet::new();
    // Allow only the supported reactive instructions; state loads also establish
    // dependencies.
    for op in &f.code {
        match op {
            Op::LoadState(i) => {
                result.insert(*i);
            }
            Op::Convert(_)
            | Op::RangeKey
            | Op::RangeValue
            | Op::LoadLocal(_)
            | Op::Const(_)
            | Op::Add(_)
            | Op::Sub(_)
            | Op::Mul(_)
            | Op::Div(_)
            | Op::Rem(_)
            | Op::Neg(_)
            | Op::Eq(_)
            | Op::Lt(_)
            | Op::Le(_)
            | Op::Not
            | Op::And
            | Op::Or
            | Op::Jump(_)
            | Op::JumpFalse(_)
            | Op::JumpFalseBlock(..)
            | Op::ToText
            | Op::Concat
            | Op::Return
            | Op::Make(..)
            | Op::Field(_)
            | Op::SetField(_)
            | Op::Index
            | Op::Len
            | Op::Append
            | Op::SetIndex
            | Op::RemoveKey
            | Op::IsSome
            | Op::UnwrapOr
            | Op::Unwrap
            | Op::Slice
            | Op::ErrorNew
            | Op::ErrorMessage => {}
            Op::Call(id) if function(m, *id).is_ok_and(reactive_slice_helper) => {}
            Op::CallImport(id)
                if m.imports.iter().any(|i| {
                    i.id == *id
                        && crate::stdlib::reserved_path(&i.alias)
                        && crate::stdlib::resolve_import(i).is_ok()
                        && crate::stdlib::reactive_safe(i.target)
                }) => {}
            _ => {
                return Err("side effect or unsupported instruction in reactive expression".into())
            }
        }
    }
    Ok(result)
}

/// Checks binding `id` (`Id`) in module `m` (`&Module`) against `owner` (`Option<Id>`),
/// expected argument types `args` (`&[Type]`) and optional result type `result`
/// (`Option<&Type>`). Returns `Result<Type>`; rejects invalid reactive functions, scope or
/// signature mismatches and missing results.
fn bind(
    m: &Module,
    id: Id,
    owner: Option<Id>,
    args: &[Type],
    result: Option<&Type>,
) -> Result<Type> {
    dependencies(m, id)?;
    let f = function(m, id)?;
    if f.owner != owner || f.signature.args.as_slice() != args {
        return Err("binding scope or arguments mismatch".into());
    }
    let t = f.signature.result.clone().ok_or("void binding")?;
    if result.is_some_and(|x| x != &t) {
        return Err("binding result mismatch".into());
    }
    Ok(t)
}

/// Validates listener `l` (`&Listener`) in module `m` (`&Module`) for component `owner`
/// (`Option<Id>`), binding context `context` (`&[Type]`) and optional event payload
/// `payload` (`Option<&[Type]>`). Returns `Result<()>`; rejects invalid guards, handlers,
/// argument bindings and payload signatures.
fn verify_listener(
    m: &Module,
    l: &Listener,
    owner: Option<Id>,
    context: &[Type],
    payload: Option<&[Type]>,
) -> Result<()> {
    if l.guards.len() > FORMAT_COUNT {
        return Err("event guard depth limit".into());
    }
    let mut seen = BTreeSet::new();
    for (id, _) in &l.guards {
        if !seen.insert(*id) {
            return Err("duplicate event guard".into());
        }
        bind(m, *id, owner, context, Some(&Type::Bool))?;
    }
    let f = function(m, l.handler)?;
    if f.signature.result.is_some() || (f.owner.is_some() && f.owner != owner) {
        return Err("invalid event handler scope/signature".into());
    }
    if let Some(ids) = &l.arguments {
        if ids.len() != f.signature.args.len() || ids.len() > MAX_EVENT_ARGS {
            return Err("event argument count mismatch".into());
        }
        for (id, ty) in ids.iter().zip(&f.signature.args) {
            bind(m, *id, owner, context, Some(ty))?;
        }
    } else if payload.is_some_and(|p| p != f.signature.args.as_slice()) {
        return Err("UI event signature mismatch".into());
    }
    Ok(())
}

/// Checks `listeners` (`&[Listener]`) for overlapping declarations of the same event.
/// Returns `Result<()>`; rejects pairs that lack a shared guard with opposite expected
/// values.
fn exclusive_listeners(listeners: &[Listener]) -> Result<()> {
    for (i, l) in listeners.iter().enumerate() {
        for other in &listeners[..i] {
            if other.event == l.event
                && !l
                    .guards
                    .iter()
                    .any(|(id, yes)| other.guards.contains(&(*id, !*yes)))
            {
                return Err("overlapping event declarations".into());
            }
        }
    }
    Ok(())
}

/// Walks the parent chain of `nodes` (`&[Node]`) from `parent` (`Option<u16>`) to the
/// nearest host or custom node, skipping transparent control nodes. Returns
/// `Result<Option<&Node>>`; invalid parent indices or nondecreasing links are rejected.
fn destination(nodes: &[Node], mut parent: Option<u16>) -> Result<Option<&Node>> {
    while let Some(i) = parent {
        let n = nodes.get(i as usize).ok_or("invalid UI parent")?;
        if matches!(&n.kind, NodeKind::Host | NodeKind::Custom) {
            return Ok(Some(n));
        }
        if n.parent.is_some_and(|p| p >= i) {
            return Err("invalid UI parent".into());
        }
        parent = n.parent;
    }
    Ok(None)
}

/// Validates template `nodes` (`&[Node]`) and `computed` bindings (`&[Id]`) for `owner`
/// (`Option<Id>`) within `view` (`&View`) and module `m` (`&Module`). Returns `Result<()>`;
/// rejects invalid tree structure, slots, bindings, events, control nodes and resource
/// limits.
fn verify_template(
    m: &Module,
    view: &View,
    nodes: &[Node],
    computed: &[Id],
    owner: Option<Id>,
) -> Result<()> {
    let virtual_template = match owner {
        None => view.virtual_root,
        Some(id) => {
            view.component(id)
                .ok_or("unknown component template")?
                .virtual_component
        }
    };
    if virtual_template != nodes.is_empty() || computed.len() > m.functions.len() {
        return Err("invalid template shape".into());
    }
    let mut seen = BTreeSet::new();
    for &id in computed {
        if !seen.insert(id) {
            return Err("duplicate computed".into());
        }
        bind(m, id, owner, &[], None)?;
    }
    let mut scopes = Vec::<Vec<Type>>::new();
    let mut else_parents = BTreeSet::new();
    let mut outlets = BTreeSet::new();
    for (index, n) in nodes.iter().enumerate() {
        // Require parents to precede children so scope and depth can be checked in one
        // pass.
        let args = match (n.parent, n.slot) {
            (None, None) if index == 0 && matches!(&n.kind, NodeKind::Host | NodeKind::Custom) => {
                vec![]
            }
            (Some(p), Some(_)) if (p as usize) < index => scopes[p as usize].clone(),
            _ => return Err("invalid UI parent or slot".into()),
        };
        let mut child_args = args.clone();
        if let Some(p) = n.parent {
            if matches!(
                &nodes[p as usize].kind,
                NodeKind::If(_) | NodeKind::Else | NodeKind::For { .. }
            ) && n.slot != nodes[p as usize].slot
            {
                return Err("transparent control cannot change destination slot".into());
            }
            if else_parents.contains(&p) {
                return Err("else must be final child".into());
            }
            if matches!(&nodes[p as usize].kind, NodeKind::Outlet(_)) {
                return Err("outlet has children".into());
            }
        }
        if let Some(parent) = destination(nodes, n.parent)? {
            if matches!(&parent.kind, NodeKind::Custom) {
                let c = view
                    .component(parent.component)
                    .ok_or("unknown parent component")?;
                if !n.slot.is_some_and(|id| c.slots.contains(&id)) {
                    return Err("unknown custom slot".into());
                }
            }
        }
        if n.bindings.len() > MAX_BINDINGS || n.listeners.len() > MAX_EVENTS {
            return Err("UI member limit".into());
        }
        match &n.kind {
            NodeKind::Host => {
                let mut properties = BTreeSet::new();
                exclusive_listeners(&n.listeners)?;
                for b in &n.bindings {
                    if !properties.insert(b.property)
                        || !bind(m, b.function, owner, &args, None)?.scalar()
                    {
                        return Err("invalid host property".into());
                    }
                }
                for e in &n.listeners {
                    verify_listener(m, e, owner, &args, None)?;
                }
            }
            NodeKind::Custom => {
                let c = view
                    .component(n.component)
                    .ok_or("unknown custom component")?;
                if c.virtual_component && n.parent.is_none() {
                    return Err("virtual component cannot be the root of a visual template".into());
                }
                if n.bindings.len() != c.props.len() {
                    return Err("invalid custom component members".into());
                }
                let mut properties = BTreeSet::new();
                for b in &n.bindings {
                    if !properties.insert(b.property) {
                        return Err("duplicate custom prop".into());
                    }
                    let p = c
                        .props
                        .iter()
                        .find(|p| p.id == b.property)
                        .ok_or("unknown custom prop")?;
                    bind(
                        m,
                        b.function,
                        owner,
                        &args,
                        Some(&m.states[p.state as usize].initial.ty()),
                    )?;
                }
                exclusive_listeners(&n.listeners)?;
                for l in &n.listeners {
                    let e = c
                        .events
                        .iter()
                        .find(|e| e.id == l.event)
                        .ok_or("unknown component event")?;
                    verify_listener(m, l, owner, &args, Some(&e.args))?;
                }
            }
            kind => {
                if !n.bindings.is_empty() || !n.listeners.is_empty() {
                    return Err("control node has host members".into());
                }
                match kind {
                    NodeKind::If(id) => {
                        bind(m, *id, owner, &args, Some(&Type::Bool))?;
                    }
                    NodeKind::Else => {
                        let p = n.parent.ok_or("else root")?;
                        if !matches!(&nodes[p as usize].kind, NodeKind::If(_))
                            || !else_parents.insert(p)
                            || n.slot != nodes[p as usize].slot
                        {
                            return Err("invalid else placement".into());
                        }
                    }
                    NodeKind::For { source, key } => {
                        let t = bind(m, *source, owner, &args, None)?.element()?;
                        child_args.push(t);
                        if child_args.len() > MAX_LOCALS
                            || !bind(m, *key, owner, &child_args, None)?.key()
                        {
                            return Err("invalid range binding".into());
                        }
                    }
                    NodeKind::Outlet(id) => {
                        let c = owner
                            .and_then(|id| view.component(id))
                            .ok_or("outlet outside component")?;
                        if !c.slots.contains(id) || !outlets.insert(*id) {
                            return Err("invalid or duplicate slot outlet".into());
                        }
                    }
                    _ => unreachable!(),
                }
            }
        }
        scopes.push(child_args);
    }
    Ok(())
}

/// Validates declared `timers` (`&[TimerDef]`) for `owner` (`Option<Id>`) in module `m`
/// (`&Module`). Records callback identifiers in `all` (`&mut BTreeSet<Id>`). Returns
/// `Result<()>`; rejects excessive timers, invalid intervals, handler signatures or
/// duplicate callbacks. May extend the set before failure.
fn verify_timers(
    m: &Module,
    timers: &[TimerDef],
    owner: Option<Id>,
    all: &mut BTreeSet<Id>,
) -> Result<()> {
    if timers.len() > m.functions.len().min(MAX_TEMPLATE_TIMERS) {
        return Err("template timer limit".into());
    }
    for timer in timers {
        let f = function(m, timer.handler)?;
        if timer.interval_ms == 0
            || f.owner != owner
            || f.exported
            || !f.asynchronous
            || !f.signature.args.is_empty()
            || f.signature.result.is_some()
            || !all.insert(f.id)
        {
            return Err("invalid timer declaration".into());
        }
    }
    Ok(())
}

/// Checks lifecycle `hooks` (`&Hooks`) for `owner` (`Option<Id>`) in module `m` (`&Module`)
/// and records unique callbacks in `all` (`&mut BTreeSet<Id>`). Returns `Result<()>`;
/// rejects invalid signatures, duplicate callbacks, disallowed transitive calls and writes
/// outside the component scope. May extend the set before failure.
fn verify_hooks(
    m: &Module,
    hooks: &Hooks,
    owner: Option<Id>,
    all: &mut BTreeSet<Id>,
) -> Result<()> {
    let state_scopes = scopes(m)?;
    for id in hooks.iter().flatten() {
        let f = function(m, *id)?;
        if f.owner != owner
            || f.exported
            || f.asynchronous
            || !f.signature.args.is_empty()
            || f.signature.result.is_some()
            || !all.insert(*id)
        {
            return Err("invalid lifecycle hook".into());
        }
        // Traverse local calls as well as the hook body to enforce lifecycle
        // restrictions transitively.
        let mut todo = vec![*id];
        let mut visited = BTreeSet::new();
        while let Some(id) = todo.pop() {
            if !visited.insert(id) {
                continue;
            }
            let f = function(m, id)?;
            for op in &f.code {
                match op {
                    op if crate::execution::uses_opcode(op) => {
                        return Err("execution instruction in lifecycle hook".into())
                    }
                    Op::CallNSI(..)
                    | Op::AwaitNSI(..)
                    | Op::SubscribeHost(..)
                    | Op::UnsubscribeHost
                    | Op::SubscribeNSI(..)
                    | Op::UnsubscribeNSI
                    | Op::Feature(..)
                    | Op::RestrictOpcode(..)
                    | Op::Info(..) => return Err("system instruction in lifecycle hook".into()),
                    Op::Call(target) | Op::DeferCall(target) => todo.push(*target),
                    Op::CallImport(id)
                        if m.imports.iter().any(|i| {
                            i.id == *id
                                && crate::stdlib::reserved_path(&i.alias)
                                && crate::stdlib::resolve_import(i).is_ok()
                                && crate::fs_contract::FsOp::from_id(i.target).is_none()
                        }) => {}
                    Op::ScheduleTimer(_)
                    | Op::CancelTimer(_)
                    | Op::CancelTask(_)
                    | Op::Emit(_)
                    | Op::CallHost(_)
                    | Op::CallImport(_)
                    | Op::AwaitImport(_)
                    | Op::DeferImport(_)
                    | Op::AwaitCall(_)
                    | Op::AwaitHost(_) => {
                        return Err("lifecycle hooks cannot suspend or call external code".into())
                    }
                    Op::StoreState(i) if owner.is_some() => {
                        if state_scopes.get(i).map(|(id, _)| *id) != owner {
                            return Err("component lifecycle may only write its own state".into());
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    Ok(())
}

/// Validates UI-related declarations and bytecode in module `m` (`&Module`). Returns
/// `Result<()>`; rejects invalid state ownership, cross-component calls, callback use,
/// templates, resource limits and recursive custom components.
pub fn verify(m: &Module) -> Result<()> {
    let state_scopes = scopes(m)?;
    if state_scopes
        .keys()
        .any(|i| m.states[*i as usize].storage != Storage::State)
    {
        return Err("component state cannot be store or persist".into());
    }
    for f in &m.functions {
        if f.owner.is_some_and(|id| {
            f.exported
                || m.ui
                    .as_ref()
                    .and_then(|v| v.component(id))
                    .is_none_or(|c| c.external.is_some())
        }) {
            return Err("invalid component function owner".into());
        }
        for op in &f.code {
            match op {
                Op::LoadState(i) | Op::StoreState(i) => {
                    if let Some((id, readonly)) = state_scopes.get(i) {
                        if f.owner != Some(*id) || (*readonly && matches!(op, Op::StoreState(_))) {
                            return Err("invalid component state access".into());
                        }
                    }
                }
                Op::Call(id) | Op::AwaitCall(id) | Op::DeferCall(id) => {
                    // Ordinary bytecode calls use the execution-scope check in
                    // execution::verify, not the UI callback resolver.
                    let t = m
                        .functions
                        .iter()
                        .find(|target| target.id == *id)
                        .ok_or("unknown UI function")?;
                    if t.owner.is_some() && t.owner != f.owner {
                        return Err("cross-component function call".into());
                    }
                }
                _ => {}
            }
        }
    }
    let Some(view) = &m.ui else { return Ok(()) };
    if m.library
        && (view.virtual_root
            || !view.nodes.is_empty()
            || !view.computed.is_empty()
            || !view.timers.is_empty()
            || view.hooks.iter().any(Option::is_some))
    {
        return Err("library cannot have a root view".into());
    }
    for nodes in std::iter::once(&view.nodes).chain(view.components.iter().map(|c| &c.nodes)) {
        if nodes.len() > MAX_TEMPLATE_NODES {
            return Err("template node format limit".into());
        }
        for n in nodes {
            if n.bindings.len() > MAX_BINDINGS || n.listeners.len() > MAX_EVENTS {
                return Err("UI member limit".into());
            }
            for l in &n.listeners {
                if l.guards.len() > FORMAT_COUNT
                    || l.arguments
                        .as_ref()
                        .is_some_and(|a| a.len() > MAX_EVENT_ARGS)
                {
                    return Err("UI listener format limit".into());
                }
            }
        }
    }
    let mut hook_ids = BTreeSet::new();
    verify_hooks(m, &view.hooks, None, &mut hook_ids)?;
    verify_timers(m, &view.timers, None, &mut hook_ids)?;
    for c in &view.components {
        verify_hooks(m, &c.hooks, Some(c.id), &mut hook_ids)?;
        verify_timers(m, &c.timers, Some(c.id), &mut hook_ids)?;
    }
    for f in &m.functions {
        if f.code.iter().any(|op| matches!(op, Op::Call(id) | Op::AwaitCall(id) | Op::DeferCall(id) | Op::ScheduleTimer(id) | Op::CancelTimer(id) | Op::CancelTask(id) | Op::FunctionRef(id) | Op::SubscribeHost(_, id) | Op::SubscribeNSI(_, id) if hook_ids.contains(id))) {
            return Err("lifecycle/timer callback cannot be called directly".into());
        }
        for op in &f.code {
            if let Op::Feature(id, operands) = op {
                if *id == crate::features::STRUCT_INSTANCE_SUBSCRIBE {
                    let (_, _, handler) = crate::features::instance_operands(*id, operands)?;
                    if handler.is_some_and(|id| hook_ids.contains(&id)) {
                        return Err(
                            "lifecycle/timer callback cannot be an instance event handler".into(),
                        );
                    }
                }
            }
        }
    }
    for nodes in std::iter::once(&view.nodes).chain(view.components.iter().map(|c| &c.nodes)) {
        if nodes
            .iter()
            .flat_map(|n| &n.listeners)
            .any(|l| hook_ids.contains(&l.handler))
        {
            return Err("lifecycle/timer callback cannot be an event handler".into());
        }
    }
    if !m.library {
        verify_template(m, view, &view.nodes, &view.computed, None)?;
    }
    for c in &view.components {
        if c.external.is_some() {
            continue;
        }
        for i in &c.initializers {
            let t = m.states[i.state as usize].initial.ty();
            bind(m, i.function, Some(c.id), &[], Some(&t))?;
        }
        verify_template(m, view, &c.nodes, &c.computed, Some(c.id))?;
    }

    // Iterative depth-first walk: active paths detect cycles, completed components
    // may be shared by independent branches.
    let mut done = BTreeSet::new();
    let mut active = BTreeSet::new();
    for component in &view.components {
        if done.contains(&component.id) {
            continue;
        }
        active.insert(component.id);
        let mut stack = vec![(component.id, 0usize)];
        while let Some((id, next)) = stack.last_mut() {
            let current = view.component(*id).ok_or("unknown component")?;
            while *next < current.nodes.len()
                && !matches!(&current.nodes[*next].kind, NodeKind::Custom)
            {
                *next += 1;
            }
            if let Some(node) = current.nodes.get(*next) {
                *next += 1;
                let child = node.component;
                if done.contains(&child) {
                    continue;
                }
                if !active.insert(child) {
                    return Err("recursive component templates".into());
                }
                stack.push((child, 0));
            } else {
                let (finished, _) = stack.pop().ok_or("component traversal stack")?;
                active.remove(&finished);
                done.insert(finished);
            }
        }
    }
    Ok(())
}

/// The trusted host registry is the sole authority on actual renderer components.
///
/// Checks module `m` (`&Module`) against trusted host registry `r`
/// (`&contracts::Registry`). Returns `Result<()>`; rejects host/custom ID collisions,
/// missing registered components, slots, properties or events, and incompatible property or
/// event signatures.
pub fn verify_registry(m: &Module, r: &contracts::Registry) -> Result<()> {
    let Some(v) = &m.ui else { return Ok(()) };
    for c in &v.components {
        if r.component(c.id).is_some() {
            return Err("host/custom component ID collision".into());
        }
    }
    for nodes in
        std::iter::once(v.nodes.as_slice()).chain(v.components.iter().map(|c| c.nodes.as_slice()))
    {
        for n in nodes {
            if let Some(p) = destination(nodes, n.parent)? {
                if matches!(&p.kind, NodeKind::Host) {
                    r.check_slot(p.component, n.slot.ok_or("missing slot")?)?;
                }
            }
            if !matches!(&n.kind, NodeKind::Host) {
                continue;
            }
            let c = r
                .component(n.component)
                .ok_or("unregistered UI component")?;
            for b in &n.bindings {
                let p = c
                    .properties
                    .iter()
                    .find(|p| p.id == b.property)
                    .ok_or("unregistered UI property")?;
                if function(m, b.function)?.signature.result.as_ref() != Some(&p.ty) {
                    return Err("UI property type mismatch".into());
                }
            }
            for e in &n.listeners {
                let event = c
                    .events
                    .iter()
                    .find(|p| p.id == e.event)
                    .ok_or("unregistered UI event")?;
                if e.arguments.is_none() && function(m, e.handler)?.signature.args != event.args {
                    return Err("UI event signature mismatch".into());
                }
            }
        }
    }
    Ok(())
}

/// Encodes UI patch batch `batch` (`&Batch`) as wire bytes (`Vec<u8>`), including the
/// generation, patch count and operation payloads in protocol order. Expects a bounded
/// batch; the count is cast to `u16` without a local bounds check.
pub fn encode_batch(batch: &Batch) -> Vec<u8> {
    // Preserve the protocol field order and little-endian numeric encoding.
    let mut out = batch.generation.to_le_bytes().to_vec();
    out.extend((batch.patches.len() as u16).to_le_bytes());
    for p in &batch.patches {
        match p {
            Patch::Clear => out.push(0),
            Patch::Create {
                node,
                component,
                parent,
                slot,
                sensitive,
            } => {
                out.push(1);
                out.extend(node.to_le_bytes());
                out.extend(component.bytes());
                out.extend(parent.unwrap_or(u16::MAX).to_le_bytes());
                if let Some(s) = slot {
                    out.extend(s.bytes());
                } else {
                    out.extend([0; 16]);
                }
                out.push(*sensitive as u8);
            }
            Patch::Set {
                node,
                property,
                value,
            } => {
                out.push(2);
                out.extend(node.to_le_bytes());
                out.extend(property.bytes());
                put_value(&mut out, value);
            }
            Patch::Listen { node, event } => {
                out.push(3);
                out.extend(node.to_le_bytes());
                out.extend(event.bytes());
            }
            Patch::Unlisten { node, event } => {
                out.push(6);
                out.extend(node.to_le_bytes());
                out.extend(event.bytes());
            }
            Patch::Remove { node } => {
                out.push(4);
                out.extend(node.to_le_bytes());
            }
            Patch::Move { node, index } => {
                out.push(5);
                out.extend(node.to_le_bytes());
                out.extend(index.to_le_bytes());
            }
        }
    }
    out
}

/// Appends the binary representation of guest value `v` (`&Value`) to `out` (`&mut
/// Vec<u8>`). Returns `()`; delegates value encoding to the binary module.
#[doc(hidden)]
pub fn put_value(out: &mut Vec<u8>, v: &Value) {
    binary::append_value(out, v);
}

/// Resolves component `name` (`&str`) in registry `r` (`&contracts::Registry`). Returns
/// `Result<&contracts::Component>` borrowing the registry; unknown names are rejected.
#[doc(hidden)]
pub fn named_component<'a>(
    r: &'a contracts::Registry,
    name: &str,
) -> Result<&'a contracts::Component> {
    r.components()
        .find(|c| c.name == name)
        .ok_or_else(|| format!("unknown component {name}"))
}
