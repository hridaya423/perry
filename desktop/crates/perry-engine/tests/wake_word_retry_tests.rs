mod voice_support;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use perry_engine::voice::wake_word::{WakeWordCallbacks, WakeWordListener};
use voice_support::run_local;

fn listener(failures: &Rc<RefCell<Vec<String>>>) -> WakeWordListener {
    let reported = failures.clone();
    WakeWordListener::new(
        None,
        WakeWordCallbacks {
            on_failure: Box::new(move |reason| reported.borrow_mut().push(reason)),
            ..WakeWordCallbacks::default()
        },
    )
}

fn delays(milliseconds: u64) -> Vec<Duration> {
    vec![Duration::from_millis(milliseconds); 3]
}

fn counting(listener: &WakeWordListener, fails: impl Fn(usize) -> bool + 'static) -> Rc<Cell<usize>> {
    let attempts = Rc::new(Cell::new(0));
    let counted = attempts.clone();
    listener.set_begin_listening(move || {
        counted.set(counted.get() + 1);
        if fails(counted.get()) { Err("mic busy".into()) } else { Ok(()) }
    });
    attempts
}

#[test]
fn test_one_thrown_start_retries_without_reporting_failure() {
    run_local(async {
        let failures = Rc::default();
        let listener = listener(&failures);
        listener.set_retry_delays(delays(10));
        let attempts = counting(&listener, |attempt| attempt == 1);

        listener.start();
        tokio::time::sleep(Duration::from_millis(300)).await;

        assert_eq!(attempts.get(), 2);
        assert!(failures.borrow().is_empty());
        listener.stop();
    });
}

#[test]
fn test_persistent_failure_is_reported_after_three_retries() {
    run_local(async {
        let failures = Rc::default();
        let listener = listener(&failures);
        listener.set_retry_delays(delays(10));
        let attempts = counting(&listener, |_| true);

        listener.start();
        tokio::time::sleep(Duration::from_millis(500)).await;

        assert_eq!(attempts.get(), 4);
        assert_eq!(failures.borrow().as_slice(), ["mic busy"]);
        listener.stop();
    });
}

#[test]
fn test_stopping_cancels_pending_retries() {
    run_local(async {
        let listener = listener(&Rc::default());
        listener.set_retry_delays(delays(50));
        let attempts = counting(&listener, |_| true);

        listener.start();
        listener.stop();
        tokio::time::sleep(Duration::from_millis(300)).await;

        assert_eq!(attempts.get(), 1);
    });
}

#[test]
fn test_starting_again_during_a_retry_runs_one_chain_and_reports_once() {
    run_local(async {
        let failures = Rc::default();
        let listener = listener(&failures);
        listener.set_retry_delays(delays(20));
        let attempts = counting(&listener, |_| true);

        listener.start();
        listener.start();
        tokio::time::sleep(Duration::from_millis(500)).await;

        assert_eq!(attempts.get(), 5);
        assert_eq!(failures.borrow().as_slice(), ["mic busy"]);
        listener.stop();
    });
}
