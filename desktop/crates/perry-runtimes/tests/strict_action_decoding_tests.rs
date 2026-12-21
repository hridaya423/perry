use perry_runtimes::RuntimeError;
use perry_runtimes::execution_plan::{
    ComputerCommand, ExecutableIdentity, FileTransform, IntegrationCommand, KeyModifier, Operation, Postcondition,
    SandboxConfinement, SandboxedCommand, Selector, WindowIdentity, canonical_json,
};
use perry_runtimes::file_url::FileUrl;
use perry_runtimes::strict_json::{Fields, parse};
use serde_json::{Value, json};

fn workspace() -> FileUrl {
    FileUrl::from_path("/private/tmp/perry-strict-plan", true)
}

fn encode_envelope(operation: &Operation) -> Vec<u8> {
    serde_json::to_vec(&json!({"operation": operation.to_json()})).unwrap()
}

fn swift_encodings(key: &str) -> Vec<Vec<u8>> {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/swift-golden/round-trip-encodings.json");
    let golden: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    golden[key].as_array().unwrap().iter().map(|item| item.as_str().unwrap().as_bytes().to_vec()).collect()
}

fn sorted(data: &[u8]) -> Vec<u8> {
    canonical_json(&serde_json::from_slice(data).unwrap())
}

fn decode_operation_envelope(data: &[u8]) -> Result<Operation, RuntimeError> {
    let value = parse(data)?;
    let fields = Fields::new(&value, &["operation"])?;
    Operation::decode_strict(fields.value("operation")?)
}

fn decode_postcondition_envelope(data: &[u8]) -> Result<Postcondition, RuntimeError> {
    let value = parse(data)?;
    let fields = Fields::new(&value, &["postcondition"])?;
    Postcondition::decode_strict(fields.value("postcondition")?)
}

#[test]
fn test_strict_operation_matches_synthesized_shape_across_nested_families() {
    let operations = [
        Operation::Computer {
            window: WindowIdentity::new("com.apple.TextEdit", 11, 22, 3),
            command: ComputerCommand::Hotkey {
                key: "s".into(),
                modifiers: vec![KeyModifier::Command, KeyModifier::Shift],
                target: None,
            },
        },
        Operation::Integration {
            account_id: "slack-account".into(),
            command: IntegrationCommand::SlackSendMessage {
                channel_id: "C123".into(),
                text: "Keep this exact text".into(),
            },
        },
        Operation::Shell {
            workspace: workspace(),
            executable: ExecutableIdentity::new(
                FileUrl::from_path("/opt/perry/codex", false),
                "fixture-1",
                "a".repeat(64),
            ),
            confinement: SandboxConfinement::WorkspaceReadWrite,
            command: SandboxedCommand::CodingTask {
                runtime_id: "codex".into(),
                prompt: "Inspect the workspace".into(),
            },
        },
        Operation::Transform {
            workspace: workspace(),
            command: FileTransform::CreateUtf8File { path: "report.txt".into(), contents: "e\u{301}\r\n🍐".into() },
        },
        Operation::AskUser { prompt: "Choose a report".into(), choices: vec!["Monthly".into(), "Annual".into()] },
    ];

    let swift = swift_encodings("strictOperationEnvelopes");
    assert_eq!(swift.len(), operations.len() + 1);
    for (operation, swift_data) in operations.iter().zip(&swift) {
        let data = encode_envelope(operation);
        assert_eq!(sorted(&data), sorted(swift_data));
        assert_eq!(&decode_operation_envelope(&data).unwrap(), operation);
        assert_eq!(&decode_operation_envelope(swift_data).unwrap(), operation);
    }
}

#[test]
fn test_strict_operation_rejects_unknown_variant_and_nested_fields() {
    let unknown_variant = br#"{"operation":{"futureOperation":{}}}"#;
    assert!(decode_operation_envelope(unknown_variant).is_err());

    let operation = Operation::Computer {
        window: WindowIdentity::new("com.apple.TextEdit", 11, 22, 3),
        command: ComputerCommand::Click(Selector::AccessibilityId("save".into())),
    };
    let swift = swift_encodings("strictOperationEnvelopes");
    assert_eq!(sorted(&encode_envelope(&operation)), sorted(swift.last().unwrap()));
    let mut root: Value = serde_json::from_slice(swift.last().unwrap()).unwrap();
    root["operation"]["computer"]["window"]["futureIdentityField"] = Value::Bool(true);

    let data = serde_json::to_vec(&root).unwrap();
    assert!(decode_operation_envelope(&data).is_err());
}

#[test]
fn test_strict_postcondition_rejects_unknown_fields_and_keeps_empty_cases_strict() {
    let answered = br#"{"postcondition":{"answered":{"future":true}}}"#;
    assert!(decode_postcondition_envelope(answered).is_err());

    let unknown = br#"{"postcondition":{"futurePostcondition":{}}}"#;
    assert!(decode_postcondition_envelope(unknown).is_err());

    let valid = br#"{"postcondition":{"answered":{}}}"#;
    assert_eq!(decode_postcondition_envelope(valid).unwrap(), Postcondition::Answered);
}
