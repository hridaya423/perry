mod brain_support;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use brain_support::{FakeProcess, SharedProcess};
use perry_brain::model_fit::{Chip, MachineProfile, ModelRung, PowerSource, ThermalState};
use perry_brain::model_types::{ModelCapabilities, ModelProvider};
use perry_brain::providers::acp_agent::AcpAgent;
use perry_contract::state::brain::{LocalPhase, ModelChoice, SetupState};
use perry_engine::brain::controller::brain_beat::{self, Route};
use perry_engine::brain::controller::{CloudBrainRow, cloud_brain_list};
use perry_engine::brain::local::brain::{
    Budget, IdlePolicy, LocalBrain, MemoryPressureLevel, idle_policy, is_small, machine_line,
};
use perry_engine::brain::local::downloader::ModelDownloader;
use perry_engine::brain::local::engine::{Lane, LocalEngine, Model};

fn cursor() -> AcpAgent {
    AcpAgent::new("Cursor", "cursor-agent", vec!["acp".into()]).id("cursor")
}

fn ready(detail: &str) -> SetupState {
    SetupState::Ready { detail: detail.into() }
}

fn engine(directory: &std::path::Path, process: Arc<FakeProcess>) -> LocalEngine {
    LocalEngine::with(
        "/bin/llama-server",
        directory,
        Arc::new(move |_, _| Ok(Box::new(SharedProcess(process.clone())))),
        Arc::new(|_| Box::pin(async { true })),
        Duration::from_secs(90),
        Arc::new(|| Some(4000)),
    )
}

fn local(engine: Option<LocalEngine>, directory: &std::path::Path) -> LocalBrain {
    LocalBrain::new(
        engine,
        ModelDownloader::default(),
        directory,
        directory.join("bench.json"),
        brain_support::defaults(),
    )
}

#[test]
fn test_the_cloud_rows_come_in_plan_order() {
    assert_eq!(
        cloud_brain_list::rows(true, &[cursor()]),
        [CloudBrainRow::ChatGpt, CloudBrainRow::ClaudeCode, CloudBrainRow::Agent(cursor()), CloudBrainRow::ApiKey]
    );
    assert_eq!(cloud_brain_list::rows(false, &[]), [CloudBrainRow::ChatGpt, CloudBrainRow::ApiKey]);
}

#[test]
fn test_the_saved_choice_wins_then_the_first_ready_row() {
    let rows = cloud_brain_list::rows(true, &[cursor()]);
    let mut states = HashMap::from([
        (ModelChoice::ChatGpt, SetupState::NeedsSignIn),
        (ModelChoice::ClaudeCode, ready("Signed in")),
        (ModelChoice::Acp, ready("Installed")),
    ]);
    let preselected = cloud_brain_list::preselected;
    assert_eq!(preselected(Some(ModelChoice::ChatGpt), None, &rows, &states, false), Some(CloudBrainRow::ChatGpt));
    assert_eq!(
        preselected(Some(ModelChoice::Acp), Some(&cursor()), &rows, &states, false),
        Some(CloudBrainRow::Agent(cursor()))
    );
    assert_eq!(preselected(Some(ModelChoice::Local), None, &rows, &states, false), None);
    assert_eq!(preselected(None, None, &rows, &states, false), Some(CloudBrainRow::ClaudeCode));
    states = HashMap::from([
        (ModelChoice::ChatGpt, SetupState::NeedsSignIn),
        (ModelChoice::ClaudeCode, SetupState::NeedsSignIn),
        (ModelChoice::Acp, SetupState::NotInstalled),
    ]);
    assert_eq!(preselected(None, None, &rows, &states, true), Some(CloudBrainRow::ApiKey));
    assert_eq!(preselected(None, None, &rows, &states, false), None);
}

#[test]
fn test_onboarding_highlights_the_route_that_is_ready_now() {
    assert_eq!(brain_beat::initial_route(None, false, false), Route::Cloud);
    assert_eq!(brain_beat::initial_route(None, false, true), Route::Local);
    assert_eq!(brain_beat::initial_route(None, true, true), Route::Cloud);
    assert_eq!(brain_beat::initial_route(Some(ModelChoice::Local), true, true), Route::Local);
    assert_eq!(brain_beat::initial_route(Some(ModelChoice::Local), false, false), Route::Cloud);
}

#[test]
fn test_an_api_key_counts_as_ready_only_with_a_saved_profile() {
    assert!(!brain_beat::is_ready(&CloudBrainRow::ApiKey, &HashMap::new(), false));
    assert!(brain_beat::is_ready(&CloudBrainRow::ApiKey, &HashMap::new(), true));
    assert!(!brain_beat::is_ready(
        &CloudBrainRow::ChatGpt,
        &HashMap::from([(ModelChoice::ChatGpt, SetupState::NeedsSignIn)]),
        true
    ));
    assert!(brain_beat::is_ready(
        &CloudBrainRow::ChatGpt,
        &HashMap::from([(ModelChoice::ChatGpt, ready("a@b.c"))]),
        false
    ));
}

#[test]
fn test_no_cloud_row_sells_voice() {
    for row in cloud_brain_list::rows(true, &[cursor()]) {
        assert!(!row.capability().to_lowercase().contains("voice"), "{}", row.title());
        assert!(!row.capability().to_lowercase().contains("speak"), "{}", row.title());
    }
}

