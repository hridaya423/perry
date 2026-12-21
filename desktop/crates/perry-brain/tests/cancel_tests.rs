use std::sync::mpsc;
use std::time::Duration;

use perry_brain::cancel::{self, CancelToken};

#[test]
fn test_cancel_waits_until_the_gate_is_released() {
    let token = CancelToken::new();
    let (cancelled_inside, observed) = mpsc::channel();
    let canceller = token.with_gate(|| {
        let other = token.clone();
        let canceller = std::thread::spawn(move || other.cancel());
        std::thread::sleep(Duration::from_millis(200));
        cancelled_inside.send(token.is_cancelled()).unwrap();
        canceller
    });
    canceller.join().unwrap();
    assert!(!observed.recv().unwrap(), "a cancel landed while the gate was held");
    assert!(token.is_cancelled());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_a_cancel_during_admission_lands_after_the_admitted_work_starts() {
    let token = CancelToken::new();
    let canceller = std::sync::Mutex::new(None);
    let started_uncancelled = token
        .admit(
            || {
                let other = token.clone();
                *canceller.lock().unwrap() = Some(std::thread::spawn(move || other.cancel()));
                std::thread::sleep(Duration::from_millis(200));
                true
            },
            async { !token.is_cancelled() },
        )
        .await;
    canceller.lock().unwrap().take().unwrap().join().unwrap();
    assert_eq!(started_uncancelled, Some(true), "the cancel overtook an admission in progress");
    assert!(token.is_cancelled());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_linked_work_is_cancelled_when_its_caller_is() {
    let caller = CancelToken::new();
    let shared = CancelToken::new();
    let linked_to = shared.clone();
    let task = cancel::spawn_with(caller.clone(), async move {
        cancel::linked(&linked_to, async {
            cancel::cancelled().await;
            cancel::is_cancelled()
        })
        .await
    });
    tokio::time::sleep(Duration::from_millis(50)).await;
    caller.cancel();
    let outcome =
        tokio::time::timeout(Duration::from_secs(5), task.join()).await.expect("the linked work saw its caller's Stop");
    assert_eq!(outcome, Some(true));
    assert!(!shared.is_cancelled(), "cancelling one caller must not cancel the shared token");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_linked_work_is_cancelled_when_its_token_is() {
    let shared = CancelToken::new();
    let linked_to = shared.clone();
    let task = cancel::spawn(async move { cancel::linked(&linked_to, cancel::cancelled()).await });
    tokio::time::sleep(Duration::from_millis(50)).await;
    shared.cancel();
    let outcome =
        tokio::time::timeout(Duration::from_secs(5), task.join()).await.expect("the linked work saw the token's Stop");
    assert_eq!(outcome, Some(()));
}

#[tokio::test]
async fn test_dropping_a_task_handle_cancels_its_token() {
    let handle = cancel::spawn(std::future::pending::<()>());
    let token = handle.token().clone();
    assert!(!token.is_cancelled());
    drop(handle);
    assert!(token.is_cancelled(), "work linked to a dropped task kept running");
}

#[tokio::test]
async fn test_a_detached_task_keeps_its_token() {
    let handle = cancel::spawn(async {});
    let token = handle.token().clone();
    handle.detach();
    assert!(!token.is_cancelled());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_admitted_work_can_cancel_its_own_tree_at_once() {
    let token = CancelToken::new();
    let child = token.child();
    let outcome = tokio::time::timeout(
        Duration::from_secs(5),
        token.admit(|| true, async {
            child.cancel();
            let child_cancelled = child.is_cancelled();
            token.cancel();
            child_cancelled && token.is_cancelled()
        }),
    )
    .await
    .expect("a cancel from inside admitted work must not wait for its own admission");
    assert_eq!(outcome, Some(true));
}

#[test]
fn test_a_cancel_from_another_thread_waits_even_while_the_gate_is_reentered() {
    let token = CancelToken::new();
    let (cancelled_inside, observed) = mpsc::channel();
    let canceller = token.with_gate(|| {
        token.with_gate(|| {
            let other = token.clone();
            let canceller = std::thread::spawn(move || other.cancel());
            std::thread::sleep(Duration::from_millis(200));
            cancelled_inside.send(token.is_cancelled()).unwrap();
            canceller
        })
    });
    canceller.join().unwrap();
    assert!(!observed.recv().unwrap());
    assert!(token.is_cancelled());
}
