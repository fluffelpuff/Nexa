//! Trusted host registry; no platform-specific implementations or browser access.
use crate::*;
use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU128;
/// Nonzero 128-bit identifier shared by wire-level symbols and contract members.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct Id(NonZeroU128);
impl Id {
    /// Creates a nonzero identifier from `v` (`u128`). Returns `Result<Id>`; zero is
    /// rejected.
    pub fn new(v: u128) -> Result<Self> {
        NonZeroU128::new(v)
            .map(Self)
            .ok_or_else(|| "zero ID".into())
    }

    /// Returns the underlying nonzero identifier as a `u128`.
    pub fn get(self) -> u128 {
        self.0.get()
    }

    /// Parses `s` (`&str`) as an unsigned decimal identifier. Returns `Result<Id>`;
    /// empty input, nondigits, overflow, and zero are rejected.
    pub fn parse(s: &str) -> Result<Self> {
        if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
            return Err("expected unsigned decimal ID".into());
        }
        Self::new(s.parse().map_err(|_| "ID overflow")?)
    }

    /// Returns the identifier as a little-endian `[u8; 16]` for wire encoding.
    pub fn bytes(self) -> [u8; 16] {
        self.get().to_le_bytes()
    }
    // Module-scoped symbolic IDs, not cryptographic identities or capabilities.
    /// Derives a deterministic `Id` from `domain` and `name` (both `&str`). The zero
    /// hash is mapped to the minimum nonzero ID. This is not a cryptographic
    /// capability.
    pub fn symbol(domain: &str, name: &str) -> Self {
        let mut h = 0x6c62272e07bb014262b821756295c58du128;
        for b in domain.bytes().chain([0]).chain(name.bytes()) {
            h ^= b as u128;
            h = h.wrapping_mul(0x0000000001000000000000000000013b);
        }
        Self(NonZeroU128::new(h).unwrap_or(NonZeroU128::MIN))
    }
}
impl std::fmt::Display for Id {
    /// Writes the identifier in decimal to `f` (`&mut std::fmt::Formatter<'_>`).
    /// Returns `std::fmt::Result`, propagating formatter failures.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.get())
    }
}
/// Declaration of a host callable; registration describes its interface, not permission to invoke it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostFunction {
    /// Stable host function identifier.
    pub id: Id,
    /// Import namespace of the host function.
    pub alias: String,
    /// Callable name within the namespace.
    pub name: String,
    /// Required argument and result types.
    pub signature: Signature,
}
/// Versioned NSI symbol name scoped to a manufacturer and namespace.
/// The identity is symbolic; no public numeric function ID is assigned.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct NsiSymbol {
    pub manufacturer: Id,
    pub namespace: Id,
    pub name: String,
    pub version: SymbolVersion,
}
/// Exact NSI callable contract. Signature and execution mode are part of its identity.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NsiFunction {
    pub symbol: NsiSymbol,
    pub signature: Signature,
    pub asynchronous: bool,
}
/// Exact NSI event contract with an ordered payload signature.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NsiEvent {
    pub symbol: NsiSymbol,
    pub args: Vec<Type>,
}
/// System event emitted by an existing host, independent of UI components.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostEvent {
    pub id: Id,
    pub alias: String,
    pub name: String,
    pub args: Vec<Type>,
}
/// Launch-policy identity. The root is a distinct principal, never a library
/// path supplied by bytecode. Library identities are verified by the linker.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ModuleIdentity {
    Application,
    Library(String),
}
impl ModuleIdentity {
    fn validate(&self) -> Result<()> {
        match self {
            Self::Application => Ok(()),
            Self::Library(path) if valid_import_path(path) && !stdlib::reserved_path(path) => {
                Ok(())
            }
            Self::Library(_) => Err("invalid system grant module identity".into()),
        }
    }

    fn parse(value: &str) -> Result<Self> {
        let identity = if value == "@app" {
            Self::Application
        } else {
            Self::Library(value.to_owned())
        };
        identity.validate()?;
        Ok(identity)
    }
}

/// System capabilities are exact contracts, not symbolic aliases or public
/// numeric NSI function IDs. No implicit grant follows a version or overload.
#[derive(Clone, Debug, PartialEq, Eq)]
enum SystemGrant {
    NsiFunction(NsiFunction),
    NsiEvent(NsiEvent),
    HostEvent(Id),
}

/// Typed property exposed by a host component.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Property {
    /// Stable property identifier.
    pub id: Id,
    /// Property name within its component.
    pub name: String,
    /// Required property value type.
    pub ty: Type,
}
/// Host component event declaration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Event {
    /// Stable event identifier.
    pub id: Id,
    /// Event name within its component.
    pub name: String,
    /// Ordered event payload types.
    pub args: Vec<Type>,
}
/// Named insertion point for child content.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Slot {
    /// Stable slot identifier.
    pub id: Id,
    /// Slot name within its component.
    pub name: String,
}
/// Host component contract containing its supported members.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Component {
    /// Stable component identifier.
    pub id: Id,
    /// Component name used by source resolution.
    pub name: String,
    /// Accepted typed properties.
    pub properties: Vec<Property>,
    /// Supported events and payload signatures.
    pub events: Vec<Event>,
    /// Supported child-content insertion points.
    pub slots: Vec<Slot>,
}
/// Trusted contract definitions, unique identifier index and explicit library host grants.
#[derive(Clone, Debug, Default)]
pub struct Registry {
    /// Registered host functions indexed by ID.
    functions: BTreeMap<Id, HostFunction>,
    /// Registered host components indexed by ID.
    components: BTreeMap<Id, Component>,
    /// Shared uniqueness index for registered identifiers.
    ids: BTreeSet<Id>,
    /// Explicit pairs of library path and permitted host function.
    library_grants: BTreeSet<(String, Id)>,
    nsi_functions: BTreeMap<NsiSymbol, Vec<NsiFunction>>,
    nsi_events: BTreeMap<NsiSymbol, Vec<NsiEvent>>,
    host_events: BTreeMap<Id, HostEvent>,
    system_grants: BTreeMap<ModuleIdentity, Vec<SystemGrant>>,
}
impl Registry {
    /// Returns a registry containing the receiver's grants and both sets of definitions.
    /// `definitions` supplies declarations only, never grants.
    /// Rejects conflicting definitions; neither input is modified.
    pub fn with_definitions(&self, definitions: &Registry) -> Result<Self> {
        let mut merged = self.clone();
        for f in definitions.functions() {
            merged.merge_function(f.clone())?;
        }
        for c in definitions.components() {
            merged.merge_component(c.clone())?;
        }
        for f in definitions.nsi_functions() {
            if merged.nsi_function(f).is_none() {
                merged.register_nsi_function(f.clone())?;
            }
        }
        for e in definitions.nsi_events() {
            if merged.nsi_event(e).is_none() {
                merged.register_nsi_event(e.clone())?;
            }
        }
        for e in definitions.host_events() {
            if merged.host_event(e.id) != Some(e) {
                merged.register_host_event(e.clone())?;
            }
        }
        Ok(merged)
    }

