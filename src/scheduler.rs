//! Bounded, deterministic, host-clock-driven event queue. No OS/browser imports.
use crate::linker::Target;
use crate::vm::{security::SecurityContext, SystemEvent};
use crate::{
    ui::{path_bytes, Instance, KeyPart, Path, TimerDef},
    Id, Module, Result, Value,
};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc,
    },
};

// One VM-local sequence shared by committed ready sources and scheduler candidates.
// Dropped candidates leave gaps, never duplicate tickets or rewind the sequence.
#[derive(Clone, Default)]
pub(crate) struct ReadyOrder(Arc<AtomicU64>);
impl ReadyOrder {
    pub(crate) fn next(&self) -> Result<u64> {
        self.0
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_add(1))
            .map(|n| n + 1)
            .map_err(|_| "scheduler ready identity exhausted".into())
    }
}
// Joiners of one target share its terminal epoch and are ordered by registration.
pub(crate) type ReadyKey = (u64, u64);
/// Identity of a timer within a module and component scope.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct TimerKey {
    pub module: usize,
    pub scope: Option<Path>,
    pub handler: Id,
}
impl TimerKey {
    pub(crate) fn logical_size(&self) -> usize {
        128usize.saturating_add(self.scope.as_ref().map_or(0, path_bytes))
    }

    // Reserve room for one coalesced delivery per live timer. A full timer
    // registry must not permanently starve its own pending deliveries.
    fn scheduler_size(&self) -> usize {
        self.logical_size().saturating_mul(2)
    }
}
/// Scheduled timer configuration and its next due time.
#[derive(Clone)]
struct Timer {
    due: Option<u64>,
    interval: u32,
    repeat: bool,
    dynamic: bool,
    security: Option<SecurityContext>,
}
/// A committed subscription owns its opaque handle and captures the originating
/// execution context. Clones retain the same monotonic security policy.
#[derive(Clone)]
pub(crate) struct Subscription {
    pub handle: Value,
    pub event: SystemEvent,
    pub target: Target,
    pub scope: Option<Path>,
    pub window: u64,
    pub security: Option<SecurityContext>,
}
impl Subscription {
    pub(crate) fn logical_size(&self) -> usize {
        192usize
            .saturating_add(self.event.logical_size())
            .saturating_add(self.scope.as_ref().map_or(0, path_bytes))
    }
    pub(crate) fn account_memory(
        &self,
        account: &mut crate::vm::memory::MemoryAccount,
    ) -> Result<()> {
        account.add(128usize.saturating_add(self.event.logical_size()))?;
        account.values([&self.handle])?;
        account.scope(self.scope.as_ref())?;
        if let Some(security) = &self.security {
            security.account_memory(account)?;
        }
        Ok(())
    }
}

pub(crate) enum SubscriptionAction {
    Add(Subscription),
    Remove(Value),
}
impl SubscriptionAction {
    pub(crate) fn logical_size(&self) -> usize {
        match self {
            Self::Add(sub) => sub.logical_size(),
            Self::Remove(_) => 128,
        }
    }
    pub(crate) fn account_memory(
        &self,
        account: &mut crate::vm::memory::MemoryAccount,
    ) -> Result<()> {
        match self {
            Self::Add(sub) => sub.account_memory(account),
            Self::Remove(handle) => {
                account.add(64)?;
                account.values([handle])
            }
        }
    }
}

/// Queued runtime event or timer delivery.
#[derive(Clone)]
pub(crate) enum Job {
    Event {
        generation: u64,
        node: u16,
        event: Id,
        args: Vec<Value>,
    },
    Timer(TimerKey, Option<SecurityContext>),
    System {
        handle: Value,
        args: Vec<Value>,
        window: u64,
        security: Option<SecurityContext>,
    },
    ModuleEvent {
        instance: bool,
        target: Target,
        args: Vec<Value>,
        window: u64,
        security: Option<SecurityContext>,
    },
    Component {
        source: Path,
        event: Id,
        args: Vec<Value>,
        key: crate::ui::RouteKey,
        security: Option<SecurityContext>,
    },
}
impl Job {
    pub(crate) fn security(&self) -> Option<&SecurityContext> {
        match self {
            Self::Event { .. } => None,
            Self::Timer(_, security)
            | Self::Component { security, .. }
            | Self::System { security, .. }
            | Self::ModuleEvent { security, .. } => security.as_ref(),
        }
    }
    fn queue_size(&self) -> usize {
        // Timer deliveries already occupy the reservation of their live timer.
        if matches!(self, Self::Timer(..)) {
            0
        } else {
            self.logical_size()
        }
    }

