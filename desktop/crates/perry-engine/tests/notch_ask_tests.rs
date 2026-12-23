use perry_contract::card::{NotchAnswer, NotchCard, NotchPriority};
use perry_engine::executor::MainActor;
use perry_engine::notch::confirmation::NotchConfirmation;
use perry_engine::notch::presentation::{Ask, NotchPresentation};
use perry_engine::notch::task_question::{Cancelled, ask_choice};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

async fn wait_for_entry(presentation: &NotchPresentation) -> Option<Uuid> {
    for _ in 0..200 {
        if presentation.current().is_some() {
            break;
        }
        tokio::task::yield_now().await;
    }
    presentation.current().map(|entry| entry.id)
}

fn confirm_card() -> NotchCard {
    NotchCard::TaskQuestion { prompt: "Confirm".into(), choices: vec![] }
}

fn ask<A>(id: Uuid, cancelled: A) -> Ask<A> {
    Ask { id, priority: NotchPriority::Approval, title: None, card: confirm_card(), cancelled }
}

fn approve(answer: &NotchAnswer) -> Option<bool> {
    matches!(answer, NotchAnswer::Approve).then_some(true)
}

fn run(test: impl std::future::Future<Output = ()>) {
    MainActor::new().unwrap().block_on(test);
}

#[test]
fn test_answering_resolves_once_and_removes_the_entry() {
    run(async {
        let presentation = NotchPresentation::new();
        let asking = {
            let presentation = presentation.clone();
            tokio::task::spawn_local(async move {
                let choices = ["first", "second"];
                let token = CancellationToken::new();
                presentation
                    .ask(
                        Ask {
                            id: Uuid::new_v4(),
                            priority: NotchPriority::Approval,
                            title: None,
                            card: confirm_card(),
                            cancelled: "none".to_owned(),
                        },
                        move |answer| match answer {
                            NotchAnswer::Choose { index } => {
                                choices.get(*index as usize).map(|choice| (*choice).to_owned())
                            }
                            _ => None,
                        },
                        &token,
                    )
                    .await
            })
        };
        let id = wait_for_entry(&presentation).await.expect("an entry");
        assert_eq!(presentation.current().map(|entry| entry.priority), Some(NotchPriority::Approval));
        presentation.answer(id, NotchAnswer::Choose { index: 0 });
        presentation.answer(id, NotchAnswer::Choose { index: 1 });
        let result = asking.await.unwrap();
        assert_eq!(result, "first");
        assert!(!presentation.contains(id));
    });
}

#[test]
fn test_cancel_ask_resolves_with_the_cancelled_value() {
    run(async {
        let presentation = NotchPresentation::new();
        let id = Uuid::new_v4();
        let asking = {
            let presentation = presentation.clone();
            tokio::task::spawn_local(async move {
                presentation.ask(ask(id, false), approve, &CancellationToken::new()).await
            })
        };
        wait_for_entry(&presentation).await;
        presentation.cancel_ask(id);
        let result = asking.await.unwrap();
        assert!(!result);
        assert!(!presentation.contains(id));
    });
}

#[test]
fn test_answer_after_cancel_ask_is_ignored() {
    run(async {
        let presentation = NotchPresentation::new();
        let id = Uuid::new_v4();
        let asking = {
            let presentation = presentation.clone();
            tokio::task::spawn_local(async move {
                presentation.ask(ask(id, false), approve, &CancellationToken::new()).await
            })
        };
        wait_for_entry(&presentation).await;
        presentation.cancel_ask(id);
        presentation.answer(id, NotchAnswer::Approve);
        let result = asking.await.unwrap();
        assert!(!result);
    });
}

#[test]
fn test_cancelling_the_task_while_visible_removes_the_entry() {
    run(async {
        let presentation = NotchPresentation::new();
        let token = CancellationToken::new();
        let asking = {
            let presentation = presentation.clone();
            let token = token.clone();
            tokio::task::spawn_local(async move { presentation.ask(ask(Uuid::new_v4(), false), approve, &token).await })
        };
        let id = wait_for_entry(&presentation).await.expect("an entry");
        token.cancel();
        let result = asking.await.unwrap();
        assert!(!result);
        assert!(!presentation.contains(id));
    });
}

#[test]
fn test_cancelling_before_presentation_presents_nothing() {
    run(async {
        let presentation = NotchPresentation::new();
        let token = CancellationToken::new();
        let asking = {
            let presentation = presentation.clone();
            let token = token.clone();
            tokio::task::spawn_local(async move { presentation.ask(ask(Uuid::new_v4(), false), approve, &token).await })
        };
        token.cancel();
        let result = asking.await.unwrap();
        assert!(!result);
        assert!(presentation.entries().is_empty());
    });
}

#[test]
fn test_dismissing_the_entry_resolves_with_the_cancelled_value() {
    run(async {
        let presentation = NotchPresentation::new();
        let asking = {
            let presentation = presentation.clone();
            tokio::task::spawn_local(async move {
                presentation.ask(ask(Uuid::new_v4(), false), approve, &CancellationToken::new()).await
            })
        };
        let id = wait_for_entry(&presentation).await.expect("an entry");
        presentation.dismiss_current();
        let result = asking.await.unwrap();
        assert!(!result);
        assert!(!presentation.contains(id));
    });
}

#[test]
fn test_confirmation_cancel_resolves_false_and_removes_the_entry() {
    run(async {
        let presentation = NotchPresentation::new();
        let confirmation = std::rc::Rc::new(NotchConfirmation::new(
            "Erase?",
            "Cannot be undone.",
            "Erase",
            "Cancel",
            false,
            &presentation,
        ));
        let asking = {
            let confirmation = confirmation.clone();
            tokio::task::spawn_local(async move { confirmation.confirm(&CancellationToken::new()).await })
        };
        for _ in 0..200 {
            if presentation.contains(confirmation.request_id) {
                break;
            }
            tokio::task::yield_now().await;
        }
        assert_eq!(presentation.current().map(|entry| entry.priority), Some(NotchPriority::Approval));
        confirmation.cancel();
        let result = asking.await.unwrap();
        assert!(!result);
        assert!(!presentation.contains(confirmation.request_id));
    });
}

#[test]
fn test_choice_question_throws_when_cancelled() {
    run(async {
        let presentation = NotchPresentation::new();
        let token = CancellationToken::new();
        let asking = {
            let presentation = presentation.clone();
            let token = token.clone();
            tokio::task::spawn_local(async move {
                ask_choice(&presentation, "Which report?", &["Monthly".into(), "Annual".into()], &token).await
            })
        };
        wait_for_entry(&presentation).await;
        token.cancel();
        assert_eq!(asking.await.unwrap(), Err(Cancelled), "Cancelling a question must throw");
        assert!(presentation.entries().is_empty());
    });
}
