mod agent_support;

use std::rc::Rc;
use std::sync::Arc;

use perry_brain::json_value::JsonValue;
use perry_brain::model_types::{ToolCall, ToolSpec};
use perry_brain::tools::tool_consent::ToolConsentStore;
use perry_brain::tools::tool_host::ToolApproval;
use perry_contract::card::{NotchAnswer, NotchCard, NotchEntry};
use perry_core::TrustTier;
use perry_engine::agent::approval::{ApprovalAsk, Approver, ToolApprovalPresenter, serve};
use perry_engine::executor::MainActor;
use perry_engine::notch::intent_card::IntentCardPresenter;
use perry_engine::notch::presentation::NotchPresentation;
use perry_engine::testing::shell::RecordingShell;
use perry_platform::testing::workspace::MemoryWorkspace;
use tokio_util::sync::CancellationToken;

struct Fixture {
    presentation: NotchPresentation,
    presenter: Rc<ToolApprovalPresenter>,
    consent: Arc<ToolConsentStore>,
}

fn fixture() -> Fixture {
    let presentation = NotchPresentation::new();
    let cards = Rc::new(IntentCardPresenter::new(
        &presentation,
        Arc::new(MemoryWorkspace::default()),
        Rc::new(RecordingShell::default()),
    ));
    Fixture {
        presentation,
        presenter: Rc::new(ToolApprovalPresenter::new(cards)),
        consent: Arc::new(ToolConsentStore::new(None)),
    }
}

fn ask(fixture: &Fixture, name: &str, tier: TrustTier, scope: Option<&str>, unattended: bool) -> ApprovalAsk {
    ApprovalAsk {
        call: ToolCall::new("1", name, JsonValue::object([("path", JsonValue::string("/tmp/report.txt"))])),
        spec: ToolSpec::new(name, "", JsonValue::empty_object()).tier(tier),
        consent_scope: scope.map(str::to_owned),
        consent: fixture.consent.clone(),
        unattended,
    }
}

async fn card(presentation: &NotchPresentation) -> Option<NotchEntry> {
    for _ in 0..200 {
        if let Some(entry) = presentation.current() {
            return Some(entry);
        }
        tokio::task::yield_now().await;
    }
    None
}

async fn answered(
    fixture: &Fixture,
    ask: ApprovalAsk,
    answer: impl FnOnce(&NotchCard) -> NotchAnswer,
) -> (ToolApproval, NotchCard) {
    let presenter = fixture.presenter.clone();
    let asking = tokio::task::spawn_local(async move { presenter.present(&ask, &CancellationToken::new()).await });
    let entry = card(&fixture.presentation).await.expect("a card shows");
    fixture.presentation.answer(entry.id, answer(&entry.card));
    (asking.await.unwrap(), entry.card)
}

#[test]
fn test_red_tools_always_show_the_card_with_a_typed_phrase_and_no_always_choice() {
    MainActor::new().unwrap().block_on(async {
        let fixture = fixture();
        fixture.consent.grant_always("files.trash", "thread").unwrap();
        let (approval, card) = answered(
            &fixture,
            ask(&fixture, "files.trash", TrustTier::Red, Some("thread"), false),
            |card| match card {
                NotchCard::IntentCard { required_phrase: Some(phrase), .. } => {
                    NotchAnswer::ApproveTyped { phrase: phrase.clone() }
                }
                other => panic!("a red card asks for a phrase: {other:?}"),
            },
        )
        .await;
        assert_eq!(approval, ToolApproval::ApprovedTyped);
        let NotchCard::IntentCard { required_phrase, always_allow_label, title, .. } = card else { panic!("{card:?}") };
        assert_eq!(required_phrase.as_deref(), Some("/tmp/report.txt"));
        assert_eq!(always_allow_label, None);
        assert_eq!(title, "Move report.txt to the Trash?");
    });
}

#[test]
fn test_an_always_approve_grant_skips_the_card_below_red_only_in_its_thread() {
    MainActor::new().unwrap().block_on(async {
        let fixture = fixture();
        fixture.consent.grant_always("files.write", "thread").unwrap();
        let granted = tokio::time::timeout(
            std::time::Duration::from_secs(2),
            fixture.presenter.present(
                &ask(&fixture, "files.write", TrustTier::Orange, Some("thread"), false),
                &CancellationToken::new(),
            ),
        )
        .await;
        assert_eq!(granted, Ok(ToolApproval::ApprovedOnce), "a granted tool must not wait for a card");
        assert!(fixture.presentation.current().is_none());
        let (elsewhere, _) =
            answered(&fixture, ask(&fixture, "files.write", TrustTier::Orange, Some("other"), false), |_| {
                NotchAnswer::Deny
            })
            .await;
        assert_eq!(elsewhere, ToolApproval::Denied);
    });
}