    pub(crate) fn logical_size(&self) -> usize {
        let values = |args: &[Value]| {
            args.iter()
                .fold(0usize, |n, v| n.saturating_add(v.logical_size()))
        };
        128usize.saturating_add(match self {
            Self::Event { args, .. } | Self::ModuleEvent { args, .. } => values(args),
            Self::System { args, .. } => 64usize.saturating_add(values(args)),
            Self::Component {
                source, args, key, ..
            } => values(args)
                .saturating_add(path_bytes(source))
                .saturating_add(key.logical_size()),
            Self::Timer(key, _) => key.scope.as_ref().map_or(0, path_bytes),
        })
    }
}
/// Host-clock-driven scheduler tracking pending timers and queued jobs.
#[derive(Clone)]
pub(crate) struct Scheduler {
    clock: u64,
    timers: BTreeMap<TimerKey, Timer>,
    queue: VecDeque<(ReadyKey, Job)>,
    subscriptions: Vec<Subscription>,
    subscription_bytes: usize,
    order: ReadyOrder,
    queue_budget: usize,
    queued_bytes: usize,
    timer_bytes: usize,
}
impl Scheduler {
    pub fn new(queue_budget: usize, order: ReadyOrder) -> Self {
        Self {
            clock: 0,
            timers: BTreeMap::new(),
            queue: VecDeque::new(),
            subscriptions: Vec::new(),
            subscription_bytes: 0,
            order,
            queue_budget,
            queued_bytes: 0,
            timer_bytes: 0,
        }
    }

    /// Counts retained jobs and timers, not the unused delivery reservations.
    pub(crate) fn account_memory(
        &self,
        account: &mut crate::vm::memory::MemoryAccount,
    ) -> Result<()> {
        for (key, timer) in &self.timers {
            account.add(128)?;
            account.scope(key.scope.as_ref())?;
            if let Some(security) = &timer.security {
                security.account_memory(account)?;
            }
        }
        for sub in &self.subscriptions {
            sub.account_memory(account)?;
        }
        for (_, job) in &self.queue {
            account.job(job)?;
        }
        Ok(())
    }

    pub(crate) fn has_pending_timers(&self) -> bool {
        self.timers.values().any(|timer| timer.due.is_some())
    }

    fn total_bytes(&self) -> usize {
        self.queued_bytes
            .saturating_add(self.timer_bytes)
            .saturating_add(self.subscription_bytes)
    }

    pub(crate) fn check_bytes(&self, additional: usize) -> Result<()> {
        if self.total_bytes().saturating_add(additional) > self.queue_budget {
            return Err("scheduler memory budget exceeded".into());
        }
        Ok(())
    }

    fn refresh_queue_bytes(&mut self) {
        self.queued_bytes = self
            .queue
            .iter()
            .fold(0usize, |n, (_, job)| n.saturating_add(job.queue_size()));
    }

    pub(crate) fn subscriptions(&self) -> impl Iterator<Item = &Subscription> {
        self.subscriptions.iter()
    }

    pub(crate) fn subscription(&self, handle: &Value) -> Option<&Subscription> {
        self.subscriptions.iter().find(|sub| &sub.handle == handle)
    }

    pub(crate) fn apply_subscription(&mut self, action: SubscriptionAction) -> Result<()> {
        match action {
            SubscriptionAction::Add(sub) => {
                if self.subscription(&sub.handle).is_some() {
                    return Err("duplicate subscription".into());
                }
                let size = sub.logical_size();
                self.check_bytes(size)?;
                self.subscription_bytes = self.subscription_bytes.saturating_add(size);
                self.subscriptions.push(sub);
            }
            SubscriptionAction::Remove(handle) => {
                if self.subscription(&handle).is_none() {
                    return Err("stale system subscription".into());
                }
                self.retain_subscriptions(|sub| sub.handle != handle);
            }
        }
        Ok(())
    }

    fn retain_subscriptions(&mut self, keep: impl FnMut(&Subscription) -> bool) {
        self.subscriptions.retain(keep);
        self.subscription_bytes = self
            .subscriptions
            .iter()
            .fold(0usize, |n, sub| n.saturating_add(sub.logical_size()));
        let subscriptions = &self.subscriptions;
        self.queue.retain(|(_, job)| match job {
            Job::System { handle, .. } => subscriptions.iter().any(|sub| &sub.handle == handle),
            _ => true,
        });
        self.refresh_queue_bytes();
    }

