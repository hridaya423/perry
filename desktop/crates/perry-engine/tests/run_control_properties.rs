mod foreground_support;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use foreground_support::{
    AnswerProvider, ApprovingConfirmer, Harness, Options, VerifiedVerifier, main_actor, routine, routine_window,
    wait_until,
};
use futures::FutureExt;
use perry_core::action_policy::ApprovalScope;
use perry_core::task_id::TaskId;
use perry_core::transcript_store::TranscriptOutcome;
use perry_drivers::testing::FakeScreenWorker;
use perry_engine::session::controller::{ExecutionLifecycle, SessionState};
use perry_engine::tasks::typed_router::TypedActionRouter;
use perry_runtimes::do_supervisor::{Control, DoSupervisor};
use perry_runtimes::execution_plan::{
    ComputerCommand, ExecutableAction, ExecutionPlan, KeyModifier, Operation, Postcondition, WindowIdentity,
};
use perry_runtimes::runtime_types::{ScreenContext, TypedDoEvent};
use proptest::prelude::*;
use tokio::sync::Semaphore;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Press {
    Pause,
    Resume,
    Stop,
}

fn press() -> impl Strategy<Value = (Press, u64)> {
    (prop_oneof![Just(Press::Pause), Just(Press::Resume), Just(Press::Stop)], 0u64..25)
}

#[derive(Debug, PartialEq)]
enum Entry {
    Paused,
    Resumed,
    Started,
}

fn plan(steps: usize) -> ExecutionPlan {
    let target = routine_window().target;
    let window =
        WindowIdentity::new(target.bundle_id, target.process_id, target.window_id as u32, target.connection_generation);
    let actions: Vec<_> = (0..steps)
        .map(|index| {
            ExecutableAction::new(
                format!("step-{index}"),
                format!("press return {index}"),
                ApprovalScope::Plan,
                Operation::Computer {
                    window: window.clone(),
                    command: ComputerCommand::PressKey {
                        key: "return".into(),
                        modifiers: Vec::<KeyModifier>::new(),
                        target: None,
                    },
                },
                Postcondition::ElementValue(String::new()),
            )
            .unwrap()
        })
        .collect();
    let scopes: Vec<_> = actions.iter().flat_map(|action| action.operation.required_scopes()).collect();
    ExecutionPlan::new(TaskId::new("property"), "press return", actions, scopes).unwrap()
}

fn supervisor_case(presses: Vec<(Press, u64)>, pacing: Vec<u64>) -> Result<(), TestCaseError> {
    let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
    let log = Arc::new(Mutex::new(Vec::<Entry>::new()));
    let gate = Arc::new(Semaphore::new(0));
    let worker = Arc::new(FakeScreenWorker { gate: Some(gate.clone()), ..FakeScreenWorker::default() });
    worker.windows.lock().unwrap().push(routine_window());
    let started_log = log.clone();
    let planned = Arc::new(AtomicBool::new(false));
    let on_planned = planned.clone();
    let supervisor = Arc::new(
        DoSupervisor::new(Arc::new(ApprovingConfirmer))
            .with_typed_verifier(Arc::new(VerifiedVerifier))
            .with_event_handler(Arc::new(move |event| {
                if matches!(event, perry_runtimes::runtime_types::DoEvent::Planned { .. }) {
                    on_planned.store(true, Ordering::SeqCst);
                }
                async {}.boxed()
            }))
            .with_typed_event_handler(Arc::new(move |event| {
                if matches!(event, TypedDoEvent::ActionStarted { .. }) {
                    started_log.lock().unwrap().push(Entry::Started);
                }
                async {}.boxed()
            })),
    );
    let steps = pacing.len();
    let router = TypedActionRouter { worker: Some(worker.clone()), ..TypedActionRouter::default() };
    let running = supervisor.clone();
    let run = runtime.spawn(async move { running.run(&plan(steps), &ScreenContext::empty(), None, &router).await });

    let feeder = {
        let gate = gate.clone();
        std::thread::spawn(move || {
            for delay in pacing {
                std::thread::sleep(Duration::from_millis(delay));
                gate.add_permits(1);
            }
        })
    };
    let controls = {
        let supervisor = supervisor.clone();
        let log = log.clone();
        std::thread::spawn(move || {
            while !planned.load(Ordering::SeqCst) {
                std::thread::yield_now();
            }
            for (press, delay) in presses {
                std::thread::sleep(Duration::from_millis(delay));
                let mut log = log.lock().unwrap();
                match press {
                    Press::Pause => {
                        supervisor.control(Control::Pause);
                        log.push(Entry::Paused);
                    }
                    Press::Resume => {
                        supervisor.control(Control::Resume);
                        log.push(Entry::Resumed);
                    }
                    Press::Stop => {
                        supervisor.control(Control::Cancel);
                    }
                }
            }
            supervisor.control(Control::Resume);
            log.lock().unwrap().push(Entry::Resumed);
        })
    };
    controls.join().unwrap();
    feeder.join().unwrap();
    gate.add_permits(64);
    runtime.block_on(run).unwrap();

    let executed = worker.executed.lock().unwrap().len();
    let log = log.lock().unwrap();
    let started = log.iter().filter(|entry| **entry == Entry::Started).count();
    prop_assert!(
        started >= executed,
        "an action ran without being reported as started: {} started, {} ran",
        started,
        executed
    );
    let mut paused = false;
    let mut started_while_paused = 0;
    for entry in log.iter() {
        match entry {
            Entry::Paused => {
                paused = true;
                started_while_paused = 0;
            }
            Entry::Resumed => paused = false,
            Entry::Started if paused => {
                started_while_paused += 1;
                prop_assert!(
                    started_while_paused <= 1,
                    "more than the one admitted action started while paused: {:?}",
                    *log
                );
            }
            Entry::Started => {}
        }
    }
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 48, failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn test_supervisor_controls_from_another_thread_keep_the_run_honest(
        presses in proptest::collection::vec(press(), 1..8),
        pacing in proptest::collection::vec(0u64..15, 1..6),
    ) {
        supervisor_case(presses, pacing)?;
    }
}

