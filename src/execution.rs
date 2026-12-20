//! Static declarations for protected data and virtual execution contexts.
//! Descriptors are not runtime handles or executable capabilities.
use crate::{
    stdlib, valid_name, DescriptorRef, Function, Id, Module, Op, ReferenceType, Result, Signature,
    SymbolVersion, Type, FORMAT_COUNT,
};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// Access from outside the declaring context is explicitly granted per member.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Visibility {
    Private,
    Public,
}

/// One statically typed slot with independent read and write visibility.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContextSlot {
    pub name: String,
    pub ty: Type,
    pub read: Visibility,
    pub write: Visibility,
}

/// Module-local function bound to a protected execution or data context.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContextMember {
    pub target: Id,
    pub visibility: Visibility,
}

/// Declaration of a persistent data context, independent of any stack.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContextDescriptor {
    pub id: Id,
    pub name: String,
    pub version: SymbolVersion,
    pub slots: Vec<ContextSlot>,
    pub members: Vec<ContextMember>,
}

/// Declaration of a virtual stack and its single controlled entry function.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VStackDescriptor {
    pub id: Id,
    pub name: String,
    pub version: SymbolVersion,
    pub entry: Id,
    pub members: Vec<ContextMember>,
}

/// Declared or imported event contract and statically registered handler order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModuleEvent {
    pub id: Id,
    pub name: String,
    /// A canonical dependency path for an imported event; None declares it locally.
    pub source: Option<String>,
    pub exported: bool,
    pub args: Vec<Type>,
    pub handlers: Vec<Id>,
}

impl ModuleEvent {
    /// Separate event IDs from functions, UI events and system events.
    pub fn identity(source: Option<&str>, name: &str) -> Id {
        match source {
            Some(path) => Id::symbol(&format!("module-event-import:{path}"), name),
            None => Id::symbol("module-event", name),
        }
    }
}

/// A typed event declared on a concrete struct. Unlike a module event, this
/// descriptor has no static handler list and does not itself identify an instance.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StructEvent {
    pub name: String,
    pub exported: bool,
    pub args: Vec<Type>,
}

/// The event contracts of a single nominal struct, kept separate from its data
/// fields so declaring an event does not change construction or value equality.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StructEvents {
    pub owner: Type,
    pub events: Vec<StructEvent>,
    /// A concrete specialization of a public generic type contract.
    pub specialization: Option<StructEventSpecialization>,
}

/// The exact nominal template and concrete arguments producing an event owner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StructEventSpecialization {
    pub template: String,
    pub args: Vec<Type>,
}

fn struct_event_group<'a>(m: &'a Module, owner: &Type) -> Option<&'a StructEvents> {
    m.execution
        .struct_events
        .iter()
        .find(|group| &group.owner == owner)
}

fn struct_event_contract_name(group: &StructEvents) -> &str {
    if let Some(specialization) = &group.specialization {
        return &specialization.template;
    }
    match &group.owner {
        Type::Struct(name, _) => name,
        _ => "",
    }
}

fn struct_event_matches_type(group: &StructEvents, ty: &Type) -> bool {
    match &group.specialization {
        None => !crate::type_exports::is_template(ty) && &group.owner == ty,
        Some(s) => {
            matches!(ty, Type::Struct(name, _) if name == &s.template)
                && crate::type_exports::instantiate(ty, s.args.clone())
                    .is_ok_and(|owner| owner == group.owner)
        }
    }
}

pub(crate) fn struct_event_group_is_public(m: &Module, group: &StructEvents) -> bool {
    m.type_exports
        .iter()
        .any(|export| !export.interface && struct_event_matches_type(group, &export.ty))
}

pub(crate) fn struct_event_public_type(m: &Module, owner: &Type) -> bool {
    struct_event_group(m, owner).is_some_and(|group| struct_event_group_is_public(m, group))
}

pub(crate) fn struct_event_group_import<'a>(
    m: &'a Module,
    group: &StructEvents,
) -> Option<&'a crate::type_exports::TypeImport> {
    let name = struct_event_contract_name(group);
    m.type_imports
        .iter()
        .find(|import| matches!(&import.contract.ty, Type::Struct(n, _) if n == name))
}