    /// Adds `f` (`HostFunction`) or accepts an identical existing definition.
    /// Returns an error on conflicts; only a new valid definition changes the registry.
    /// Registers `f` unless the identical function is already registered.
    pub fn merge_function(&mut self, f: HostFunction) -> Result<()> {
        if self.function(f.id) == Some(&f) {
            return Ok(());
        }
        self.register_function(f)
    }

    /// Adds `c` (`Component`) or accepts an identical existing definition.
    /// Returns an error on conflicts; only a new valid definition changes the registry.
    /// Registers `c` unless the identical component is already registered.
    pub fn merge_component(&mut self, c: Component) -> Result<()> {
        if self.component(c.id) == Some(&c) {
            return Ok(());
        }
        self.register_component(c)
    }

    /// Registers `e` unless the identical host event is already registered.
    pub fn merge_host_event(&mut self, e: HostEvent) -> Result<()> {
        if self.host_event(e.id) == Some(&e) {
            return Ok(());
        }
        self.register_host_event(e)
    }

    /// Registers `f` (`HostFunction`) after validating its signature, names and IDs.
    /// Returns `Result<()>`; invalid, reserved, or duplicate entries are rejected before
    /// registration. On success, updates the shared ID set and function registry.
    pub fn register_function(&mut self, f: HostFunction) -> Result<()> {
        self.register_function_with_limit(f, None)
    }

    // Module metadata uses the wire count; trusted registration is not a wire vector.
    pub(crate) fn register_module_function(&mut self, f: HostFunction) -> Result<()> {
        self.register_function_with_limit(f, Some(FORMAT_COUNT))
    }

    fn register_function_with_limit(
        &mut self,
        f: HostFunction,
        limit: Option<usize>,
    ) -> Result<()> {
        if f.signature
            .args
            .iter()
            .chain(f.signature.result.iter())
            .any(|t| t.validate().is_err() || !host_type(t))
            || !valid_import_path(&f.alias)
            || stdlib::reserved_path(&f.alias)
            || stdlib::reserved_id(f.id)
            || !valid_name(&f.name)
            || f.signature.args.len() > MAX_LOCALS
            || limit.is_some_and(|max| self.ids.len() >= max)
            || self.ids.contains(&f.id)
            || self
                .functions
                .values()
                .any(|x| x.alias == f.alias && x.name == f.name)
        {
            return Err("invalid or duplicate host function".into());
        }
        // Reserve the shared identifier only after all contract checks have succeeded.
        self.ids.insert(f.id);
        self.functions.insert(f.id, f);
        Ok(())
    }

    /// Registers `c` (`Component`) and its member IDs. Returns `Result<()>`; rejects
    /// invalid names, member types or arities, and duplicate or reserved IDs.
    /// Updates the ID set and component registry only after validation.
    pub fn register_component(&mut self, c: Component) -> Result<()> {
        let mut ids = BTreeSet::new();
        let mut names = BTreeSet::new();
        if !valid_name(&c.name) || self.components.values().any(|x| x.name == c.name) {
            return Err("invalid or duplicate component".into());
        }
        ids.insert(c.id);
        for p in &c.properties {
            if !p.ty.scalar()
                || !valid_name(&p.name)
                || !ids.insert(p.id)
                || !names.insert((0, &p.name))
            {
                return Err("invalid property".into());
            }
        }
        for e in &c.events {
            if e.args.iter().any(|t| !t.scalar())
                || !valid_name(&e.name)
                || e.args.len() > MAX_LOCALS
                || !ids.insert(e.id)
                || !names.insert((1, &e.name))
            {
                return Err("invalid event".into());
            }
        }
        for s in &c.slots {
            if !valid_name(&s.name) || !ids.insert(s.id) || !names.insert((2, &s.name)) {
                return Err("invalid slot".into());
            }
        }
        if ids
            .iter()
            .any(|i| self.ids.contains(i) || stdlib::reserved_id(*i))
        {
            return Err("duplicate ID or reserved ID".into());
        }
        // Commit all member identifiers together to avoid a partially registered component.
        self.ids.extend(ids);
        self.components.insert(c.id, c);
        Ok(())
    }

    /// Registers an exact NSI callable. Other signatures, modes and versions may coexist.
    pub fn register_nsi_function(&mut self, f: NsiFunction) -> Result<()> {
        if !valid_name(&f.symbol.name)
            || f.signature.args.len() > MAX_LOCALS
            || f.signature
                .args
                .iter()
                .chain(f.signature.result.iter())
                .any(|t| t.validate().is_err() || !host_type(t))
            || self.nsi_function(&f).is_some()
        {
            return Err("invalid or duplicate NSI function".into());
        }
        self.nsi_functions
            .entry(f.symbol.clone())
            .or_default()
            .push(f);
        Ok(())
    }

    /// Resolves an exact callable identity, with no implicit version or mode fallback.
    pub fn nsi_function(&self, contract: &NsiFunction) -> Option<&NsiFunction> {
        self.nsi_functions
            .get(&contract.symbol)?
            .iter()
            .find(|f| *f == contract)
    }

