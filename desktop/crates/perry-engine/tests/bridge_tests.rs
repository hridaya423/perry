use perry_contract::bridge::{Mirror, StateUpdate};
use perry_contract::state::{AppState, SliceId};
use perry_engine::fixtures::settings;
use perry_engine::store::Store;
use perry_platform::defaults::MemoryDefaults;
use proptest::prelude::*;

fn initial() -> AppState {
    AppState::new(settings(&MemoryDefaults::default()))
}

fn write(store: &Store, slice: u8, text: &str) -> Option<StateUpdate> {
    let id = if slice.is_multiple_of(2) { SliceId::Activity } else { SliceId::Session };
    let changed = store.write(id, |state| match id {
        SliceId::Activity => state.activity.title = text.into(),
        _ => state.session.status_line = text.into(),
    });
    changed.then(|| StateUpdate { revision: store.revision(), value: store.snapshot(&[id]).slices.remove(0) })
}

proptest! {
    #[test]
    fn a_mirror_converges_whatever_order_updates_arrive_in(
        writes in proptest::collection::vec((any::<u8>(), "[a-c]{0,2}"), 1..40),
        snapshot_at in any::<prop::sample::Index>(),
        order in any::<prop::sample::Index>(),
    ) {
        let store = Store::new(initial());
        let snapshot_after = snapshot_at.index(writes.len() + 1);
        let mut snapshot = None;
        let mut updates = Vec::new();
        for (step, (slice, text)) in writes.iter().enumerate() {
            if step == snapshot_after {
                snapshot = Some(store.snapshot(&SliceId::ALL));
            }
            updates.extend(write(&store, *slice, text));
        }
        let snapshot = snapshot.unwrap_or_else(|| store.snapshot(&SliceId::ALL));
        let mut mirror = Mirror::new(initial(), snapshot);
        let rotate = order.index(updates.len() + 1).min(updates.len());
        updates.rotate_left(rotate);
        updates.reverse();
        let replayed = updates.clone();
        for update in updates.into_iter().chain(replayed) {
            mirror.apply(update);
        }
        prop_assert_eq!(&mirror.state, &store.read(Clone::clone));
    }
}

#[test]
fn a_mirror_drops_updates_its_snapshot_already_holds() {
    let store = Store::new(initial());
    let stale = write(&store, 0, "old").unwrap();
    let mut mirror = Mirror::new(initial(), store.snapshot(&SliceId::ALL));
    assert!(!mirror.apply(stale));
    let newer = write(&store, 0, "new").unwrap();
    assert!(mirror.apply(newer.clone()));
    assert!(!mirror.apply(newer));
    assert_eq!(mirror.state.activity.title, "new");
}
