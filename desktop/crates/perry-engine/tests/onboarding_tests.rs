use std::cell::Cell;
use std::rc::Rc;

use perry_contract::state::onboarding::{Beat, InterviewStep, MemoryService};
use perry_engine::onboarding::coordinator::{FirstGoal, FirstGoalHeard, first_goal_heard};
use perry_engine::onboarding::director::{DirectorEffects, OnboardingDirector};
use perry_engine::onboarding::interview::{InterviewEffects, InterviewModel};

struct SetOnDrop(Rc<Cell<bool>>);

impl Drop for SetOnDrop {
    fn drop(&mut self) {
        self.0.set(true);
    }
}

#[tokio::test(flavor = "current_thread")]
async fn test_skipping_the_interview_beat_stops_an_import_in_progress() {
    tokio::task::LocalSet::new()
        .run_until(async {
            let director = OnboardingDirector::new(DirectorEffects::default(), None);
            director.start(false);
            director.skip();
            director.skip();
            director.skip();
            assert_eq!(director.beat(), Some(Beat::Interview));

            let cancelled = Rc::new(Cell::new(false));
            let started = Rc::new(Cell::new(false));
            let (import_cancelled, import_started) = (cancelled.clone(), started.clone());
            let model = director.interview_model(|| {
                InterviewModel::new(
                    "",
                    InterviewEffects {
                        complete: Some(Rc::new(|_| Box::pin(async { Ok(String::new()) }))),
                        import_memory: Some(Rc::new(move |_| {
                            let guard = SetOnDrop(import_cancelled.clone());
                            let started = import_started.clone();
                            Box::pin(async move {
                                let _guard = guard;
                                started.set(true);
                                std::future::pending::<Option<String>>().await
                            })
                        })),
                        ..InterviewEffects::default()
                    },
                )
            });
            model.answer(None);
            assert_eq!(model.step(), InterviewStep::ImportOffer);
            model.choose_import(Some(MemoryService::ChatGpt));
            model.allow_import(true);
            assert_eq!(model.step(), InterviewStep::Importing { service: MemoryService::ChatGpt });
            while !started.get() {
                tokio::task::yield_now().await;
            }

            director.skip();
            for _ in 0..10 {
                tokio::task::yield_now().await;
            }

            assert_eq!(director.beat(), Some(Beat::FirstGoal));
            assert_eq!(model.step(), InterviewStep::Done);
            assert!(cancelled.get(), "the import future was never cancelled");
        })
        .await;
}

#[test]
fn test_first_goal_routes_to_the_longest_named_app_then_to_making_or_asking() {
    let installed = vec!["Notes".to_owned(), "Visual Studio Code".to_owned(), "Code".to_owned()];
    assert_eq!(
        FirstGoal::route("how do I split panes in visual studio code", &installed),
        FirstGoal::Guide { app: "Visual Studio Code".into() }
    );
    assert_eq!(FirstGoal::route("barcode scanning", &installed), FirstGoal::Ask);
    assert_eq!(FirstGoal::route("Write a cover letter", &installed), FirstGoal::Make);
    assert_eq!(FirstGoal::request("spreadsheets", &FirstGoal::Ask), "I want to learn spreadsheets.");
    assert_eq!(first_goal_heard("no thanks", "spreadsheets"), FirstGoalHeard::ClearSaved);
    assert_eq!(first_goal_heard("yes", "spreadsheets"), FirstGoalHeard::Start(None));
}