    pub fn nsi_functions(&self) -> impl Iterator<Item = &NsiFunction> {
        self.nsi_functions.values().flatten()
    }

    /// Registers an exact NSI event contract, without subscribing any module.
    pub fn register_nsi_event(&mut self, e: NsiEvent) -> Result<()> {
        if !valid_name(&e.symbol.name)
            || e.args.len() > MAX_LOCALS
            || e.args
                .iter()
                .any(|t| t.validate().is_err() || !host_type(t))
            || self.nsi_event(&e).is_some()
        {
            return Err("invalid or duplicate NSI event".into());
        }
        self.nsi_events.entry(e.symbol.clone()).or_default().push(e);
        Ok(())
    }

    pub fn nsi_event(&self, contract: &NsiEvent) -> Option<&NsiEvent> {
        self.nsi_events
            .get(&contract.symbol)?
            .iter()
            .find(|e| *e == contract)
    }

    pub fn nsi_events(&self) -> impl Iterator<Item = &NsiEvent> {
        self.nsi_events.values().flatten()
    }

    /// Registers a host system event using the existing shared host ID namespace.
    pub fn register_host_event(&mut self, e: HostEvent) -> Result<()> {
        if !valid_import_path(&e.alias)
            || stdlib::reserved_path(&e.alias)
            || !valid_name(&e.name)
            || stdlib::reserved_id(e.id)
            || e.args.len() > MAX_LOCALS
            || e.args
                .iter()
                .any(|t| t.validate().is_err() || !host_type(t))
            || self.ids.contains(&e.id)
            || self.named_host_event(&e.alias, &e.name).is_some()
        {
            return Err("invalid or duplicate host event".into());
        }
        self.ids.insert(e.id);
        self.host_events.insert(e.id, e);
        Ok(())
    }

    pub fn host_event(&self, id: Id) -> Option<&HostEvent> {
        self.host_events.get(&id)
    }

    pub fn named_host_event(&self, alias: &str, name: &str) -> Option<&HostEvent> {
        self.host_events
            .values()
            .find(|e| e.alias == alias && e.name == name)
    }

    pub fn host_events(&self) -> impl Iterator<Item = &HostEvent> {
        self.host_events.values()
    }

    fn grant_system(&mut self, module: ModuleIdentity, grant: SystemGrant) -> Result<()> {
        module.validate()?;
        let registered = match &grant {
            SystemGrant::NsiFunction(f) => self.nsi_function(f).is_some(),
            SystemGrant::NsiEvent(e) => self.nsi_event(e).is_some(),
            SystemGrant::HostEvent(id) => self.host_event(*id).is_some(),
        };
        if !registered {
            return Err("unknown system grant contract".into());
        }
        let grants = self.system_grants.entry(module).or_default();
        if grants.contains(&grant) {
            return Err("duplicate system grant".into());
        }
        grants.push(grant);
        Ok(())
    }

    /// Trusted launch policy: grant an exact NSI callable to one module.
    pub fn grant_nsi_function(
        &mut self,
        module: ModuleIdentity,
        function: &NsiFunction,
    ) -> Result<()> {
        self.grant_system(module, SystemGrant::NsiFunction(function.clone()))
    }

    /// Trusted launch policy: grant one exact NSI event subscription contract.
    pub fn grant_nsi_event(&mut self, module: ModuleIdentity, event: &NsiEvent) -> Result<()> {
        self.grant_system(module, SystemGrant::NsiEvent(event.clone()))
    }

    /// Trusted launch policy: grant one registered host event subscription.
    pub fn grant_host_event(&mut self, module: ModuleIdentity, id: Id) -> Result<()> {
        self.grant_system(module, SystemGrant::HostEvent(id))
    }

    /// Checks the exact contract for this principal, with no inheritance.
    pub fn nsi_function_allowed(&self, module: &ModuleIdentity, function: &NsiFunction) -> bool {
        self.system_grants.get(module).is_some_and(|grants| {
            grants
                .iter()
                .any(|grant| matches!(grant, SystemGrant::NsiFunction(f) if f == function))
        })
    }

    /// Checks the exact event contract for this principal.
    pub fn nsi_event_allowed(&self, module: &ModuleIdentity, event: &NsiEvent) -> bool {
        self.system_grants.get(module).is_some_and(|grants| {
            grants
                .iter()
                .any(|grant| matches!(grant, SystemGrant::NsiEvent(e) if e == event))
        })
    }

    /// Checks the host event ID for this principal.
    pub fn host_event_allowed(&self, module: &ModuleIdentity, id: Id) -> bool {
        self.system_grants.get(module).is_some_and(|grants| {
            grants
                .iter()
                .any(|grant| matches!(grant, SystemGrant::HostEvent(e) if *e == id))
        })
    }

    /// Trusted launch policy. Registry grants are not serialized into the application.
    ///
    /// Authorizes the library at `path` (`&str`) to call the host function `id` (`Id`).
    /// Returns `Result<()>`; rejects invalid or reserved paths, unknown functions,
    /// and duplicates. On success, inserts a trusted launch-policy grant.
    pub fn grant_library_host(&mut self, path: &str, id: Id) -> Result<()> {
        if !valid_import_path(path)
            || stdlib::reserved_path(path)
            || !self.functions.contains_key(&id)
            || !self.library_grants.insert((path.to_owned(), id))
        {
            return Err("invalid or duplicate library host grant".into());
        }
        Ok(())
    }

    /// Checks whether `path` (`&str`) is granted access to `id` (`Id`). Returns `bool`
    /// without changing the registry.
    pub fn library_host_allowed(&self, path: &str, id: Id) -> bool {
        self.library_grants.contains(&(path.to_owned(), id))
    }

    /// Looks up `id` (`Id`) and returns `Option<&HostFunction>`; an unknown ID yields
    /// `None`.
    pub fn function(&self, id: Id) -> Option<&HostFunction> {
        self.functions.get(&id)
    }