fn foreground_case(
    presses: Vec<(Press, u64)>,
    pacing: Vec<u64>,
    supervisor: &tokio::runtime::Runtime,
) -> Result<(), TestCaseError> {
    main_actor(async {
        let gate = Arc::new(Semaphore::new(0));
        let worker = FakeScreenWorker { gate: Some(gate.clone()), ..FakeScreenWorker::default() };
        let harness = Harness::new(
            AnswerProvider::new(None),
            Options {
                worker: Some(worker),
                supervisor_runtime: Some(supervisor.handle().clone()),
                ..Options::default()
            },
        );
        let steps = pacing.len();
        let feeder = {
            let gate = gate.clone();
            std::thread::spawn(move || {
                for delay in pacing {
                    std::thread::sleep(Duration::from_millis(delay));
                    gate.add_permits(1);
                }
            })
        };
        harness.controller.start_routine(routine(steps), HashMap::new());

        let mut stopped_while_running = false;
        let mut last = None;
        for (press, delay) in presses {
            tokio::time::sleep(Duration::from_millis(delay)).await;
            let lifecycle = match harness.state() {
                SessionState::Executing(execution) => Some(execution.lifecycle().clone()),
                _ => None,
            };
            match press {
                Press::Pause => harness.controller.pause(),
                Press::Resume => harness.controller.resume(),
                Press::Stop => {
                    stopped_while_running |= lifecycle
                        .as_ref()
                        .is_some_and(|lifecycle| !matches!(lifecycle, ExecutionLifecycle::Finalizing(_)));
                    harness.controller.cancel();
                }
            }
            if lifecycle.is_some() {
                last = Some(press);
            }
        }
        feeder.join().unwrap();
        gate.add_permits(64);

        if last == Some(Press::Pause) && !stopped_while_running {
            if matches!(harness.state(), SessionState::Executing(execution) if *execution.lifecycle() == ExecutionLifecycle::Paused)
            {
                let before = harness.worker.executed.lock().unwrap().len();
                tokio::time::sleep(Duration::from_millis(150)).await;
                let after = harness.worker.executed.lock().unwrap().len();
                prop_assert!(after <= before + 1, "the run kept acting while paused: {} then {}", before, after);
            }
            harness.controller.resume();
        }
        let settled = wait_until(Duration::from_secs(10), || !harness.controller.start_is_in_flight()).await;
        prop_assert!(settled, "the run never settled: {:?}", harness.state());

        let executed = harness.worker.executed.lock().unwrap().len();
        let history = harness.history();
        let Some(entry) = history.first() else {
            prop_assert_eq!(executed, 0, "actions ran but nothing was saved to History");
            return Ok(());
        };
        prop_assert!(
            entry.steps.len() >= executed,
            "the report does not count every action that ran: {} ran, {:?}",
            executed,
            entry
        );
        if stopped_while_running {
            prop_assert_ne!(
                entry.outcome,
                TranscriptOutcome::Completed,
                "a stopped run was reported as completed: {:?}",
                entry
            );
        }
        Ok(())
    })
}

#[test]
fn test_presses_at_random_points_keep_the_foreground_report_honest() {
    let supervisor = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
    let mut runner = proptest::test_runner::TestRunner::new(ProptestConfig {
        cases: 32,
        failure_persistence: None,
        ..ProptestConfig::default()
    });
    runner
        .run(
            &(proptest::collection::vec(press(), 1..8), proptest::collection::vec(0u64..15, 1..5)),
            |(presses, pacing)| foreground_case(presses, pacing, &supervisor),
        )
        .unwrap();
}
