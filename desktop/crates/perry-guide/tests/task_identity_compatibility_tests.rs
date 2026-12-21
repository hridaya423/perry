use perry_core::task_id::TaskId;

#[test]
fn test_task_id_keeps_legacy_raw_string_json_encoding() {
    let legacy_json = b"\"legacy-task-42\"";
    let encoded = serde_json::to_vec(&TaskId::new("legacy-task-42")).unwrap();

    assert_eq!(encoded, legacy_json);
    assert_eq!(serde_json::from_slice::<TaskId>(legacy_json).unwrap().raw_value(), "legacy-task-42");
}

#[test]
fn test_task_id_decoder_rejects_empty_raw_string() {
    assert!(serde_json::from_slice::<TaskId>(b"\"\"").is_err());
}