/// Locate the exact nominal type import for a struct event owner. A mismatched
/// layout must not turn a foreign nominal type into a local declaration.
pub(crate) fn struct_event_type_import<'a>(
    m: &'a Module,
    owner: &Type,
) -> Option<&'a crate::type_exports::TypeImport> {
    let Type::Struct(name, _) = owner else {
        return None;
    };
    if let Some(group) = struct_event_group(m, owner) {
        return struct_event_group_import(m, group);
    }
    m.type_imports
        .iter()
        .find(|import| matches!(&import.contract.ty, Type::Struct(n, _) if n == name))
}

/// Source loop classification, retained independently of the jump opcodes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum LoopKind {
    For = 0,
    Conditional = 1,
    Unlimited = 2,
    Range = 3,
}
impl LoopKind {
    pub fn feature(self) -> &'static str {
        match self {
            Self::For => "loop.for",
            Self::Conditional => "loop.conditional",
            Self::Unlimited => "loop.unlimited",
            Self::Range => "loop.range",
        }
    }
    pub(crate) fn decode(value: u8) -> Result<Self> {
        match value {
            0 => Ok(Self::For),
            1 => Ok(Self::Conditional),
            2 => Ok(Self::Unlimited),
            3 => Ok(Self::Range),
            _ => Err("invalid loop feature kind".into()),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoopRegion {
    pub function: Id,
    pub entry: u16,
    /// Exclusive end of the source loop region, including its backedge.
    pub end: u16,
    pub kind: LoopKind,
}

/// Original bytes and declared type of an embedded source resource.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EmbeddedResource {
    pub name: String,
    pub data: Vec<u8>,
    pub text: bool,
}

/// Static declarations in the execution section.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExecutionDescriptors {
    /// Expected versioned contracts for descriptors in declared dependencies.
    pub imports: Vec<DescriptorContract>,
    pub contexts: Vec<ContextDescriptor>,
    pub vstacks: Vec<VStackDescriptor>,
    pub events: Vec<ModuleEvent>,
    pub struct_events: Vec<StructEvents>,
    /// Explicit source-level restrictions of the module compiler profile.
    pub disabled_features: Vec<String>,
    pub loop_regions: Vec<LoopRegion>,
    /// Source-only capability mask; None denotes legacy/unknown provenance.
    pub source_features: Option<u8>,
    /// Original resource bytes, indexed by the declared constant name for optional VFS mounting.
    pub filesystem_resources: std::collections::BTreeMap<String, Vec<u8>>,
    /// Original bytes for typed #embed / #embedl constants, including non-VFS resources.
    pub embedded_resources: Vec<EmbeddedResource>,
    /// Optional native foreign-language metadata, distinct from VFS resources.
    pub foreign_bindings: Vec<crate::foreign::ForeignBinding>,
}

impl ExecutionDescriptors {
    pub fn is_empty(&self) -> bool {
        self.contexts.is_empty()
            && self.vstacks.is_empty()
            && self.imports.is_empty()
            && self.events.is_empty()
            && self.struct_events.is_empty()
            && self.disabled_features.is_empty()
            && self.loop_regions.is_empty()
            && self.source_features.is_none()
            && self.filesystem_resources.is_empty()
            && self.embedded_resources.is_empty()
            && self.foreign_bindings.is_empty()
    }

    /// Resolve a module-relative event; component events remain in the UI metadata.
    pub(crate) fn event(&self, id: Id) -> Option<&ModuleEvent> {
        self.events.iter().find(|event| event.id == id)
    }

