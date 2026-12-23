use std::time::{Duration, Instant};

use perry_engine::maintenance::perf_log;

const TEST: &str = "test_markers_reach_the_log_in_the_order_they_were_marked";
const COUNT: usize = 300;

fn names() -> Vec<String> {
    (0..COUNT).map(|index| format!("lab.marker.{index}")).collect()
}

fn expected() -> Vec<String> {
    names().into_iter().chain(["lab.span.begin", "lab.inside", "lab.span.end"].map(str::to_owned)).collect()
}

#[test]
fn test_markers_reach_the_log_in_the_order_they_were_marked() {
    if std::env::var_os("PERRY_PERFORMANCE_EVENT_LOG").is_some() {
        for name in names() {
            perf_log::mark(&name);
        }
        {
            let _span = perf_log::span("lab.span.begin", "lab.span.end");
            perf_log::mark("lab.inside");
        }
        let markers = format!("{}.markers.jsonl", std::env::var("PERRY_PERFORMANCE_EVENT_LOG").unwrap());
        let deadline = Instant::now() + Duration::from_secs(60);
        while std::fs::read_to_string(&markers).unwrap_or_default().lines().count() < COUNT + 3
            && Instant::now() < deadline
        {
            std::thread::yield_now();
        }
        return;
    }
    let directory = tempfile::tempdir().unwrap();
    let log = directory.path().join("perf.jsonl");
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .args([TEST, "--exact", "--nocapture"])
        .env("PERRY_PERFORMANCE_EVENT_LOG", &log)
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stdout));
    let written: Vec<String> = std::fs::read_to_string(directory.path().join("perf.jsonl.markers.jsonl"))
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap()["name"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(written, expected());
}
