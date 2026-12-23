mod common;
mod talk_support;

use std::cell::Cell;
use std::rc::Rc;

use futures::FutureExt;
use perry_brain::tools::agent_loop::{AgentFinish, AgentLoopEvent};
use perry_core::date::Date;
use perry_engine::session::controller::{
    AskSessionState, ExecutionLifecycle, SessionController, SessionFailure, SessionState,
};
use perry_engine::talk::session::{AcceptedInput, TalkError, TalkServices, TalkSession};
use perry_guide::ax_models::AXSnapshot;
use perry_guide::guide_plan::GuideObservation;
use perry_overlay::state::BuddyState;
use talk_support::{
    Barrier, OutputStub, answering, ask_observation, main_actor, one_password_id, overlay, scripted_runner,
    session_controller, sleep_ms, wait_until, yield_now,
};
use uuid::Uuid;

fn make_controller(
    session: &Rc<std::cell::RefCell<SessionController>>,
    output: &Rc<OutputStub>,
    capture: impl Fn() -> talk_support::Observed + 'static,
    mut services: TalkServices,
) -> TalkSession {
    services.capture = Rc::new(capture);
    talk_support::talk_session(session, &overlay(), output.clone(), services)
}

fn observed() -> talk_support::Observed {
    async { Ok(ask_observation("capture-1", Some(7), "Document")) }.boxed_local()
}

fn asking(session: &Rc<std::cell::RefCell<SessionController>>) -> Option<AskSessionState> {
    match session.borrow().state() {
        SessionState::Asking(ask) => Some(ask.clone()),
        _ => None,
    }
}

#[test]
fn test_cancelled_input_save_failure_cannot_clear_replacement_question() {
    main_actor(async {
        let session = session_controller();
        let output = Rc::new(OutputStub::default());
        let first_save = Barrier::default();
        let capture = Barrier::default();
        let captured = Rc::new(Cell::new(false));
        let accepted = Rc::new(Cell::new(0));
        let mut services = scripted_runner(|| {}, |_| async { Vec::new() }.boxed_local());
        let save = first_save.clone();
        services.accept_input = Rc::new(move |text, id, _| {
            accepted.set(accepted.get() + 1);
            let is_first = accepted.get() == 1;
            let save = save.clone();
            AcceptedInput::new(
                id.unwrap_or_else(Uuid::new_v4),
                perry_brain::thread_store::WaitingInput::new(Uuid::new_v4(), text, Date::now()),
                async move {
                    if is_first {
                        save.wait().await;
                        return Err(TalkError::Localized("The file couldn’t be saved.".into()));
                    }
                    Ok(())
                },
            )
        });
        let (entered, gate) = (captured.clone(), capture.clone());
        let controller = make_controller(
            &session,
            &output,
            move || {
                entered.set(true);
                let gate = gate.clone();
                async move {
                    gate.wait().await;
                    Ok(ask_observation("capture-1", Some(7), "Document"))
                }
                .boxed_local()
            },
            services,
        );
        controller.submit_composer("First");
        controller.submit_composer("Replacement");
        assert!(wait_until(|| captured.get()).await, "Replacement capture is active");
        first_save.release();
        sleep_ms(30).await;
        let ask = asking(&session).expect("Missing replacement");
        assert_eq!(ask.question, "Replacement");
        assert!(ask.is_working);
        assert!(!output.buddy_states.borrow().contains(&BuddyState::Blocked));
        controller.cancel();
        capture.release();
    });
}

#[test]
fn test_queued_transition_waits_and_cannot_survive_cancellation() {
    main_actor(async {
        for cancel in [false, true] {
            let session = session_controller();
            let output = Rc::new(OutputStub::default());
            let barrier = Barrier::default();
            let gate = barrier.clone();
            let controller = make_controller(
                &session,
                &output,
                observed,
                scripted_runner(
                    || {},
                    move |_| {
                        let gate = gate.clone();
                        async move {
                            gate.wait().await;
                            answering("Ready")
                        }
                        .boxed_local()
                    },
                ),
            );
            controller.submit_composer("Explain this");
            let transitioned = Rc::new(Cell::new(false));
            controller.after_current_answer(|| async { true }.boxed_local(), |_| panic!("Superseded transition ran"));
            let done = transitioned.clone();
            controller.after_current_answer(
                || async { true }.boxed_local(),
                move |state| {
                    assert!(!state.is_working);
                    assert_eq!(state.answer_text.as_deref(), Some("Ready"));
                    done.set(true);
                },
            );
            yield_now().await;
            assert!(!transitioned.get());
            if cancel {
                controller.cancel();
            }
            barrier.release();
            if cancel {
                sleep_ms(30).await;
                assert!(!transitioned.get());
            } else {
                assert!(wait_until(|| transitioned.get()).await);
            }
            controller.cancel();
        }
    });
}