    /// Looks up a function by `alias` and `name` (both `&str`). Returns
    /// `Option<&HostFunction>`; no exact match yields `None`.
    pub fn named_function(&self, alias: &str, name: &str) -> Option<&HostFunction> {
        self.functions
            .values()
            .find(|f| f.alias == alias && f.name == name)
    }

    /// Checks whether any registered host function uses `alias` (`&str`). Returns
    /// `bool`.
    pub fn has_alias(&self, alias: &str) -> bool {
        self.functions.values().any(|f| f.alias == alias)
    }

    /// Looks up `id` (`Id`) and returns `Option<&Component>`; an unknown ID yields
    /// `None`.
    pub fn component(&self, id: Id) -> Option<&Component> {
        self.components.get(&id)
    }

    /// Validates `v` (`Value`) against property `p` (`Id`) of component `c` (`Id`).
    /// Returns `Result<()>`; rejects unknown properties, invalid values, and type
    /// mismatches. Does not mutate the registry.
    pub fn check_property(&self, c: Id, p: Id, v: Value) -> Result<()> {
        let p = self
            .component(c)
            .and_then(|c| c.properties.iter().find(|x| x.id == p))
            .ok_or("unknown property")?;
        v.validate()?;
        if p.ty != v.ty() {
            return Err("property type mismatch".into());
        }
        Ok(())
    }

    /// Validates `args` (`&[Value]`) against event `e` (`Id`) of component `c` (`Id`).
    /// Returns `Result<()>`; unknown events, invalid values, and signature mismatches
    /// are rejected.
    pub fn check_event(&self, c: Id, e: Id, args: &[Value]) -> Result<()> {
        let e = self
            .component(c)
            .and_then(|c| c.events.iter().find(|x| x.id == e))
            .ok_or("unknown event")?;
        check_args(&e.args, args)
    }

    /// Checks whether slot `s` (`Id`) is declared by component `c` (`Id`). Returns
    /// `Result<()>`; an unknown component or slot yields an error.
    pub fn check_slot(&self, c: Id, s: Id) -> Result<()> {
        if self
            .component(c)
            .is_some_and(|c| c.slots.iter().any(|x| x.id == s))
        {
            Ok(())
        } else {
            Err("unknown slot".into())
        }
    }

    /// Returns a borrowing `impl Iterator<Item = &HostFunction>` over registered
    /// functions in ID order.
    pub fn functions(&self) -> impl Iterator<Item = &HostFunction> {
        self.functions.values()
    }

    /// Returns a borrowing `impl Iterator<Item = &Component>` over registered
    /// components in ID order.
    pub fn components(&self) -> impl Iterator<Item = &Component> {
        self.components.values()
    }
}

/// Checks `args` (`&[Value]`) against the ordered signature `types` (`&[Type]`).
/// Returns `Result<()>`; invalid values, differing arities, or mismatched types yield
/// errors.
pub fn check_args(types: &[Type], args: &[Value]) -> Result<()> {
    for v in args {
        v.validate()?;
    }
    if types.len() != args.len() || types.iter().zip(args).any(|(t, v)| t != &v.ty()) {
        Err("argument type mismatch".into())
    } else {
        Ok(())
    }
}

/// Recursively checks whether `t` (`&Type`) is allowed at the host boundary. Returns
/// `bool`; rejects unsupported internal struct names or fields and map keys that cannot
/// be used as keys.
fn host_type(t: &Type) -> bool {
    if t.contains_reference() {
        return false;
    }
    let mut pending = vec![t];
    while let Some(ty) = pending.pop() {
        match ty {
            Type::Array(_, e) | Type::Slice(e) | Type::Optional(e) => pending.push(e),
            Type::Map(k, v) => {
                if !k.key() {
                    return false;
                }
                pending.push(v);
                pending.push(k);
            }
            Type::Tuple(ts) => pending.extend(ts.iter().rev()),
            Type::Enum(n, _, members) => {
                if (n.starts_with("_nexa_") && !type_exports::internal(n))
                    || members.iter().any(|(name, _)| name.starts_with("_nexa_"))
                {
                    return false;
                }
            }
            Type::Struct(n, fields) => {
                if (n.starts_with("_nexa_") && !type_exports::internal(n))
                    || fields.iter().any(|(n, _)| n.starts_with("_nexa_"))
                {
                    return false;
                }
                pending.extend(fields.iter().rev().map(|(_, t)| t));
            }
            _ => {}
        }
    }
    true
}
// Commas at depth zero separate arguments; parentheses group tuple results.
/// Splits `s` (`&str`) at commas outside nested tuple and array delimiters. Returns
/// `Result<Vec<&str>>` borrowing the original text. Rejects excessive depth or arity
/// and unmatched or unclosed delimiters.
fn split_types(s: &str) -> Result<Vec<&str>> {
    let mut brackets = Vec::new();
    let mut start = 0;
    let mut parts = vec![];
    for (i, c) in s.char_indices() {
        match c {
            '(' | '[' => {
                brackets.push(c);
            }
            ')' | ']' => {
                let expected = if c == ')' { '(' } else { '[' };
                if brackets.pop() != Some(expected) {
                    return Err("unmatched type delimiter".into());
                }
            }
            ',' if brackets.is_empty() => {
                parts.push(&s[start..i]);
                start = i + 1;
                if parts.len() >= MAX_LOCALS {
                    return Err("contract arity".into());
                }
            }
            _ => {}
        }
    }
    if !brackets.is_empty() {
        return Err("unclosed type delimiter".into());
    }
    parts.push(&s[start..]);
    Ok(parts)
}

