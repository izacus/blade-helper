//! Cross-platform battery health (remaining full-charge capacity) telemetry (zero USB HID traffic).
//!
//! - **Windows**: queries the ACPI battery class driver via `SetupDiGetClassDevsW` +
//!   `IOCTL_BATTERY_QUERY_TAG` + `IOCTL_BATTERY_QUERY_INFORMATION` (`BatteryInformation`).
//! - **Linux**: reads system batteries from `/sys/class/power_supply/*` (`energy_full*` in µWh
//!   or `charge_full*` in µAh with optional `voltage_min_design` in µV), skipping peripheral
//!   (`scope = Device`) batteries.

use serde::{Deserialize, Serialize};
use std::fmt;
#[cfg(any(target_os = "linux", test))]
use std::fs;
#[cfg(any(target_os = "linux", test))]
use std::path::Path;

/// Unit of the capacity values stored in [`BatteryHealth`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CapacityUnit {
    /// Milliwatt-hours (`mWh`), standard for Windows ACPI and Linux `energy_*` sysfs entries.
    MilliwattHours,
    /// Dimensionless/relative units (Windows `BATTERY_CAPACITY_RELATIVE`, or Linux `charge_*`
    /// without a design voltage to convert to mWh).
    Relative,
}

/// System battery health (remaining full-charge capacity vs. design capacity) readout.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct BatteryHealth {
    /// Current full-charged capacity (in [`Self::unit`], typically mWh).
    pub full_charged_capacity: u64,
    /// Factory design capacity (in [`Self::unit`], typically mWh).
    pub designed_capacity: u64,
    /// Unit of `full_charged_capacity` and `designed_capacity`.
    pub unit: CapacityUnit,
    /// Remaining capacity percentage (`0.0..=100.0`), clamped so over-spec batteries report `100.0`.
    pub health_percent: f64,
    /// Battery cycle count if reported by the OS/firmware (`> 0`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cycle_count: Option<u32>,
}

impl BatteryHealth {
    /// Computes [`BatteryHealth`] from full-charged and factory design capacities.
    ///
    /// Returns `None` if either capacity is `0` or the Windows unknown sentinel (`u32::MAX`).
    /// Batteries whose full-charged capacity exceeds designed capacity report `100.0%` health.
    pub fn from_capacities(
        full_charged_capacity: u64,
        designed_capacity: u64,
        unit: CapacityUnit,
        cycle_count: Option<u32>,
    ) -> Option<Self> {
        if designed_capacity == 0
            || full_charged_capacity == 0
            || designed_capacity == u32::MAX as u64
            || full_charged_capacity == u32::MAX as u64
        {
            return None;
        }
        let ratio = full_charged_capacity as f64 / designed_capacity as f64;
        let health = (ratio * 100.0).clamp(0.0, 100.0);
        Some(Self {
            full_charged_capacity,
            designed_capacity,
            unit,
            health_percent: health,
            cycle_count: cycle_count.filter(|&c| c > 0),
        })
    }

    /// Estimated battery wear percentage (`100.0 - health_percent`, clamped to `0.0..=100.0`).
    pub fn wear_percent(&self) -> f64 {
        (100.0 - self.health_percent).clamp(0.0, 100.0)
    }

    /// Full-charged capacity in watt-hours (`Wh`), if reported in milliwatt-hours.
    pub fn full_charged_wh(&self) -> Option<f64> {
        if self.unit == CapacityUnit::MilliwattHours && self.designed_capacity >= 1000 {
            Some(self.full_charged_capacity as f64 / 1000.0)
        } else {
            None
        }
    }

    /// Factory design capacity in watt-hours (`Wh`), if reported in milliwatt-hours.
    pub fn designed_wh(&self) -> Option<f64> {
        if self.unit == CapacityUnit::MilliwattHours && self.designed_capacity >= 1000 {
            Some(self.designed_capacity as f64 / 1000.0)
        } else {
            None
        }
    }
}

