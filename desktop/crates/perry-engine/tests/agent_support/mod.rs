#![allow(dead_code)]

use std::collections::BTreeMap;
use std::sync::Arc;

use perry_drivers::models::screen::{ScreenCapturedWindow, ScreenWindowTarget};
use perry_drivers::testing::FakeScreenWorker;
use perry_engine::agent::worker_lease::testing::FakeScreenWorkers;
use perry_platform::PermissionProbe;
use perry_platform::image_codec::{Image, ImageCodec, RustImageCodec};
use perry_platform::permissions::{PermissionStatus, PlatformPermissions};
use perry_platform::testing::FixedPermissionProbe;

pub const FIXTURE_APP: &str = "fixture.shared";
pub const FIXTURE_PID: i32 = 4242;

pub fn png(width: u32, height: u32) -> Vec<u8> {
    RustImageCodec.encode_png(&Image { width, height, rgba: vec![255; (width * height * 4) as usize] }).unwrap()
}

pub fn fixture_window() -> ScreenCapturedWindow {
    ScreenCapturedWindow {
        target: ScreenWindowTarget {
            bundle_id: FIXTURE_APP.into(),
            process_id: FIXTURE_PID,
            window_id: 1,
            connection_generation: 1,
            session_id: "s1".into(),
            title: "Fixture".into(),
            x: 0.0,
            y: 0.0,
            width: 800.0,
            height: 600.0,
            z_index: Some(0),
            is_on_screen: true,
            is_on_current_space: true,
        },
        screenshot_data: png(80, 60),
        screenshot_mime_type: "image/png".into(),
        accessibility_snapshot: Some("window Fixture".into()),
        accessibility_snapshot_model: None,
        snapshot_id: Some("s1".into()),
        element_details: BTreeMap::new(),
        tree_complete: true,
    }
}

pub fn fake_workers(worker: FakeScreenWorker) -> Arc<FakeScreenWorkers> {
    worker.windows.lock().unwrap().push(fixture_window());
    Arc::new(FakeScreenWorkers::new(Arc::new(worker)))
}

pub fn granted() -> Arc<dyn PermissionProbe> {
    Arc::new(FixedPermissionProbe {
        accessibility: true,
        screen_recording: PermissionStatus::Granted,
        input_monitoring: true,
        microphone: PermissionStatus::Granted,
        microphone_request_result: true,
        platform: PlatformPermissions::default(),
    })
}

pub mod recording_tool;
