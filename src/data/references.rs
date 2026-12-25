//! VM-owned opaque reference allocations and iterative tracing.
// Parts of this module serve only the native backend, which Beta 2 does not compile.
#![cfg_attr(not(feature = "native-execution"), allow(dead_code))]
use super::{LiveReference, ReferenceType, Type, Value};
use crate::native_abi::storage::Storage;
use crate::{
    linker::Target,
    scheduler::{ReadyKey, ReadyOrder},
    vm::{memory::MemoryAccount, security::SecurityContext, StackBudget},
    Result,
};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

// Ready tickets preserve start order, independently of allocation identity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StackControl {
    Created(StackBudget),
    Runnable(ReadyKey, StackBudget),
    Running,
    Waiting,
    SuspendedReady(StackBudget),
    SuspendedRunning,
    SuspendedWaiting,
    Completed(u64),
    Failed(u64),
    Cancelled(u64),
}

/// Instance subscriptions are ordinary arena metadata. A stack key is a
/// non-owning identity: a subscription must not keep its owner stack alive.
#[derive(Clone)]
struct StructInstance {
    storage: Arc<Storage>,
    stack: Option<u64>,
    handlers: Vec<(u64, Target)>,
}

#[derive(Clone)]
struct Allocation {
    ty: ReferenceType,
    values: Vec<Value>,
    callable: Option<Target>,
    stack: Option<StackControl>,
    security: Option<SecurityContext>,
    #[cfg(not(feature = "without-info"))]
    stack_parent: u64,
    instance: Option<StructInstance>,
}

impl Allocation {
    fn roots(&self) -> impl Iterator<Item = &Value> {
        self.values.iter().chain(
            self.instance
                .iter()
                .flat_map(|instance| instance.storage.handles().iter()),
        )
    }
}

// Only the exclusive, uncommitted turn may change allocations. Keep the
// original cells on the first write; later writes need no additional snapshot.
struct TurnJournal {
    before: u64,
    old: BTreeMap<u64, Allocation>,
}

/// Borrowed native resolution, internal to the VM. No arena identity is minted
/// and no host address or mutable storage is returned to guest code.
#[derive(Debug)]
pub(crate) enum NativeReference<'a> {
    Null,
    Dynamic(&'a Value),
    Reference {
        identity: &'a Value,
        values: &'a [Value],
    },
    Struct {
        identity: &'a Value,
        storage: &'a Storage,
    },
}

/// One identity domain per VM. Allocation IDs never wrap or get recycled.
#[derive(Default)]
pub(crate) struct ReferenceArena {
    owner: Arc<()>,
    last: u64,
    order: ReadyOrder,
    allocations: BTreeMap<u64, Allocation>,
    // Ordinary programs need no extra allocation scan at turn boundaries.
    scoped_instances_used: bool,
    journal: Option<TurnJournal>,
}

impl ReferenceArena {
    pub(crate) fn with_order(order: ReadyOrder) -> Self {
        Self {
            order,
            ..Self::default()
        }
    }

    // Ready and terminal changes made inside an exclusive turn are provisional.
    // Reissue their epochs at the commit boundary, in instruction order, so
    // host work enqueued during a quantum pause is not overtaken by staged work.
    // A failed commit restores the previous controls through the existing journal.
    pub(crate) fn prepare_publication(&mut self) -> Result<()> {
        let Some(journal) = &self.journal else {
            return Ok(());
        };
        let mut staged = Vec::new();
        for (&id, entry) in &self.allocations {
            if id <= journal.before
                && journal
                    .old
                    .get(&id)
                    .is_none_or(|old| old.stack == entry.stack)
            {
                continue;
            }
            let epoch = match entry.stack {
                Some(
                    StackControl::Runnable((epoch, 0), _)
                    | StackControl::Completed(epoch)
                    | StackControl::Failed(epoch)
                    | StackControl::Cancelled(epoch),
                ) => epoch,
                _ => continue,
            };
            staged.push((epoch, id));
        }
        staged.sort_unstable();
        for (_, id) in staged {
            let epoch = self.order.next()?;
            let entry = self
                .allocations
                .get_mut(&id)
                .ok_or("missing staged stack")?;
            entry.stack = match entry.stack {
                Some(StackControl::Runnable(_, budget)) => {
                    Some(StackControl::Runnable((epoch, 0), budget))
                }
                Some(StackControl::Completed(_)) => Some(StackControl::Completed(epoch)),
                Some(StackControl::Failed(_)) => Some(StackControl::Failed(epoch)),
                Some(StackControl::Cancelled(_)) => Some(StackControl::Cancelled(epoch)),
                _ => return Err("invalid staged stack control".into()),
            };
        }
        Ok(())
    }

    pub(crate) fn terminal_epoch(&self, value: &Value) -> Result<Option<u64>> {
        Ok(match self.stack_control(value)? {
            StackControl::Completed(epoch)
            | StackControl::Failed(epoch)
            | StackControl::Cancelled(epoch) => Some(epoch),
            _ => None,
        })
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.allocations.is_empty()
    }

    pub(crate) fn turn_active(&self) -> bool {
        self.journal.is_some()
    }

    /// A resumed exclusive turn retains its original journal.
    pub(crate) fn begin_turn(&mut self) {
        if self.journal.is_none() {
            self.journal = Some(TurnJournal {
                before: self.last,
                old: BTreeMap::new(),
            });
        }
    }

    pub(crate) fn commit_turn(&mut self) {
        self.journal = None;
        self.clear_ended_instance_handlers();
    }

    pub(crate) fn rollback_turn(&mut self) {
        if let Some(mut journal) = self.journal.take() {
            self.allocations.retain(|id, _| *id <= journal.before);
            self.allocations.append(&mut journal.old);
        }
        // Never rewind last: rejected or rolled-back identities stay stale.
    }

    /// Undo admission of the most recently allocated, unpublished handle.
    pub(crate) fn discard_unpublished(&mut self, value: &Value) -> Result<()> {
        let Value::LiveReference(reference) = value else {
            return Err("invalid unpublished reference".into());
        };
        self.resolve(reference)?;
        if reference.allocation != self.last
            || self
                .journal
                .as_ref()
                .is_some_and(|j| reference.allocation <= j.before)
        {
            return Err("not a new reference allocation".into());
        }
        self.allocations.remove(&reference.allocation);
        Ok(())
    }

    fn resolve(&self, reference: &LiveReference) -> Result<&Allocation> {
        if !Arc::ptr_eq(&self.owner, &reference.owner) {
            return Err("foreign execution reference".into());
        }
        let entry = self
            .allocations
            .get(&reference.allocation)
            .ok_or("stale execution reference")?;
        if entry.ty != reference.ty {
            return Err("execution reference type mismatch".into());
        }
        Ok(entry)
    }