#[test]
fn test_cancelled_transition_still_joins_its_input_save_without_starting_guide() {
    main_actor(async {
        let session = session_controller();
        let barrier = Barrier::default();
        let controller = make_controller(
            &session,
            &Rc::new(OutputStub::default()),
            observed,
            scripted_runner(|| {}, |_| async { answering("Ready") }.boxed_local()),
        );
        controller.submit_composer("Explain this");
        let saved = Rc::new(Cell::new(false));
        let transitioned = Rc::new(Cell::new(false));
        let (gate, save) = (barrier.clone(), saved.clone());
        let done = transitioned.clone();
        controller.after_current_answer(
            move || {
                async move {
                    gate.wait().await;
                    save.set(true);
                    true
                }
                .boxed_local()
            },
            move |_| done.set(true),
        );
        controller.cancel();
        let joined = Rc::new(Cell::new(false));
        let join = {
            let (controller, joined) = (controller.clone(), joined.clone());
            tokio::task::spawn_local(async move {
                controller.join_input_saves().await;
                joined.set(true);
            })
        };
        yield_now().await;
        assert!(!joined.get());
        barrier.release();
        join.await.unwrap();
        assert!(saved.get());
        assert!(!transitioned.get());
    });
}

#[test]
fn test_streamed_answer_updates_session_and_speaks() {
    main_actor(async {
        let session = session_controller();
        let output = Rc::new(OutputStub::default());
        let controller = make_controller(
            &session,
            &output,
            observed,
            scripted_runner(|| {}, |_| async { answering("Save writes the document.") }.boxed_local()),
        );

        controller.submit_composer("What does Save do?");

        assert!(wait_until(|| asking(&session).is_some_and(|ask| !ask.is_working)).await);
        let ask = asking(&session).expect("expected asking");
        assert_eq!(ask.answer_text.as_deref(), Some("Save writes the document."));
        assert_eq!(ask.turn_count, 1);
        assert_eq!(*output.spoken.borrow(), ["Save writes the document."]);
        assert_eq!(output.overlay_shows.get(), 1);
    });
}

#[test]
fn test_protected_window_never_reaches_runner() {
    main_actor(async {
        let session = session_controller();
        let output = Rc::new(OutputStub::default());
        let ran = Rc::new(Cell::new(false));
        let protected = GuideObservation::new(AXSnapshot::new(one_password_id(), "Vault", Vec::new()))
            .identified(Some(9), Some(9), Some(1))
            .with_window_bounds(talk_support::frame(0.0, 0.0, 100.0, 100.0))
            .with_observation_id("p1");
        let flag = ran.clone();
        let controller = make_controller(
            &session,
            &output,
            move || {
                let protected = protected.clone();
                async move { Ok(protected) }.boxed_local()
            },
            scripted_runner(move || flag.set(true), |_| async { answering("x") }.boxed_local()),
        );

        controller.submit_composer("What is this?");
        assert!(wait_until(|| asking(&session).is_some_and(|ask| !ask.is_working)).await);
        assert!(!ran.get());
        assert_eq!(output.buddy_states.borrow().last(), Some(&BuddyState::Blocked));
    });
}

#[test]
fn test_busy_session_is_not_preempted() {
    main_actor(async {
        let session = session_controller();
        let output = Rc::new(OutputStub::default());
        let captures = Rc::new(Cell::new(0));
        let count = captures.clone();
        let controller = make_controller(
            &session,
            &output,
            move || {
                count.set(count.get() + 1);
                observed()
            },
            scripted_runner(|| {}, |_| async { answering("x") }.boxed_local()),
        );
        session.borrow_mut().debug_set(SessionState::Executing(common::make_execution_with(
            Uuid::new_v4(),
            "task",
            "/tmp",
            ExecutionLifecycle::Running,
        )));

        controller.submit_composer("What is this?");

        assert_eq!(captures.get(), 0);
        assert!(
            output.statuses.borrow().iter().any(|status| status == "Finish or dismiss what I’m doing before you ask.")
        );
    });
}

