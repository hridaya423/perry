use std::time::Duration;

use perry_contract::state::activity::ActivitySlice;
use perry_contract::state::{AppState, SliceId, SliceValue};
use perry_engine::fixtures::settings;
use perry_engine::publisher;
use perry_engine::store::Store;
use perry_engine::testing::shell::RecordingShell;
use perry_platform::defaults::MemoryDefaults;
use tokio::time::sleep;

fn store() -> Store {
    Store::new(AppState::new(settings(&MemoryDefaults::default())))
}

fn set_title(store: &Store, title: &str) -> bool {
    store.write(SliceId::Activity, |state| state.activity.title = title.into())
}

fn titles(shell: &RecordingShell) -> Vec<(u64, String)> {
    shell
        .published()
        .into_iter()
        .filter_map(|update| match update.value {
            SliceValue::Activity(activity) => Some((update.revision, activity.title)),
            _ => None,
        })
        .collect()
}

async fn with_publisher(store: &Store, shell: &RecordingShell, script: impl Future<Output = ()>) {
    tokio::select! {
        biased;
        () = script => {}
        () = publisher::run(store, shell) => unreachable!("the publisher runs for the life of the engine"),
    }
}

const MS: Duration = Duration::from_millis(1);

#[test]
fn test_every_change_bumps_one_global_revision() {
    let store = store();
    assert!(set_title(&store, "One"));
    assert!(store.write(SliceId::Session, |state| state.session.status_line = "Working".into()));
    assert_eq!(store.revision(), 2);
    let snapshot = store.snapshot(&[SliceId::Activity, SliceId::Session]);
    assert_eq!(snapshot.revision, 2);
    assert_eq!(snapshot.slices[0].id(), SliceId::Activity);
    assert_eq!(snapshot.slices[1].id(), SliceId::Session);
}

#[test]
fn test_a_write_that_changes_nothing_keeps_the_revision() {
    let store = store();
    assert!(!store.write(SliceId::Activity, |state| state.activity.title = ActivitySlice::default().title));
    assert_eq!(store.revision(), 0);
}

#[tokio::test(start_paused = true)]
async fn test_a_change_is_published_at_once_with_its_revision() {
    let (store, shell) = (store(), RecordingShell::default());
    with_publisher(&store, &shell, async {
        set_title(&store, "One");
        sleep(MS).await;
        assert_eq!(titles(&shell), [(1, "One".to_owned())]);
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn test_a_burst_publishes_at_most_once_per_16_ms_with_the_latest_value() {
    let (store, shell) = (store(), RecordingShell::default());
    with_publisher(&store, &shell, async {
        set_title(&store, "0");
        sleep(MS / 2).await;
        for step in 1..=10 {
            set_title(&store, &step.to_string());
            sleep(MS).await;
        }
        sleep(Duration::from_millis(4)).await;
        assert_eq!(titles(&shell), [(1, "0".to_owned())]);
        sleep(Duration::from_millis(2)).await;
        assert_eq!(titles(&shell), [(1, "0".to_owned()), (11, "10".to_owned())]);
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn test_slices_are_throttled_separately() {
    let (store, shell) = (store(), RecordingShell::default());
    with_publisher(&store, &shell, async {
        set_title(&store, "One");
        sleep(MS).await;
        store.write(SliceId::Session, |state| state.session.status_line = "Working".into());
        sleep(MS).await;
        let ids: Vec<SliceId> = shell.published().iter().map(|update| update.value.id()).collect();
        assert_eq!(ids, [SliceId::Activity, SliceId::Session]);
    })
    .await;
}

#[tokio::test(start_paused = true)]
async fn test_nothing_is_published_while_idle() {
    let (store, shell) = (store(), RecordingShell::default());
    with_publisher(&store, &shell, async {
        set_title(&store, "One");
        sleep(MS).await;
        set_title(&store, "One");
        sleep(Duration::from_secs(60)).await;
        assert_eq!(shell.published().len(), 1);
        assert!(shell.commands().is_empty());
    })
    .await;
}