    /// Verify a borrowed bridge reference against the actual arena and stack.
    /// No new identity or root is created by a bridge grant.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn bridge_validate(&self, value: &Value, stack: Option<&Value>) -> Result<()> {
        value.validate()?;
        if !value.ty().contains_reference() {
            return Err("expected NBP reference-bearing value".into());
        }
        self.validate_reference_scope(value, stack)
    }

    pub(crate) fn validate_reference_scope(
        &self,
        value: &Value,
        stack: Option<&Value>,
    ) -> Result<()> {
        let mut pending = vec![value];
        while let Some(value) = pending.pop() {
            match value {
                Value::LiveReference(reference) => {
                    let entry = self.resolve(reference)?;
                    if entry.instance.is_some() {
                        self.instance_entry(value, stack)?;
                    }
                }
                Value::Tuple(_, items) => pending.extend(items.iter()),
                Value::Sequence(_, items) => pending.extend(items.iter()),
                Value::Record(_, storage) => pending.extend(storage.handles()),
                Value::Map(_, items) => {
                    for (key, value) in items.iter() {
                        pending.push(key);
                        pending.push(value);
                    }
                }
                Value::Optional(_, Some(value)) => pending.push(value.as_ref()),
                _ => {}
            }
        }
        Ok(())
    }

    /// Resolve a typed ABI handle using the existing ownership and stack rules.
    /// Dynamic values may themselves contain live references. Validate those
    /// edges before lending their payload, without following reference cycles.
    pub(crate) fn native_resolve<'a>(
        &'a self,
        value: &'a Value,
        stack: Option<&Value>,
    ) -> Result<NativeReference<'a>> {
        value.validate()?;
        self.validate_reference_scope(value, stack)?;
        match value {
            Value::LiveReference(reference) => {
                let entry = self.resolve(reference)?;
                if let Some(instance) = &entry.instance {
                    for edge in instance.storage.handles() {
                        self.validate_reference_scope(edge, stack)?;
                    }
                    Ok(NativeReference::Struct {
                        identity: value,
                        storage: instance.storage.as_ref(),
                    })
                } else {
                    let values = self.values(value)?;
                    for edge in values {
                        self.validate_reference_scope(edge, stack)?;
                    }
                    Ok(NativeReference::Reference {
                        identity: value,
                        values,
                    })
                }
            }
            Value::String(_)
            | Value::Error(_)
            | Value::Sequence(Type::Slice(_), _)
            | Value::Map(..) => Ok(NativeReference::Dynamic(value)),
            _ => Err("invalid native handle value".into()),
        }
    }

    // No allocation entry point is exposed to the host.
    pub(crate) fn allocate(&mut self, ty: ReferenceType, values: Vec<Value>) -> Result<Value> {
        if matches!(&ty, ReferenceType::StructInstance(_)) {
            return Err("struct instance requires scoped allocation".into());
        }
        self.allocate_entry(ty, values, None)
    }

    fn allocate_entry(
        &mut self,
        ty: ReferenceType,
        values: Vec<Value>,
        instance: Option<StructInstance>,
    ) -> Result<Value> {
        Type::Reference(ty.clone()).validate()?;
        self.validate_edges(&values)?;
        let id = self
            .last
            .checked_add(1)
            .ok_or("execution reference identity exhausted")?;
        let stack = if matches!(&ty, ReferenceType::VStack(_)) {
            if !values.is_empty() {
                return Err("unstarted virtual stack has no values".into());
            }
            Some(StackControl::Created(StackBudget::default()))
        } else {
            None
        };
        let security = stack.is_some().then(SecurityContext::default);
        self.allocations.insert(
            id,
            Allocation {
                ty: ty.clone(),
                values,
                callable: None,
                stack,
                security,
                #[cfg(not(feature = "without-info"))]
                stack_parent: 0,
                instance,
            },
        );
        self.last = id;
        Ok(Value::LiveReference(LiveReference {
            owner: self.owner.clone(),
            allocation: id,
            ty,
        }))
    }

    // Only active V-Stacks can own new instances. Root-stack identities are
    // represented by None; no implicit bridge between stacks is allowed.
    fn instance_scope(&self, stack: Option<&Value>) -> Result<Option<u64>> {
        match stack {
            None => Ok(None),
            Some(stack) => {
                if !Self::active_stack(Some(self.stack_control(stack)?)) {
                    return Err("struct event stack is not active".into());
                }
                Ok(Some(self.stack_key(stack)?))
            }
        }
    }

    /// Allocate an identity independent of the immutable record payload.
    /// Callers must resolve the owner's verified event contracts first.
    #[cfg(any(test, not(feature = "without-events-struct")))]
    pub(crate) fn allocate_struct_instance(
        &mut self,
        record: Value,
        stack: Option<&Value>,
    ) -> Result<Value> {
        let owner = record.ty();
        let Value::Record(_, storage) = &record else {
            return Err("struct instance requires a record value".into());
        };
        let scope = self.instance_scope(stack)?;
        self.validate_edges(std::slice::from_ref(&record))?;
        let storage = storage.clone();
        let handle = self.allocate_entry(
            ReferenceType::StructInstance(Arc::new(owner)),
            vec![],
            Some(StructInstance {
                storage,
                stack: scope,
                handlers: vec![],
            }),
        )?;
        self.scoped_instances_used |= scope.is_some();
        Ok(handle)
    }

    fn instance_entry(&self, value: &Value, stack: Option<&Value>) -> Result<(u64, &Allocation)> {
        let scope = self.instance_scope(stack)?;
        let Value::LiveReference(reference) = value else {
            return Err("invalid struct instance reference".into());
        };
        let entry = self.resolve(reference)?;
        let instance = entry.instance.as_ref().ok_or("expected struct instance")?;
        if instance.stack != scope {
            return Err("struct instance belongs to a different stack".into());
        }
        Ok((reference.allocation, entry))
    }

    /// Read the record without changing its identity or subscriptions.
    #[cfg(any(test, not(feature = "without-events-struct")))]
    pub(crate) fn struct_instance_record(
        &self,
        value: &Value,
        stack: Option<&Value>,
    ) -> Result<Value> {
        let storage = &self
            .instance_entry(value, stack)?
            .1
            .instance
            .as_ref()
            .ok_or("expected struct instance")?
            .storage;
        Ok(Value::Record(storage.ty().clone(), storage.clone()))
    }

    /// A language-level copy receives a fresh identity and no subscriptions.
    #[cfg(any(test, not(feature = "without-events-struct")))]
    pub(crate) fn copy_struct_instance(
        &mut self,
        value: &Value,
        stack: Option<&Value>,
    ) -> Result<Value> {
        let record = self.struct_instance_record(value, stack)?;
        self.allocate_struct_instance(record, stack)
    }

    fn journal_instance(&mut self, id: u64) -> Result<&mut Allocation> {
        let entry = self
            .allocations
            .get_mut(&id)
            .ok_or("stale struct instance")?;
        if let Some(journal) = &mut self.journal {
            if id <= journal.before && !journal.old.contains_key(&id) {
                journal.old.insert(id, entry.clone());
            }
        }
        Ok(entry)
    }

    /// Field updates replace the immutable record while retaining identity.
    #[cfg(any(test, not(feature = "without-events-struct")))]
    pub(crate) fn replace_struct_instance_record(
        &mut self,
        value: &Value,
        record: Value,
        stack: Option<&Value>,
    ) -> Result<()> {
        let (id, entry) = self.instance_entry(value, stack)?;
        let ReferenceType::StructInstance(owner) = &entry.ty else {
            return Err("expected struct instance".into());
        };
        let Value::Record(ty, storage) = &record else {
            return Err("struct instance record type mismatch".into());
        };
        if ty != owner.as_ref() {
            return Err("struct instance record type mismatch".into());
        }
        self.validate_edges(std::slice::from_ref(&record))?;
        let storage = storage.clone();
        self.journal_instance(id)?
            .instance
            .as_mut()
            .ok_or("expected struct instance")?
            .storage = storage;
        Ok(())
    }

    /// Registration order is preserved; event indices and targets must already
    /// have been checked against the verified owner contract by the VM.
    #[cfg(any(test, not(feature = "without-events-struct")))]
    pub(crate) fn subscribe_struct_instance(
        &mut self,
        value: &Value,
        event: u64,
        target: Target,
        stack: Option<&Value>,
    ) -> Result<()> {
        let (id, _) = self.instance_entry(value, stack)?;
        let handlers = &mut self
            .journal_instance(id)?
            .instance
            .as_mut()
            .ok_or("expected struct instance")?
            .handlers;
        handlers
            .try_reserve(1)
            .map_err(|_| "struct event handler allocation failed")?;
        handlers.push((event, target));
        Ok(())
    }

    /// Account for an append and the first-write rollback snapshot before the
    /// VM admits a new registration. Shared record payloads remain deduplicated.
    #[cfg(any(test, not(feature = "without-events-struct")))]
    pub(crate) fn account_struct_subscription(
        &self,
        value: &Value,
        stack: Option<&Value>,
        account: &mut MemoryAccount,
    ) -> Result<()> {
        let (id, entry) = self.instance_entry(value, stack)?;
        account.add(32)?;
        self.account_instance_snapshot(id, entry, account)
    }

    // Native writes use the same first-write snapshot as subscriptions. The
    // caller accounts for the replacement payload separately, before mutation.
    #[cfg(any(test, not(feature = "without-events-struct")))]
    pub(crate) fn account_native_instance_snapshot(
        &self,
        value: &Value,
        stack: Option<&Value>,
        account: &mut MemoryAccount,
    ) -> Result<()> {
        if !self.turn_active() {
            return Err("native mutation requires active turn".into());
        }
        let (id, entry) = self.instance_entry(value, stack)?;
        self.account_instance_snapshot(id, entry, account)
    }

    #[cfg(any(test, not(feature = "without-events-struct")))]
    fn account_instance_snapshot(
        &self,
        id: u64,
        entry: &Allocation,
        account: &mut MemoryAccount,
    ) -> Result<()> {
        if self
            .journal
            .as_ref()
            .is_some_and(|j| id <= j.before && !j.old.contains_key(&id))
        {
            account.add(160)?;
            account.slots(
                entry
                    .instance
                    .as_ref()
                    .ok_or("expected struct instance")?
                    .handlers
                    .len(),
                32,
            )?;
            account.native_storage(
                &entry
                    .instance
                    .as_ref()
                    .ok_or("expected struct instance")?
                    .storage,
            )?;
        }
        Ok(())
    }

    #[cfg(any(test, not(feature = "without-events-struct")))]
    pub(crate) fn struct_instance_handlers(
        &self,
        value: &Value,
        event: u64,
        stack: Option<&Value>,
    ) -> Result<Vec<Target>> {
        let (_, entry) = self.instance_entry(value, stack)?;
        Ok(entry
            .instance
            .as_ref()
            .ok_or("expected struct instance")?
            .handlers
            .iter()
            .filter_map(|(index, target)| (*index == event).then_some(*target))
            .collect())
    }

    // Terminal stack transitions discard registrations only after commit. If a
    // guest retains a handle elsewhere, it still cannot use that stack's events.
    fn clear_ended_instance_handlers(&mut self) {
        if self.journal.is_some() || !self.scoped_instances_used {
            return;
        }
        // Avoid allocating a separate stack index when no registrations remain.
        if !self.allocations.values().any(|entry| {
            entry
                .instance
                .as_ref()
                .is_some_and(|i| i.stack.is_some() && !i.handlers.is_empty())
        }) {
            return;
        }
        let active: BTreeSet<u64> = self
            .allocations
            .iter()
            .filter_map(|(&id, entry)| Self::active_stack(entry.stack).then_some(id))
            .collect();
        for entry in self.allocations.values_mut() {
            if let Some(instance) = &mut entry.instance {
                if instance.stack.is_some_and(|id| !active.contains(&id)) {
                    instance.handlers = Vec::new();
                }
            }
        }
    }

    pub(crate) fn values(&self, value: &Value) -> Result<&[Value]> {
        let Value::LiveReference(reference) = value else {
            return Err("null or invalid execution reference".into());
        };
        let entry = self.resolve(reference)?;
        if entry.instance.is_some() {
            return Err("struct instance requires scoped access".into());
        }
        Ok(&entry.values)
    }

    /// Security state is shared with the journal but never rolled back.
    pub(crate) fn stack_security(&self, value: &Value) -> Result<SecurityContext> {
        let Value::LiveReference(reference) = value else {
            return Err("null or invalid virtual stack reference".into());
        };
        self.resolve(reference)?
            .security
            .clone()
            .ok_or_else(|| "expected virtual stack reference".into())
    }

    fn stack_control(&self, value: &Value) -> Result<StackControl> {
        let Value::LiveReference(reference) = value else {
            return Err("null or invalid execution reference".into());
        };
        self.resolve(reference)?
            .stack
            .ok_or_else(|| "expected virtual stack reference".into())
    }

    // The exclusive turn journal also records the first change of stack
    // metadata. Other tasks can observe it only after the turn commits.
    fn update_stack(
        &mut self,
        value: &Value,
        next: StackControl,
        values: Vec<Value>,
    ) -> Result<()> {
        self.stack_control(value)?;
        self.validate_edges(&values)?;
        let Value::LiveReference(reference) = value else {
            return Err("invalid virtual stack reference".into());
        };
        let id = reference.allocation;
        let entry = self
            .allocations
            .get_mut(&id)
            .ok_or("stale virtual stack reference")?;
        if let Some(journal) = &mut self.journal {
            if id <= journal.before && !journal.old.contains_key(&id) {
                journal.old.insert(id, entry.clone());
            }
        }
        entry.stack = Some(next);
        entry.values = values;
        if matches!(
            next,
            StackControl::Completed(_) | StackControl::Failed(_) | StackControl::Cancelled(_)
        ) {
            self.clear_ended_instance_handlers();
        }
        Ok(())
    }

    fn update_stack_control(&mut self, value: &Value, next: StackControl) -> Result<()> {
        if self.stack_control(value)? == next {
            return Ok(());
        }
        self.update_stack(value, next, vec![])
    }

    pub(crate) fn stack_budget(&self, value: &Value) -> Result<StackBudget> {
        match self.stack_control(value)? {
            StackControl::Created(budget) => Ok(budget),
            _ => Err("virtual stack can only start once".into()),
        }
    }

    pub(crate) fn start_stack(&mut self, value: &Value, args: Vec<Value>) -> Result<()> {
        let budget = self.stack_budget(value)?;
        let ticket = (self.order.next()?, 0);
        self.update_stack(value, StackControl::Runnable(ticket, budget), args)?;
        Ok(())
    }

    // Stable continuation keys are allocation identities, not FIFO tickets.
    // Suspending and resuming can change the ready ticket without moving frames.
    #[cfg(not(feature = "without-info"))]
    pub(crate) fn set_stack_parent(&mut self, value: &Value, parent: u64) -> Result<()> {
        let key = self.stack_key(value)?;
        if key != self.last || self.journal.as_ref().is_some_and(|j| key <= j.before) {
            return Err("not a new virtual stack".into());
        }
        self.allocations
            .get_mut(&key)
            .ok_or("missing virtual stack")?
            .stack_parent = parent;
        Ok(())
    }

    #[cfg(not(feature = "without-info"))]
    pub(crate) fn stack_parent(&self, value: &Value) -> Result<u64> {
        let key = self.stack_key(value)?;
        Ok(self
            .allocations
            .get(&key)
            .ok_or("missing virtual stack")?
            .stack_parent)
    }

    pub(crate) fn stack_key(&self, value: &Value) -> Result<u64> {
        self.stack_control(value)?;
        let Value::LiveReference(reference) = value else {
            return Err("invalid virtual stack reference".into());
        };
        Ok(reference.allocation)
    }

    pub(crate) fn suspend_stack(&mut self, value: &Value) -> Result<()> {
        let (next, args) = match self.stack_control(value)? {
            StackControl::Runnable(_, budget) => (
                StackControl::SuspendedReady(budget),
                self.values(value)?.to_vec(),
            ),
            StackControl::Running => (StackControl::SuspendedRunning, vec![]),
            StackControl::Waiting => (StackControl::SuspendedWaiting, vec![]),
            _ => return Err("virtual stack cannot be suspended in its current state".into()),
        };
        self.update_stack(value, next, args)
    }

    pub(crate) fn resume_stack(&mut self, value: &Value) -> Result<()> {
        match self.stack_control(value)? {
            StackControl::SuspendedReady(budget) => {
                let ticket = (self.order.next()?, 0);
                let args = self.values(value)?.to_vec();
                self.update_stack(value, StackControl::Runnable(ticket, budget), args)?;
                Ok(())
            }
            StackControl::SuspendedWaiting => {
                self.update_stack_control(value, StackControl::Waiting)
            }
            _ => Err("virtual stack is not suspended".into()),
        }
    }

    // A host response can resolve an await while its stack is suspended.
    // Retain the continuation, but do not make it executable until resume.
    pub(crate) fn resolve_suspended_wait(
        &mut self,
        value: &Value,
        budget: StackBudget,
    ) -> Result<()> {
        if self.stack_control(value)? != StackControl::SuspendedWaiting {
            return Err("virtual stack has no suspended wait".into());
        }
        self.update_stack_control(value, StackControl::SuspendedReady(budget))
    }

    // Join resolution preserves explicit suspension; otherwise it becomes ready
    // at the target's terminal epoch. Already resolved continuations stay ordered.
    pub(crate) fn resolve_join_wait(
        &mut self,
        value: &Value,
        budget: StackBudget,
        ticket: ReadyKey,
    ) -> Result<()> {
        match self.stack_control(value)? {
            StackControl::SuspendedWaiting => self.resolve_suspended_wait(value, budget),
            StackControl::Waiting => {
                self.update_stack_control(value, StackControl::Runnable(ticket, budget))
            }
            _ => Ok(()),
        }
    }

    // A yielded continuation receives a fresh ticket in the same FIFO as new
    // starts unless it explicitly suspended itself. Return its stable key.
    pub(crate) fn yield_stack(
        &mut self,
        value: &Value,
        budget: StackBudget,
    ) -> Result<Option<u64>> {
        let key = self.stack_key(value)?;
        match self.stack_control(value)? {
            StackControl::Cancelled(_) => return Ok(None),
            StackControl::SuspendedRunning => {
                self.update_stack_control(value, StackControl::SuspendedReady(budget))?;
            }
            StackControl::Running => {
                let ticket = (self.order.next()?, 0);
                self.update_stack_control(value, StackControl::Runnable(ticket, budget))?;
            }
            _ => return Err("virtual stack is not running".into()),
        }
        Ok(Some(key))
    }

    pub(crate) fn first_ready(&self) -> Option<ReadyKey> {
        if self.journal.is_some() {
            return None;
        }
        self.allocations
            .values()
            .filter_map(|entry| match entry.stack {
                Some(StackControl::Runnable(ticket, _)) => Some(ticket),
                _ => None,
            })
            .min()
    }

    // Only the host poll boundary may dispatch committed ready work. The arena's
    // ready records are the queue, and their arguments are ordinary trace edges.
    pub(crate) fn next_stack(&self) -> Option<(Value, StackBudget, Vec<Value>, ReadyKey)> {
        if self.journal.is_some() {
            return None;
        }
        self.allocations
            .iter()
            .filter_map(|(&id, entry)| {
                let Some(StackControl::Runnable(ticket, budget)) = entry.stack else {
                    return None;
                };
                Some((ticket, id, entry, budget))
            })
            .min_by_key(|(ticket, ..)| *ticket)
            .map(|(ticket, allocation, entry, budget)| {
                let value = Value::LiveReference(LiveReference {
                    owner: self.owner.clone(),
                    allocation,
                    ty: entry.ty.clone(),
                });
                (value, budget, entry.values.clone(), ticket)
            })
    }

    pub(crate) fn running_stack(&mut self, value: &Value) -> Result<()> {
        if !matches!(
            self.stack_control(value)?,
            StackControl::Runnable(..) | StackControl::Running | StackControl::Waiting
        ) {
            return Err("virtual stack is not executable".into());
        }
        self.update_stack_control(value, StackControl::Running)
    }

    pub(crate) fn wait_stack(&mut self, value: &Value) -> Result<()> {
        if matches!(self.stack_control(value)?, StackControl::Cancelled(_)) {
            return Ok(());
        }
        self.update_stack_control(value, StackControl::Waiting)
    }

    pub(crate) fn complete_stack(&mut self, value: &Value, result: Option<Value>) -> Result<()> {
        if matches!(self.stack_control(value)?, StackControl::Cancelled(_)) {
            return Ok(());
        }
        let epoch = self.order.next()?;
        self.update_stack(
            value,
            StackControl::Completed(epoch),
            result.into_iter().collect(),
        )
    }

    pub(crate) fn fail_stack(&mut self, value: &Value) -> Result<()> {
        if matches!(
            self.stack_control(value)?,
            StackControl::Completed(_) | StackControl::Cancelled(_) | StackControl::Failed(_)
        ) {
            return Ok(());
        }
        let epoch = self.order.next()?;
        self.update_stack_control(value, StackControl::Failed(epoch))
    }

    pub(crate) fn store_stack_failure(&mut self, value: &Value, detail: Value) -> Result<()> {
        let StackControl::Failed(epoch) = self.stack_control(value)? else {
            return Ok(());
        };
        self.update_stack(value, StackControl::Failed(epoch), vec![detail])
    }

    pub(crate) fn set_stack_budget(&mut self, value: &Value, budget: StackBudget) -> Result<()> {
        if !matches!(self.stack_control(value)?, StackControl::Created(_)) {
            return Err("virtual stack budget can only be set before start".into());
        }
        self.update_stack_control(value, StackControl::Created(budget))
    }

    pub(crate) fn stack_status(&self, value: &Value) -> Result<i64> {
        Ok(match self.stack_control(value)? {
            StackControl::Created(_) => 0,
            StackControl::Runnable(..) => 1,
            StackControl::Running => 2,
            StackControl::SuspendedReady(_)
            | StackControl::SuspendedRunning
            | StackControl::SuspendedWaiting => 3,
            StackControl::Waiting => 4,
            StackControl::Completed(_) => 5,
            StackControl::Failed(_) => 6,
            StackControl::Cancelled(_) => 7,
        })
    }

    pub(crate) fn cancel_stack(&mut self, value: &Value) -> Result<()> {
        if matches!(
            self.stack_control(value)?,
            StackControl::Completed(_) | StackControl::Failed(_) | StackControl::Cancelled(_)
        ) {
            return Ok(());
        }
        let epoch = self.order.next()?;
        self.update_stack_control(value, StackControl::Cancelled(epoch))
    }

    fn active_stack(control: Option<StackControl>) -> bool {
        matches!(
            control,
            Some(
                StackControl::Runnable(..)
                    | StackControl::Running
                    | StackControl::Waiting
                    | StackControl::SuspendedReady(_)
                    | StackControl::SuspendedRunning
                    | StackControl::SuspendedWaiting
            )
        )
    }

    pub(crate) fn network_token(&self, value: &Value, ty: ReferenceType) -> Result<i64> {
        let label = if matches!(
            ty,
            ReferenceType::WebRtcPeerConnection | ReferenceType::WebRtcDataChannel
        ) {
            "WebRTC reference"
        } else if matches!(ty, ReferenceType::SshConnection | ReferenceType::SshChannel) {
            "SSH reference"
        } else if ty == ReferenceType::WebSocketConnection {
            "WebSocket connection"
        } else if ty == ReferenceType::TlsConnection {
            "TLS connection"
        } else if ty == ReferenceType::UdpSocket {
            "UDP socket"
        } else if ty == ReferenceType::Process {
            "process"
        } else {
            "TCP connection"
        };
        if value.ty() != Type::Reference(ty) {
            return Err(format!("expected {label}"));
        }
        match self.values(value)? {
            [Value::Int(token)] if *token > 0 => Ok(*token),
            _ => Err(format!("invalid {label}")),
        }
    }
    /// Tokens of the processes that a live reference still names.
    pub(crate) fn process_tokens(&self) -> impl Iterator<Item = i64> + '_ {
        self.allocations
            .values()
            .filter_map(|entry| match entry.values.as_slice() {
                [Value::Int(token)] if entry.ty == ReferenceType::Process => Some(*token),
                _ => None,
            })
    }
    pub(crate) fn network_tokens(&self) -> impl Iterator<Item = i64> + '_ {
        self.allocations.values().filter_map(|entry| {
            if matches!(
                entry.ty,
                ReferenceType::TcpConnection
                    | ReferenceType::UdpSocket
                    | ReferenceType::TlsConnection
                    | ReferenceType::WebSocketConnection
                    | ReferenceType::SshConnection
                    | ReferenceType::SshChannel
                    | ReferenceType::WebRtcPeerConnection
                    | ReferenceType::WebRtcDataChannel
            ) {
                if let [Value::Int(token)] = entry.values.as_slice() {
                    return Some(*token);
                }
            }
            None
        })
    }
    pub(crate) fn active_stack_id(&self, id: u64) -> bool {
        id == 0
            || self
                .allocations
                .get(&id)
                .is_some_and(|entry| Self::active_stack(entry.stack))
    }
    pub(crate) fn has_active_stacks(&self) -> bool {
        self.allocations
            .values()
            .any(|entry| Self::active_stack(entry.stack))
    }

    // Trusted global cancellation follows cancellation of the exclusive turn.
    // Unmount cancels started work; an explicit VM cancellation also cancels
    // created handles that have not yet been started.
    pub(crate) fn cancel_stacks(&mut self, include_created: bool) {
        for entry in self.allocations.values_mut() {
            if Self::active_stack(entry.stack)
                || (include_created && matches!(entry.stack, Some(StackControl::Created(_))))
            {
                entry.stack = Some(StackControl::Cancelled(0));
                entry.values.clear();
            }
        }
        self.clear_ended_instance_handlers();
    }

    /// Attach the immutable code target to a newly admitted callable. The
    /// captured receiver is retained as an ordinary tracing edge.
    pub(crate) fn bind_callable(&mut self, value: &Value, target: Target) -> Result<()> {
        let Value::LiveReference(reference) = value else {
            return Err("invalid callable reference".into());
        };
        let entry = self.resolve(reference)?;
        if !matches!(&entry.ty, ReferenceType::Callable { .. })
            || entry.callable.is_some()
            || reference.allocation != self.last
        {
            return Err("invalid callable allocation".into());
        }
        self.allocations
            .get_mut(&reference.allocation)
            .ok_or("stale callable reference")?
            .callable = Some(target);
        Ok(())
    }

    pub(crate) fn callable(&self, value: &Value) -> Result<(Target, Option<Value>)> {
        let Value::LiveReference(reference) = value else {
            return Err("null or invalid callable reference".into());
        };
        let entry = self.resolve(reference)?;
        let target = entry.callable.ok_or("invalid callable target")?;
        if entry.values.len() > 1 {
            return Err("invalid callable capture".into());
        }
        Ok((target, entry.values.first().cloned()))
    }

    /// Replace the edges of an existing allocation after the caller has checked
    /// its descriptor and access rights. Validation precedes mutation.
    pub(crate) fn replace(&mut self, value: &Value, values: Vec<Value>) -> Result<()> {
        let Value::LiveReference(reference) = value else {
            return Err("null or invalid execution reference".into());
        };
        let allocation = self.resolve(reference)?;
        if allocation.callable.is_some() {
            return Err("immutable callable capture".into());
        }
        if allocation.stack.is_some() {
            return Err("virtual stack values require lifecycle operations".into());
        }
        if allocation.instance.is_some() {
            return Err("struct instance requires scoped update".into());
        }
        self.validate_edges(&values)?;
        let id = reference.allocation;
        let entry = self
            .allocations
            .get_mut(&id)
            .ok_or("stale execution reference")?;
        if let Some(journal) = &mut self.journal {
            if id <= journal.before && !journal.old.contains_key(&id) {
                journal.old.insert(
                    id,
                    Allocation {
                        ty: entry.ty.clone(),
                        values: std::mem::replace(&mut entry.values, values),
                        callable: entry.callable,
                        stack: entry.stack,
                        security: entry.security.clone(),
                        #[cfg(not(feature = "without-info"))]
                        stack_parent: entry.stack_parent,
                        instance: None,
                    },
                );
                return Ok(());
            }
        }
        entry.values = values;
        Ok(())
    }

    fn validate_edges(&self, values: &[Value]) -> Result<()> {
        for value in values {
            value.validate()?;
        }
        self.trace(&values.iter().collect::<Vec<_>>(), false)
            .map(|_| ())
    }

    /// Trace from the supplied guest roots and the active turn journal.
    /// No recursive
    /// Rust call stack, reference counts or guest finalizers are involved.
    fn trace<'a>(&'a self, roots: &[&'a Value], follow: bool) -> Result<BTreeSet<u64>> {
        let mut pending: Vec<&Value> = roots.to_vec();
        let mut marked = BTreeSet::new();
        // The modified cell and both versions of its edges remain reachable
        // until commit or rollback, even if all ordinary handles were dropped.
        if follow {
            // Committed or staged ready work survives even without guest handles.
            for (id, entry) in &self.allocations {
                if matches!(
                    entry.stack,
                    Some(StackControl::Runnable(..) | StackControl::SuspendedReady(_))
                ) {
                    marked.insert(*id);
                    pending.extend(entry.roots());
                }
            }
            if let Some(journal) = &self.journal {
                for (id, old) in &journal.old {
                    let current = self
                        .allocations
                        .get(id)
                        .ok_or("missing journaled reference")?;
                    marked.insert(*id);
                    pending.extend(current.roots());
                    pending.extend(old.roots());
                }
            }
        }
        let mut seen_payloads = BTreeSet::new();
        while let Some(value) = pending.pop() {
            match value {
                Value::LiveReference(reference) => {
                    let entry = self.resolve(reference)?;
                    if marked.insert(reference.allocation) && follow {
                        pending.extend(entry.roots());
                    }
                }
                Value::Tuple(_, items) => {
                    if seen_payloads.insert((0u8, Arc::as_ptr(items) as *const () as usize)) {
                        pending.extend(items.iter());
                    }
                }
                Value::Sequence(_, items) => {
                    if seen_payloads.insert((0u8, Arc::as_ptr(items) as *const () as usize)) {
                        pending.extend(items.iter());
                    }
                }
                Value::Record(_, storage) => {
                    if seen_payloads.insert((3, Arc::as_ptr(storage) as usize)) {
                        pending.extend(storage.handles());
                    }
                }
                Value::Map(_, items) => {
                    if seen_payloads.insert((1, Arc::as_ptr(items) as *const () as usize)) {
                        for (key, value) in items.iter() {
                            pending.push(key);
                            pending.push(value);
                        }
                    }
                }
                Value::Optional(_, Some(value)) => {
                    if seen_payloads.insert((2, Arc::as_ptr(value) as usize)) {
                        pending.push(value.as_ref());
                    }
                }
                _ => {}
            }
        }
        Ok(marked)
    }

    /// Sweep only after a successful complete trace. A handle held outside the
    /// supplied roots becomes stale; it does not keep an allocation alive.
    pub(crate) fn collect<'a>(
        &mut self,
        roots: impl IntoIterator<Item = &'a Value>,
    ) -> Result<usize> {
        let roots: Vec<&Value> = roots.into_iter().collect();
        let marked = self.trace(&roots, true)?;
        let before = self.allocations.len();
        self.allocations.retain(|id, _| marked.contains(id));
        self.clear_ended_instance_handlers();
        Ok(before - self.allocations.len())
    }

    /// Count all retained allocations (including unreachable ones until a sweep)
    /// in the same pass as stack/state roots, sharing immutable payload identity.
    pub(crate) fn account_memory(&self, account: &mut MemoryAccount) -> Result<()> {
        for entry in self.allocations.values() {
            account.add(128)?;
            if entry.stack.is_some() {
                account.add(32)?;
                #[cfg(not(feature = "without-info"))]
                account.add(8)?;
            }
            if let Some(security) = &entry.security {
                security.account_memory(account)?;
            }
            if matches!(entry.stack, Some(StackControl::Runnable(..))) {
                account.add(16)?;
            }
            if let Some(instance) = &entry.instance {
                account.add(32)?;
                account.slots(instance.handlers.len(), 32)?;
                account.native_storage(&instance.storage)?;
            }
            account.values(&entry.values)?;
        }
        if let Some(journal) = &self.journal {
            for old in journal.old.values() {
                account.add(128)?;
                if old.stack.is_some() {
                    account.add(32)?;
                    #[cfg(not(feature = "without-info"))]
                    account.add(8)?;
                }
                if let Some(security) = &old.security {
                    security.account_memory(account)?;
                }
                if matches!(old.stack, Some(StackControl::Runnable(..))) {
                    account.add(16)?;
                }
                if let Some(instance) = &old.instance {
                    account.add(32)?;
                    account.slots(instance.handlers.len(), 32)?;
                    account.native_storage(&instance.storage)?;
                }
                account.values(&old.values)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DescriptorRef, SymbolVersion};

    fn ty() -> ReferenceType {
        ReferenceType::Context(DescriptorRef {
            module: None,
            name: "Node".into(),
            version: SymbolVersion { major: 1, minor: 0 },
        })
    }

    fn instance_record(number: i64) -> Value {
        Value::make(
            Type::Struct(
                "Connection".into(),
                vec![("value".into(), Type::Int)].into(),
            ),
            vec![Value::Int(number)],
        )
        .unwrap()
    }

    fn target(function: usize) -> Target {
        Target {
            module: 0,
            function,
        }
    }

    #[test]
    fn struct_instance_copy_has_independent_identity_and_subscriptions() {
        let mut arena = ReferenceArena::default();
        let record = instance_record(20);
        let first = arena
            .allocate_struct_instance(record.clone(), None)
            .unwrap();
        let second = arena.allocate_struct_instance(record, None).unwrap();
        assert_ne!(first, second); // even when the immutable payload is shared
        let alias = first.clone();
        arena
            .subscribe_struct_instance(&first, 0, target(1), None)
            .unwrap();
        arena
            .subscribe_struct_instance(&alias, 1, target(3), None)
            .unwrap();
        arena
            .subscribe_struct_instance(&alias, 0, target(2), None)
            .unwrap();
        let copied = arena.copy_struct_instance(&first, None).unwrap();
        assert_ne!(first, copied);
        assert_eq!(
            arena.struct_instance_record(&copied, None).unwrap(),
            instance_record(20)
        );
        assert!(arena
            .struct_instance_handlers(&second, 0, None)
            .unwrap()
            .is_empty());
        assert!(arena
            .struct_instance_handlers(&copied, 0, None)
            .unwrap()
            .is_empty());
        let order: Vec<_> = arena
            .struct_instance_handlers(&first, 0, None)
            .unwrap()
            .iter()
            .map(|t| t.function)
            .collect();
        assert_eq!(order, vec![1, 2]);
        arena
            .replace_struct_instance_record(&first, instance_record(42), None)
            .unwrap();
        assert_eq!(
            arena.struct_instance_record(&alias, None).unwrap(),
            instance_record(42)
        );
        assert_eq!(
            arena.struct_instance_record(&copied, None).unwrap(),
            instance_record(20)
        );
        assert_eq!(
            arena
                .struct_instance_handlers(&alias, 0, None)
                .unwrap()
                .len(),
            2
        );
        assert!(arena
            .replace_struct_instance_record(&first, Value::Int(1), None)
            .is_err());
        assert!(arena.replace(&first, vec![instance_record(1)]).is_err());
        assert!(arena.values(&first).is_err());
        assert!(ReferenceArena::default()
            .struct_instance_record(&first, None)
            .is_err());
    }

    #[test]
    fn struct_instance_rollback_restores_values_and_registrations() {
        let mut arena = ReferenceArena::default();
        let first = arena
            .allocate_struct_instance(instance_record(20), None)
            .unwrap();
        arena
            .subscribe_struct_instance(&first, 0, target(1), None)
            .unwrap();
        arena.begin_turn();
        let copied = arena.copy_struct_instance(&first, None).unwrap();
        arena
            .subscribe_struct_instance(&first, 0, target(2), None)
            .unwrap();
        arena
            .replace_struct_instance_record(&first, instance_record(42), None)
            .unwrap();
        assert_eq!(
            arena
                .struct_instance_handlers(&first, 0, None)
                .unwrap()
                .len(),
            2
        );
        arena.rollback_turn();
        assert_eq!(
            arena.struct_instance_record(&first, None).unwrap(),
            instance_record(20)
        );
        assert_eq!(
            arena
                .struct_instance_handlers(&first, 0, None)
                .unwrap()
                .len(),
            1
        );
        assert!(arena.struct_instance_record(&copied, None).is_err());
        assert_ne!(arena.copy_struct_instance(&first, None).unwrap(), copied);
    }

    #[test]
    fn ordinary_record_handles_remain_roots_without_struct_instance() {
        let mut arena = ReferenceArena::default();
        let child = arena.allocate(ty(), vec![Value::Int(7)]).unwrap();
        let record_ty = Type::Struct(
            "Nested".into(),
            vec![("child".into(), Type::Reference(ty()))].into(),
        );
        let record = Value::record(record_ty.clone(), vec![child.clone()]).unwrap();
        let null = Value::record(record_ty, vec![Value::NullReference(ty())]).unwrap();
        assert_eq!(record.logical_size(), null.logical_size());
        assert!(record.validate_literal().is_err());
        assert_eq!(arena.collect([&record]).unwrap(), 0);
        assert_eq!(arena.values(&child).unwrap(), &[Value::Int(7)]);
        assert_eq!(arena.collect([]).unwrap(), 1);
        assert!(arena.validate_edges(&[record]).is_err());
    }

    #[test]
    fn native_instance_storage_retains_dynamic_reference_edges_and_journal() {
        let mut arena = ReferenceArena::default();
        let child = arena.allocate(ty(), vec![Value::Int(7)]).unwrap();
        let record_ty = Type::Struct(
            "Nested".into(),
            vec![("child".into(), Type::Reference(ty()))].into(),
        );
        let record = Value::record(record_ty.clone(), vec![child.clone()]).unwrap();
        let instance = arena
            .allocate_struct_instance(record.clone(), None)
            .unwrap();
        let (_, entry) = arena.instance_entry(&instance, None).unwrap();
        assert!(entry.values.is_empty()); // no retained duplicate record payload
        assert_eq!(
            entry.instance.as_ref().unwrap().storage.handles(),
            &[child.clone()]
        );
        let Value::Record(_, storage) = &record else {
            panic!("expected record")
        };
        assert!(Arc::ptr_eq(
            &entry.instance.as_ref().unwrap().storage,
            storage
        ));
        assert_eq!(arena.collect([&instance]).unwrap(), 0);
        arena.begin_turn();
        arena
            .replace_struct_instance_record(
                &instance,
                Value::record(record_ty, vec![Value::NullReference(ty())]).unwrap(),
                None,
            )
            .unwrap();
        assert_eq!(arena.collect([&instance]).unwrap(), 0); // rollback still owns the old edge
        arena.rollback_turn();
        assert_eq!(
            arena.struct_instance_record(&instance, None).unwrap(),
            record
        );
        assert_eq!(arena.values(&child).unwrap(), &[Value::Int(7)]);
        assert_eq!(arena.collect([]).unwrap(), 2);
    }

    #[test]
    fn struct_instance_registrations_obey_stack_identity_and_terminal_commit() {
        let mut arena = ReferenceArena::default();
        let stack_type = ReferenceType::VStack(DescriptorRef {
            module: None,
            name: "Worker".into(),
            version: SymbolVersion::INITIAL,
        });
        let stack = arena.allocate(stack_type.clone(), vec![]).unwrap();
        let other = arena.allocate(stack_type, vec![]).unwrap();
        assert!(arena
            .allocate_struct_instance(instance_record(1), Some(&stack))
            .is_err());
        arena.start_stack(&stack, vec![]).unwrap();
        arena.running_stack(&stack).unwrap();
        arena.start_stack(&other, vec![]).unwrap();
        let receiver = arena
            .allocate_struct_instance(instance_record(1), Some(&stack))
            .unwrap();
        arena
            .subscribe_struct_instance(&receiver, 0, target(1), Some(&stack))
            .unwrap();
        assert!(arena.struct_instance_handlers(&receiver, 0, None).is_err());
        assert!(arena
            .struct_instance_handlers(&receiver, 0, Some(&other))
            .is_err());
        assert!(arena
            .subscribe_struct_instance(&receiver, 0, target(2), Some(&other))
            .is_err());
        arena.begin_turn();
        arena.complete_stack(&stack, None).unwrap();
        assert!(arena
            .struct_instance_handlers(&receiver, 0, Some(&stack))
            .is_err());
        arena.rollback_turn();
        assert_eq!(
            arena
                .struct_instance_handlers(&receiver, 0, Some(&stack))
                .unwrap()
                .len(),
            1
        );
        arena.begin_turn();
        arena.complete_stack(&stack, None).unwrap();
        arena.commit_turn();
        let Value::LiveReference(reference) = &receiver else {
            panic!("expected live instance");
        };
        assert!(arena
            .resolve(reference)
            .unwrap()
            .instance
            .as_ref()
            .unwrap()
            .handlers
            .is_empty());
        assert!(arena
            .struct_instance_record(&receiver, Some(&stack))
            .is_err());
    }

    #[test]
    fn struct_instance_subscriptions_share_memory_accounting_and_are_collected() {
        let mut arena = ReferenceArena::default();
        let receiver = arena
            .allocate_struct_instance(instance_record(1), None)
            .unwrap();
        let mut baseline = MemoryAccount::default();
        arena.account_memory(&mut baseline).unwrap();
        arena.begin_turn();
        arena
            .account_struct_subscription(&receiver, None, &mut baseline)
            .unwrap();
        arena
            .subscribe_struct_instance(&receiver, 0, target(1), None)
            .unwrap();
        let mut actual = MemoryAccount::default();
        arena.account_memory(&mut actual).unwrap();
        assert_eq!(actual.bytes(), baseline.bytes()); // includes first-write snapshot
        arena.commit_turn();
        let mut committed = MemoryAccount::default();
        arena.account_memory(&mut committed).unwrap();
        assert!(committed.bytes() < actual.bytes());
        assert_eq!(arena.collect([&receiver]).unwrap(), 0);
        assert_eq!(arena.collect([]).unwrap(), 1);
        assert!(arena.struct_instance_handlers(&receiver, 0, None).is_err());
        let mut after = MemoryAccount::default();
        arena.account_memory(&mut after).unwrap();
        assert_eq!(after.bytes(), 0);
    }

    #[test]
    fn identities_are_opaque_distinct_and_vm_local() {
        let mut a = ReferenceArena::default();
        let mut b = ReferenceArena::default();
        let first = a.allocate(ty(), vec![Value::Int(1)]).unwrap();
        let second = a.allocate(ty(), vec![Value::Int(1)]).unwrap();
        let foreign = b.allocate(ty(), vec![]).unwrap();
        assert_eq!(first, first.clone());
        assert_ne!(first, second);
        assert_ne!(first, foreign);
        assert!(a.values(&foreign).is_err());
        assert!(a.values(&Value::NullReference(ty())).is_err());
        assert!(a.allocate(ty(), vec![foreign]).is_err());
        assert_eq!(a.values(&first).unwrap(), &[Value::Int(1)]);
    }

    #[test]
    fn tracing_retains_nested_roots_and_reclaims_cycles() {
        let mut arena = ReferenceArena::default();
        let a = arena.allocate(ty(), vec![]).unwrap();
        let b = arena.allocate(ty(), vec![a.clone()]).unwrap();
        arena.replace(&a, vec![b.clone()]).unwrap();
        let root = Value::make(
            Type::Slice(Arc::new(Type::Reference(ty()))),
            vec![a.clone()],
        )
        .unwrap();
        assert_eq!(arena.collect([&root]).unwrap(), 0);
        assert_eq!(arena.collect([]).unwrap(), 2);
        assert!(arena.values(&a).is_err());
        let next = arena.allocate(ty(), vec![]).unwrap();
        assert_ne!(a, next);
        assert!(arena.collect([&a]).is_err());
        assert!(arena.values(&next).is_ok());
    }

    #[test]
    fn reference_literals_are_rejected_recursively() {
        let mut arena = ReferenceArena::default();
        let value = arena.allocate(ty(), vec![]).unwrap();
        let nested =
            Value::make(Type::Slice(Arc::new(Type::Reference(ty()))), vec![value]).unwrap();
        assert!(nested.validate().is_ok());
        assert!(nested.validate_literal().is_err());
        assert!(Value::NullReference(ty()).validate_literal().is_ok());
    }

    #[test]
    fn allocations_share_accounting_with_other_roots() {
        let mut arena = ReferenceArena::default();
        let text = Value::text("payload").unwrap();
        let handle = arena.allocate(ty(), vec![text.clone()]).unwrap();
        let mut account = MemoryAccount::default();
        account.values([&text, &handle]).unwrap();
        arena.account_memory(&mut account).unwrap();
        assert_eq!(account.bytes(), 128 + 3 * 64 + 7);
        arena.collect([]).unwrap();
        assert!(arena.values(&handle).is_err());
    }

    #[test]
    fn rollback_preserves_original_edges_and_never_reuses_ids() {
        let mut arena = ReferenceArena::default();
        let child = arena.allocate(ty(), vec![]).unwrap();
        let parent = arena.allocate(ty(), vec![child.clone()]).unwrap();
        arena.begin_turn();
        let created = arena.allocate(ty(), vec![]).unwrap();
        arena.replace(&parent, vec![created.clone()]).unwrap();
        arena.begin_turn(); // continuation of the same exclusive turn
        arena.replace(&parent, vec![Value::Int(2)]).unwrap();
        assert_eq!(arena.collect([]).unwrap(), 1); // only the new unreachable cell
        assert!(arena.values(&child).is_ok());
        arena.rollback_turn();
        assert_eq!(arena.values(&parent).unwrap(), &[child]);
        assert!(arena.values(&created).is_err());
        assert_ne!(arena.allocate(ty(), vec![]).unwrap(), created);
    }

    #[test]
    fn commit_releases_journal_roots_and_accounts_for_snapshot() {
        let mut arena = ReferenceArena::default();
        let child = arena.allocate(ty(), vec![]).unwrap();
        let parent = arena.allocate(ty(), vec![child.clone()]).unwrap();
        arena.begin_turn();
        arena.replace(&parent, vec![Value::Int(1)]).unwrap();
        let mut account = MemoryAccount::default();
        arena.account_memory(&mut account).unwrap();
        assert_eq!(account.bytes(), 3 * 128 + 2 * 64);
        assert_eq!(arena.collect([&parent]).unwrap(), 0);
        arena.commit_turn();
        assert_eq!(arena.collect([&parent]).unwrap(), 1);
        assert!(arena.values(&child).is_err());
        arena.begin_turn();
        arena.replace(&parent, vec![Value::Int(2)]).unwrap();
        arena.rollback_turn();
        assert_eq!(arena.values(&parent).unwrap(), &[Value::Int(1)]);
    }

    #[test]
    fn rejected_unpublished_allocation_does_not_rewind_identity() {
        let mut arena = ReferenceArena::default();
        arena.begin_turn();
        let rejected = arena.allocate(ty(), vec![]).unwrap();
        arena.discard_unpublished(&rejected).unwrap();
        assert!(arena.values(&rejected).is_err());
        assert_ne!(arena.allocate(ty(), vec![]).unwrap(), rejected);
        arena.rollback_turn();
        assert!(arena.is_empty());
    }

    #[cfg(not(feature = "without-info"))]
    #[test]
    fn info_stack_parent_is_stable_and_non_owning() {
        let ty = ReferenceType::VStack(DescriptorRef {
            module: None,
            name: "Worker".into(),
            version: SymbolVersion::INITIAL,
        });
        let mut arena = ReferenceArena::default();
        let parent = arena.allocate(ty.clone(), vec![]).unwrap();
        let parent_key = arena.stack_key(&parent).unwrap();
        assert_eq!(arena.stack_parent(&parent).unwrap(), 0);
        let child = arena.allocate(ty, vec![]).unwrap();
        arena.set_stack_parent(&child, parent_key).unwrap();
        assert_eq!(arena.stack_parent(&child).unwrap(), parent_key);
        arena.begin_turn();
        arena.cancel_stack(&child).unwrap();
        arena.rollback_turn();
        assert_eq!(arena.stack_parent(&child).unwrap(), parent_key);
        arena.collect([&child]).unwrap();
        assert!(arena.stack_key(&parent).is_err());
        assert_eq!(arena.stack_parent(&child).unwrap(), parent_key);
    }

    #[test]
    fn stack_controls_use_the_turn_journal_and_shared_accounting() {
        let ty = ReferenceType::VStack(DescriptorRef {
            module: None,
            name: "Worker".into(),
            version: SymbolVersion::INITIAL,
        });
        let mut arena = ReferenceArena::default();
        let handle = arena.allocate(ty.clone(), vec![]).unwrap();
        let other = ReferenceArena::default()
            .allocate(ty.clone(), vec![])
            .unwrap();
        assert_eq!(arena.stack_status(&handle).unwrap(), 0);
        assert!(arena.stack_status(&other).is_err());
        assert!(arena.stack_status(&Value::NullReference(ty)).is_err());
        let mut account = MemoryAccount::default();
        arena.account_memory(&mut account).unwrap();
        let info_bytes = if cfg!(feature = "without-info") { 0 } else { 8 };
        assert_eq!(account.bytes(), 160 + 32 + info_bytes);
        arena.begin_turn();
        // Both caps are copied into stack control without reserving any new budget.
        let budget = StackBudget::from_guest(Value::Int(123), Value::Int(456)).unwrap();
        arena.set_stack_budget(&handle, budget).unwrap();
        assert_eq!(
            arena.stack_control(&handle).unwrap(),
            StackControl::Created(budget)
        );
        arena.cancel_stack(&handle).unwrap();
        arena.cancel_stack(&handle).unwrap();
        assert_eq!(arena.stack_status(&handle).unwrap(), 7);
        assert!(arena.set_stack_budget(&handle, budget).is_err());
        let mut account = MemoryAccount::default();
        arena.account_memory(&mut account).unwrap();
        assert_eq!(account.bytes(), 320 + 32 + 2 * info_bytes);
        assert_eq!(arena.collect([]).unwrap(), 0);
        arena.rollback_turn();
        assert_eq!(
            arena.stack_control(&handle).unwrap(),
            StackControl::Created(StackBudget::default())
        );
        arena.begin_turn();
        arena.cancel_stack(&handle).unwrap();
        arena.commit_turn();
        assert_eq!(arena.stack_status(&handle).unwrap(), 7);
        assert_eq!(arena.collect([]).unwrap(), 1);
        assert!(arena.stack_status(&handle).is_err());
    }

    #[test]
    fn identity_exhaustion_cannot_reuse_an_old_id() {
        let mut arena = ReferenceArena {
            last: u64::MAX,
            ..ReferenceArena::default()
        };
        assert!(arena.allocate(ty(), vec![]).is_err());
        assert!(arena.allocations.is_empty());
    }

    #[test]
    fn ready_queue_uses_start_order_and_retains_terminal_reference_results() {
        let stack_ty = ReferenceType::VStack(DescriptorRef {
            module: None,
            name: "Worker".into(),
            version: SymbolVersion::INITIAL,
        });
        let mut arena = ReferenceArena::default();
        let first = arena.allocate(stack_ty.clone(), vec![]).unwrap();
        let second = arena.allocate(stack_ty, vec![]).unwrap();
        let data = arena.allocate(ty(), vec![Value::Int(42)]).unwrap();
        arena.begin_turn();
        arena.start_stack(&second, vec![data.clone()]).unwrap();
        arena.start_stack(&first, vec![]).unwrap();
        assert!(arena.next_stack().is_none());
        arena.prepare_publication().unwrap();
        arena.commit_turn();
        assert_eq!(arena.collect([]).unwrap(), 0);
        assert_eq!(arena.next_stack().unwrap().0, second);
        arena.begin_turn();
        arena.running_stack(&second).unwrap();
        arena.complete_stack(&second, Some(data.clone())).unwrap();
        arena.prepare_publication().unwrap();
        arena.commit_turn();
        assert_eq!(arena.next_stack().unwrap().0, first);
        arena.collect([&second]).unwrap();
        assert_eq!(arena.values(&second).unwrap(), &[data.clone()]);
        assert!(arena.values(&data).is_ok());
        arena.collect([]).unwrap();
        assert!(arena.values(&second).is_err());
        assert!(arena.values(&data).is_err());
    }
}