    pub(crate) fn remove_window_subscriptions(&mut self, window: u64) {
        self.retain_subscriptions(|sub| sub.window != window);
        self.queue.retain(
            |(_, job)| !matches!(job, Job::ModuleEvent { window: origin, .. } if *origin == window),
        );
        self.refresh_queue_bytes();
    }

    /// Reconciles declarative timers and pending jobs with the current UI tree.
    ///
    /// `modules` (`&[Module]`) supplies root and component timer definitions.
    /// `instances` (`&BTreeMap<Path, Instance>`) describes mounted components.
    /// `generation` (`u64`) identifies the current render generation.
    /// Returns `Ok(())` after refreshing timers and removing obsolete jobs.
    ///
    /// # Errors
    ///
    /// Returns an error for missing UI definitions, duplicate timers, scheduler budget
    /// violations, or deadline overflow. Requires valid module indices.
    ///
    /// # Side effects
    ///
    /// Updates timers and the queue in place; an error can leave partial changes.
    pub fn reconcile(
        &mut self,
        modules: &[Module],
        instances: &BTreeMap<Path, Instance>,
        generation: u64,
        security: Option<SecurityContext>,
    ) -> Result<()> {
        let mut desired = BTreeMap::new();
        let mut desired_bytes = 0usize;
        let mut add = |module: usize, scope: Option<Path>, defs: &[TimerDef]| -> Result<()> {
            for def in defs {
                let key = TimerKey {
                    module,
                    scope: scope.clone(),
                    handler: def.handler,
                };
                desired_bytes = desired_bytes.saturating_add(key.scheduler_size());
                if desired_bytes > self.queue_budget {
                    return Err("scheduler memory budget exceeded".into());
                }
                if desired.insert(key, def.clone()).is_some() {
                    return Err("duplicate timer".into());
                }
            }
            Ok(())
        };
        add(
            0,
            None,
            &modules[0].ui.as_ref().ok_or("missing root view")?.timers,
        )?;
        for (path, instance) in instances {
            add(
                instance.module,
                Some(path.clone()),
                &modules[instance.module]
                    .ui
                    .as_ref()
                    .and_then(|v| v.component(instance.owner))
                    .ok_or("missing timer component")?
                    .timers,
            )?;
        }
        // Keep dynamic timers only while their owning scope exists.
        self.timers.retain(|key, t| {
            if t.dynamic {
                key.scope.as_ref().is_none_or(|p| instances.contains_key(p))
            } else {
                desired.contains_key(key)
            }
        });
        self.timer_bytes = self
            .timers
            .keys()
            .fold(0usize, |n, key| n.saturating_add(key.scheduler_size()));
        self.retain_subscriptions(|sub| {
            sub.scope.as_ref().is_none_or(|path| {
                instances.get(path).is_some_and(|instance| {
                    instance.module == sub.target.module
                        && modules[sub.target.module].functions[sub.target.function].owner
                            == Some(instance.owner)
                })
            })
        });
        // Drop work whose generation, timer, or component route is obsolete.
        let timers = &self.timers;
        self.queue.retain(|(_, job)| match job {
            Job::Event { generation: g, .. } => *g == generation,
            Job::Timer(key, _) => timers.contains_key(key),
            Job::System { .. } => true, // already reconciled with live subscriptions above
            Job::ModuleEvent { .. } => true, // static handlers live in the linked module
            Job::Component {
                source, event, key, ..
            } => instances
                .get(source)
                .and_then(|i| i.listeners.get(event))
                .is_some_and(|r| r.key() == *key),
        });
        self.refresh_queue_bytes();
        for (key, def) in desired {
            if !self.timers.contains_key(&key) {
                self.check_bytes(key.scheduler_size())?;
                let due = self
                    .clock
                    .checked_add(u64::from(def.interval_ms))
                    .ok_or("clock exhausted")?;
                self.timer_bytes += key.scheduler_size();
                self.timers.insert(
                    key,
                    Timer {
                        due: Some(due),
                        interval: def.interval_ms,
                        repeat: def.repeat,
                        dynamic: false,
                        security: security.clone(),
                    },
                );
            }
        }
        Ok(())
    }

