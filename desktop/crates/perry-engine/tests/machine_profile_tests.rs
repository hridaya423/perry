mod brain_support;

use futures::StreamExt;
use perry_brain::model_fit::{ChipKind, Lane, MemoryBudget, ModelFit, PowerSource, ThermalState};
use perry_engine::brain::local::brain::{MemoryPressureLevel, MemoryPressureMonitor, current_profile};
use perry_platform::machine_probe;
use perry_platform::testing::machine_probe::FixedMachineProbe;

const GB: u64 = 1 << 30;

fn probe() -> FixedMachineProbe {
    FixedMachineProbe { total_memory: 32 * GB, ..FixedMachineProbe::default() }
}

#[cfg(any(windows, target_os = "linux"))]
#[test]
fn test_current_profile_reads_this_machine() {
    use perry_platform::machine_probe::MachineProbe;
    let probe = machine_probe::SystemMachineProbe;
    let profile = current_profile(&probe, false);
    assert_eq!(profile.memory_bytes, probe.total_memory());
    assert!(profile.memory_bytes > 0);
    assert!(profile.working_set_bytes > 0);
    assert!(profile.working_set_bytes <= profile.memory_bytes);
}

#[test]
fn without_a_gpu_the_working_set_is_three_quarters_of_memory() {
    let probe = probe();
    let profile = current_profile(&probe, false);
    assert_eq!(profile.memory_bytes, probe.total_memory);
    assert!(profile.working_set_bytes > 0);
    assert!(profile.working_set_bytes <= profile.memory_bytes);
    assert_eq!(profile.working_set_bytes, 24 * GB);
    assert_eq!(profile.chip.generation, 0);
    assert_eq!(profile.gpu_cores, None);
    assert_eq!(profile.power_source, PowerSource::Ac);
    assert!(!profile.apple_intelligence_available);
}

#[test]
fn a_discrete_gpu_sets_the_working_set_up_to_the_machine_memory() {
    let gpu = current_profile(&FixedMachineProbe { gpu_memory: Some(16 * GB), on_battery: true, ..probe() }, true);
    assert_eq!(gpu.working_set_bytes, 16 * GB);
    assert_eq!(gpu.power_source, PowerSource::Battery);
    assert!(gpu.apple_intelligence_available);
    let oversized = current_profile(&FixedMachineProbe { gpu_memory: Some(64 * GB), ..probe() }, false);
    assert_eq!(oversized.working_set_bytes, 32 * GB);
}

#[test]
fn the_profile_reads_the_processor_name_and_thermal_state() {
    let unknown = current_profile(&probe(), false);
    assert_eq!(unknown.thermal_state, ThermalState::Nominal);
    let hot = current_profile(
        &FixedMachineProbe {
            cpu_brand: Some("Apple M3 Pro"),
            thermal_state: Some(machine_probe::ThermalState::Serious),
            ..probe()
        },
        false,
    );
    assert_eq!((hot.chip.generation, hot.chip.kind), (3, ChipKind::Pro));
    assert_eq!(hot.thermal_state, ThermalState::Serious);
    let pc = current_profile(
        &FixedMachineProbe {
            cpu_brand: Some("AMD Ryzen 9 7950X 16-Core Processor"),
            thermal_state: Some(machine_probe::ThermalState::Critical),
            ..probe()
        },
        false,
    );
    assert_eq!(pc.chip.generation, 0);
    assert_eq!(pc.thermal_state, ThermalState::Critical);
}

#[cfg(any(windows, target_os = "linux"))]
#[tokio::test]
async fn the_system_memory_pressure_stream_sends_the_current_level_first() {
    let mut levels =
        perry_engine::brain::local::brain::system_memory_pressure(std::time::Duration::from_millis(50)).unwrap();
    let first = tokio::time::timeout(std::time::Duration::from_secs(5), levels.next()).await.unwrap();
    assert!(first.is_some());
}

#[cfg(any(windows, target_os = "linux"))]
#[test]
fn the_default_downloader_knows_the_free_space_of_this_volume() {
    let directory = std::env::temp_dir();
    let free = (perry_engine::brain::local::downloader::ModelDownloader::default().free_space)(&directory);
    assert!(free.is_some_and(|bytes| bytes > 0));
}

#[test]
fn test_current_profile_feeds_the_model_fit() {
    let profile = current_profile(&probe(), false);
    let result = ModelFit::recommend(&profile, MemoryBudget::KeepMainReady);
    assert!(ModelFit::fits(&result.interactive, &profile) || result.interactive == ModelFit::interactive_ladder()[0]);
    assert_eq!(result.resident.first(), Some(&Lane::Interactive));
}

#[tokio::test]
async fn test_memory_pressure_monitor_starts_and_stops() {
    let (sender, receiver) = futures::channel::mpsc::unbounded();
    let (seen_sender, mut seen) = futures::channel::mpsc::unbounded();
    let mut monitor = Some(MemoryPressureMonitor::new(receiver.boxed(), move |level| {
        let _ = seen_sender.unbounded_send(level);
    }));
    assert!(monitor.is_some());
    sender.unbounded_send(MemoryPressureLevel::Warning).unwrap();
    assert_eq!(seen.next().await, Some(MemoryPressureLevel::Warning));
    monitor = None;
    assert!(monitor.is_none());
    tokio::task::yield_now().await;
    let _ = sender.unbounded_send(MemoryPressureLevel::Critical);
    assert_eq!(seen.next().await, None);
}
