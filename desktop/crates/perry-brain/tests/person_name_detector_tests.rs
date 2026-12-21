use std::sync::Arc;

use perry_brain::privacy::personal_details::{PersonalDetailKind, PersonalDetails, Redactor};
use perry_platform::names::testing::ListedNames;
use perry_platform::names::{ListedNameDetector, PersonNameDetector};

fn tagged(text: &str) -> Vec<&str> {
    ListedNameDetector.personal_name_words(text).into_iter().map(|range| &text[range]).collect()
}

fn people(text: &str) -> Vec<&str> {
    PersonalDetails::find(text, &[])
        .into_iter()
        .filter(|detail| detail.kind == PersonalDetailKind::Person)
        .map(|detail| &text[detail.range])
        .collect()
}

#[test]
fn test_the_shipped_detector_finds_common_given_names_and_their_surnames() {
    assert_eq!(people("Tell Sarah Johnson that hridya will join the call."), ["Sarah Johnson"]);
    assert_eq!(people("Sarah called about the venue."), ["Sarah"]);
    assert_eq!(people("Can you forward this to Michael and Jennifer Lopez?"), ["Michael", "Jennifer Lopez"]);
    assert_eq!(people("Book a table for Dr. Okafor at seven."), ["Dr. Okafor"]);
    assert_eq!(people("Remind me that Emily's flight lands at 6."), ["Emily"]);
}

#[test]
fn test_the_shipped_detector_leaves_ordinary_words_alone() {
    for text in [
        "Open Figma, export at 2x, then set the meeting for 2026-10-26 at 3:30.",
        "Will you mark the May invoices as paid?",
        "Grace period ends in June; hope that helps.",
        "Move the Brown Street files into New York Projects.",
        "Apple released a new Mac.",
        "Tell me the weather.",
    ] {
        assert_eq!(tagged(text), Vec::<&str>::new(), "{text}");
    }
}

#[test]
fn test_names_that_are_also_words_count_beside_a_surname() {
    assert_eq!(tagged("Send the draft to Mark Thompson today."), ["Mark", "Thompson"]);
    assert_eq!(tagged("Send the draft to Mark today."), Vec::<&str>::new());
}

#[test]
fn test_redaction_mechanics_merge_adjacent_tagged_words_and_drop_a_leading_command() {
    let redactor = Redactor::with_detector(Vec::new(), Arc::new(ListedNames::new(["Tell", "Ada", "Lovelace"])));
    assert_eq!(redactor.redact("Tell Ada Lovelace hello."), "Tell ⟨PERSON_1⟩ hello.");
    assert_eq!(redactor.redact("Then Ada Lovelace left."), "Then ⟨PERSON_1⟩ left.");
    assert_eq!(redactor.restore("Then ⟨PERSON_1⟩ left."), "Then Ada Lovelace left.");
}
