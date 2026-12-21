use std::rc::Rc;
use std::sync::Arc;

use perry_contract::card::NotchAnswer;
use perry_core::TrustTier;
use perry_engine::executor::MainActor;
use perry_engine::notch::intent_card::IntentCardPresenter;
use perry_engine::notch::presentation::NotchPresentation;
use perry_engine::testing::shell::RecordingShell;
use perry_guide::intent_card::IntentCard;
use perry_platform::testing::workspace::MemoryWorkspace;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

fn decide(tier: TrustTier, required_phrase: Option<&str>, answer: NotchAnswer) -> bool {
    MainActor::new().unwrap().block_on(async move {
        let presentation = NotchPresentation::new();
        let presenter = Rc::new(IntentCardPresenter::new(
            &presentation,
            Arc::new(MemoryWorkspace::default()),
            Rc::new(RecordingShell::default()),
        ));
        let mut card = IntentCard::new("Delete the folder?", tier, "Reports");
        card.required_phrase = required_phrase.map(str::to_owned);
        let asking = presenter.clone();
        let decision = tokio::task::spawn_local(async move {
            asking.present(Uuid::new_v4(), &card, None, &CancellationToken::new()).await
        });
        let mut entry = None;
        for _ in 0..200 {
            entry = presentation.current();
            if entry.is_some() {
                break;
            }
            tokio::task::yield_now().await;
        }
        presentation.answer(entry.expect("a card shows").id, answer);
        decision.await.unwrap()
    })
}

fn typed(phrase: &str) -> NotchAnswer {
    NotchAnswer::ApproveTyped { phrase: phrase.into() }
}

#[test]
fn test_red_card_refuses_an_approval_without_the_phrase() {
    assert!(!decide(TrustTier::Red, Some("Reports"), NotchAnswer::Approve));
}

#[test]
fn test_red_card_refuses_a_wrong_phrase() {
    assert!(!decide(TrustTier::Red, Some("Reports"), typed("reports")));
    assert!(!decide(TrustTier::Red, Some("Reports"), typed("")));
}

#[test]
fn test_red_card_accepts_the_typed_phrase_trimmed() {
    assert!(decide(TrustTier::Red, Some("Reports"), typed("  Reports\n")));
}

#[test]
fn test_red_card_without_a_required_phrase_asks_for_its_target() {
    assert!(decide(TrustTier::Red, None, typed("Reports")));
    assert!(!decide(TrustTier::Red, None, NotchAnswer::Approve));
}

#[test]
fn test_cards_below_red_approve_without_a_phrase() {
    assert!(decide(TrustTier::Orange, None, NotchAnswer::Approve));
    assert!(decide(TrustTier::Yellow, None, typed("anything")));
}