#[test]
fn test_cancel_stops_pending_answer() {
    main_actor(async {
        let session = session_controller();
        let output = Rc::new(OutputStub::default());
        let barrier = Barrier::default();
        let gate = barrier.clone();
        let controller = make_controller(
            &session,
            &output,
            observed,
            scripted_runner(
                || {},
                move |_| {
                    let gate = gate.clone();
                    async move {
                        gate.wait().await;
                        answering("too late")
                    }
                    .boxed_local()
                },
            ),
        );

        controller.submit_composer("What is this?");
        assert!(wait_until(|| asking(&session).is_some_and(|ask| ask.is_working)).await);
        controller.cancel();
        barrier.release();

        sleep_ms(50).await;
        let ask = asking(&session).expect("expected asking");
        assert_eq!(ask.answer_text, None);
        assert!(output.spoken.borrow().is_empty());
    });
}

#[test]
fn dismissed_question_never_speaks_its_late_answer() {
    main_actor(async {
        let session = session_controller();
        let output = Rc::new(OutputStub::default());
        let barrier = Barrier::default();
        let gate = barrier.clone();
        let ran = Rc::new(Cell::new(false));
        let flag = ran.clone();
        let controller = make_controller(
            &session,
            &output,
            observed,
            scripted_runner(
                move || flag.set(true),
                move |_| {
                    let gate = gate.clone();
                    async move {
                        gate.wait().await;
                        answering("too late")
                    }
                    .boxed_local()
                },
            ),
        );

        controller.submit_composer("What is this?");
        assert!(wait_until(|| ran.get()).await);
        session.borrow_mut().request_dismissal();
        barrier.release();

        sleep_ms(50).await;
        assert!(matches!(session.borrow().state(), SessionState::Idle));
        assert!(output.spoken.borrow().is_empty());
        assert_ne!(output.buddy_states.borrow().last(), Some(&BuddyState::Success));
    });
}

#[test]
fn test_failed_answer_leaves_session_ready_for_retry() {
    main_actor(async {
        let session = session_controller();
        let output = Rc::new(OutputStub::default());
        let controller = make_controller(
            &session,
            &output,
            observed,
            scripted_runner(
                || {},
                |call| {
                    async move {
                        if call == 1 {
                            vec![AgentLoopEvent::Finished(AgentFinish::Failed("The model is unavailable.".into()))]
                        } else {
                            answering("Second try worked.")
                        }
                    }
                    .boxed_local()
                },
            ),
        );

        controller.submit_composer("What is this?");
        assert!(
            wait_until(|| asking(&session).is_some_and(|ask| !ask.is_working)
                && output.buddy_states.borrow().last() == Some(&BuddyState::Blocked))
            .await
        );
        let ask = asking(&session).expect("expected asking");
        assert_eq!(ask.answer_text, None);
        assert_eq!(ask.turn_count, 0);
        assert!(output.spoken.borrow().is_empty());

        controller.submit_composer("What is this?");
        assert!(wait_until(|| asking(&session).is_some_and(|ask| ask.turn_count == 1)).await);
        let retried = asking(&session).expect("expected asking");
        assert_eq!(retried.answer_text.as_deref(), Some("Second try worked."));
        assert_eq!(*output.spoken.borrow(), ["Second try worked."]);
    });
}

#[test]
fn test_session_controller_ask_transitions() {
    let mut controller = SessionController::new();
    let ask = AskSessionState::new(Uuid::new_v4(), Date::now(), "q");
    assert!(common::start_ask(&mut controller, ask.clone()).is_err());

    common::wake(&mut controller).unwrap();
    common::start_ask(&mut controller, ask.clone()).unwrap();
    let SessionState::Asking(live) = controller.state() else { panic!("expected asking") };
    assert_eq!(live.question, "q");

    controller.update_ask(|ask| {
        ask.answer_text = Some("a".into());
        ask.turn_count += 1;
    });
    let SessionState::Asking(updated) = controller.state() else { panic!("expected asking") };
    assert_eq!(updated.answer_text.as_deref(), Some("a"));
    assert_eq!(updated.turn_count, 1);

    controller.fail(SessionFailure { task_id: Some(ask.id), ..SessionFailure::message("boom") }).unwrap();
    let SessionState::Failed(failure) = controller.state() else { panic!("expected failed") };
    assert_eq!(failure.task_id, Some(ask.id));
}

#[test]
fn test_with_no_window_to_look_at_talk_says_so_in_a_sentence() {
    let error = perry_engine::talk::session::TalkError::from(perry_guide::guide_plan::GuideError::other(
        perry_engine::talk::observer::ObserveFailure::NoTargetWindow,
    ));
    assert_eq!(error.failure_text(), perry_engine::talk::session::NO_WINDOW_TO_SEE);
}
