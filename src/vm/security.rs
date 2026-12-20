//! Monotonic opcode restrictions shared by execution contexts and their descendants.
//! Security state is deliberately outside transactional guest state.
use super::memory::MemoryAccount;
use crate::{RestrictionMode, RestrictionTarget, Result};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex},
};

#[derive(Default)]
pub(super) struct Restrictions(BTreeMap<RestrictionTarget, RestrictionMode>);
impl Restrictions {
    #[cfg_attr(not(feature = "native-execution"), allow(dead_code))]
    pub(super) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub(super) fn mode(&self, target: RestrictionTarget) -> Option<RestrictionMode> {
        self.0.get(&target).copied()
    }
    pub(super) fn additional_bytes(&self, target: RestrictionTarget) -> usize {
        if self.0.contains_key(&target) {
            0
        } else {
            32
        }
    }
    pub(super) fn restrict(&mut self, target: RestrictionTarget, mode: RestrictionMode) {
        self.0
            .entry(target)
            .and_modify(|old| *old = (*old).max(mode))
            .or_insert(mode);
    }
    pub(super) fn account_memory(&self, account: &mut MemoryAccount) -> Result<()> {
        account.slots(self.0.len(), 32)
    }
}

#[derive(Default)]
struct State {
    parents: Vec<SecurityContext>,
    restrictions: Restrictions,
}

// A cloned context is the same security principal, not a copy of its policy.
// A journal snapshot can never restore an earlier, weaker policy.
#[derive(Clone, Default)]
pub(crate) struct SecurityContext(Arc<Mutex<State>>);
impl SecurityContext {
    fn identity(&self) -> usize {
        Arc::as_ptr(&self.0) as usize
    }

    fn walk(&self, mut visit: impl FnMut(&Self, &State) -> Result<()>) -> Result<()> {
        let mut pending = vec![self.clone()];
        let mut seen = BTreeSet::new();
        while let Some(node) = pending.pop() {
            if !seen.insert(node.identity()) {
                continue;
            }
            let state = node
                .0
                .lock()
                .map_err(|_| "execution security state poisoned")?;
            visit(&node, &state)?;
            pending.extend(state.parents.iter().cloned());
        }
        Ok(())
    }

    fn contains(&self, identity: usize) -> Result<bool> {
        let mut found = false;
        self.walk(|node, _| {
            found |= node.identity() == identity;
            Ok(())
        })?;
        Ok(found)
    }

    /// Check a proposed ancestry edge before accounting and publication.
    pub(crate) fn inheritance_bytes(&self, parent: Option<&Self>) -> Result<usize> {
        let Some(parent) = parent else {
            return Ok(0);
        };
        if self.contains(parent.identity())? {
            return Ok(0);
        }
        if parent.contains(self.identity())? {
            return Err("cyclic execution security inheritance".into());
        }
        Ok(16)
    }

    /// Inheritance is monotonic. Starting a previously created stack under a
    /// stricter context cannot turn that new execution into an escape path.
    pub(crate) fn inherit(&self, parent: Option<&Self>) -> Result<()> {
        if self.inheritance_bytes(parent)? != 0 {
            let parent = parent.ok_or("missing execution security parent")?;
            self.0
                .lock()
                .map_err(|_| "execution security state poisoned")?
                .parents
                .push(parent.clone());
        }
        Ok(())
    }

    #[cfg_attr(not(feature = "native-execution"), allow(dead_code))]
    pub(super) fn is_unrestricted(&self) -> Result<bool> {
        let mut unrestricted = true;
        self.walk(|_, state| {
            unrestricted &= state.restrictions.is_empty();
            Ok(())
        })?;
        Ok(unrestricted)
    }

    pub(super) fn mode(&self, target: RestrictionTarget) -> Result<Option<RestrictionMode>> {
        let mut mode = None;
        self.walk(|_, state| {
            mode = mode.max(state.restrictions.mode(target));
            Ok(())
        })?;
        Ok(mode)
    }

    pub(super) fn additional_bytes(&self, target: RestrictionTarget) -> Result<usize> {
        Ok(self
            .0
            .lock()
            .map_err(|_| "execution security state poisoned")?
            .restrictions
            .additional_bytes(target))
    }

    pub(super) fn restrict(&self, target: RestrictionTarget, mode: RestrictionMode) -> Result<()> {
        self.0
            .lock()
            .map_err(|_| "execution security state poisoned")?
            .restrictions
            .restrict(target, mode);
        Ok(())
    }

    pub(crate) fn account_memory(&self, account: &mut MemoryAccount) -> Result<()> {
        self.walk(|node, state| {
            if account.first_security(node.identity()) {
                account.add(32)?;
                account.slots(state.parents.len(), 16)?;
                state.restrictions.account_memory(account)?;
            }
            Ok(())
        })
    }
}
