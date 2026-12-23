use std::sync::Arc;
use std::time::Instant;

use perry_brain::error::BrainError;
use perry_brain::geometry::CgSize;
use perry_brain::grounding::click_grounder::{ClickGrounder, Endpoint};
use url::Url;

#[tokio::test]
#[ignore = "needs a live local vision model: set PERRY_GROUNDER_URL and PERRY_GROUNDER_TASKS, then run with --ignored"]
async fn test_a_live_server_finds_most_targets_on_the_hard_set() {
    let server =
        std::env::var("PERRY_GROUNDER_URL").ok().and_then(|raw| Url::parse(&raw).ok()).expect("set PERRY_GROUNDER_URL");
    let folder = std::path::PathBuf::from(std::env::var("PERRY_GROUNDER_TASKS").expect("set PERRY_GROUNDER_TASKS"));
    let minimum: usize = std::env::var("PERRY_GROUNDER_MINIMUM").ok().and_then(|raw| raw.parse().ok()).unwrap_or(28);
    let tasks: Vec<serde_json::Value> =
        serde_json::from_slice(&std::fs::read(folder.join("tasks.json")).unwrap()).unwrap();
    let key = std::env::var("PERRY_GROUNDER_KEY").ok();
    let grounder = ClickGrounder::new(
        Arc::new(move || {
            let endpoint = Endpoint { base_url: server.clone(), api_key: key.clone() };
            Box::pin(async move { Ok::<_, BrainError>(endpoint) })
        }),
        None,
    );
    let mut hits = 0;
    let mut seconds = Vec::new();
    for task in &tasks {
        let scene = task[0].as_str().unwrap();
        let goal = task[1].as_str().unwrap();
        let bounds: Vec<f64> = task[2].as_array().unwrap().iter().map(|value| value.as_f64().unwrap()).collect();
        let screenshot = std::fs::read(folder.join(format!("{scene}.png"))).unwrap();
        let started = Instant::now();
        let located = grounder.locate(goal, &screenshot, CgSize::new(1920.0, 1080.0), None).await.unwrap();
        seconds.push(started.elapsed().as_secs_f64());
        let point = located.point;
        if (bounds[0] - 4.0..=bounds[2] + 4.0).contains(&point.x)
            && (bounds[1] - 4.0..=bounds[3] + 4.0).contains(&point.y)
        {
            hits += 1;
        }
    }
    seconds.sort_by(f64::total_cmp);
    println!(
        "grounder eval: {hits}/{} hits, median {:.2} s, mean {:.2} s",
        tasks.len(),
        seconds[seconds.len() / 2],
        seconds.iter().sum::<f64>() / seconds.len() as f64
    );
    assert!(hits >= minimum);
}