impl fmt::Display for BatteryHealth {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match (self.full_charged_wh(), self.designed_wh()) {
            (Some(full_wh), Some(design_wh)) => write!(
                f,
                "{:.1}% ({:.1} / {:.1} Wh)",
                self.health_percent, full_wh, design_wh
            ),
            _ => write!(f, "{:.1}%", self.health_percent),
        }
    }
}

/// Reads system battery health/wear from the host OS.
///
/// Returns `None` if no system battery is present or capacity information is unavailable.
pub fn read_battery_health() -> Option<BatteryHealth> {
    platform::read_battery_health()
}

/// Parses Linux `/sys/class/power_supply` directory entries into an aggregated [`BatteryHealth`].
#[cfg(any(target_os = "linux", test))]
pub(crate) fn read_sysfs_power_supply(base: &Path) -> Option<BatteryHealth> {
    fn read_trimmed(path: &Path) -> Option<String> {
        fs::read_to_string(path).ok().map(|s| s.trim().to_string())
    }

    fn read_u64(path: &Path) -> Option<u64> {
        read_trimmed(path)?.parse::<u64>().ok()
    }

    let entries = fs::read_dir(base).ok()?;

    let mut mwh_designed: u64 = 0;
    let mut mwh_full: u64 = 0;
    let mut rel_designed: u64 = 0;
    let mut rel_full: u64 = 0;
    let mut max_cycles: Option<u32> = None;

    for entry in entries.flatten() {
        let dir = entry.path();
        if !dir.is_dir() {
            continue;
        }
        if read_trimmed(&dir.join("type")).as_deref() != Some("Battery") {
            continue;
        }
        // Ignore peripheral batteries (e.g., wireless mouse/keyboard/headset)
        if read_trimmed(&dir.join("scope")).as_deref() == Some("Device") {
            continue;
        }

        let mut matched = false;

        // Preferred: energy_full / energy_full_design in microwatt-hours (µWh)
        if let (Some(full_uwh), Some(design_uwh)) = (
            read_u64(&dir.join("energy_full")),
            read_u64(&dir.join("energy_full_design")),
        ) {
            let full_mwh = (full_uwh + 500) / 1000;
            let design_mwh = (design_uwh + 500) / 1000;
            if full_mwh > 0 && design_mwh > 0 {
                mwh_full = mwh_full.saturating_add(full_mwh);
                mwh_designed = mwh_designed.saturating_add(design_mwh);
                matched = true;
            }
        } else if let (Some(full_uah), Some(design_uah)) = (
            read_u64(&dir.join("charge_full")),
            read_u64(&dir.join("charge_full_design")),
        ) {
            if full_uah > 0 && design_uah > 0 {
                // Convert µAh to mWh if design voltage (µV) is present
                if let Some(voltage_uv) =
                    read_u64(&dir.join("voltage_min_design")).filter(|&v| v > 0)
                {
                    let full_mwh = ((u128::from(full_uah) * u128::from(voltage_uv) + 500_000_000)
                        / 1_000_000_000) as u64;
                    let design_mwh = ((u128::from(design_uah) * u128::from(voltage_uv)
                        + 500_000_000)
                        / 1_000_000_000) as u64;
                    if full_mwh > 0 && design_mwh > 0 {
                        mwh_full = mwh_full.saturating_add(full_mwh);
                        mwh_designed = mwh_designed.saturating_add(design_mwh);
                        matched = true;
                    }
                } else {
                    rel_full = rel_full.saturating_add(full_uah);
                    rel_designed = rel_designed.saturating_add(design_uah);
                    matched = true;
                }
            }
        }

        if matched {
            if let Some(cycles) = read_u64(&dir.join("cycle_count"))
                .and_then(|c| u32::try_from(c).ok())
                .filter(|&c| c > 0)
            {
                max_cycles = Some(max_cycles.map_or(cycles, |prev| prev.max(cycles)));
            }
        }
    }

    if mwh_designed > 0 && mwh_full > 0 {
        BatteryHealth::from_capacities(
            mwh_full,
            mwh_designed,
            CapacityUnit::MilliwattHours,
            max_cycles,
        )
    } else if rel_designed > 0 && rel_full > 0 {
        BatteryHealth::from_capacities(rel_full, rel_designed, CapacityUnit::Relative, max_cycles)
    } else {
        None
    }
}

