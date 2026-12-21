use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use perry_contract::card::{NotchCard, NotchPriority};
use perry_core::trust_guard::TrustTier;
use perry_engine::executor::MainActor;
use perry_engine::notch::intent_card::IntentCardPresenter;
use perry_engine::notch::presentation::{NotchPresentation, Present};
use perry_engine::testing::shell::RecordingShell;
use perry_guide::intent_card::IntentCard;
use perry_overlay::notch_geometry::panel_frame;
use perry_platform::geometry::{Rect, Size};
use perry_platform::testing::workspace::MemoryWorkspace;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

fn text(_: &str) -> NotchCard {
    NotchCard::ActivityStrip
}

fn presenter(presentation: &NotchPresentation) -> Rc<IntentCardPresenter> {
    Rc::new(IntentCardPresenter::new(
        presentation,
        Arc::new(MemoryWorkspace::default()),
        Rc::new(RecordingShell::default()),
    ))
}

async fn wait_for_entry(presentation: &NotchPresentation) {
    for _ in 0..200 {
        if presentation.current().is_some() {
            return;
        }
        tokio::task::yield_now().await;
    }
}

#[test]
fn test_navigation_dismisses_only_visible_opt_in_content() {
    let presentation = NotchPresentation::new();
    let progress_id = Uuid::new_v4();
    let dialog_id = Uuid::new_v4();
    let cancellations = Rc::new(Cell::new(0));
    presentation.present(Present::new(progress_id, NotchPriority::Activity, text("Working")));
    presentation.dismiss_current();
    assert!(presentation.contains(progress_id));
    let counted = cancellations.clone();
    let removing = presentation.clone();
    presentation.present(Present::new(dialog_id, NotchPriority::Approval, text("Confirm")).on_dismiss(move || {
        counted.set(counted.get() + 1);
        removing.remove(dialog_id);
    }));
    presentation.set_shows_interaction(false);
    presentation.dismiss_current();
    assert_eq!(cancellations.get(), 0);
    presentation.set_shows_interaction(true);
    presentation.dismiss_current();
    presentation.dismiss_current();
    assert_eq!(cancellations.get(), 1);
    assert_eq!(presentation.current().map(|entry| entry.id), Some(progress_id));
}

#[test]
fn test_reopening_same_content_retains_measured_height_until_it_changes() {
    let presentation = NotchPresentation::new();
    let id = Uuid::new_v4();
    presentation.present(Present::new(id, NotchPriority::Guide, text("Guide")));
    presentation.measure(id, 180.0);
    presentation.set_shows_interaction(false);
    presentation.present(Present::new(id, NotchPriority::Guide, text("Guide")));
    assert!(presentation.shows_interaction());
    assert_eq!(presentation.entries().len(), 1);
    assert_eq!(presentation.current().and_then(|entry| entry.content_height), Some(180.0));
    presentation.measure(id, 240.0);
    assert_eq!(presentation.current().and_then(|entry| entry.content_height), Some(240.0));
}

#[test]
fn test_collapsing_does_not_resolve_approval_and_dismiss_resolves_cancel() {
    let actor = MainActor::new().unwrap();
    actor.block_on(async {
        let presentation = NotchPresentation::new();
        let presenter = presenter(&presentation);
        let mut card = IntentCard::new("Remove file", TrustTier::Red, "Selected file");
        card.detail = Some("Remove selected file".into());
        let asking = {
            let presenter = presenter.clone();
            tokio::task::spawn_local(
                async move { presenter.present(card.id, &card, None, &CancellationToken::new()).await },
            )
        };
        wait_for_entry(&presentation).await;
        presentation.set_shows_interaction(false);
        assert_eq!(presentation.current().map(|entry| entry.priority), Some(NotchPriority::Approval));
        presenter.dismiss();
        presenter.dismiss();
        let decision = asking.await.unwrap();
        assert!(!decision, "Approval must cancel");
        assert!(presentation.current().is_none());
    });
}

#[test]
fn test_presenting_a_second_intent_card_cancels_the_first() {
    let actor = MainActor::new().unwrap();
    actor.block_on(async {
        let presentation = NotchPresentation::new();
        let presenter = presenter(&presentation);
        let card = IntentCard::new("Remove file", TrustTier::Orange, "Selected file");
        let first = {
            let presenter = presenter.clone();
            let card = card.clone();
            tokio::task::spawn_local(async move {
                presenter.present(Uuid::new_v4(), &card, None, &CancellationToken::new()).await
            })
        };
        wait_for_entry(&presentation).await;
        let second = {
            let presenter = presenter.clone();
            tokio::task::spawn_local(async move {
                presenter.present(Uuid::new_v4(), &card, None, &CancellationToken::new()).await
            })
        };
        let first_decision = first.await.unwrap();
        assert!(!first_decision, "The first card must be cancelled");
        assert_eq!(presentation.entries().len(), 1);
        presenter.dismiss();
        second.await.unwrap();
        assert!(presentation.current().is_none());
    });
}

#[test]
fn test_ordinary_progress_does_not_open_notch() {
    let presentation = NotchPresentation::new();
    let presentations = Rc::new(Cell::new(0));
    let counted = presentations.clone();
    presentation.set_on_present(move |_| counted.set(counted.get() + 1));
    presentation.present(Present::new(Uuid::new_v4(), NotchPriority::Activity, text("Working")).reveal(false));
    assert_eq!(presentations.get(), 0);
    presentation.present(Present::new(Uuid::new_v4(), NotchPriority::Approval, text("Approval")));
    assert_eq!(presentations.get(), 1);
}

#[test]
fn test_notch_remains_attached_on_offset_and_small_displays() {
    for screen in [Rect::new(0.0, 0.0, 1512.0, 982.0), Rect::new(-1280.0, 500.0, 1280.0, 720.0)] {
        let frame = panel_frame(Size { width: 892.0, height: 552.0 }, screen, screen.mid_x());
        assert_eq!(frame.min_y(), screen.min_y());
        assert_eq!(frame.mid_x(), screen.mid_x());
        assert!(frame.min_x() >= screen.min_x());
        assert!(frame.max_x() <= screen.max_x());
    }
}
