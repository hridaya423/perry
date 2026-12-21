mod common;

use std::collections::HashMap;
use std::sync::Arc;

use common::{ScriptedProvider, obj, s};
use futures::StreamExt;
use perry_brain::model_types::{
    ModelContentPart, ModelEvent, ModelMessage, ModelProvider, ModelRequest, ModelStopReason, ToolCall,
};
use perry_brain::privacy::personal_details::{PersonalDetailKind, PersonalDetails, Redactor, RestoringText};
use perry_brain::privacy::redacting_provider::{RedactingProvider, RedactionVaults};
fn kinds(text: &str, known: &[&str]) -> HashMap<String, PersonalDetailKind> {
    let known: Vec<String> = known.iter().map(|name| (*name).to_owned()).collect();
    let mut found = HashMap::new();
    for detail in PersonalDetails::find(text, &known) {
        found.entry(text[detail.range.clone()].to_owned()).or_insert(detail.kind);
    }
    found
}

#[test]
fn test_finds_each_kind() {
    let text = "Mail ada.lovelace@example.com or call +44 20 7946 0958. Card 4111 1111 1111 1111, IBAN GB82 WEST 1234 5698 7654 32. I live at 221B Baker Street. Key sk-proj-AbCdEf0123456789xyz.";
    let found = kinds(text, &[]);
    assert_eq!(found.get("ada.lovelace@example.com"), Some(&PersonalDetailKind::Email));
    assert_eq!(found.get("+44 20 7946 0958"), Some(&PersonalDetailKind::Phone));
    assert_eq!(found.get("4111 1111 1111 1111"), Some(&PersonalDetailKind::Card));
    assert_eq!(found.get("GB82 WEST 1234 5698 7654 32"), Some(&PersonalDetailKind::Iban));
    assert_eq!(found.get("221B Baker Street"), Some(&PersonalDetailKind::Address));
    assert_eq!(found.get("sk-proj-AbCdEf0123456789xyz"), Some(&PersonalDetailKind::Secret));
}

#[test]
fn test_finds_people_by_name_and_known_names() {
    let found = kinds("Tell Sarah Johnson that hridya will join the call.", &["Hridya"]);
    assert_eq!(found.get("Sarah Johnson"), Some(&PersonalDetailKind::Person), "{found:?}");
    assert_eq!(found.get("hridya"), Some(&PersonalDetailKind::Person));
    assert_eq!(kinds("Sarah called about the venue.", &[]).get("Sarah"), Some(&PersonalDetailKind::Person));
}

#[test]
fn test_leaves_ordinary_work_alone() {
    let text = "Open Figma, export at 2x, then set the meeting for 2026-10-26 at 3:30. Version 1.2.3 fixed order 42 of 1200 items.";
    assert_eq!(PersonalDetails::find(text, &[]), Vec::new());
}

#[test]
fn test_rejects_numbers_that_fail_their_checksums() {
    let card = kinds("Card 4111 1111 1111 1112", &[]);
    assert!(card.is_empty(), "{card:?}");
    let iban = kinds("Ref GB82 WEST 1234 5698 7654 33", &[]);
    assert!(iban.is_empty(), "{iban:?}");
}

#[test]
fn test_redaction_is_consistent_and_restores() {
    let redactor = Redactor::new(vec!["Hridya".into()]);
    let first = redactor.redact("Email hridya@example.com about Hridya's trip.");
    let second = redactor.redact("Did Hridya reply from hridya@example.com?");
    assert_eq!(first, "Email ⟨EMAIL_1⟩ about ⟨PERSON_1⟩'s trip.");
    assert_eq!(second, "Did ⟨PERSON_1⟩ reply from ⟨EMAIL_1⟩?");
    assert_eq!(redactor.restore(&second), "Did Hridya reply from hridya@example.com?");
    assert_eq!(redactor.hidden_count(), 2);
}

#[test]
fn test_streaming_restore_waits_for_a_whole_placeholder() {
    let redactor = Arc::new(Redactor::new(vec!["Sam".into()]));
    redactor.redact("Ask Sam.");
    let mut text = RestoringText::new(redactor);
    assert_eq!(text.feed("Sure, I will ask ⟨PER"), "Sure, I will ask ");
    assert_eq!(text.feed("SON_1⟩ now"), "Sam now");
    assert_eq!(text.flush(), "");
}

#[tokio::test]
async fn test_provider_sees_placeholders_and_user_sees_real_values() {
    let base = Arc::new(ScriptedProvider::new(vec![vec![
        ModelEvent::TextDelta("Done. I wrote to ⟨EM".into()),
        ModelEvent::TextDelta("AIL_1⟩ for ⟨PERSON_1⟩.".into()),
        ModelEvent::ToolCall(ToolCall::new("1", "mail.send", obj([("to", s("⟨EMAIL_1⟩"))]))),
        ModelEvent::Done(ModelStopReason::EndTurn),
    ]]));
    let provider =
        RedactingProvider::new(base.clone(), Arc::new(RedactionVaults::new(Arc::new(|| vec!["Hridya".to_owned()]))));
    assert!(!provider.executes_tools());
    let mut text = String::new();
    let mut calls = Vec::new();
    let request =
        ModelRequest::new(vec![ModelMessage::User(vec![ModelContentPart::text("Email sam@example.com for me")])])
            .system("The user is Hridya.");
    let mut stream = provider.stream(request);
    while let Some(event) = stream.next().await {
        match event.unwrap() {
            ModelEvent::TextDelta(chunk) => text.push_str(&chunk),
            ModelEvent::ToolCall(call) => calls.push(call),
            _ => {}
        }
    }
    let sent = base.requests().first().cloned().unwrap();
    assert!(!sent.system.contains("Hridya"));
    assert!(sent.system.contains("⟨PERSON_1⟩"));
    assert_eq!(sent.messages, vec![ModelMessage::User(vec![ModelContentPart::text("Email ⟨EMAIL_1⟩ for me")])]);
    assert_eq!(text, "Done. I wrote to sam@example.com for Hridya.");
    assert_eq!(calls.first().map(|call| call.arguments.clone()), Some(obj([("to", s("sam@example.com"))])));
}
