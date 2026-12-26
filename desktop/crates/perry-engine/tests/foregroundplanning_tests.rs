#![allow(clippy::type_complexity)]

mod foreground_support;
mod home_support;

use std::rc::Rc;
use std::time::Duration;

use foreground_support::{AnswerProvider, Harness, Options, main_actor, wait_until};
use home_support::{TempDir, home_with, store};
use perry_brain::model_types::ModelStopReason;
use perry_contract::state::home::ComposerMode;
use perry_engine::home::controller::ComposerStarts;

#[test]
fn test_do_mode_chip_sends_the_composer_text_to_the_foreground_agent() {
    main_actor(async {
        let harness = Harness::new(AnswerProvider::new(Some(ModelStopReason::EndTurn)), Options::default());
        let directory = TempDir::new();
        let home = home_with(&store(directory.path()));
        home.set_composer_starts(Some(ComposerStarts {
            session: harness.session.clone(),
            foreground: harness.controller.clone(),
            start_guiding: Rc::new(|_| panic!("Do mode must not guide")),
            queue_background: Rc::new(|_, _| panic!("Do mode must not queue")),
        }));
        let model = home.model();
        harness.wake();
        model.update(|state| state.composer_mode = ComposerMode::Task);
        model.update_new_draft("describe the screen");
        model.on_start_conversation("describe the screen".into());

        assert_eq!(model.state().composer_mode, ComposerMode::Ask);
        assert_eq!(model.state().new_conversation_draft, "");
        assert!(model.state().pending_questions().is_empty());
        let finished = wait_until(Duration::from_secs(10), || harness.preview() == "The fixture answer.").await;
        assert!(
            finished,
            "Do mode never reached the foreground agent — state: {:?}, status: {}",
            harness.state(),
            harness.status()
        );
        harness.controller.join_start_task().await;
    });
}