#[cfg(windows)]
mod platform {
    use super::{BatteryHealth, CapacityUnit};
    use std::mem::{size_of, zeroed};
    use std::ptr;
    use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
        SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInterfaces, SetupDiGetClassDevsW,
        SetupDiGetDeviceInterfaceDetailW, DIGCF_DEVICEINTERFACE, DIGCF_PRESENT,
        SP_DEVICE_INTERFACE_DATA, SP_DEVICE_INTERFACE_DETAIL_DATA_W,
    };
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{
        CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_GENERIC_READ, FILE_SHARE_READ, FILE_SHARE_WRITE,
        OPEN_EXISTING,
    };
    use windows_sys::Win32::System::Power::{
        BatteryInformation, BATTERY_CAPACITY_RELATIVE, BATTERY_INFORMATION,
        BATTERY_QUERY_INFORMATION, BATTERY_SYSTEM_BATTERY, GUID_DEVICE_BATTERY,
        IOCTL_BATTERY_QUERY_INFORMATION, IOCTL_BATTERY_QUERY_TAG,
    };
    use windows_sys::Win32::System::IO::DeviceIoControl;

    pub fn read_battery_health() -> Option<BatteryHealth> {
        unsafe {
            let hdev = SetupDiGetClassDevsW(
                &GUID_DEVICE_BATTERY,
                ptr::null(),
                ptr::null_mut(),
                DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
            );
            if hdev == 0 || hdev == INVALID_HANDLE_VALUE as isize {
                return None;
            }

            let mut total_designed: u64 = 0;
            let mut total_full: u64 = 0;
            let mut any_relative = false;
            let mut max_cycles: Option<u32> = None;
            let mut index: u32 = 0;

            loop {
                let mut iface_data: SP_DEVICE_INTERFACE_DATA = zeroed();
                iface_data.cbSize = size_of::<SP_DEVICE_INTERFACE_DATA>() as u32;
                if SetupDiEnumDeviceInterfaces(
                    hdev,
                    ptr::null(),
                    &GUID_DEVICE_BATTERY,
                    index,
                    &mut iface_data,
                ) == 0
                {
                    break;
                }
                index += 1;

                let mut required_size: u32 = 0;
                let _ = SetupDiGetDeviceInterfaceDetailW(
                    hdev,
                    &iface_data,
                    ptr::null_mut(),
                    0,
                    &mut required_size,
                    ptr::null_mut(),
                );
                let min_size = size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
                if required_size < min_size || required_size > 64 * 1024 {
                    continue;
                }

                // Allocate u64-aligned storage for SP_DEVICE_INTERFACE_DETAIL_DATA_W
                let mut buf = vec![0u64; (required_size as usize).div_ceil(size_of::<u64>())];
                let detail = buf.as_mut_ptr().cast::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>();
                (*detail).cbSize = min_size;

                if SetupDiGetDeviceInterfaceDetailW(
                    hdev,
                    &iface_data,
                    detail,
                    required_size,
                    ptr::null_mut(),
                    ptr::null_mut(),
                ) == 0
                {
                    continue;
                }

                let device_path: *const u16 = ptr::addr_of!((*detail).DevicePath).cast();
                let handle = CreateFileW(
                    device_path,
                    FILE_GENERIC_READ,
                    FILE_SHARE_READ | FILE_SHARE_WRITE,
                    ptr::null(),
                    OPEN_EXISTING,
                    FILE_ATTRIBUTE_NORMAL,
                    ptr::null_mut(),
                );
                if handle.is_null() || handle == INVALID_HANDLE_VALUE {
                    continue;
                }

                let wait: u32 = 0;
                let mut battery_tag: u32 = 0;
                let mut bytes_returned: u32 = 0;
                let tag_ok = DeviceIoControl(
                    handle,
                    IOCTL_BATTERY_QUERY_TAG,
                    (&wait as *const u32).cast(),
                    size_of::<u32>() as u32,
                    (&mut battery_tag as *mut u32).cast(),
                    size_of::<u32>() as u32,
                    &mut bytes_returned,
                    ptr::null_mut(),
                );

                if tag_ok != 0 && battery_tag != 0 {
                    let bqi = BATTERY_QUERY_INFORMATION {
                        BatteryTag: battery_tag,
                        InformationLevel: BatteryInformation,
                        AtRate: 0,
                    };
                    let mut info: BATTERY_INFORMATION = zeroed();
                    let info_ok = DeviceIoControl(
                        handle,
                        IOCTL_BATTERY_QUERY_INFORMATION,
                        (&bqi as *const BATTERY_QUERY_INFORMATION).cast(),
                        size_of::<BATTERY_QUERY_INFORMATION>() as u32,
                        (&mut info as *mut BATTERY_INFORMATION).cast(),
                        size_of::<BATTERY_INFORMATION>() as u32,
                        &mut bytes_returned,
                        ptr::null_mut(),
                    );
                    if info_ok != 0
                        && (info.Capabilities & BATTERY_SYSTEM_BATTERY) != 0
                        && info.DesignedCapacity > 0
                        && info.DesignedCapacity != u32::MAX
                        && info.FullChargedCapacity > 0
                        && info.FullChargedCapacity != u32::MAX
                    {
                        total_designed =
                            total_designed.saturating_add(info.DesignedCapacity as u64);
                        total_full = total_full.saturating_add(info.FullChargedCapacity as u64);
                        if (info.Capabilities & BATTERY_CAPACITY_RELATIVE) != 0 {
                            any_relative = true;
                        }
                        if info.CycleCount > 0 {
                            max_cycles = Some(
                                max_cycles
                                    .map_or(info.CycleCount, |prev| prev.max(info.CycleCount)),
                            );
                        }
                    }
                }

                CloseHandle(handle);
            }

            SetupDiDestroyDeviceInfoList(hdev);

            let unit = if any_relative {
                CapacityUnit::Relative
            } else {
                CapacityUnit::MilliwattHours
            };
            BatteryHealth::from_capacities(total_full, total_designed, unit, max_cycles)
        }
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use super::{read_sysfs_power_supply, BatteryHealth};
    use std::path::Path;

    pub fn read_battery_health() -> Option<BatteryHealth> {
        read_sysfs_power_supply(Path::new("/sys/class/power_supply"))
    }
}