/// Parses contract type expressions using heap-backed continuations and the actual
/// structural and format limits, without an independent depth cap.
fn ty(s: &str) -> Result<Type> {
    use std::sync::Arc;
    enum Step<'a> {
        Visit(&'a str),
        Slice,
        Optional,
        Array(u16),
        Map,
        Tuple(usize),
        Struct(String, Vec<String>),
    }
    let mut pending = vec![Step::Visit(s)];
    let mut output = Vec::<Type>::new();
    while let Some(step) = pending.pop() {
        match step {
            Step::Visit(s) => {
                if s.is_empty() {
                    return Err("contract empty type".into());
                }
                match s {
                    "int" => output.push(Type::Int),
                    "byte" => output.push(Type::Byte),
                    "float64" => output.push(Type::Float64),
                    name if crate::FloatWidth::named(name).is_some() => {
                        output.push(Type::Float(crate::FloatWidth::named(name).unwrap()))
                    }
                    "bool" => output.push(Type::Bool),
                    "string" => output.push(Type::String),
                    "error" => output.push(Type::Error),
                    _ => {
                        if let Some(inner) = s.strip_prefix("[]") {
                            pending.push(Step::Slice);
                            pending.push(Step::Visit(inner));
                        } else if let Some(inner) = s.strip_prefix('?') {
                            pending.push(Step::Optional);
                            pending.push(Step::Visit(inner));
                        } else if let Some(rest) = s.strip_prefix("map[") {
                            let (key, value) = rest.split_once(']').ok_or("map key delimiter")?;
                            pending.push(Step::Map);
                            pending.push(Step::Visit(value));
                            pending.push(Step::Visit(key));
                        } else if let Some(rest) = s.strip_prefix('[') {
                            let (n, inner) = rest.split_once(']').ok_or("array delimiter")?;
                            let count = n.parse().map_err(|_| "array size")?;
                            pending.push(Step::Array(count));
                            pending.push(Step::Visit(inner));
                        } else if let Some(rest) =
                            s.strip_prefix("enum(").and_then(|v| v.strip_suffix(')'))
                        {
                            let mut parts = split_types(rest)?.into_iter();
                            let name = parts.next().ok_or("enum name")?;
                            let base = match parts.next() {
                                Some("int") => EnumBase::Int,
                                Some("byte") => EnumBase::Byte,
                                _ => return Err("invalid enum base".into()),
                            };
                            let mut members = Vec::new();
                            for member in parts {
                                let (name, number) =
                                    member.split_once(':').ok_or("enum member value")?;
                                if number.starts_with('+') {
                                    return Err("invalid enum member value".into());
                                }
                                members.push((
                                    name.to_owned(),
                                    number
                                        .parse::<i64>()
                                        .map_err(|_| "invalid enum member value")?,
                                ));
                            }
                            output.push(Type::Enum(name.to_owned(), base, members.into()));
                        } else if let Some(rest) =
                            s.strip_prefix("struct(").and_then(|v| v.strip_suffix(')'))
                        {
                            let parts = split_types(rest)?;
                            let mut parts = parts.into_iter();
                            let name = parts.next().ok_or("struct name")?;
                            if !valid_name(name) {
                                return Err("invalid contract struct name".into());
                            }
                            let mut names = Vec::new();
                            let mut types = Vec::new();
                            for field in parts {
                                let (name, ty) =
                                    field.split_once(':').ok_or("struct field type")?;
                                names.push(name.to_owned());
                                types.push(ty);
                            }
                            pending.push(Step::Struct(name.to_owned(), names));
                            pending.extend(types.into_iter().rev().map(Step::Visit));
                        } else {
                            let rest = s
                                .strip_prefix('(')
                                .and_then(|v| v.strip_suffix(')'))
                                .ok_or("unknown contract type")?;
                            let parts = split_types(rest)?;
                            pending.push(Step::Tuple(parts.len()));
                            pending.extend(parts.into_iter().rev().map(Step::Visit));
                        }
                    }
                }
            }
            Step::Slice => {
                let ty = output.pop().ok_or("type stack")?;
                output.push(Type::Slice(Arc::new(ty)));
            }
            Step::Optional => {
                let ty = output.pop().ok_or("type stack")?;
                output.push(Type::Optional(Arc::new(ty)));
            }
            Step::Array(count) => {
                let ty = output.pop().ok_or("type stack")?;
                output.push(Type::Array(count, Arc::new(ty)));
            }
            Step::Map => {
                let value = output.pop().ok_or("type stack")?;
                let key = output.pop().ok_or("type stack")?;
                output.push(Type::Map(Arc::new(key), Arc::new(value)));
            }
            Step::Tuple(len) => {
                let begin = output.len().checked_sub(len).ok_or("type stack")?;
                let fields = output.split_off(begin);
                output.push(Type::Tuple(fields.into()));
            }
            Step::Struct(name, names) => {
                let begin = output.len().checked_sub(names.len()).ok_or("type stack")?;
                let fields = names
                    .into_iter()
                    .zip(output.split_off(begin))
                    .collect::<Vec<_>>();
                output.push(Type::Struct(name, fields.into()));
            }
        }
    }
    let t = output.pop().ok_or("type stack")?;
    t.validate()?;
    Ok(t)
}

/// Parses a contract argument list `s` (`&str`) into `Result<Vec<Type>>`. A single
/// hyphen represents no arguments; malformed lists or types return errors.
fn args(s: &str) -> Result<Vec<Type>> {
    if s == "-" {
        Ok(vec![])
    } else {
        split_types(s)?.into_iter().map(ty).collect()
    }
}

// NSI identity numbers may be written in decimal or hexadecimal in trusted contract text.
fn nsi_id(s: &str) -> Result<Id> {
    if let Some(hex) = s.strip_prefix("0x") {
        if hex.is_empty() || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("invalid NSI identifier".into());
        }
        Id::new(u128::from_str_radix(hex, 16).map_err(|_| "NSI ID overflow")?)
    } else {
        Id::parse(s)
    }
}

fn nsi_symbol(manufacturer: &str, namespace: &str, name: &str, version: &str) -> Result<NsiSymbol> {
    let (major, minor) = version
        .split_once('.')
        .ok_or("expected symbol version major.minor")?;
    if [major, minor]
        .iter()
        .any(|p| p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()))
    {
        return Err("invalid NSI symbol version".into());
    }
    Ok(NsiSymbol {
        manufacturer: nsi_id(manufacturer)?,
        namespace: nsi_id(namespace)?,
        name: name.to_owned(),
        version: SymbolVersion {
            major: major.parse().map_err(|_| "NSI major version overflow")?,
            minor: minor.parse().map_err(|_| "NSI minor version overflow")?,
        },
    })
}

