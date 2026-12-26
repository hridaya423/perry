use crate::machine_probe::{MachineProbe, ThermalState};

#[derive(Debug, Default, Clone, Copy)]
pub struct FixedMachineProbe {
    pub total_memory: u64,
    pub available_memory: Option<u64>,
    pub gpu_memory: Option<u64>,
    pub on_battery: bool,
    pub cpu_brand: Option<&'static str>,
    pub thermal_state: Option<ThermalState>,
}

impl MachineProbe for FixedMachineProbe {
    fn total_memory(&self) -> u64 {
        self.total_memory
    }

    fn available_memory(&self) -> Option<u64> {
        self.available_memory
    }

    fn gpu_memory(&self) -> Option<u64> {
        self.gpu_memory
    }

    fn on_battery(&self) -> bool {
        self.on_battery
    }

    fn cpu_brand(&self) -> Option<String> {
        self.cpu_brand.map(str::to_owned)
    }

    fn thermal_state(&self) -> Option<ThermalState> {
        self.thermal_state
    }
}