    /// Verify nominal identities against local declarations or exact imported contracts.
    pub(crate) fn verify_type(&self, ty: &Type) -> Result<()> {
        ty.validate()?;
        let mut pending = vec![ty];
        while let Some(t) = pending.pop() {
            match t {
                Type::Reference(reference) => match reference {
                    ReferenceType::Context(id) | ReferenceType::VStack(id) => {
                        let exists = match reference {
                            ReferenceType::Context(_) => self
                                .contexts
                                .iter()
                                .any(|d| d.name == id.name && d.version == id.version),
                            ReferenceType::VStack(_) => self
                                .vstacks
                                .iter()
                                .any(|d| d.name == id.name && d.version == id.version),
                            _ => unreachable!(),
                        };
                        let resolved = if id.module.is_some() {
                            self.imports.iter().any(|c| {
                                &c.identity == id
                                    && c.entry.is_some()
                                        == matches!(reference, ReferenceType::VStack(_))
                            })
                        } else {
                            exists
                        };
                        if !resolved {
                            return Err("unresolved execution descriptor reference".into());
                        }
                    }
                    ReferenceType::HostSubscription
                    | ReferenceType::NsiSubscription
                    | ReferenceType::TcpConnection
                    | ReferenceType::UdpSocket
                    | ReferenceType::TlsConnection
                    | ReferenceType::WebSocketConnection
                    | ReferenceType::SshConnection
                    | ReferenceType::SshChannel
                    | ReferenceType::WebRtcPeerConnection
                    | ReferenceType::WebRtcDataChannel => {}
                    ReferenceType::StructInstance(_) => {
                        return Err(
                            "struct instance references are not yet available in bytecode".into(),
                        );
                    }
                    ReferenceType::Callable { signature, .. } => {
                        pending.extend(signature.args.iter());
                        pending.extend(signature.result.iter());
                    }
                },
                Type::Tuple(ts) => pending.extend(ts.iter()),
                Type::Array(_, t) | Type::Slice(t) | Type::Optional(t) => pending.push(t),
                Type::Map(k, v) => {
                    pending.push(k);
                    pending.push(v);
                }
                Type::Struct(_, fields) => pending.extend(fields.iter().map(|(_, t)| t)),
                _ => {}
            }
        }
        Ok(())
    }

    /// A protected member is not an ordinary UI or host callback.
    pub(crate) fn contains_member(&self, target: Id) -> bool {
        self.contexts
            .iter()
            .map(|d| d.members.as_slice())
            .chain(self.vstacks.iter().map(|d| d.members.as_slice()))
            .flatten()
            .any(|member| member.target == target)
    }
}

/// A member's receiver-free signature and visibility in a descriptor contract.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MemberContract {
    pub target: Id,
    pub visibility: Visibility,
    pub asynchronous: bool,
    pub signature: Signature,
}

/// Canonical, exact-version contract. `entry` is present only for virtual stacks.
/// All nominal reference types in these contracts are qualified by module path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DescriptorContract {
    pub identity: DescriptorRef,
    pub slots: Vec<ContextSlot>,
    pub members: Vec<MemberContract>,
    pub entry: Option<Id>,
}

/// Derive export contracts from verified declarations, never from independent
/// caller-controlled metadata.
pub fn descriptor_exports(m: &Module) -> Result<Vec<DescriptorContract>> {
    if !m.library {
        return Ok(Vec::new());
    }
    let path = m
        .identity
        .as_deref()
        .ok_or("missing descriptor export module identity")?;
    let mut exports = Vec::new();
    for (name, version, slots, members, entry) in m
        .execution
        .contexts
        .iter()
        .map(|d| {
            (
                d.name.as_str(),
                d.version,
                d.slots.as_slice(),
                d.members.as_slice(),
                None,
            )
        })
        .chain(m.execution.vstacks.iter().map(|d| {
            (
                d.name.as_str(),
                d.version,
                &[][..],
                d.members.as_slice(),
                Some(d.entry),
            )
        }))
    {
        let identity = DescriptorRef {
            module: Some(path.into()),
            name: name.into(),
            version,
        };
        let mut canonical_slots = slots.to_vec();
        for slot in &mut canonical_slots {
            slot.ty = crate::binary::qualify_type(&slot.ty, Some(path))?;
        }
        let mut contracts = Vec::new();
        for member in members {
            let f = function(m, member.target)?;
            let receiver = Type::Reference(ReferenceType::Context(descriptor_ref(name, version)));
            let signature = bound_signature(
                f,
                if entry.is_none() {
                    Some(&receiver)
                } else {
                    None
                },
            )?;
            contracts.push(MemberContract {
                target: member.target,
                visibility: member.visibility,
                asynchronous: f.asynchronous,
                signature: crate::binary::qualify_signature(&signature, Some(path))?,
            });
        }
        exports.push(DescriptorContract {
            identity,
            slots: canonical_slots,
            members: contracts,
            entry,
        });
    }
    Ok(exports)
}