fn parse_nsi_function(
    manufacturer: &str,
    namespace: &str,
    name: &str,
    version: &str,
    mode: &str,
    a: &str,
    result: &str,
) -> Result<NsiFunction> {
    Ok(NsiFunction {
        symbol: nsi_symbol(manufacturer, namespace, name, version)?,
        signature: Signature {
            args: args(a)?,
            result: if result == "-" {
                None
            } else {
                Some(ty(result)?)
            },
        },
        asynchronous: match mode {
            "sync" => false,
            "async" => true,
            _ => return Err("invalid NSI execution mode".into()),
        },
    })
}

/// Dependency-free canonical authoring format. Components must precede members.
/// Additional definition rows use the existing whitespace-delimited type grammar:
/// `nsi-function manufacturer namespace name major.minor sync|async args result`,
/// `nsi-event manufacturer namespace name major.minor args`,
/// `host-event id alias name args`. A dash represents no arguments or result.
/// Trusted grants follow their definitions: `grant-nsi-function module` followed
/// by the same fields as `nsi-function`, `grant-nsi-event module` followed by
/// the same fields as `nsi-event`, or `grant-host-event module id`.
/// Module is `@app` for the root or the exact library path.
///
/// Builds a `Registry` from canonical contract `text` (`&str`). Returns
/// `Result<Registry>`; rejects oversized input, invalid rows, unknown references,
/// duplicates, and failed registry validation. The registry is built locally, not
/// applied to an existing registry.
pub fn parse(text: &str) -> Result<Registry> {
    parse_with_base(text, &Registry::default())
}

/// Parses `text` (`&str`) over a trusted `base` registry without modifying it.
/// Allows exact repetitions of base declarations, but rejects duplicate declarations
/// within the supplied text, conflicting definitions and invalid explicit grants.
/// Returns a new registry on success; no base grants are implicitly changed.
pub fn parse_with_base(text: &str, base: &Registry) -> Result<Registry> {
    let mut r = base.clone();
    let mut declared_functions = BTreeSet::new();
    let mut declared_system = Registry::default();
    // Accumulate component declarations before registering their complete member sets.
    let mut cs = BTreeMap::<Id, Component>::new();
    for line in text.lines() {
        let t: Vec<_> = line
            .split('#')
            .next()
            .unwrap_or("")
            .split_whitespace()
            .collect();
        if t.is_empty() {
            continue;
        }
        match t.as_slice() {
            ["function", id, alias, name, a, result] => {
                let id = declared_id(id, || function_id(alias, name))?;
                if !declared_functions.insert(id) {
                    return Err("duplicate host function".into());
                }
                r.merge_function(HostFunction {
                    id,
                    alias: (*alias).into(),
                    name: (*name).into(),
                    signature: Signature {
                        args: args(a)?,
                        result: if *result == "-" {
                            None
                        } else {
                            Some(ty(result)?)
                        },
                    },
                })?;
            }
            ["nsi-function", manufacturer, namespace, name, version, mode, a, result] => {
                let f =
                    parse_nsi_function(manufacturer, namespace, name, version, mode, a, result)?;
                declared_system.register_nsi_function(f.clone())?;
                if r.nsi_function(&f).is_none() {
                    r.register_nsi_function(f)?;
                }
            }
            ["nsi-event", manufacturer, namespace, name, version, a] => {
                let e = NsiEvent {
                    symbol: nsi_symbol(manufacturer, namespace, name, version)?,
                    args: args(a)?,
                };
                declared_system.register_nsi_event(e.clone())?;
                if r.nsi_event(&e).is_none() {
                    r.register_nsi_event(e)?;
                }
            }
            ["host-event", id, alias, name, a] => {
                let e = HostEvent {
                    id: declared_id(id, || event_id(alias, name))?,
                    alias: (*alias).into(),
                    name: (*name).into(),
                    args: args(a)?,
                };
                declared_system.register_host_event(e.clone())?;
                if r.host_event(e.id) != Some(&e) {
                    r.register_host_event(e)?;
                }
            }
            ["grant-nsi-function", module, manufacturer, namespace, name, version, mode, a, result] =>
            {
                let f =
                    parse_nsi_function(manufacturer, namespace, name, version, mode, a, result)?;
                r.grant_nsi_function(ModuleIdentity::parse(module)?, &f)?;
            }
            ["grant-nsi-event", module, manufacturer, namespace, name, version, a] => {
                let e = NsiEvent {
                    symbol: nsi_symbol(manufacturer, namespace, name, version)?,
                    args: args(a)?,
                };
                r.grant_nsi_event(ModuleIdentity::parse(module)?, &e)?;
            }
            ["grant-host-event", module, id] => {
                let id = named_id(id, event_id)?;
                r.grant_host_event(ModuleIdentity::parse(module)?, id)?
            }
            ["library-host", path, id] => r.grant_library_host(path, named_id(id, function_id)?)?,
            ["component", id, name] => {
                let id = declared_id(id, || component_id(name))?;
                if cs
                    .insert(
                        id,
                        Component {
                            id,
                            name: (*name).into(),
                            properties: vec![],
                            events: vec![],
                            slots: vec![],
                        },
                    )
                    .is_some()
                {
                    return Err("duplicate component".into());
                }
            }
            ["property", c, id, name, t] => {
                let c = component_row(&mut cs, c)?;
                let id = declared_id(id, || property_id(&c.name, name))?;
                c.properties.push(Property {
                    id,
                    name: (*name).into(),
                    ty: ty(t)?,
                })
            }
            ["event", c, id, name, a] => {
                let c = component_row(&mut cs, c)?;
                let id = declared_id(id, || component_event_id(&c.name, name))?;
                c.events.push(Event {
                    id,
                    name: (*name).into(),
                    args: args(a)?,
                })
            }
            ["slot", c, id, name] => {
                let c = component_row(&mut cs, c)?;
                let id = declared_id(id, || slot_id(&c.name, name))?;
                c.slots.push(Slot {
                    id,
                    name: (*name).into(),
                })
            }
            _ => return Err(format!("invalid contract row: {line}")),
        }
    }
    for (_, c) in cs {
        r.merge_component(c)?;
    }
    Ok(r)
}

