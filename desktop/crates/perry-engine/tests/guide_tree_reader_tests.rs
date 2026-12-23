use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use perry_drivers::models::screen::{ScreenCapturedWindow, ScreenWindowTarget};
use perry_drivers::testing::FakeScreenWorker;
use perry_engine::guide::tree_reader::{ScreenGuideTargetStore, ScreenGuideTreeReader};
use perry_guide::guide_plan::GuideObserving;
use perry_platform::log::testing::MemoryLog;

fn treeless_capture() -> ScreenCapturedWindow {
    ScreenCapturedWindow {
        target: ScreenWindowTarget {
            bundle_id: "org.xfce.mousepad.desktop".into(),
            process_id: 1039,
            window_id: 77,
            connection_generation: 1,
            session_id: "guide".into(),
            title: "notes.txt - Mousepad".into(),
            x: 0.0,
            y: 0.0,
            width: 640.0,
            height: 480.0,
            z_index: None,
            is_on_screen: true,
            is_on_current_space: true,
        },
        screenshot_data: vec![1, 2, 3],
        screenshot_mime_type: "image/png".into(),
        accessibility_snapshot: None,
        accessibility_snapshot_model: None,
        snapshot_id: None,
        element_details: BTreeMap::new(),
        tree_complete: false,
    }
}

#[tokio::test]
async fn a_capture_without_a_tree_keeps_the_mac_message_and_logs_the_real_cause() {
    let log = Arc::new(MemoryLog::default());
    perry_platform::log::set_logger(log.clone());
    let worker = FakeScreenWorker { windows: Mutex::new(vec![treeless_capture()]), ..FakeScreenWorker::default() };
    let reader = ScreenGuideTreeReader::new(Arc::new(worker), Arc::new(ScreenGuideTargetStore::default()));

    let error = reader.observe().await.unwrap_err();

    assert_eq!(error.to_string(), "I couldn’t tell which window to use. Click the window, then try again.");
    let causes: Vec<String> = log
        .entries()
        .into_iter()
        .filter(|entry| entry.subsystem == "ai.perry.guide" && entry.category == "guide")
        .map(|entry| entry.message)
        .collect();
    assert_eq!(
        causes,
        [
            "guide capture of pid 1039 window 77 came back without an accessibility tree: the snapshot did not finish in time or the app was busy; shown as noTargetWindow, as on the Mac"
        ]
    );
}

#[tokio::test]
async fn a_routine_is_observed_with_its_windows_identity_and_screenshot() {
    let mut capture = treeless_capture();
    capture.accessibility_snapshot_model =
        Some(perry_guide::ax_models::AXSnapshot::new("org.xfce.mousepad.desktop", "notes.txt - Mousepad", Vec::new()));
    let worker = FakeScreenWorker { windows: Mutex::new(vec![capture]), ..FakeScreenWorker::default() };
    let hint = perry_drivers::models::screen::ScreenTargetHint {
        bundle_id: Some("org.xfce.mousepad.desktop".into()),
        process_id: None,
        window_id: None,
        window_title: None,
    };

    let observation = perry_engine::guide::tree_reader::routine_observer()(Arc::new(worker), hint).await.unwrap();

    assert_eq!(
        (observation.process_id, observation.window_id, observation.connection_generation),
        (Some(1039), Some(77), Some(1))
    );
    assert_eq!(observation.screenshot_data.as_deref(), Some(&[1, 2, 3][..]));
}