fn verify_imports(m: &Module) -> Result<()> {
    let mut keys = BTreeSet::new();
    if m.execution.imports.len() > FORMAT_COUNT {
        return Err("execution contract count overflow".into());
    }
    for c in &m.execution.imports {
        let path = c
            .identity
            .module
            .as_ref()
            .ok_or("external descriptor requires module identity")?;
        if !m.dependencies.contains(path)
            || !valid_name(&c.identity.name)
            || !keys.insert((path, &c.identity.name, c.identity.version))
        {
            return Err("invalid or duplicate execution descriptor import".into());
        }
        if c.slots.len() > FORMAT_COUNT
            || c.members.len() > FORMAT_COUNT
            || (c.entry.is_some() && !c.slots.is_empty())
        {
            return Err("invalid execution descriptor contract shape".into());
        }
        let mut names = BTreeSet::new();
        for slot in &c.slots {
            if !valid_name(&slot.name) || !names.insert(&slot.name) {
                return Err("invalid execution contract slot".into());
            }
            verify_contract_type(m, &slot.ty)?;
        }
        let mut members = BTreeSet::new();
        for member in &c.members {
            if stdlib::reserved_id(member.target)
                || !members.insert(member.target)
                || member.signature.args.len() > crate::MAX_LOCALS
            {
                return Err("invalid execution contract member".into());
            }
            for ty in member
                .signature
                .args
                .iter()
                .chain(member.signature.result.iter())
            {
                verify_contract_type(m, ty)?;
            }
        }
        if let Some(entry) = c.entry {
            if !c
                .members
                .iter()
                .any(|f| f.target == entry && f.visibility == Visibility::Public)
            {
                return Err("invalid imported virtual stack entry".into());
            }
        }
    }
    Ok(())
}

// Contract types are already canonical in the provider's namespace; they
// must not silently acquire a new meaning in the importing module.
fn verify_contract_type(m: &Module, ty: &Type) -> Result<()> {
    m.execution.verify_type(ty)?;
    if crate::binary::qualify_type(ty, Some("_nexa_local"))? != *ty {
        return Err("unqualified execution contract reference".into());
    }
    Ok(())
}

fn descriptor_ref(name: &str, version: SymbolVersion) -> DescriptorRef {
    DescriptorRef {
        module: None,
        name: name.into(),
        version,
    }
}
fn context_type(d: &ContextDescriptor) -> Type {
    Type::Reference(ReferenceType::Context(descriptor_ref(&d.name, d.version)))
}
fn vstack_type(d: &VStackDescriptor) -> Type {
    Type::Reference(ReferenceType::VStack(descriptor_ref(&d.name, d.version)))
}
fn context_for_type<'a>(m: &'a Module, ty: &Type) -> Result<&'a ContextDescriptor> {
    m.execution
        .contexts
        .iter()
        .find(|d| context_type(d) == *ty)
        .ok_or("expected local data-context reference".into())
}
fn stack_for_type<'a>(m: &'a Module, ty: &Type) -> Result<&'a VStackDescriptor> {
    m.execution
        .vstacks
        .iter()
        .find(|d| vstack_type(d) == *ty)
        .ok_or("expected local virtual-stack reference".into())
}
fn external_contract<'a>(m: &'a Module, ty: &Type, stack: bool) -> Option<&'a DescriptorContract> {
    let id = match (ty, stack) {
        (Type::Reference(ReferenceType::Context(id)), false)
        | (Type::Reference(ReferenceType::VStack(id)), true) => id,
        _ => return None,
    };
    m.execution
        .imports
        .iter()
        .find(|c| &c.identity == id && c.entry.is_some() == stack)
}

fn slot_type(
    m: &Module,
    caller: &Function,
    receiver: &Type,
    index: u16,
    write: bool,
) -> Result<Type> {
    let (slot, authorized) = if let Some(c) = external_contract(m, receiver, false) {
        (
            c.slots.get(index as usize).ok_or("context slot index")?,
            false,
        )
    } else {
        let d = context_for_type(m, receiver)?;
        (
            d.slots.get(index as usize).ok_or("context slot index")?,
            scope_contains(&d.members, caller),
        )
    };
    let visibility = if write { slot.write } else { slot.read };
    if visibility == Visibility::Private && !authorized {
        return Err(if write {
            "private context slot write"
        } else {
            "private context slot read"
        }
        .into());
    }
    Ok(slot.ty.clone())
}