#[cfg(not(any(windows, target_os = "linux")))]
mod platform {
    use super::BatteryHealth;

    pub fn read_battery_health() -> Option<BatteryHealth> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_temp_dir(name: &str) -> std::path::PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "librazer_battery_test_{}_{}_{}",
            name,
            std::process::id(),
            nanos
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn test_battery_health_from_capacities() {
        assert_eq!(
            BatteryHealth::from_capacities(0, 72000, CapacityUnit::MilliwattHours, None),
            None
        );
        assert_eq!(
            BatteryHealth::from_capacities(72000, 0, CapacityUnit::MilliwattHours, None),
            None
        );
        assert_eq!(
            BatteryHealth::from_capacities(
                u32::MAX as u64,
                72000,
                CapacityUnit::MilliwattHours,
                None
            ),
            None
        );

        // Over-spec new battery clamps cleanly to 100.0% health (0.0% wear)
        let fresh =
            BatteryHealth::from_capacities(72400, 72000, CapacityUnit::MilliwattHours, Some(0))
                .unwrap();
        assert_eq!(fresh.health_percent, 100.0);
        assert_eq!(fresh.wear_percent(), 0.0);
        assert_eq!(fresh.cycle_count, None);
        assert_eq!(fresh.to_string(), "100.0% (72.4 / 72.0 Wh)");

        // Typical worn battery
        let worn =
            BatteryHealth::from_capacities(68976, 72000, CapacityUnit::MilliwattHours, Some(42))
                .unwrap();
        assert!((worn.health_percent - 95.8).abs() < 1e-6);
        assert!((worn.wear_percent() - 4.2).abs() < 1e-6);
        assert_eq!(worn.cycle_count, Some(42));
        assert_eq!(worn.to_string(), "95.8% (69.0 / 72.0 Wh)");

        // Relative capacity units omit Wh breakdown
        let rel = BatteryHealth::from_capacities(92, 100, CapacityUnit::Relative, None).unwrap();
        assert!((rel.health_percent - 92.0).abs() < 1e-6);
        assert!((rel.wear_percent() - 8.0).abs() < 1e-6);
        assert_eq!(rel.full_charged_wh(), None);
        assert_eq!(rel.to_string(), "92.0%");
    }

