//! The engine's copy of `AppState`, with one global revision.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use perry_contract::bridge::{Snapshot, StateUpdate};
use perry_contract::state::{AppState, SliceId};
use tokio::sync::Notify;

struct Inner {
    state: AppState,
    revision: u64,
    slice_revisions: BTreeMap<SliceId, u64>,
    dirty: BTreeSet<SliceId>,
}

/// Lives on the main actor. Every change that alters a slice bumps the
/// revision once and marks the slice for the publisher; a write that leaves
/// the slice equal changes nothing.
pub struct Store {
    inner: RefCell<Inner>,
    changed: Notify,
}

impl Store {
    pub fn new(state: AppState) -> Self {
        Self {
            inner: RefCell::new(Inner { state, revision: 0, slice_revisions: BTreeMap::new(), dirty: BTreeSet::new() }),
            changed: Notify::new(),
        }
    }

    pub fn revision(&self) -> u64 {
        self.inner.borrow().revision
    }

    pub fn read<R>(&self, read: impl FnOnce(&AppState) -> R) -> R {
        read(&self.inner.borrow().state)
    }

    /// Applies `edit` to slice `id`. Returns whether the slice changed.
    pub fn write(&self, id: SliceId, edit: impl FnOnce(&mut AppState)) -> bool {
        let mut inner = self.inner.borrow_mut();
        let before = inner.state.slice(id);
        edit(&mut inner.state);
        if inner.state.slice(id) == before {
            return false;
        }
        inner.revision += 1;
        let revision = inner.revision;
        inner.slice_revisions.insert(id, revision);
        inner.dirty.insert(id);
        drop(inner);
        self.changed.notify_one();
        true
    }

    /// What `perry_snapshot(slices)` returns.
    pub fn snapshot(&self, ids: &[SliceId]) -> Snapshot {
        let inner = self.inner.borrow();
        Snapshot { revision: inner.revision, slices: ids.iter().map(|id| inner.state.slice(*id)).collect() }
    }

    pub(crate) fn dirty(&self) -> Vec<SliceId> {
        self.inner.borrow().dirty.iter().copied().collect()
    }

    /// The slice's current value, tagged with the revision of its last change, and clears its mark.
    pub(crate) fn take_update(&self, id: SliceId) -> Option<StateUpdate> {
        let mut inner = self.inner.borrow_mut();
        if !inner.dirty.remove(&id) {
            return None;
        }
        Some(StateUpdate { revision: inner.slice_revisions[&id], value: inner.state.slice(id) })
    }

    pub(crate) async fn changed(&self) {
        self.changed.notified().await;
    }
}