#[test]
fn test_each_memory_choice_sets_the_server_idle_rules() {
    let leave = IdlePolicy { sleep_idle_seconds: Some(300), exit_after_idle: Some(Duration::from_secs(1800)) };
    assert_eq!(idle_policy(Budget::Nothing), leave);
    assert_eq!(idle_policy(Budget::UpTo2Gb), leave);
    assert_eq!(idle_policy(Budget::KeepMainReady), IdlePolicy { sleep_idle_seconds: None, exit_after_idle: None });
    let model = Model::new("/m.gguf", None);
    let key = std::path::Path::new("/k");
    let arguments =
        |budget| LocalEngine::arguments(Lane::Interactive, &model, 1, key, idle_policy(budget).sleep_idle_seconds);
    assert!(arguments(Budget::Nothing).contains(&"--sleep-idle-seconds".to_owned()));
    assert!(!arguments(Budget::KeepMainReady).contains(&"--sleep-idle-seconds".to_owned()));
}

#[tokio::test]
async fn test_a_pressure_warning_stops_the_server_and_normal_does_not() {
    let directory = brain_support::temp_dir();
    let process = Arc::new(FakeProcess::default());
    let engine = engine(directory.path(), process.clone());
    let local = local(Some(engine.clone()), directory.path());
    engine.start(Lane::Interactive, Model::new("/m.gguf", None), None, None).await.unwrap();
    local.memory_pressure(MemoryPressureLevel::Normal);
    assert_eq!(process.terminations(), 0);
    local.memory_pressure(MemoryPressureLevel::Warning);
    assert_eq!(process.terminations(), 1);
    assert!(engine.endpoint().is_none());
}

#[test]
fn test_each_rung_names_its_hugging_face_files() {
    assert_eq!(ModelRung::qwen36_35b_udq4kxl().repo, "unsloth/Qwen3.6-35B-A3B-GGUF");
    assert_eq!(ModelRung::qwen36_35b_udq4kxl().files, ["Qwen3.6-35B-A3B-UD-Q4_K_XL.gguf", "mmproj-F16.gguf"]);
    assert_eq!(ModelRung::holo31_4b_q4km().repo, "mradermacher/Holo-3.1-4B-GGUF");
    assert_eq!(ModelRung::holo31_4b_q4km().files, ["Holo-3.1-4B.Q4_K_M.gguf", "Holo-3.1-4B.mmproj-f16.gguf"]);
}

#[tokio::test]
async fn test_a_downloaded_lineup_model_is_ready_at_launch_and_serves_the_local_route() {
    let directory = brain_support::temp_dir();
    let engine = engine(directory.path(), Arc::new(FakeProcess::default()));
    let empty = local(Some(engine.clone()), directory.path());
    assert_eq!(empty.phase(), LocalPhase::NotSetUp);
    assert!(empty.provider().is_none());

    let rung = ModelRung::gui_owl15_2b_q4km();
    let folder = directory.path().join(rung.id());
    std::fs::create_dir_all(&folder).unwrap();
    for file in &rung.files {
        std::fs::write(folder.join(file), [1u8]).unwrap();
    }

    let local = local(Some(engine), directory.path());
    assert_eq!(local.phase(), LocalPhase::Ready);
    assert_eq!(local.installed(), Some(rung.clone()));
    assert_eq!(
        local.model(&rung).and_then(|model| model.weights.file_name().map(|name| name.to_string_lossy().into_owned())),
        Some("GUI-Owl-1.5-2B-Instruct.Q4_K_M.gguf".to_owned())
    );
    let provider = local.provider().unwrap();
    assert_eq!(provider.id().as_str(), "local.perry.GUI-Owl-1.5-2B-Q4_K_M");
    assert!(
        provider
            .capabilities()
            .is_superset(ModelCapabilities::TOOLS.union(ModelCapabilities::VISION).union(ModelCapabilities::LOCAL))
    );
}

#[tokio::test]
async fn test_without_the_engine_nothing_downloads() {
    let parent = brain_support::temp_dir();
    let directory = parent.path().join("models");
    let local = local(None, &directory);
    local.set_up(&ModelRung::qwen35_2b_udq4kxl()).await;
    let LocalPhase::Failed { message } = local.phase() else { panic!("Expected a failure") };
    assert!(message.contains("nothing was downloaded"));
    assert!(!directory.exists());
}

fn profile(gb: u64, chip: &str) -> MachineProfile {
    MachineProfile {
        memory_bytes: gb << 30,
        working_set_bytes: (gb << 30) * 3 / 4,
        chip: Chip::from_brand_string(chip),
        gpu_cores: Some(20),
        power_source: PowerSource::Ac,
        low_power_mode: false,
        thermal_state: ThermalState::Nominal,
        apple_intelligence_available: true,
    }
}

#[test]
fn test_the_machine_line_names_chip_and_memory() {
    assert_eq!(
        machine_line(&profile(48, "Apple M4 Pro")),
        format!("This {}: M4 Pro, 48 GB", perry_core::machine::COMPUTER)
    );
    assert_eq!(machine_line(&profile(8, "Apple M2")), format!("This {}: M2, 8 GB", perry_core::machine::COMPUTER));
    assert!(is_small(&profile(8, "Apple M2")));
    assert!(!is_small(&profile(16, "Apple M2")));
}

#[test]
fn a_machine_without_an_apple_chip_names_only_its_memory() {
    assert_eq!(
        machine_line(&profile(32, "AMD Ryzen 9 7950X 16-Core Processor")),
        format!("This {}: 32 GB", perry_core::machine::COMPUTER)
    );
}
