use perry_drivers::models::screen::ScreenWorkerError;

#[test]
fn test_every_case_reads_as_a_plain_sentence_without_a_code() {
    let cases = [
        ScreenWorkerError::AdmissionClosed,
        ScreenWorkerError::CapacityReached,
        ScreenWorkerError::ResourceBusy,
        ScreenWorkerError::Retired,
        ScreenWorkerError::OperationDidNotStop,
        ScreenWorkerError::MaintenanceInsideWorker,
    ];
    for error in cases {
        let message = error.to_string();
        assert!(!message.contains("error "), "{message}");
        assert!(!message.contains("ScreenWorkerError"), "{message}");
        assert!(message.ends_with('.'), "{message}");
    }
    assert_eq!(
        ScreenWorkerError::ResourceBusy.to_string(),
        "Another task is using that app. Wait for it to finish, or stop it."
    );
}