    #[test]
    fn test_read_sysfs_energy_and_filters_peripherals() {
        let root = unique_temp_dir("energy");

        // AC adapter (ignored)
        let ac = root.join("ADP1");
        fs::create_dir_all(&ac).unwrap();
        fs::write(ac.join("type"), "Mains\n").unwrap();

        // Wireless mouse battery (scope=Device -> ignored)
        let mouse = root.join("hidpp_battery_0");
        fs::create_dir_all(&mouse).unwrap();
        fs::write(mouse.join("type"), "Battery\n").unwrap();
        fs::write(mouse.join("scope"), "Device\n").unwrap();
        fs::write(mouse.join("energy_full"), "500000\n").unwrap();
        fs::write(mouse.join("energy_full_design"), "1000000\n").unwrap();

        // System laptop battery (in µWh)
        let bat0 = root.join("BAT0");
        fs::create_dir_all(&bat0).unwrap();
        fs::write(bat0.join("type"), "Battery\n").unwrap();
        fs::write(bat0.join("scope"), "System\n").unwrap();
        fs::write(bat0.join("energy_full"), "68976000\n").unwrap();
        fs::write(bat0.join("energy_full_design"), "72000000\n").unwrap();
        fs::write(bat0.join("cycle_count"), "37\n").unwrap();

        let health = read_sysfs_power_supply(&root).expect("should read BAT0");
        assert_eq!(health.unit, CapacityUnit::MilliwattHours);
        assert_eq!(health.full_charged_capacity, 68976);
        assert_eq!(health.designed_capacity, 72000);
        assert_eq!(health.cycle_count, Some(37));
        assert_eq!(health.to_string(), "95.8% (69.0 / 72.0 Wh)");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_read_sysfs_charge_with_and_without_voltage() {
        let root_v = unique_temp_dir("charge_volt");
        let bat = root_v.join("BAT0");
        fs::create_dir_all(&bat).unwrap();
        fs::write(bat.join("type"), "Battery\n").unwrap();
        fs::write(bat.join("charge_full"), "4480000\n").unwrap();
        fs::write(bat.join("charge_full_design"), "4676000\n").unwrap();
        fs::write(bat.join("voltage_min_design"), "15400000\n").unwrap();

        let health = read_sysfs_power_supply(&root_v).expect("should convert µAh*µV to mWh");
        assert_eq!(health.unit, CapacityUnit::MilliwattHours);
        assert_eq!(health.full_charged_capacity, 68992);
        assert_eq!(health.designed_capacity, 72010);
        let _ = fs::remove_dir_all(&root_v);

        let root_rel = unique_temp_dir("charge_rel");
        let bat2 = root_rel.join("BAT0");
        fs::create_dir_all(&bat2).unwrap();
        fs::write(bat2.join("type"), "Battery\n").unwrap();
        fs::write(bat2.join("charge_full"), "4500000\n").unwrap();
        fs::write(bat2.join("charge_full_design"), "5000000\n").unwrap();

        let rel = read_sysfs_power_supply(&root_rel).expect("should fall back to Relative");
        assert_eq!(rel.unit, CapacityUnit::Relative);
        assert!((rel.health_percent - 90.0).abs() < 1e-6);
        assert_eq!(rel.to_string(), "90.0%");
        let _ = fs::remove_dir_all(&root_rel);
    }
}