fn member_signature(
    m: &Module,
    caller: &Function,
    receiver: &Type,
    target: Id,
    stack: bool,
) -> Result<(bool, Signature)> {
    if let Some(c) = external_contract(m, receiver, stack) {
        let member = c
            .members
            .iter()
            .find(|f| f.target == target)
            .ok_or("unknown execution member")?;
        if member.visibility != Visibility::Public {
            return Err("private execution member access".into());
        }
        return Ok((member.asynchronous, member.signature.clone()));
    }
    let members = if stack {
        &stack_for_type(m, receiver)?.members
    } else {
        &context_for_type(m, receiver)?.members
    };
    member_allowed(members, caller, target)?;
    let f = function(m, target)?;
    Ok((
        f.asynchronous,
        bound_signature(f, if stack { None } else { Some(receiver) })?,
    ))
}

fn stack_entry(m: &Module, receiver: &Type) -> Result<Signature> {
    if let Some(c) = external_contract(m, receiver, true) {
        let entry = c.entry.ok_or("missing virtual stack entry")?;
        return Ok(c
            .members
            .iter()
            .find(|f| f.target == entry)
            .ok_or("missing virtual stack entry")?
            .signature
            .clone());
    }
    let d = stack_for_type(m, receiver)?;
    Ok(function(m, d.entry)?.signature.clone())
}

fn function(m: &Module, id: Id) -> Result<&Function> {
    m.functions
        .iter()
        .find(|f| f.id == id)
        .ok_or("unknown execution function".into())
}
fn scope_contains(members: &[ContextMember], f: &Function) -> bool {
    members.iter().any(|member| member.target == f.id)
}
fn member_allowed(members: &[ContextMember], caller: &Function, id: Id) -> Result<()> {
    let member = members
        .iter()
        .find(|member| member.target == id)
        .ok_or("unknown execution member")?;
    if member.visibility == Visibility::Private && !scope_contains(members, caller) {
        return Err("private execution member access".into());
    }
    // Exact bound-instance authority is checked again by the runtime.
    Ok(())
}
fn bound_signature(f: &Function, receiver: Option<&Type>) -> Result<Signature> {
    let mut sig = f.signature.clone();
    if let Some(ty) = receiver {
        if sig.args.first() != Some(ty) {
            return Err("invalid context receiver signature".into());
        }
        sig.args.remove(0);
    }
    Ok(sig)
}
fn callable(asynchronous: bool, signature: Signature) -> Type {
    Type::Reference(ReferenceType::Callable {
        asynchronous,
        signature: Arc::new(signature),
    })
}
fn pop(s: &mut Vec<Type>) -> Result<Type> {
    s.pop().ok_or("execution operand stack underflow".into())
}
fn expect(s: &mut Vec<Type>, ty: &Type) -> Result<()> {
    if pop(s)? != *ty {
        return Err("execution operand type mismatch".into());
    }
    Ok(())
}
fn check_call_mode(caller: &Function, asynchronous: bool, awaited: bool) -> Result<()> {
    if asynchronous != awaited || (awaited && !caller.asynchronous) {
        return Err("invalid async execution call".into());
    }
    Ok(())
}
// With no immediate argument count, a receiver must be uniquely identified by
// its signature and the exact stack suffix. Never guess when several fit.
fn unique_receiver<T>(mut candidates: impl Iterator<Item = (usize, T)>) -> Result<(usize, T)> {
    let candidate = candidates.next().ok_or("execution call operand mismatch")?;
    if candidates.next().is_some() {
        return Err("ambiguous execution receiver".into());
    }
    Ok(candidate)
}

