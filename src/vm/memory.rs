//! Aggregate logical accounting of retained guest runtime data and execution checkpoints.
//! Existing task/state admission uses its own conservative size calculations.
use super::{Context, Execution, PendingSource, RenderBuild, Task, TimerAction, Vm};
use crate::{
    scheduler::Job,
    ui::{self, Dependency, DependencyStep, EventRoute, Instance, KeyPart, Path},
    Result, Value,
};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// Whether every value of the type is counted by its slot alone: it holds no
/// text, members, record storage or reference.
fn no_payload(ty: &crate::Type) -> bool {
    use crate::Type;
    matches!(
        ty,
        Type::Int | Type::Byte | Type::Bool | Type::Float64 | Type::Float(_) | Type::Enum(..)
    )
}

/// Borrowed additional roots owned by callers, valid for one accounting pass.
pub(super) type Roots<'a> = dyn Fn(&mut MemoryAccount) -> Result<()> + 'a;

pub(super) fn empty(_: &mut MemoryAccount) -> Result<()> {
    Ok(())
}

/// One accounting pass; allocation identities are valid only for this pass while
/// all roots remain borrowed. No address is exposed to the guest or persisted.
#[derive(Default)]
pub(crate) struct MemoryAccount {
    bytes: u64,
    payloads: BTreeSet<(u8, usize)>,
    // In tracing mode the same structural walk discovers opaque live handles
    // without measuring bytes or treating all arena allocations as roots.
    reference_roots: Option<Vec<Value>>,
}

impl MemoryAccount {
    pub(crate) fn first_security(&mut self, identity: usize) -> bool {
        self.payloads.insert((5, identity))
    }

    pub(crate) fn add(&mut self, bytes: usize) -> Result<()> {
        let bytes = u64::try_from(bytes).map_err(|_| "shared memory size overflow")?;
        self.add_bytes(bytes)
    }

    fn add_bytes(&mut self, bytes: u64) -> Result<()> {
        if self.reference_roots.is_some() {
            return Ok(());
        }
        self.bytes = self
            .bytes
            .checked_add(bytes)
            .ok_or("shared memory size overflow")?;
        Ok(())
    }

    pub(crate) fn slots(&mut self, count: usize, size: usize) -> Result<()> {
        let count = u64::try_from(count).map_err(|_| "shared memory size overflow")?;
        let size = u64::try_from(size).map_err(|_| "shared memory size overflow")?;
        self.add_bytes(
            count
                .checked_mul(size)
                .ok_or("shared memory size overflow")?,
        )
    }

    fn first<T: ?Sized>(&mut self, kind: u8, value: &Arc<T>) -> bool {
        self.payloads
            .insert((kind, Arc::as_ptr(value) as *const () as usize))
    }

    fn text(&mut self, text: &Arc<str>) -> Result<()> {
        if self.first(0, text) {
            self.add(text.len())?;
        }
        Ok(())
    }

