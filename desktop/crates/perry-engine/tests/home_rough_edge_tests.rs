#![allow(clippy::type_complexity)]

mod common;
mod foreground_support;
mod home_support;

use std::cell::RefCell;
use std::rc::Rc;

use foreground_support::{AnswerProvider, Harness, Options, main_actor};
use home_support::{TempDir, answers, home_with, poll_until, store};
use perry_brain::model_types::ModelStopReason;
use perry_brain::tools::agent_loop::AgentFinish;
use perry_contract::state::home::ComposerMode;
use perry_core::date::Date;
use perry_engine::home::controller::{ComposerStarts, HomeController};
use perry_engine::session::controller::AskSessionState;
use tokio::sync::Notify;
use uuid::Uuid;

fn refused_start(harness: &Harness, directory: &TempDir) -> HomeController {
    let home = home_with(&store(directory.path()));
    home.set_composer_starts(Some(ComposerStarts {
        session: harness.session.clone(),
        foreground: harness.controller.clone(),
        start_guiding: Rc::new(|_| panic!("A refused start must not guide")),
        queue_background: Rc::new(|_, _| {}),
    }));
    harness.wake();
    common::start_ask(
        &mut harness.session.borrow_mut(),
        AskSessionState::new(Uuid::new_v4(), Date::now(), "What is on screen?"),
    )
    .unwrap();
    home
}

#[test]
fn test_refused_do_start_keeps_the_draft_and_mode() {
    main_actor(async {
        let harness = Harness::new(AnswerProvider::new(Some(ModelStopReason::EndTurn)), Options::default());
        let directory = TempDir::new();
        let home = refused_start(&harness, &directory);
        let model = home.model();
        model.update(|state| state.composer_mode = ComposerMode::Task);
        model.update_new_draft("tidy my desktop");
        model.on_start_conversation("tidy my desktop".into());
        assert_eq!(model.state().composer_mode, ComposerMode::Task);
        assert_eq!(model.state().new_conversation_draft, "tidy my desktop");
        assert!(model.state().composer_notice.is_some());
        assert!(model.state().pending_questions().is_empty());
        model.update(|state| state.composer_mode = ComposerMode::Ask);
        model.update_new_draft("Open Settings");
        home.handle(&perry_contract::event::ShellEvent::SubmitComposer {
            text: "Open Settings".into(),
            background: false,
        });
        assert!(model.state().composer_notice.is_some());
        assert_eq!(model.state().new_conversation_draft, "Open Settings");
        assert!(model.state().pending_questions().is_empty());
        model.update_new_draft("tidy my desktop now");
        assert!(model.state().composer_notice.is_none());
    });
}

#[test]
fn test_refused_guide_start_keeps_the_draft_and_mode() {
    main_actor(async {
        let harness = Harness::new(AnswerProvider::new(Some(ModelStopReason::EndTurn)), Options::default());
        let directory = TempDir::new();
        let home = refused_start(&harness, &directory);
        let model = home.model();
        model.update(|state| state.composer_mode = ComposerMode::Guide);
        model.update_new_draft("show me how to export");
        model.on_start_conversation("show me how to export".into());
        assert_eq!(model.state().composer_mode, ComposerMode::Guide);
        assert_eq!(model.state().new_conversation_draft, "show me how to export");
        assert!(model.state().composer_notice.is_some());
    });
}

#[test]
fn test_second_conversation_starts_while_the_first_answer_streams() {
    main_actor(async {
        let directory = TempDir::new();
        let home = home_with(&store(directory.path()));
        let started: Rc<RefCell<Vec<String>>> = Rc::default();
        let gate = Rc::new(Notify::new());
        let (recorded, waiting) = (started.clone(), gate.clone());
        home.set_answer_provider(answers(move |input, _, _| {
            recorded.borrow_mut().push(input.request.text.clone());
            let waiting = waiting.clone();
            async move {
                waiting.notified().await;
                AgentFinish::Completed
            }
        }));
        let model = home.model();
        model.update_new_draft("first question");
        model.on_start_conversation("first question".into());
        assert!(model.state().is_creating_conversation);
        let released = poll_until(|| !model.state().is_creating_conversation).await;
        assert!(released);
        model.update_new_draft("second question");
        model.on_start_conversation("second question".into());
        let both = poll_until(|| started.borrow().len() == 2).await;
        assert!(both, "Second conversation never started: {:?}", started.borrow());
        gate.notify_waiters();
        home.join_all().await;
    });
}
