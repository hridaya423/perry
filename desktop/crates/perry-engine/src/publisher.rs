//! Sends changed slices to the shell: at most once per 16 ms per slice, the
//! latest value winning, and nothing at all (no timer either) while idle.

use std::collections::BTreeMap;
use std::time::Duration;

use perry_contract::state::SliceId;
use tokio::time::Instant;

use crate::shell::Shell;
use crate::store::Store;

pub const INTERVAL: Duration = Duration::from_millis(16);

/// Runs on the main actor for the life of the engine.
pub async fn run(store: &Store, shell: &dyn Shell) {
    let mut last_sent: BTreeMap<SliceId, Instant> = BTreeMap::new();
    loop {
        let now = Instant::now();
        let mut next_due: Option<Instant> = None;
        for id in store.dirty() {
            let due = last_sent.get(&id).map_or(now, |sent| *sent + INTERVAL);
            if due <= now {
                if let Some(update) = store.take_update(id) {
                    shell.publish(update);
                    last_sent.insert(id, now);
                }
            } else {
                next_due = Some(next_due.map_or(due, |current| current.min(due)));
            }
        }
        match next_due {
            Some(due) => {
                tokio::select! {
                    () = tokio::time::sleep_until(due) => {}
                    () = store.changed() => {}
                }
            }
            None => store.changed().await,
        }
    }
}
