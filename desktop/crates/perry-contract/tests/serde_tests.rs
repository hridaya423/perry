use std::collections::BTreeSet;
use std::path::PathBuf;

use perry_contract::card::{NotchAnswer, NotchCard};
use perry_contract::event::ShellEvent;
use perry_contract::fixtures::StateFixture;
use perry_contract::state::SliceId;
use perry_contract::ui::{MenuItem, UiCommand};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

fn samples() -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../ui/fixtures/contract-samples.json");
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn union_tags(name: &str, tag: &str) -> BTreeSet<String> {
    let typescript = perry_contract::typescript();
    let prefix = format!("export type {name} = ");
    let start = typescript
        .match_indices(&prefix)
        .find(|(index, _)| *index == 0 || typescript[..*index].ends_with('\n'))
        .unwrap_or_else(|| panic!("{name} is not exported"))
        .0;
    let rest = &typescript[start..];
    let line = &rest[..rest.find(";\n").unwrap_or(rest.len())];
    let marker = format!("\"{tag}\": \"");
    line.match_indices(&marker)
        .map(|(start, _)| {
            let rest = &line[start + marker.len()..];
            rest[..rest.find('"').unwrap()].to_owned()
        })
        .collect()
}

fn round_trips<T: Serialize + DeserializeOwned + PartialEq + std::fmt::Debug>(name: &str, tag: &str) {
    let samples = samples();
    let values = samples[name].as_array().unwrap_or_else(|| panic!("no samples for {name}"));
    let mut seen = BTreeSet::new();
    for value in values {
        let decoded: T =
            serde_json::from_value(value.clone()).unwrap_or_else(|error| panic!("{name} {value}: {error}"));
        assert_eq!(&serde_json::to_value(&decoded).unwrap(), value, "{name} changed on the way back");
        let again: T = serde_json::from_str(&serde_json::to_string(&decoded).unwrap()).unwrap();
        assert_eq!(again, decoded);
        seen.insert(value[tag].as_str().unwrap().to_owned());
    }
    assert_eq!(seen, union_tags(name, tag), "{name} samples must cover every variant once");
    assert_eq!(seen.len(), values.len(), "{name} has a duplicate sample");
}

#[test]
fn every_shell_event_round_trips() {
    round_trips::<ShellEvent>("ShellEvent", "type");
}

#[test]
fn every_notch_card_round_trips() {
    round_trips::<NotchCard>("NotchCard", "kind");
}

#[test]
fn every_notch_answer_round_trips() {
    round_trips::<NotchAnswer>("NotchAnswer", "kind");
}

#[test]
fn every_ui_command_round_trips() {
    round_trips::<UiCommand>("UiCommand", "kind");
}

#[test]
fn every_menu_item_round_trips() {
    round_trips::<MenuItem>("MenuItem", "kind");
}

#[test]
fn unknown_events_are_malformed() {
    assert!(serde_json::from_str::<ShellEvent>(r#"{"type":"launch_rockets"}"#).is_err());
    assert!(serde_json::from_str::<ShellEvent>(r#"{"type":"dictate_begin"}"#).is_err());
}

#[test]
fn slice_ids_use_their_wire_names() {
    let names: Vec<String> =
        SliceId::ALL.iter().map(|id| serde_json::to_value(id).unwrap().as_str().unwrap().to_owned()).collect();
    assert_eq!(
        names,
        [
            "session",
            "notch",
            "activity",
            "guide_controls",
            "routine_review",
            "talk",
            "overlay",
            "home",
            "background_tasks",
            "brain",
            "onboarding",
            "permission_guide",
            "connectors",
            "settings"
        ]
    );
}

#[test]
fn fixtures_keep_the_mac_launch_argument_values() {
    for fixture in StateFixture::ALL {
        assert_eq!(StateFixture::from_raw_value(fixture.raw_value()), Some(fixture));
        let arguments = vec!["Perry".to_owned(), "--perry-debug-state".to_owned(), fixture.raw_value().to_owned()];
        assert_eq!(StateFixture::from_arguments(&arguments), Some(fixture));
        assert_eq!(serde_json::to_value(fixture).unwrap(), Value::from(fixture.raw_value()));
    }
    assert_eq!(StateFixture::from_raw_value("nonsense"), None);
}