/// Identify all execution instructions, including those still gated at runtime.
pub(crate) fn uses_opcode(op: &Op) -> bool {
    matches!(
        op,
        Op::ContextCreate(_)
            | Op::ContextLoad(_)
            | Op::ContextStore(_)
            | Op::RefEqual
            | Op::FunctionRef(_)
            | Op::FunctionRefImport(_)
            | Op::ContextFunctionRef(_)
            | Op::CallIndirect
            | Op::AwaitIndirect
            | Op::CallContext(_)
            | Op::AwaitContext(_)
            | Op::VStackCreate(_)
            | Op::VStackSetBudget
            | Op::VStackStart
            | Op::VStackStatus
            | Op::VStackCancel
            | Op::VStackYield
            | Op::VStackSuspend
            | Op::VStackResume
            | Op::VStackJoin
            | Op::VStackFunctionRef(_)
    )
}
/// Apply reference and execution instruction effects using local declarations
/// or exact imported contracts. External callers receive only public access.
pub(crate) fn check(m: &Module, caller: &Function, op: &Op, s: &mut Vec<Type>) -> Result<()> {
    use Op::*;
    match op {
        ContextCreate(id) => {
            let d = m
                .execution
                .contexts
                .iter()
                .find(|d| d.id == *id)
                .ok_or("unknown data context")?;
            for slot in d.slots.iter().rev() {
                expect(s, &slot.ty)?;
            }
            s.push(context_type(d));
        }
        ContextLoad(index) => {
            let receiver = pop(s)?;
            s.push(slot_type(m, caller, &receiver, *index, false)?);
        }
        ContextStore(index) => {
            let value = pop(s)?;
            let receiver = pop(s)?;
            if value != slot_type(m, caller, &receiver, *index, true)? {
                return Err("context slot type mismatch".into());
            }
        }
        RefEqual => {
            let ty = pop(s)?;
            if !matches!(&ty, Type::Reference(_)) {
                return Err("reference equality requires references".into());
            }
            expect(s, &ty)?;
            s.push(Type::Bool);
        }
        FunctionRef(id) => {
            let target = function(m, *id)?;
            if matches!(
                target.signature.args.first(),
                Some(Type::Reference(ReferenceType::StructInstance(_)))
            ) {
                return Err("struct instance method cannot be captured as a callable".into());
            }
            if target.owner.is_some() {
                return Err("component function reference is not supported".into());
            }
            let mut receiver = None;
            for d in &m.execution.contexts {
                if scope_contains(&d.members, target) {
                    if !scope_contains(&d.members, caller) {
                        return Err("unbound execution member reference".into());
                    }
                    receiver = Some(context_type(d));
                }
            }
            for d in &m.execution.vstacks {
                if scope_contains(&d.members, target) && !scope_contains(&d.members, caller) {
                    return Err("unbound execution member reference".into());
                }
            }
            s.push(callable(
                target.asynchronous,
                bound_signature(target, receiver.as_ref())?,
            ));
        }
        FunctionRefImport(id) => {
            let import = m
                .imports
                .iter()
                .find(|i| i.id == *id)
                .ok_or("unknown function reference import")?;
            if stdlib::reserved_path(&import.alias) || import.symbol_version.is_none() {
                return Err("function reference requires versioned guest import".into());
            }
            if matches!(
                import.signature.args.first(),
                Some(Type::Reference(ReferenceType::StructInstance(_)))
            ) {
                return Err("struct instance method cannot be captured as a callable".into());
            }
            s.push(callable(import.asynchronous, import.signature.clone()));
        }
        ContextFunctionRef(id) => {
            let receiver = pop(s)?;
            let (asynchronous, signature) = member_signature(m, caller, &receiver, *id, false)?;
            s.push(callable(asynchronous, signature));
        }
        CallIndirect | AwaitIndirect => {
            let awaited = matches!(op, AwaitIndirect);
            let (index, (asynchronous, signature)) =
                unique_receiver(s.iter().enumerate().filter_map(|(i, ty)| {
                    let Type::Reference(ReferenceType::Callable {
                        asynchronous,
                        signature,
                    }) = ty
                    else {
                        return None;
                    };
                    if s[i + 1..] == signature.args[..] {
                        Some((i, (*asynchronous, signature.clone())))
                    } else {
                        None
                    }
                }))?;
            check_call_mode(caller, asynchronous, awaited)?;
            s.truncate(index);
            s.extend(signature.result.iter().cloned());
        }
        CallContext(id) | AwaitContext(id) => {
            // Locate the typed receiver by the member's exact argument suffix.
            // Keep visibility errors for the unique matching receiver.
            let (index, receiver) = unique_receiver(s.iter().enumerate().filter_map(|(i, ty)| {
                let signature = if let Some(c) = external_contract(m, ty, false) {
                    c.members
                        .iter()
                        .find(|f| f.target == *id)?
                        .signature
                        .clone()
                } else {
                    let d = context_for_type(m, ty).ok()?;
                    if !d.members.iter().any(|f| f.target == *id) {
                        return None;
                    }
                    bound_signature(function(m, *id).ok()?, Some(ty)).ok()?
                };
                (s[i + 1..] == signature.args[..]).then_some((i, ty.clone()))
            }))?;
            let (asynchronous, signature) = member_signature(m, caller, &receiver, *id, false)?;
            check_call_mode(caller, asynchronous, matches!(op, AwaitContext(_)))?;
            s.truncate(index);
            s.extend(signature.result);
        }
        VStackCreate(id) => {
            let d = m
                .execution
                .vstacks
                .iter()
                .find(|d| d.id == *id)
                .ok_or("unknown virtual stack")?;
            s.push(vstack_type(d));
        }
        VStackSetBudget => {
            expect(s, &Type::Int)?;
            expect(s, &Type::Int)?;
            stack_entry(m, &pop(s)?)?;
        }
        VStackStart => {
            let (index, _) = unique_receiver(s.iter().enumerate().filter_map(|(i, ty)| {
                let entry = stack_entry(m, ty).ok()?;
                (s[i + 1..] == entry.args[..]).then_some((i, ()))
            }))?;
            s.truncate(index);
        }
        VStackStatus => {
            stack_entry(m, &pop(s)?)?;
            s.push(Type::Int);
        }
        VStackCancel | VStackSuspend | VStackResume => {
            stack_entry(m, &pop(s)?)?;
        }
        VStackYield => {
            if !caller.asynchronous {
                return Err("yield requires async execution".into());
            }
            // Whether this path is executing in a started stack is a runtime check.
        }
        VStackJoin => {
            if !caller.asynchronous {
                return Err("join requires async execution".into());
            }
            let entry = stack_entry(m, &pop(s)?)?;
            s.extend(entry.result);
        }
        VStackFunctionRef(id) => {
            let receiver = pop(s)?;
            let (asynchronous, signature) = member_signature(m, caller, &receiver, *id, true)?;
            s.push(callable(asynchronous, signature));
        }
        _ => return Err("not an execution instruction".into()),
    }
    Ok(())
}

