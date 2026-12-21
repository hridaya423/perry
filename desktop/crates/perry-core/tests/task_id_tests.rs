use perry_core::task_id::TaskId;

#[test]
fn test_task_id_rejects_blank_raw_values() {
    for raw in ["\"\"", "\"   \"", "\"\\n\\t\"", "\"\\u3000\""] {
        assert!(serde_json::from_str::<TaskId>(raw).is_err(), "{raw}");
    }
    assert_eq!(serde_json::from_str::<TaskId>("\" t-1 \"").unwrap().raw_value(), " t-1 ");
}

#[test]
fn random_ids_are_upper_case_uuids_like_swift_uuid_strings() {
    let ids: Vec<TaskId> = (0..20).map(|_| TaskId::random()).collect();
    for id in &ids {
        let raw = id.raw_value();
        assert!(uuid::Uuid::parse_str(raw).is_ok(), "{raw}");
        assert_eq!(raw.len(), 36, "{raw}");
        assert_eq!(raw, raw.to_uppercase(), "Swift's UUID().uuidString is upper case");
    }
    assert!(ids.iter().any(|id| id.raw_value().chars().any(|c| c.is_ascii_alphabetic())), "no hex letter in 20 ids");
    assert_ne!(ids[0], ids[1]);
}