    /// Schedules or replaces a dynamic timer using the internal clock.
    ///
    /// `key` (`TimerKey`) identifies the timer and its scope.
    /// `interval` (`u32`) is the interval in milliseconds.
    /// `repeat` (`bool`) selects repeating rather than one-shot execution.
    /// Returns `Ok(())` after installing the timer and clearing its queued jobs.
    ///
    /// # Errors
    ///
    /// Rejects invalid intervals, replacement of declared timers, exhausted scheduler
    /// memory, and deadline overflow.
    pub fn schedule(
        &mut self,
        key: TimerKey,
        interval: u32,
        repeat: bool,
        security: Option<SecurityContext>,
    ) -> Result<()> {
        if interval == 0 {
            return Err("timer interval limit".into());
        }
        // A dynamic request must never override a declarative timer.
        if self.timers.get(&key).is_some_and(|t| !t.dynamic) {
            return Err("cannot replace declared timer".into());
        }
        let additional = if self.timers.contains_key(&key) {
            0
        } else {
            key.scheduler_size()
        };
        self.check_bytes(additional)?;
        // Compute the deadline before mutating queue or timer state.
        let due = self
            .clock
            .checked_add(u64::from(interval))
            .ok_or("clock exhausted")?;
        // Discard pending work associated with the previous timer configuration.
        self.queue
            .retain(|(_, j)| !matches!(j, Job::Timer(k, _) if k == &key));
        self.refresh_queue_bytes();
        self.timer_bytes += additional;
        self.timers.insert(
            key,
            Timer {
                due: Some(due),
                interval,
                repeat,
                dynamic: true,
                security,
            },
        );
        Ok(())
    }

    /// Cancels a dynamic timer and removes its pending jobs.
    ///
    /// `key` (`&TimerKey`) identifies the timer to remove.
    /// Returns `Ok(())` even if the timer is absent.
    ///
    /// # Errors
    ///
    /// Returns an error if the key refers to a declarative timer.
    pub fn cancel(&mut self, key: &TimerKey) -> Result<()> {
        if self.timers.get(key).is_some_and(|t| !t.dynamic) {
            return Err("cannot cancel declared timer".into());
        }
        if self.timers.remove(key).is_some() {
            self.timer_bytes -= key.scheduler_size();
        }
        self.queue
            .retain(|(_, j)| !matches!(j, Job::Timer(k, _) if k == key));
        self.refresh_queue_bytes();
        Ok(())
    }

    /// Appends a job to the pending event queue.
    ///
    /// `job` (`Job`) is the work item to enqueue. Returns `Ok(())` on insertion.
    ///
    /// # Errors
    ///
    /// Returns an error without inserting the job when its logical memory budget is exhausted.
    pub fn push(&mut self, job: Job) -> Result<()> {
        if matches!(&job, Job::Timer(..)) {
            return Err("timer delivery must use scheduler clock".into());
        }
        self.check_payloads(std::slice::from_ref(&job))?;
        let key = (self.order.next()?, 0);
        self.queued_bytes += job.queue_size();
        self.queue.push_back((key, job));
        Ok(())
    }

    /// Checks the combined logical size of pending and proposed job payloads.
    ///
    /// `jobs` (`&[Job]`) contains the additional jobs to budget.
    /// Returns `Ok(())` if their combined size with the queue is within the limit.
    /// Does not modify the scheduler.
    ///
    /// # Errors
    ///
    /// Returns an error when the combined payload budget is exceeded.
    pub fn check_payloads(&self, jobs: &[Job]) -> Result<()> {
        self.check_bytes(
            jobs.iter()
                .fold(0usize, |n, job| n.saturating_add(job.queue_size())),
        )
    }

    /// Inspect the first eligible delivery without removing it or its timer reservation.
    pub(crate) fn first_ready(&self, mut eligible: impl FnMut(&Job) -> bool) -> Option<ReadyKey> {
        self.queue
            .iter()
            .find(|(_, job)| eligible(job))
            .map(|(key, _)| *key)
    }

    /// Removes and returns the first eligible queued job.
    ///
    /// `eligible` (`impl FnMut(&Job) -> bool`) is called in queue order to
    /// select a job. Returns `None` when no job satisfies the predicate.
    /// Also removes an exhausted dynamic one-shot timer when its job is dequeued.
    /// The predicate may have caller-defined side effects.
    pub fn pop_where(&mut self, mut eligible: impl FnMut(&Job) -> bool) -> Option<Job> {
        let index = self.queue.iter().position(|(_, job)| eligible(job))?;
        let (_, job) = self.queue.remove(index)?;
        self.queued_bytes -= job.queue_size();
        if let Job::Timer(key, _) = &job {
            if self
                .timers
                .get(key)
                .is_some_and(|t| t.dynamic && !t.repeat && t.due.is_none())
            {
                self.timers.remove(key);
                self.timer_bytes -= key.scheduler_size();
            }
        }
        Some(job)
    }