/// Structural validation shared by both the encoder and decoder. A descriptor
/// grants no access to existing direct calls, exports, UI routes or host APIs.
pub(crate) fn verify(m: &Module) -> Result<()> {
    verify_imports(m)?;
    let declarations = &m.execution;
    if declarations.is_empty() {
        return Ok(());
    }
    if declarations.contexts.len() > FORMAT_COUNT || declarations.vstacks.len() > FORMAT_COUNT {
        return Err("execution descriptor count overflow".into());
    }
    let functions_by_id: BTreeMap<_, _> = m.functions.iter().map(|f| (f.id, f)).collect();
    let mut ids = BTreeSet::new();
    let mut names = BTreeSet::new();
    let mut members = BTreeMap::new();
    for (id, name, version, functions) in declarations
        .contexts
        .iter()
        .map(|d| (d.id, d.name.as_str(), d.version, d.members.as_slice()))
        .chain(
            declarations
                .vstacks
                .iter()
                .map(|d| (d.id, d.name.as_str(), d.version, d.members.as_slice())),
        )
    {
        if !valid_name(name)
            || stdlib::reserved_id(id)
            || !ids.insert(id)
            || !names.insert((name, version))
        {
            return Err("invalid or duplicate execution descriptor".into());
        }
        if functions.len() > FORMAT_COUNT {
            return Err("execution member count overflow".into());
        }
        for member in functions {
            let f = functions_by_id
                .get(&member.target)
                .ok_or("unknown execution member function")?;
            if f.owner.is_some() || f.exported || members.insert(member.target, id).is_some() {
                return Err("invalid or duplicate execution member function".into());
            }
        }
    }
    for d in &declarations.contexts {
        if d.slots.len() > FORMAT_COUNT {
            return Err("context slot count overflow".into());
        }
        let mut slots = BTreeSet::new();
        for member in &d.members {
            let f = function(m, member.target)?;
            bound_signature(f, Some(&context_type(d)))?;
        }
        for slot in &d.slots {
            if !valid_name(&slot.name) || !slots.insert(slot.name.as_str()) {
                return Err("invalid or duplicate context slot".into());
            }
            declarations.verify_type(&slot.ty)?;
        }
    }
    for d in &declarations.vstacks {
        if !d
            .members
            .iter()
            .any(|member| member.target == d.entry && member.visibility == Visibility::Public)
        {
            return Err("invalid virtual stack entry".into());
        }
    }
    if declarations.events.len() > FORMAT_COUNT {
        return Err("module event count overflow".into());
    }
    let mut event_names = BTreeSet::new();
    let mut event_handlers = BTreeSet::new();
    for event in &declarations.events {
        if !valid_name(&event.name)
            || event.id != ModuleEvent::identity(event.source.as_deref(), &event.name)
            || stdlib::reserved_id(event.id)
            || !ids.insert(event.id)
            || !event_names.insert((&event.source, &event.name))
            || event
                .source
                .as_ref()
                .is_some_and(|path| event.exported || !m.dependencies.contains(path))
            || event.args.len() > crate::MAX_LOCALS
            || event.handlers.len() > FORMAT_COUNT
            || m.ui.as_ref().is_some_and(|view| {
                view.components
                    .iter()
                    .any(|c| c.events.iter().any(|e| e.id == event.id))
            })
        {
            return Err("invalid or duplicate module event".into());
        }
        for ty in &event.args {
            declarations.verify_type(ty)?;
        }
        for handler in &event.handlers {
            let f = functions_by_id
                .get(handler)
                .ok_or("unknown module event handler")?;
            if f.owner.is_some()
                || f.exported
                || f.signature.result.is_some()
                || f.signature.args != event.args
                || members.contains_key(handler)
                || !event_handlers.insert(*handler)
            {
                return Err("invalid module event handler".into());
            }
        }
    }
    // Instance events are declarations only, never module-event dispatch targets.
    if declarations.struct_events.len() > FORMAT_COUNT {
        return Err("struct event owner count overflow".into());
    }
    let mut owners = BTreeSet::new();
    for group in &declarations.struct_events {
        let Type::Struct(owner, fields) = &group.owner else {
            return Err("struct event owner must be a struct".into());
        };
        declarations.verify_type(&group.owner)?;
        let imported = struct_event_group_import(m, group);
        if !owners.insert(owner.as_str())
            || (group.events.is_empty() && imported.is_none())
            || group.events.len() > FORMAT_COUNT
        {
            return Err("invalid or duplicate struct event owner".into());
        }
        // Imported groups carry only the public event contracts. The linker
        // independently compares them with the defining library.
        if let Some(imported) = imported {
            if imported.contract.interface
                || !struct_event_matches_type(group, &imported.contract.ty)
                || group.events.iter().any(|event| !event.exported)
            {
                return Err("invalid imported struct event contract".into());
            }
        }
        let contract_name = struct_event_contract_name(group);
        let mut public = false;
        for exported in &m.type_exports {
            if matches!(&exported.ty, Type::Struct(name, _) if name == contract_name) {
                if exported.interface || !struct_event_matches_type(group, &exported.ty) {
                    return Err("struct event owner contract mismatch".into());
                }
                public = true;
            }
        }
        if let Some(specialization) = &group.specialization {
            if specialization.args.is_empty()
                || specialization.args.len() > crate::MAX_LOCALS
                || (!public && imported.is_none())
                || (public && imported.is_some())
            {
                return Err("invalid public generic struct event specialization".into());
            }
            for ty in &specialization.args {
                if ty.contains_reference() {
                    return Err("execution references in public generic event arguments".into());
                }
                declarations.verify_type(ty)?;
            }
        }
        let mut event_names = BTreeSet::new();
        for event in &group.events {
            if !valid_name(&event.name)
                || event.name.starts_with("_nexa_")
                || !event_names.insert(event.name.as_str())
                || fields.iter().any(|(name, _)| name == &event.name)
                || event.args.len() > crate::MAX_LOCALS
            {
                return Err("invalid, duplicate or conflicting struct event".into());
            }
            for ty in &event.args {
                declarations.verify_type(ty)?;
            }
        }
    }
    // Existing direct calls cannot acquire a protected receiver implicitly from
    // an unrelated scope. Runtime checks require the exact bound instance.
    for f in &m.functions {
        for op in &f.code {
            match op {
                crate::Op::Call(target)
                | crate::Op::AwaitCall(target)
                | crate::Op::DeferCall(target) => {
                    if members
                        .get(target)
                        .is_some_and(|scope| members.get(&f.id) != Some(scope))
                    {
                        return Err("unbound execution member call".into());
                    }
                }
                crate::Op::ScheduleTimer(target)
                | crate::Op::CancelTimer(target)
                | crate::Op::CancelTask(target) => {
                    if members.contains_key(target) {
                        return Err("execution member cannot be an ordinary callback".into());
                    }
                }
                _ => {}
            }
        }
    }
    Ok(())
}
