//! Hardware facts for choosing a local model, in place of `ProcessInfo`, IOKit and
//! `DispatchSource.makeMemoryPressureSource`.

#[cfg(any(windows, target_os = "linux"))]
use std::io;
#[cfg(any(windows, target_os = "linux"))]
use std::path::Path;
#[cfg(any(windows, target_os = "linux"))]
use std::time::Duration;

#[cfg(any(windows, target_os = "linux"))]
use tokio::sync::mpsc::unbounded_channel;

#[cfg(any(windows, target_os = "linux"))]
use crate::service::Events;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
mod windows;

/// `ProcessInfo.ThermalState`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ThermalState {
    Nominal,
    Fair,
    Serious,
    Critical,
}

/// `DispatchSource.MemoryPressureEvent`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemoryPressure {
    Normal,
    Warning,
    Critical,
}

pub trait MachineProbe: Send + Sync {
    fn total_memory(&self) -> u64;
    fn gpu_memory(&self) -> Option<u64>;
    fn on_battery(&self) -> bool;
    /// Memory the system can hand out now without swapping.
    fn available_memory(&self) -> Option<u64> {
        None
    }
    fn cpu_count(&self) -> usize {
        std::thread::available_parallelism().map_or(1, usize::from)
    }
    /// The processor's marketing name, as `machdep.cpu.brand_string` gives on the Mac.
    fn cpu_brand(&self) -> Option<String> {
        None
    }
    /// `None` where the system exposes no thermal state to unprivileged apps (Windows).
    fn thermal_state(&self) -> Option<ThermalState> {
        None
    }
}

/// The real probe. Windows: `GlobalMemoryStatusEx`, the largest dedicated memory of a DXGI
/// hardware adapter, `GetSystemPowerStatus`, the processor name from the registry; no thermal
/// state. Linux: `/proc/meminfo`, `/proc/cpuinfo`, the largest `mem_info_vram_total` under
/// `/sys/class/drm` (amdgpu; NVIDIA and integrated GPUs report none), `/sys/class/power_supply`
/// and `/sys/class/thermal` trip points.
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemMachineProbe;

#[cfg(any(windows, target_os = "linux"))]
impl MachineProbe for SystemMachineProbe {
    fn total_memory(&self) -> u64 {
        imp::memory().map_or(0, |(total, _)| total)
    }

    fn gpu_memory(&self) -> Option<u64> {
        imp::gpu_memory()
    }

    fn on_battery(&self) -> bool {
        imp::on_battery()
    }

    fn available_memory(&self) -> Option<u64> {
        imp::memory().map(|(_, available)| available)
    }

    fn cpu_brand(&self) -> Option<String> {
        imp::cpu_brand()
    }

    fn thermal_state(&self) -> Option<ThermalState> {
        imp::thermal_state()
    }
}

#[cfg(target_os = "linux")]
use linux as imp;
#[cfg(windows)]
use windows as imp;

/// Bytes free to this user on the volume holding `path`.
#[cfg(any(windows, target_os = "linux"))]
pub fn free_space(path: &Path) -> io::Result<u64> {
    imp::free_space(path)
}

/// The pressure level for `available` of `total` bytes, with Linux's PSI `some avg10` share of
/// time stalled on memory when known: critical under 5% available, warning under 10% or at 20%
/// stalled.
pub fn classify_pressure(available: u64, total: u64, stalled_percent: Option<f64>) -> MemoryPressure {
    if total == 0 {
        return MemoryPressure::Normal;
    }
    let share = available as f64 / total as f64;
    if share < 0.05 {
        MemoryPressure::Critical
    } else if share < 0.10 || stalled_percent.is_some_and(|stalled| stalled >= 20.0) {
        MemoryPressure::Warning
    } else {
        MemoryPressure::Normal
    }
}

/// Memory pressure, sampled every `interval` on a thread of its own. Sends the first level, then
/// each change; the thread ends when the receiver is dropped.
#[cfg(any(windows, target_os = "linux"))]
pub fn memory_pressure(interval: Duration) -> io::Result<Events<MemoryPressure>> {
    let (sender, receiver) = unbounded_channel();
    std::thread::Builder::new().name("perry-memory-pressure".into()).spawn(move || {
        let mut last = None;
        while !sender.is_closed() {
            if let Some(level) = imp::pressure()
                && last != Some(level)
            {
                if sender.send(level).is_err() {
                    return;
                }
                last = Some(level);
            }
            std::thread::sleep(interval);
        }
    })?;
    Ok(receiver)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pressure_follows_available_share_and_stall_time() {
        const GB: u64 = 1 << 30;
        assert_eq!(classify_pressure(8 * GB, 16 * GB, None), MemoryPressure::Normal);
        assert_eq!(classify_pressure(8 * GB, 16 * GB, Some(19.9)), MemoryPressure::Normal);
        assert_eq!(classify_pressure(8 * GB, 16 * GB, Some(20.0)), MemoryPressure::Warning);
        assert_eq!(classify_pressure(GB, 16 * GB, None), MemoryPressure::Warning);
        assert_eq!(classify_pressure(GB / 2, 16 * GB, None), MemoryPressure::Critical);
        assert_eq!(classify_pressure(0, 0, None), MemoryPressure::Normal);
    }
}