    /// Advances the host-driven scheduler clock and queues eligible timer jobs.
    ///
    /// `delta` (`u32`) is elapsed time in milliseconds.
    /// `busy` (`&BTreeSet<TimerKey>`) identifies handlers already in progress.
    /// `paused` (`&BTreeSet<u64>`) identifies suspended window handles.
    /// Returns `Ok(())` after updating timer deadlines, the queue, and the clock.
    ///
    /// # Errors
    ///
    /// Rejects arithmetic overflow and inconsistent
    /// internal timer state. Errors may occur after partial timer updates.
    pub fn advance(
        &mut self,
        delta: u32,
        busy: &BTreeSet<TimerKey>,
        paused: &BTreeSet<u64>,
    ) -> Result<()> {
        let clock = self
            .clock
            .checked_add(u64::from(delta))
            .ok_or("clock exhausted")?;
        // Freeze deadlines of suspended windows while other windows continue.
        for (key, timer) in &mut self.timers {
            let window = match key.scope.as_ref().and_then(|p| p.first()) {
                Some(KeyPart::Window(h)) => *h,
                _ => 0,
            };
            if paused.contains(&window) {
                if let Some(due) = timer.due {
                    timer.due = Some(due.checked_add(u64::from(delta)).ok_or("clock exhausted")?);
                }
            }
        }
        // Never iterate over missed ticks. Deliver at most one event per timer,
        // and preserve phase of repeating timers after a large clock advance.
        let queued: BTreeSet<_> = self
            .queue
            .iter()
            .filter_map(|(_, j)| match j {
                Job::Timer(key, _) => Some(key.clone()),
                _ => None,
            })
            .collect();
        let mut due: Vec<_> = self
            .timers
            .iter()
            .filter_map(|(key, t)| {
                let window = match key.scope.as_ref().and_then(|p| p.first()) {
                    Some(KeyPart::Window(h)) => *h,
                    _ => 0,
                };
                if paused.contains(&window) {
                    None
                } else {
                    t.due
                        .filter(|due| *due <= clock)
                        .map(|due| (due, key.clone()))
                }
            })
            .collect();
        due.sort();
        for (_, key) in due {
            let timer = self.timers.get_mut(&key).ok_or("missing due timer")?;
            let old = timer.due.ok_or("missing due time")?;
            if busy.contains(&key) && !timer.repeat {
                continue;
            }
            if !queued.contains(&key) && !busy.contains(&key) {
                // The live timer already reserved room for this delivery.
                self.queue.push_back((
                    (self.order.next()?, 0),
                    Job::Timer(key.clone(), timer.security.clone()),
                ));
            }
            timer.due = if timer.repeat {
                let interval = u64::from(timer.interval);
                let remainder = (clock - old) % interval;
                Some(
                    clock
                        .checked_add(interval - remainder)
                        .ok_or("clock exhausted")?,
                )
            } else {
                None
            };
        }
        self.clock = clock;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timers_use_memory_and_reserve_delivery_without_count_limit() {
        let key = |n: u128| TimerKey {
            module: 0,
            scope: None,
            handler: Id::new(n).unwrap(),
        };
        let mut scheduler = Scheduler::new(300 * key(1).scheduler_size(), ReadyOrder::default());
        for n in 1..=300 {
            scheduler.schedule(key(n), 1, false, None).unwrap();
        }
        assert!(scheduler.schedule(key(301), 1, false, None).is_err());
        scheduler
            .advance(1, &BTreeSet::new(), &BTreeSet::new())
            .unwrap();
        assert_eq!(scheduler.queue.len(), 300);
        assert!(matches!(
            scheduler.pop_where(|_| true),
            Some(Job::Timer(..))
        ));
        scheduler.schedule(key(301), 1, false, None).unwrap();
        scheduler.cancel(&key(301)).unwrap();
        scheduler.schedule(key(302), 1, false, None).unwrap();
    }

    #[test]
    fn queue_metadata_consumes_budget_even_without_arguments() {
        let mut scheduler = Scheduler::new(300 * 128, ReadyOrder::default());
        let event = Id::new(1).unwrap();
        for _ in 0..300 {
            scheduler
                .push(Job::Event {
                    generation: 1,
                    node: 0,
                    event,
                    args: vec![],
                })
                .unwrap();
        }
        assert!(scheduler
            .push(Job::Event {
                generation: 1,
                node: 0,
                event,
                args: vec![]
            })
            .is_err());
        assert!(scheduler.pop_where(|_| true).is_some());
        scheduler
            .push(Job::Event {
                generation: 1,
                node: 0,
                event,
                args: vec![],
            })
            .unwrap();
    }
}