    /// Count each retained value slot, but walk shared immutable payloads only
    /// once. Distinct equal allocations remain distinct. The walk is iterative.
    pub(crate) fn values<'a>(&mut self, values: impl IntoIterator<Item = &'a Value>) -> Result<()> {
        let mut pending: Vec<&Value> = values.into_iter().collect();
        while let Some(value) = pending.pop() {
            self.add(64)?;
            match value {
                Value::LiveReference(_) => {
                    if let Some(roots) = &mut self.reference_roots {
                        roots.push(value.clone());
                    }
                }
                Value::String(s) | Value::Error(Some(s)) => self.text(s)?,
                Value::Tuple(_, items) => {
                    if self.first(1, items) {
                        pending.extend(items.iter());
                    }
                }
                // Members without payloads are counted by their slots alone.
                Value::Sequence(
                    crate::Type::Array(_, element) | crate::Type::Slice(element),
                    items,
                ) if no_payload(element) => {
                    if self.first(1, items) {
                        self.slots(items.len(), 64)?;
                    }
                }
                Value::Sequence(_, items) => {
                    if self.first(1, items) {
                        pending.extend(items.iter());
                    }
                }
                Value::Record(_, storage) => {
                    if self.first(6, storage) {
                        self.add(storage.allocated_bytes())?;
                        pending.extend(storage.handles());
                    }
                }
                Value::Map(crate::Type::Map(key, member), items)
                    if no_payload(key) && no_payload(member) =>
                {
                    if self.first(2, items) {
                        self.slots(items.len(), 128)?;
                    }
                }
                Value::Map(_, items) => {
                    if self.first(2, items) {
                        for (key, value) in items.iter() {
                            pending.push(key);
                            pending.push(value);
                        }
                    }
                }
                Value::Optional(_, Some(value)) => {
                    if self.first(3, value) {
                        pending.push(value.as_ref());
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// One retained record slot per owner; shared immutable rollback storage
    /// is counted once, including aligned bytes and opaque handle payloads.
    pub(crate) fn native_storage(
        &mut self,
        storage: &Arc<crate::native_abi::storage::Storage>,
    ) -> Result<()> {
        self.add(64)?;
        if self.first(6, storage) {
            self.add(storage.allocated_bytes())?;
            self.values(storage.handles())?;
        }
        Ok(())
    }

    pub(crate) fn path(&mut self, path: &Path) -> Result<()> {
        self.slots(path.len(), 32)?;
        for part in path {
            if let KeyPart::Text(s) = part {
                self.text(s)?;
            }
        }
        Ok(())
    }

    pub(super) fn key(&mut self, key: &KeyPart) -> Result<()> {
        self.add(32)?;
        if let KeyPart::Text(s) = key {
            self.text(s)?;
        }
        Ok(())
    }

    // Range work borrows the very same immutable sequence allocation as a
    // Value::Sequence. Count its slots only if that allocation is new to this pass.
    pub(super) fn range_items(&mut self, items: &Arc<Vec<Value>>) -> Result<()> {
        self.add(64)?;
        if self.first(1, items) {
            self.values(items.iter())?;
        }
        Ok(())
    }

    /// Projection chains are shared by Arc, and may be arbitrarily deep.
    pub(super) fn context(&mut self, mut context: &Context) -> Result<()> {
        loop {
            self.add(128)?;
            self.scope(context.scope.as_ref())?;
            self.values(&context.args)?;
            let Some(projection) = &context.projection else {
                break;
            };
            if !self.first(4, projection) {
                break;
            }
            context = &projection.caller;
        }
        Ok(())
    }

    pub(crate) fn scope(&mut self, scope: Option<&Path>) -> Result<()> {
        if let Some(path) = scope {
            self.path(path)?;
        }
        Ok(())
    }

    pub(super) fn route(&mut self, route: &EventRoute) -> Result<()> {
        self.add(128)?;
        self.scope(route.scope.as_ref())?;
        self.slots(route.arguments.as_ref().map_or(0, Vec::len), 16)?;
        self.values(&route.context)
    }

    pub(super) fn state(
        &mut self,
        state: &[Vec<Value>],
        instances: &BTreeMap<Path, Instance>,
    ) -> Result<()> {
        self.slots(state.len(), 32)?;
        for module in state {
            self.values(module)?;
        }
        for (path, instance) in instances {
            self.add(128)?;
            self.path(path)?;
            self.slots(instance.values.len(), 32)?;
            self.values(instance.values.values())?;
            for route in instance.listeners.values() {
                self.route(route)?;
            }
        }
        Ok(())
    }

    fn dependency(&mut self, dep: &Dependency) -> Result<()> {
        self.add(64)?;
        self.values([&dep.value])?;
        for step in &dep.path {
            match step {
                DependencyStep::Field(_) => self.add(16)?,
                DependencyStep::Index(value) => self.values([value])?,
            }
        }
        Ok(())
    }

    pub(crate) fn job(&mut self, job: &Job) -> Result<()> {
        self.add(128)?;
        if let Some(security) = job.security() {
            security.account_memory(self)?;
        }
        match job {
            Job::Event { args, .. } | Job::ModuleEvent { args, .. } => self.values(args),
            Job::System { handle, args, .. } => {
                self.values([handle])?;
                self.values(args)
            }
            Job::Component {
                source, args, key, ..
            } => {
                self.path(source)?;
                key.account_memory(self)?;
                self.values(args)
            }
            Job::Timer(key, _) => self.scope(key.scope.as_ref()),
        }
    }

    pub(super) fn task(&mut self, task: &Task) -> Result<()> {
        self.task_execution(task)?;
        self.state(&task.old, &task.old_instances)
    }

    // Separate stack-owned execution roots from rollback state, which belongs
    // to the VM-wide accounting pass rather than a future VStack's local cap.
    pub(super) fn task_execution(&mut self, task: &Task) -> Result<()> {
        self.add(128)?;
        self.values(task.vstack.iter())?;
        if let Some(security) = &task.security {
            security.account_memory(self)?;
        }
        self.values(&task.stack)?;
        for call in &task.native_calls {
            self.add(call.allocated_bytes())?;
            self.values(call.roots())?;
        }
        for frame in &task.frames {
            self.add(64)?;
            self.values(&frame.locals)?;
            self.values(frame.bound_context.iter())?;
            self.scope(frame.scope.as_ref())?;
            self.slots(frame.loops.len(), 32)?;
            for deferred in &frame.deferred {
                self.add(128)?;
                self.scope(deferred.scope.as_ref())?;
                self.values(&deferred.args)?;
                self.values(deferred.bound_context.iter())?;
            }
        }
        if let Some((_, _, _, source)) = &task.pending {
            self.add(64)?;
            if let PendingSource::Nsi(bytes) = source {
                self.add(*bytes)?;
            }
        }
        self.slots(task.bridge.len(), 96)?;
        for job in &task.emitted {
            self.job(job)?;
        }
        for job in &task.stack_events.pending {
            self.job(job)?;
        }
        if let Some(Some(value)) = &task.stack_events.result {
            self.values([value])?;
        }
        for action in &task.subscriptions {
            action.account_memory(self)?;
        }
        for action in &task.timer_actions {
            let key = match action {
                TimerAction::Schedule(key, ..) | TimerAction::Cancel(key) => key,
            };
            self.add(128)?;
            self.scope(key.scope.as_ref())?;
        }
        for key in &task.cancel_actions {
            self.add(128)?;
            self.scope(key.scope.as_ref())?;
        }
        if let Some(trace) = &task.trace {
            for dep in trace {
                self.dependency(dep)?;
            }
        }
        Ok(())
    }

    fn nodes(&mut self, nodes: &[ui::Rendered]) -> Result<()> {
        for node in nodes {
            self.add(128)?;
            self.path(&node.path)?;
            self.slots(node.values.len(), 16)?;
            self.values(node.values.iter().map(|(_, value)| value))?;
            for (_, route) in &node.listeners {
                self.route(route)?;
            }
        }
        Ok(())
    }

    fn cache(&mut self, cache: &BTreeMap<ui::EvalKey, ui::Cached>) -> Result<()> {
        for (key, cached) in cache {
            self.add(128)?;
            self.path(&key.path)?;
            self.values(&cached.args)?;
            self.values([&cached.value])?;
            for dep in &cached.inputs {
                self.dependency(dep)?;
            }
        }
        Ok(())
    }

    pub(super) fn reactive(&mut self, reactive: &ui::Reactive) -> Result<()> {
        self.nodes(&reactive.nodes)?;
        self.slots(reactive.ids.len(), 2)?;
        self.cache(&reactive.cache)?;
        for patch in &reactive.patches {
            self.add(64)?;
            if let ui::Patch::Set { value, .. } = patch {
                self.values([value])?;
            }
        }
        Ok(())
    }

    /// Candidate and committed trees may share immutable payloads but own
    /// distinct slots and routes. Count both in the same accounting pass.
    pub(super) fn candidate(&mut self, build: &RenderBuild) -> Result<()> {
        self.nodes(&build.nodes)?;
        self.cache(&build.cache)?;
        for path in &build.seen {
            self.path(path)?;
        }
        Ok(())
    }

    /// Interpreter results are still guest-owned until returned to the host.
    pub(super) fn execution(&mut self, execution: &Execution) -> Result<()> {
        match execution {
            Execution::Completed(value) => self.values(value.iter()),
            Execution::AwaitingHost(request) => {
                self.add(64)?;
                self.values(&request.args)
            }
            Execution::AwaitingNSI(request) => {
                self.add(128)?;
                self.add(crate::binary::nsi_contract_size(&request.function)?)?;
                self.values(&request.args)
            }
            Execution::Paused | Execution::AwaitingStack => Ok(()),
        }
    }

    fn vm_roots(&mut self, vm: &Vm) -> Result<()> {
        self.state(&vm.state, &vm.instances)?;
        vm.opcode_restrictions.account_memory(self)?;
        for name in &vm.disabled_features {
            self.add(32 + name.len())?;
        }
        for error in vm.restricted_type_instructions.values() {
            self.add(64 + error.len())?;
        }
        self.slots(vm.external_host_handlers.len(), 32)?;
        #[cfg(feature = "native-execution")]
        for code in &vm.native_code {
            self.add(code.allocated_bytes()?)?;
        }
        for target in vm.network.permissions() {
            self.add(128usize.saturating_add(target.len().saturating_mul(2)))?;
        }
        self.add(vm.network.connection_memory())?;
        self.add(vm.launch.memory())?;
        if let Some(security) = &vm.active_security {
            security.account_memory(self)?;
        }
        if let Some(task) = &vm.task {
            self.task(task)?;
        }
        for task in vm.waiting.values() {
            self.task(task)?;
        }
        for task in vm.yielded.values() {
            self.add(8)?;
            self.task(task)?;
        }
        for task in &vm.joined {
            self.add(8)?;
            self.task(task)?;
        }
        vm.scheduler.account_memory(self)?;
        self.reactive(&vm.reactive)?;
        self.slots(vm.windows.len(), 32)?;
        self.slots(vm.paused_windows.len(), 8)
    }

    pub(super) fn retained(vm: &Vm) -> Result<Self> {
        let mut account = Self::default();
        account.vm_roots(vm)?;
        vm.references.account_memory(&mut account)?;
        Ok(account)
    }

    pub(super) fn reference_roots(
        vm: &Vm,
        extra: impl FnOnce(&mut Self) -> Result<()>,
    ) -> Result<Vec<Value>> {
        let mut account = Self {
            reference_roots: Some(Vec::new()),
            ..Self::default()
        };
        account.vm_roots(vm)?;
        extra(&mut account)?;
        Ok(account.reference_roots.take().unwrap_or_default())
    }

    pub(crate) fn bytes(&self) -> u64 {
        self.bytes
    }
}

pub(super) fn retained(vm: &Vm) -> Result<u64> {
    Ok(MemoryAccount::retained(vm)?.bytes())
}

/// Check a stack-local cap independently of the aggregate accounting pass.
/// Rollback state and shared reference arenas are not owned by an individual
/// stack. Use one pass over its execution and any result/response roots so
/// aliases within the stack are not double charged. No pass for uncapped tasks.
pub(super) fn remaining_stack_memory(
    task: &Task,
    extra: impl FnOnce(&mut MemoryAccount) -> Result<()>,
) -> Result<usize> {
    if let Some(limit) = task.budget.memory_limit {
        let mut account = MemoryAccount::default();
        account.task_execution(task)?;
        extra(&mut account)?;
        let remaining = limit
            .checked_sub(account.bytes())
            .ok_or("virtual stack logical memory budget exceeded")?;
        return Ok(usize::try_from(remaining).unwrap_or(usize::MAX));
    }
    Ok(usize::MAX)
}

pub(super) fn admit_stack_memory(
    task: &Task,
    extra: impl FnOnce(&mut MemoryAccount) -> Result<()>,
) -> Result<()> {
    remaining_stack_memory(task, extra).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Type;

    #[test]
    fn shared_payloads_are_counted_once_but_each_slot_is_counted() {
        let text = Value::text("payload").unwrap();
        let sequence = Value::Sequence(
            Type::Slice(Arc::new(Type::String)),
            vec![text.clone()].into(),
        );
        let roots = [sequence.clone(), sequence, text];
        let mut account = MemoryAccount::default();
        account.values(&roots).unwrap();
        assert_eq!(account.bytes, 4 * 64 + 7);
    }

    #[test]
    fn ordinary_and_instance_record_roots_share_one_aligned_payload() {
        let ty = Type::Struct(
            "Record".into(),
            vec![("n".into(), Type::Int), ("text".into(), Type::String)].into(),
        );
        let value = Value::record(ty, vec![Value::Int(7), Value::text("abc").unwrap()]).unwrap();
        let Value::Record(_, storage) = &value else {
            panic!("expected record")
        };
        let mut account = MemoryAccount::default();
        account.values([&value]).unwrap();
        account.native_storage(storage).unwrap();
        assert_eq!(account.bytes, 3 * 64 + 16 + 3);
    }

    #[test]
    fn range_work_and_value_share_sequence_payload() {
        let items: Arc<Vec<Value>> = vec![Value::text("payload").unwrap()].into();
        let value = Value::Sequence(Type::Slice(Arc::new(Type::String)), items.clone());
        let mut account = MemoryAccount::default();
        account.values([&value]).unwrap();
        account.range_items(&items).unwrap();
        assert_eq!(account.bytes, 3 * 64 + 7);
    }

    #[test]
    fn equal_but_distinct_allocations_are_not_deduplicated() {
        let roots = [
            Value::text("payload").unwrap(),
            Value::text("payload").unwrap(),
        ];
        let mut account = MemoryAccount::default();
        account.values(&roots).unwrap();
        assert_eq!(account.bytes, 2 * (64 + 7));
    }

    #[test]
    fn task_execution_excludes_rollback_state_but_aggregate_counts_it() {
        let text = Value::text("payload").unwrap();
        let mut task = Task {
            direct_entry: false,
            vstack: None,
            security: None,
            joining: None,
            budget: Default::default(),
            trace: None,
            window: 0,
            cancel_actions: vec![],
            frames: vec![],
            native_calls: vec![],
            stack: vec![text.clone()],
            fuel: 1,
            old: vec![vec![text]],
            old_instances: BTreeMap::new(),
            pending: None,
            bridge: vec![],
            emitted: vec![],
            stack_events: Default::default(),
            subscriptions: vec![],
            timer_actions: vec![],
            loading: None,
        };
        let mut local = MemoryAccount::default();
        local.task_execution(&task).unwrap();
        assert_eq!(local.bytes(), 128 + 64 + 7);
        let mut aggregate = MemoryAccount::default();
        aggregate.task(&task).unwrap();
        assert_eq!(aggregate.bytes(), 128 + 64 + 7 + 32 + 64);
        task.budget.memory_limit = Some(local.bytes());
        admit_stack_memory(&task, empty).unwrap();
        task.budget.memory_limit = Some(local.bytes() - 1);
        assert!(admit_stack_memory(&task, empty).is_err());
    }

    #[test]
    fn stack_memory_accounts_for_output_and_response_without_duplicate_payload() {
        let text = Value::text("payload").unwrap();
        let mut task = Task {
            direct_entry: false,
            vstack: None,
            security: None,
            joining: None,
            budget: Default::default(),
            trace: None,
            window: 0,
            cancel_actions: vec![],
            frames: vec![],
            native_calls: vec![],
            stack: vec![text.clone()],
            fuel: 1,
            old: vec![],
            old_instances: BTreeMap::new(),
            pending: None,
            bridge: vec![],
            emitted: vec![],
            stack_events: Default::default(),
            subscriptions: vec![],
            timer_actions: vec![],
            loading: None,
        };
        let result = Execution::Completed(Some(text.clone()));
        // Both value slots count, but they point at the same immutable payload.
        task.budget.memory_limit = Some(128 + 2 * 64 + 7);
        admit_stack_memory(&task, |account| account.execution(&result)).unwrap();
        admit_stack_memory(&task, |account| account.values([&text])).unwrap();
        task.budget.memory_limit = Some(128 + 2 * 64 + 6);
        assert!(admit_stack_memory(&task, |account| account.execution(&result)).is_err());
        assert!(admit_stack_memory(&task, |account| account.values([&text])).is_err());
        task.budget.memory_limit = None;
        admit_stack_memory(&task, |_| {
            panic!("uncapped task must skip local accounting")
        })
        .unwrap();
    }

    #[test]
    fn root_mode_finds_nested_handles_in_execution_and_rollback() {
        use crate::{
            data::references::ReferenceArena, DescriptorRef, ReferenceType, SymbolVersion,
        };
        let mut arena = ReferenceArena::default();
        let ty = ReferenceType::Context(DescriptorRef {
            module: None,
            name: "Node".into(),
            version: SymbolVersion::INITIAL,
        });
        let active = arena.allocate(ty.clone(), vec![]).unwrap();
        let old = arena.allocate(ty.clone(), vec![]).unwrap();
        let garbage = arena.allocate(ty.clone(), vec![]).unwrap();
        let nested = Value::make(
            Type::Slice(Arc::new(Type::Reference(ty))),
            vec![active.clone()],
        )
        .unwrap();
        let task = Task {
            direct_entry: false,
            vstack: None,
            security: None,
            joining: None,
            budget: Default::default(),
            trace: None,
            window: 0,
            cancel_actions: vec![],
            frames: vec![],
            native_calls: vec![],
            stack: vec![nested],
            fuel: 1,
            old: vec![vec![old.clone()]],
            old_instances: BTreeMap::new(),
            pending: None,
            bridge: vec![],
            emitted: vec![],
            stack_events: Default::default(),
            subscriptions: vec![],
            timer_actions: vec![],
            loading: None,
        };
        let mut account = MemoryAccount {
            reference_roots: Some(Vec::new()),
            ..Default::default()
        };
        account.task(&task).unwrap();
        assert_eq!(account.bytes(), 0);
        assert_eq!(
            arena
                .collect(account.reference_roots.as_ref().unwrap())
                .unwrap(),
            1
        );
        assert!(arena.values(&active).is_ok());
        assert!(arena.values(&old).is_ok());
        assert!(arena.values(&garbage).is_err());
    }

    #[test]
    fn overflow_cannot_wrap() {
        let mut account = MemoryAccount {
            bytes: u64::MAX - 1,
            ..Default::default()
        };
        assert!(account.add(2).is_err());
        assert!(account.slots(usize::MAX, 2).is_err());
    }
}
