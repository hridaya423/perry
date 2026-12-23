use std::io;
use std::path::Path;

use super::{MemoryPressure, ThermalState, classify_pressure};

pub(crate) fn parse_meminfo(text: &str) -> Option<(u64, u64)> {
    let field = |name: &str| {
        text.lines().find_map(|line| {
            let rest = line.strip_prefix(name)?.strip_prefix(':')?;
            let kilobytes: u64 = rest.trim().trim_end_matches("kB").trim().parse().ok()?;
            Some(kilobytes * 1024)
        })
    };
    Some((field("MemTotal")?, field("MemAvailable")?))
}

pub(crate) fn parse_cpu_brand(text: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let (key, value) = line.split_once(':')?;
        (key.trim() == "model name").then(|| value.trim().to_owned()).filter(|value| !value.is_empty())
    })
}

pub(crate) fn parse_psi_some_avg10(text: &str) -> Option<f64> {
    let line = text.lines().find(|line| line.starts_with("some "))?;
    line.split_whitespace().find_map(|field| field.strip_prefix("avg10=")?.parse().ok())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PowerSupply {
    pub kind: String,
    pub online: Option<bool>,
    pub status: Option<String>,
}

pub(crate) fn on_battery_from(supplies: &[PowerSupply]) -> bool {
    let external = |supply: &&PowerSupply| matches!(supply.kind.as_str(), "Mains" | "USB" | "USB_C" | "USB_PD");
    if supplies.iter().filter(external).any(|supply| supply.online == Some(true)) {
        return false;
    }
    supplies.iter().any(|supply| supply.kind == "Battery" && supply.status.as_deref() == Some("Discharging"))
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ThermalZone {
    pub millidegrees: i64,
    pub trips: Vec<(String, i64)>,
}

pub(crate) fn thermal_from(zones: &[ThermalZone]) -> Option<ThermalState> {
    zones
        .iter()
        .map(|zone| {
            let trip = |kind: &str| zone.trips.iter().filter(|(name, _)| name == kind).map(|(_, at)| *at).min();
            let temperature = zone.millidegrees;
            if trip("critical").is_some_and(|at| temperature >= at) {
                ThermalState::Critical
            } else if trip("hot").or(trip("passive")).is_some_and(|at| temperature >= at) {
                ThermalState::Serious
            } else if trip("passive").or(trip("hot")).is_some_and(|at| temperature >= at - 10_000) {
                ThermalState::Fair
            } else {
                ThermalState::Nominal
            }
        })
        .max()
}

fn read(path: impl AsRef<Path>) -> Option<String> {
    std::fs::read_to_string(path).ok().map(|text| text.trim().to_owned())
}

fn entries(directory: &str) -> Vec<std::path::PathBuf> {
    std::fs::read_dir(directory).map(|entries| entries.flatten().map(|entry| entry.path()).collect()).unwrap_or_default()
}

pub fn memory() -> Option<(u64, u64)> {
    parse_meminfo(&std::fs::read_to_string("/proc/meminfo").ok()?)
}

pub fn cpu_brand() -> Option<String> {
    parse_cpu_brand(&std::fs::read_to_string("/proc/cpuinfo").ok()?)
}

pub fn gpu_memory() -> Option<u64> {
    entries("/sys/class/drm")
        .into_iter()
        .filter_map(|card| read(card.join("device/mem_info_vram_total"))?.parse::<u64>().ok())
        .filter(|bytes| *bytes > 0)
        .max()
}

pub fn on_battery() -> bool {
    let supplies: Vec<PowerSupply> = entries("/sys/class/power_supply")
        .into_iter()
        .filter_map(|supply| {
            Some(PowerSupply {
                kind: read(supply.join("type"))?,
                online: read(supply.join("online")).map(|value| value == "1"),
                status: read(supply.join("status")),
            })
        })
        .collect();
    on_battery_from(&supplies)
}

pub fn thermal_state() -> Option<ThermalState> {
    let zones: Vec<ThermalZone> = entries("/sys/class/thermal")
        .into_iter()
        .filter(|zone| zone.file_name().is_some_and(|name| name.to_string_lossy().starts_with("thermal_zone")))
        .filter_map(|zone| {
            let millidegrees = read(zone.join("temp"))?.parse().ok()?;
            let trips = (0..32)
                .map_while(|index| {
                    let kind = read(zone.join(format!("trip_point_{index}_type")))?;
                    let at = read(zone.join(format!("trip_point_{index}_temp")))?.parse().ok()?;
                    Some((kind, at))
                })
                .collect();
            Some(ThermalZone { millidegrees, trips })
        })
        .collect();
    thermal_from(&zones)
}

pub fn free_space(path: &Path) -> io::Result<u64> {
    let stats = rustix::fs::statvfs(path)?;
    Ok(stats.f_bavail.saturating_mul(stats.f_frsize))
}

pub fn pressure() -> Option<MemoryPressure> {
    let (total, available) = memory()?;
    let stalled = std::fs::read_to_string("/proc/pressure/memory").ok().and_then(|text| parse_psi_some_avg10(&text));
    Some(classify_pressure(available, total, stalled))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meminfo_cpuinfo_and_psi_parse() {
        let meminfo = "MemTotal:       16303428 kB\nMemFree:         1000 kB\nMemAvailable:    8151714 kB\n";
        assert_eq!(parse_meminfo(meminfo), Some((16_303_428 * 1024, 8_151_714 * 1024)));
        assert_eq!(parse_meminfo("MemTotal: 10 kB\n"), None);
        let cpuinfo = "processor\t: 0\nvendor_id\t: AuthenticAMD\nmodel name\t: AMD Ryzen 7 5800X 8-Core Processor\n";
        assert_eq!(parse_cpu_brand(cpuinfo).as_deref(), Some("AMD Ryzen 7 5800X 8-Core Processor"));
        assert_eq!(parse_cpu_brand("processor\t: 0\n"), None);
        let psi = "some avg10=12.50 avg60=3.00 avg300=1.00 total=1234\nfull avg10=0.00 avg60=0.00 avg300=0.00 total=0\n";
        assert_eq!(parse_psi_some_avg10(psi), Some(12.5));
        assert_eq!(parse_psi_some_avg10(""), None);
    }

    #[test]
    fn power_supplies_decide_battery() {
        let supply = |kind: &str, online: Option<bool>, status: Option<&str>| PowerSupply {
            kind: kind.into(),
            online,
            status: status.map(Into::into),
        };
        assert!(!on_battery_from(&[]));
        assert!(on_battery_from(&[supply("Mains", Some(false), None), supply("Battery", None, Some("Discharging"))]));
        assert!(!on_battery_from(&[supply("Mains", Some(true), None), supply("Battery", None, Some("Discharging"))]));
        assert!(!on_battery_from(&[supply("Battery", None, Some("Charging"))]));
        assert!(!on_battery_from(&[supply("USB_C", Some(true), None), supply("Battery", None, Some("Discharging"))]));
        assert!(on_battery_from(&[supply("Battery", None, Some("Discharging"))]));
    }

    #[test]
    fn trip_points_decide_thermal_state() {
        let zone = |millidegrees: i64, trips: &[(&str, i64)]| ThermalZone {
            millidegrees,
            trips: trips.iter().map(|(kind, at)| ((*kind).to_owned(), *at)).collect(),
        };
        let trips = [("passive", 90_000), ("critical", 105_000)];
        assert_eq!(thermal_from(&[]), None);
        assert_eq!(thermal_from(&[zone(50_000, &trips)]), Some(ThermalState::Nominal));
        assert_eq!(thermal_from(&[zone(80_000, &trips)]), Some(ThermalState::Fair));
        assert_eq!(thermal_from(&[zone(90_000, &trips)]), Some(ThermalState::Serious));
        assert_eq!(thermal_from(&[zone(105_000, &trips)]), Some(ThermalState::Critical));
        assert_eq!(thermal_from(&[zone(40_000, &[])]), Some(ThermalState::Nominal));
        assert_eq!(thermal_from(&[zone(50_000, &trips), zone(95_000, &trips)]), Some(ThermalState::Serious));
    }
}