// The inverse of the type syntax that `parse` accepts.
fn type_text(t: &Type) -> String {
    match t {
        Type::Int => "int".into(),
        Type::Byte => "byte".into(),
        Type::Float64 => "float64".into(),
        Type::Float(w) => w.name().into(),
        Type::Slice(e) => format!("[]{}", type_text(e)),
        Type::Array(n, e) => format!("[{n}]{}", type_text(e)),
        Type::Map(k, v) => format!("map[{}]{}", type_text(k), type_text(v)),
        Type::Optional(e) => format!("?{}", type_text(e)),
        Type::Struct(n, fields) => format!(
            "struct({n}{})",
            fields
                .iter()
                .map(|(n, t)| format!(",{n}:{}", type_text(t)))
                .collect::<String>()
        ),
        Type::Enum(n, base, members) => format!(
            "enum({n},{}{})",
            type_text(&base.ty()),
            members
                .iter()
                .map(|(name, number)| format!(",{name}:{number}"))
                .collect::<String>()
        ),
        Type::Bool => "bool".into(),
        Type::String => "string".into(),
        Type::Error => "error".into(),
        Type::Reference(_) => unreachable!("execution references are not host contract types"),
        Type::Tuple(ts) => format!(
            "({})",
            ts.iter().map(type_text).collect::<Vec<_>>().join(",")
        ),
    }
}

fn types_text(ts: &[Type]) -> String {
    if ts.is_empty() {
        "-".into()
    } else {
        ts.iter().map(type_text).collect::<Vec<_>>().join(",")
    }
}

/// ID of the host function `alias::name`. Host declarations carry no hand-written
/// numbers: the same names always give the same ID, for the compiler and the host.
pub fn function_id(alias: &str, name: &str) -> Id {
    Id::symbol("host-function", &format!("{alias}::{name}"))
}

/// ID of the host event `alias::name`.
pub fn event_id(alias: &str, name: &str) -> Id {
    Id::symbol("host-event", &format!("{alias}::{name}"))
}

/// ID of the host component `name`.
pub fn component_id(name: &str) -> Id {
    Id::symbol("host-component", name)
}

/// ID of property `name` of the host component `component`.
pub fn property_id(component: &str, name: &str) -> Id {
    Id::symbol("host-property", &format!("{component}.{name}"))
}

/// ID of event `name` of the host component `component`.
pub fn component_event_id(component: &str, name: &str) -> Id {
    Id::symbol("host-component-event", &format!("{component}.{name}"))
}

/// ID of slot `name` of the host component `component`.
pub fn slot_id(component: &str, name: &str) -> Id {
    Id::symbol("host-slot", &format!("{component}.{name}"))
}

fn declared_id(column: &str, derived: impl FnOnce() -> Id) -> Result<Id> {
    if column == "-" {
        Ok(derived())
    } else {
        Id::parse(column)
    }
}

// Grant rows may name their target as `alias::name` instead of giving its number.
fn named_id(column: &str, derive: fn(&str, &str) -> Id) -> Result<Id> {
    match column.rsplit_once("::") {
        Some((alias, name)) => Ok(derive(&alias.replace("::", "/"), name)),
        None => Id::parse(column),
    }
}

// A member row refers to its component by number, or by name when the number is derived.
fn component_row<'a>(
    rows: &'a mut BTreeMap<Id, Component>,
    column: &str,
) -> Result<&'a mut Component> {
    let id = if column.bytes().all(|b| b.is_ascii_digit()) {
        Id::parse(column)?
    } else {
        component_id(column)
    };
    rows.get_mut(&id).ok_or_else(|| "unknown component".into())
}

impl Component {
    /// Starts a host component declaration with derived IDs. Parameters: name (&str):
    /// the name the source uses. Returns a component without members.
    pub fn named(name: &str) -> Self {
        Self {
            id: component_id(name),
            name: name.into(),
            properties: vec![],
            events: vec![],
            slots: vec![],
        }
    }

    /// Adds a property of a scalar type. Parameters: name (&str) and ty (Type).
    pub fn property(mut self, name: &str, ty: Type) -> Self {
        self.properties.push(Property {
            id: property_id(&self.name, name),
            name: name.into(),
            ty,
        });
        self
    }

    /// Adds an outgoing event. Parameters: name (&str) and args (&[Type]): scalar payload.
    pub fn event(mut self, name: &str, args: &[Type]) -> Self {
        self.events.push(Event {
            id: component_event_id(&self.name, name),
            name: name.into(),
            args: args.to_vec(),
        });
        self
    }

    /// Adds a named child slot. Parameters: name (&str).
    pub fn slot(mut self, name: &str) -> Self {
        self.slots.push(Slot {
            id: slot_id(&self.name, name),
            name: name.into(),
        });
        self
    }

    // Every ID of a declaration shipped inside a module must follow from its names,
    // so that registering a component by name cannot be redirected to another ID.
    pub(crate) fn ids_are_derived(&self) -> bool {
        self.id == component_id(&self.name)
            && self
                .properties
                .iter()
                .all(|p| p.id == property_id(&self.name, &p.name))
            && self
                .events
                .iter()
                .all(|e| e.id == component_event_id(&self.name, &e.name))
            && self
                .slots
                .iter()
                .all(|s| s.id == slot_id(&self.name, &s.name))
    }
}

