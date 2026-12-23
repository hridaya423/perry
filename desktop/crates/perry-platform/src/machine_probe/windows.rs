use std::io;
use std::path::Path;

use ::windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIFactory1};
use ::windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use ::windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use ::windows::Win32::System::Registry::HKEY_LOCAL_MACHINE;
use ::windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use ::windows::core::HSTRING;

use super::{MemoryPressure, ThermalState, classify_pressure};
use crate::permissions::windows::registry_string;

pub(crate) fn largest_dedicated(adapters: &[(usize, u32)]) -> Option<u64> {
    adapters
        .iter()
        .filter(|(_, flags)| flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 == 0)
        .map(|(memory, _)| *memory as u64)
        .filter(|memory| *memory > 0)
        .max()
}

pub fn memory() -> Option<(u64, u64)> {
    let mut status = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    // SAFETY: `status` is a MEMORYSTATUSEX with its length set, as the call requires.
    unsafe { GlobalMemoryStatusEx(&mut status) }.ok()?;
    Some((status.ullTotalPhys, status.ullAvailPhys))
}

pub fn gpu_memory() -> Option<u64> {
    // SAFETY: COM factory and adapter interfaces are reference counted by the bindings; descriptors are written to
    // locals.
    let adapters: Vec<(usize, u32)> = unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1().ok()?;
        (0..)
            .map_while(|index| factory.EnumAdapters1(index).ok())
            .filter_map(|adapter| adapter.GetDesc1().ok())
            .map(|description| (description.DedicatedVideoMemory, description.Flags))
            .collect()
    };
    largest_dedicated(&adapters)
}

pub fn on_battery() -> bool {
    let mut status = SYSTEM_POWER_STATUS::default();
    // SAFETY: writes the power status to a local.
    unsafe { GetSystemPowerStatus(&mut status) }.is_ok() && status.ACLineStatus == 0
}

pub fn cpu_brand() -> Option<String> {
    registry_string(HKEY_LOCAL_MACHINE, r"HARDWARE\DESCRIPTION\System\CentralProcessor\0", "ProcessorNameString")
        .map(|name| name.trim().to_owned())
        .filter(|name| !name.is_empty())
}

pub fn thermal_state() -> Option<ThermalState> {
    None
}

pub fn free_space(path: &Path) -> io::Result<u64> {
    let mut available = 0u64;
    // SAFETY: the path is NUL-terminated and `available` is a writable local.
    unsafe { GetDiskFreeSpaceExW(&HSTRING::from(path.as_os_str()), Some(&mut available), None, None) }
        .map_err(|error| io::Error::from_raw_os_error(error.code().0 & 0xFFFF))?;
    Ok(available)
}

pub fn pressure() -> Option<MemoryPressure> {
    let (total, available) = memory()?;
    Some(classify_pressure(available, total, None))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn software_adapters_and_shared_memory_gpus_are_ignored() {
        let software = DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32;
        assert_eq!(largest_dedicated(&[]), None);
        assert_eq!(largest_dedicated(&[(0, 0)]), None);
        assert_eq!(largest_dedicated(&[(8 << 30, software)]), None);
        assert_eq!(largest_dedicated(&[(128 << 20, 0), (12 << 30, 0), (16 << 30, software)]), Some(12 << 30));
    }
}