#[test]
fn test_unattended_runs_are_denied_without_a_card() {
    MainActor::new().unwrap().block_on(async {
        let fixture = fixture();
        let decision = tokio::time::timeout(
            std::time::Duration::from_secs(2),
            fixture.presenter.present(
                &ask(&fixture, "files.write", TrustTier::Orange, Some("thread"), true),
                &CancellationToken::new(),
            ),
        )
        .await;
        assert_eq!(decision, Ok(ToolApproval::Denied), "an unattended run must not wait for a card");
        assert!(fixture.presentation.current().is_none());
    });
}

#[test]
fn test_always_approve_grants_the_thread_and_approves_once() {
    MainActor::new().unwrap().block_on(async {
        let fixture = fixture();
        let (approval, card) =
            answered(&fixture, ask(&fixture, "files.write", TrustTier::Orange, Some("thread"), false), |_| {
                NotchAnswer::AlwaysAllow
            })
            .await;
        assert_eq!(approval, ToolApproval::ApprovedOnce);
        let NotchCard::IntentCard { always_allow_label, required_phrase, .. } = card else { panic!() };
        assert_eq!(always_allow_label.as_deref(), Some("Always approve"));
        assert_eq!(required_phrase, None);
        assert!(fixture.consent.is_granted("files.write", "thread"));
        assert!(!fixture.consent.is_granted("files.write", "other"));
    });
}

#[test]
fn test_a_card_with_no_consent_scope_offers_no_always_choice() {
    MainActor::new().unwrap().block_on(async {
        let fixture = fixture();
        let (approval, card) =
            answered(&fixture, ask(&fixture, "browser.js", TrustTier::Orange, None, false), |_| NotchAnswer::Approve)
                .await;
        assert_eq!(approval, ToolApproval::ApprovedOnce);
        let NotchCard::IntentCard { always_allow_label, .. } = card else { panic!() };
        assert_eq!(always_allow_label, None);
    });
}

#[test]
fn test_an_approver_nobody_serves_denies() {
    MainActor::new().unwrap().block_on(async {
        let consent = Arc::new(ToolConsentStore::new(None));
        let decision = Approver::denying()
            .approve(
                ToolCall::new("1", "files.write", JsonValue::empty_object()),
                ToolSpec::new("files.write", "", JsonValue::empty_object()).tier(TrustTier::Orange),
                Some("thread".into()),
                consent,
                false,
            )
            .await;
        assert_eq!(decision, ToolApproval::Denied);
    });
}

#[test]
fn test_a_caller_that_stops_waiting_withdraws_its_card() {
    MainActor::new().unwrap().block_on(async {
        let fixture = fixture();
        let (approver, requests) = Approver::channel();
        tokio::task::spawn_local(serve(fixture.presenter.clone(), requests));
        let consent = fixture.consent.clone();
        let waiting = tokio::spawn(async move {
            approver
                .approve(
                    ToolCall::new("1", "files.write", JsonValue::empty_object()),
                    ToolSpec::new("files.write", "", JsonValue::empty_object()).tier(TrustTier::Orange),
                    Some("thread".into()),
                    consent,
                    false,
                )
                .await
        });
        assert!(card(&fixture.presentation).await.is_some());
        waiting.abort();
        let _ = waiting.await;
        for _ in 0..200 {
            if fixture.presentation.current().is_none() {
                break;
            }
            tokio::task::yield_now().await;
        }
        assert!(fixture.presentation.current().is_none(), "the card is withdrawn");
    });
}

#[test]
fn test_a_served_approval_reaches_the_tool_caller() {
    MainActor::new().unwrap().block_on(async {
        let fixture = fixture();
        let (approver, requests) = Approver::channel();
        tokio::task::spawn_local(serve(fixture.presenter.clone(), requests));
        let handler = approver.handler(Some("thread".into()), fixture.consent.clone(), false);
        let waiting = tokio::spawn(async move {
            handler(
                ToolCall::new("1", "app.launch", JsonValue::object([("name", JsonValue::string("Calculator"))])),
                ToolSpec::new("app.launch", "", JsonValue::empty_object()).tier(TrustTier::Orange),
            )
            .await
        });
        let entry = card(&fixture.presentation).await.expect("a card shows");
        let NotchCard::IntentCard { title, .. } = &entry.card else { panic!() };
        assert_eq!(title, "Open Calculator?");
        fixture.presentation.answer(entry.id, NotchAnswer::Approve);
        assert_eq!(waiting.await.unwrap(), ToolApproval::ApprovedOnce);
    });
}