impl Registry {
    /// Registers the host function `alias::name` under its derived ID. Parameters: path
    /// (&str): `alias::name`; args (&[Type]); result (Option<Type>). Returns the ID that
    /// host requests will carry, or an error for an invalid or duplicate declaration.
    pub fn declare_function(
        &mut self,
        path: &str,
        args: &[Type],
        result: Option<Type>,
    ) -> Result<Id> {
        let (alias, name) = split_path(path)?;
        let id = function_id(&alias, &name);
        self.register_function(HostFunction {
            id,
            alias,
            name,
            signature: Signature {
                args: args.to_vec(),
                result,
            },
        })?;
        Ok(id)
    }

    /// Registers the host event `alias::name` under its derived ID and returns that ID.
    pub fn declare_event(&mut self, path: &str, args: &[Type]) -> Result<Id> {
        let (alias, name) = split_path(path)?;
        let id = event_id(&alias, &name);
        self.register_host_event(HostEvent {
            id,
            alias,
            name,
            args: args.to_vec(),
        })?;
        Ok(id)
    }

    /// Grants one registered contract, written as `MODULE=SYMBOL`. MODULE is `@app` or a
    /// library path. SYMBOL is `alias::name` (host function for a library, or host
    /// event) or `manufacturer:namespace:name@version` (native service contract).
    pub fn grant_named(&mut self, grant: &str) -> Result<()> {
        let invalid = || format!("invalid or unknown grant {grant}");
        let (module, symbol) = grant.split_once('=').ok_or_else(invalid)?;
        let identity = ModuleIdentity::parse(module)?;
        if symbol.contains('@') {
            let (path, version) = symbol.split_once('@').ok_or_else(invalid)?;
            let mut parts = path.split(':');
            let (Some(manufacturer), Some(namespace), Some(name), None) =
                (parts.next(), parts.next(), parts.next(), parts.next())
            else {
                return Err(invalid());
            };
            let wanted = nsi_symbol(manufacturer, namespace, name, version)?;
            let functions: Vec<_> = self
                .nsi_functions()
                .filter(|f| f.symbol == wanted)
                .cloned()
                .collect();
            let events: Vec<_> = self
                .nsi_events()
                .filter(|e| e.symbol == wanted)
                .cloned()
                .collect();
            if functions.is_empty() && events.is_empty() {
                return Err(invalid());
            }
            for f in &functions {
                self.grant_nsi_function(identity.clone(), f)?;
            }
            for e in &events {
                self.grant_nsi_event(identity.clone(), e)?;
            }
            return Ok(());
        }
        let (alias, name) = split_path(symbol)?;
        if let Some(id) = self.named_host_event(&alias, &name).map(|e| e.id) {
            return self.grant_host_event(identity, id);
        }
        let id = self
            .named_function(&alias, &name)
            .map(|f| f.id)
            .ok_or_else(invalid)?;
        match identity {
            ModuleIdentity::Library(path) => self.grant_library_host(&path, id),
            ModuleIdentity::Application => {
                Err("the application needs no grant for host functions".into())
            }
        }
    }

    /// Builds the registry a host offers, from what modules require. Parameters: self:
    /// the required declarations; functions, components and events (&[&str]): the names
    /// the host implements (`alias::name` for functions and events). Only those are
    /// copied; offered host events are granted to the application module. Library grants
    /// stay explicit. Returns the offer, or an error for a malformed name. A name that
    /// nothing requires is ignored.
    pub fn offer(
        &self,
        functions: &[&str],
        components: &[&str],
        events: &[&str],
    ) -> Result<Registry> {
        let mut r = Registry::default();
        for path in functions {
            let (alias, name) = split_path(path)?;
            if let Some(f) = self.named_function(&alias, &name) {
                r.register_function(f.clone())?;
            }
        }
        for name in components {
            if let Some(c) = self.components().find(|c| c.name == *name) {
                r.register_component(c.clone())?;
            }
        }
        for path in events {
            let (alias, name) = split_path(path)?;
            if let Some(e) = self.named_host_event(&alias, &name) {
                r.register_host_event(e.clone())?;
                r.grant_host_event(ModuleIdentity::Application, e.id)?;
            }
        }
        Ok(r)
    }
}

/// The same event under the ID that follows from its names. Native providers number
/// their events themselves; programs derive the ID, so both sides are brought together.
pub fn derived_event(event: &HostEvent) -> HostEvent {
    HostEvent {
        id: event_id(&event.alias, &event.name),
        ..event.clone()
    }
}

// `a::b::name` names the function `name` behind the import path `a/b`.
pub(crate) fn split_path(path: &str) -> Result<(String, String)> {
    let (alias, name) = path
        .rsplit_once("::")
        .ok_or_else(|| format!("expected alias::name, got {path}"))?;
    Ok((alias.replace("::", "/"), name.into()))
}

/// Writes declarations in the row format that `parse` reads. It is the exchange form
/// between a VM and its host binding (for example the WebAssembly SDK), not a file a
/// developer writes. Grants are not included.
pub fn write(r: &Registry) -> String {
    let mut s = String::new();
    for f in r.functions() {
        s.push_str(&format!(
            "function {} {} {} {} {}\n",
            f.id,
            f.alias,
            f.name,
            types_text(&f.signature.args),
            f.signature
                .result
                .as_ref()
                .map(type_text)
                .unwrap_or_else(|| "-".into())
        ));
    }
    for e in r.host_events() {
        s.push_str(&format!(
            "host-event {} {} {} {}\n",
            e.id,
            e.alias,
            e.name,
            types_text(&e.args)
        ));
    }
    for c in r.components() {
        s.push_str(&format!("component {} {}\n", c.id, c.name));
        for p in &c.properties {
            s.push_str(&format!(
                "property {} {} {} {}\n",
                c.id,
                p.id,
                p.name,
                type_text(&p.ty)
            ));
        }
        for e in &c.events {
            s.push_str(&format!(
                "event {} {} {} {}\n",
                c.id,
                e.id,
                e.name,
                types_text(&e.args)
            ));
        }
        for x in &c.slots {
            s.push_str(&format!("slot {} {} {}\n", c.id, x.id, x.name));
        }
    }
    s
}
