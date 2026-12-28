use crate::command;
use crate::descriptor::{Descriptor, SUPPORTED};
use crate::error::{RazerError, Result};
use crate::feature;
use crate::packet::Packet;
use crate::types::{FanZone, PerfMode};

use log::{debug, trace, warn};
#[cfg(target_os = "linux")]
use std::fs;
use std::{thread, time};

/// Result of enumerating connected Razer devices.
///
/// Contains the list of detected USB product IDs and the laptop model number prefix.
#[derive(Debug, Clone)]
pub struct EnumerationResult {
    /// List of USB product IDs for detected Razer devices.
    pub pids: Vec<u16>,
    /// Model number prefix (e.g., "RZ09-0483T").
    pub model: String,
}

/// Represents a connected Razer laptop device.
///
/// Wraps hidapi for USB HID communication. Use [`Device::detect`] for automatic
/// detection or [`Device::new`] with a specific [`Descriptor`] for manual setup.
pub struct Device {
    device: hidapi::HidDevice,
    /// Device descriptor containing model info and supported features.
    pub info: Descriptor,
    /// USB Vendor ID of the opened HID device.
    vid: u16,
    /// OS-specific USB HID device node path.
    path: String,
    /// USB HID product string reported by the device, if available.
    product_string: Option<String>,
}

// Read the model id and clip to conform with https://mysupport.razer.com/app/answers/detail/a_id/5481
#[cfg(target_os = "windows")]
fn read_device_model() -> Result<String> {
    let hklm = winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE);
    let bios = hklm
        .open_subkey("HARDWARE\\DESCRIPTION\\System\\BIOS")
        .map_err(|e| RazerError::ModelDetectionFailed(e.to_string()))?;
    let system_sku: String = bios
        .get_value("SystemSKU")
        .map_err(|e| RazerError::ModelDetectionFailed(e.to_string()))?;
    Ok(system_sku.chars().take(10).collect())
}

#[cfg(target_os = "linux")]
fn read_device_model() -> Result<String> {
    let sku = fs::read_to_string("/sys/devices/virtual/dmi/id/product_sku")
        .map(|s| s.trim().to_string())
        .map_err(|e| {
            RazerError::ModelDetectionFailed(format!("Failed to read product SKU: {}", e))
        })?;

    debug!("Linux product SKU: {}", sku);

    if sku.starts_with("RZ") {
        Ok(sku.chars().take(10).collect())
    } else {
        Err(RazerError::InvalidModel(sku))
    }
}

#[cfg(not(any(target_os = "windows", target_os = "linux")))]
fn read_device_model() -> Result<String> {
    debug!("Unsupported platform detected");
    Err(RazerError::UnsupportedPlatform)
}

/// Result of probing an unrecognized Razer laptop.
pub struct ProbedDevice {
    /// Connected HID device with a generic fallback descriptor.
    pub device: Device,
    /// Detected laptop model number prefix (e.g., `"RZ09-XXXXX"`).
    pub model: String,
    /// Features detected at runtime via read-only EC probes.
    pub features: Vec<&'static str>,
}

impl Device {
    pub(crate) const RAZER_VID: u16 = 0x1532;

    /// Returns a reference to the device descriptor.
    pub fn info(&self) -> &Descriptor {
        &self.info
    }

    /// Returns the USB Vendor ID of the opened HID device.
    pub fn vid(&self) -> u16 {
        self.vid
    }

    /// Returns the OS-specific USB HID device path that was opened.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// Returns the USB HID product string reported by the device, if available.
    pub fn product_string(&self) -> Option<&str> {
        self.product_string.as_deref()
    }

    /// Reads the laptop model number prefix from BIOS/DMI.
    pub(crate) fn read_model() -> Result<String> {
        read_device_model()
    }

    /// Opens a specific USB HID device node directly without sending a dummy zero feature report.
    ///
    /// Used by the discovery/probing engine so read-only EC identification commands can be issued
    /// directly against each candidate interface.
    pub(crate) fn open_raw_path(
        api: &hidapi::HidApi,
        raw_path: &std::ffi::CStr,
        vid: u16,
        product_string: Option<String>,
        descriptor: Descriptor,
    ) -> Result<Device> {
        let device = api
            .open_path(raw_path)
            .map_err(|e| RazerError::DeviceOpenFailed {
                name: descriptor.name.to_string(),
                reason: e.to_string(),
            })?;
        Ok(Device {
            device,
            info: descriptor,
            vid,
            path: raw_path.to_string_lossy().into_owned(),
            product_string,
        })
    }

    /// Creates a new Device with the specified descriptor.
    ///
    /// Opens the USB HID device matching the descriptor's PID.
    pub fn new(descriptor: Descriptor) -> Result<Device> {
        let api = hidapi::HidApi::new()?;

        // there are multiple devices with the same pid, pick first that support feature report
        let mut last_error: Option<String> = None;
        for info in api.device_list().filter(|info| {
            (info.vendor_id(), info.product_id()) == (Device::RAZER_VID, descriptor.pid)
        }) {
            let path = info.path();
            trace!("Trying to open device at path: {:?}", path);
            match api.open_path(path) {
                Ok(device) => {
                    trace!("Opened device, testing feature report...");
                    // Report ID (1 byte) + Packet (90 bytes) = 91 bytes total
                    match device.send_feature_report(&[0u8; 91]) {
                        Ok(_) => {
                            debug!(
                                "Connected to {} (PID: 0x{:04X})",
                                descriptor.name, descriptor.pid
                            );
                            return Ok(Device {
                                device,
                                info: descriptor.clone(),
                                vid: Device::RAZER_VID,
                                path: path.to_string_lossy().into_owned(),
                                product_string: info.product_string().map(|s| s.to_string()),
                            });
                        }
                        Err(e) => {
                            debug!("Feature report failed on path {:?}: {}", path, e);
                            last_error = Some(e.to_string());
                        }
                    }
                }
                Err(e) => {
                    debug!("Failed to open path {:?}: {}", path, e);
                    last_error = Some(e.to_string());
                }
            }
        }
        Err(RazerError::DeviceOpenFailed {
            name: descriptor.name.to_string(),
            reason: last_error.unwrap_or_else(|| "no matching device found".to_string()),
        })
    }

    /// Sends a USB HID feature report and returns the response.
    ///
    /// Handles the low-level protocol including timing delays and response validation.
    pub fn send(&self, report: Packet) -> Result<Packet> {
        // extra byte for report id
        let mut response_buf: Vec<u8> = vec![0x00; 1 + std::mem::size_of::<Packet>()];

        // Delay before sending to ensure device is ready for new command.
        // Per openrazer protocol, USB HID polling rate requires minimum inter-command spacing.
        thread::sleep(time::Duration::from_micros(1000));
        self.device.send_feature_report(
            [0_u8; 1] // report id
                .iter()
                .copied()
                .chain(Into::<Vec<u8>>::into(&report))
                .collect::<Vec<_>>()
                .as_slice(),
        )?;

        // Delay before reading response to allow device to process command.
        // 2ms provides margin for device firmware to prepare response buffer.
        thread::sleep(time::Duration::from_micros(2000));
        let bytes_read = self.device.get_feature_report(&mut response_buf)?;
        if response_buf.len() != bytes_read {
            return Err(RazerError::InvalidDataSize {
                expected: response_buf.len(),
                actual: bytes_read,
            });
        }

        // skip report id byte
        let response = <&[u8] as TryInto<Packet>>::try_into(&response_buf[1..])?;
        response.ensure_matches_report(&report)
    }

    /// Enumerates connected Razer devices and detects the laptop model.
    ///
    /// Returns an [`EnumerationResult`] containing the list of PIDs found and
    /// the model number prefix (e.g., "RZ09-0483T").
    pub fn enumerate() -> Result<EnumerationResult> {
        let pids: Vec<_> = hidapi::HidApi::new()?
            .device_list()
            .filter(|info| info.vendor_id() == Device::RAZER_VID)
            .map(|info| info.product_id())
            .collect::<std::collections::HashSet<_>>()
            .into_iter()
            .collect();

        if pids.is_empty() {
            debug!("No Razer devices found in USB enumeration");
            return Err(RazerError::NoDevicesFound);
        }

        debug!("Found Razer devices with PIDs: {:?}", pids);

        match read_device_model() {
            Ok(model) => {
                debug!("Detected model: {}", model);
                if model.starts_with("RZ09-") {
                    Ok(EnumerationResult { pids, model })
                } else {
                    warn!("Model {} is not a Razer laptop (expected RZ09-*)", model);
                    Err(RazerError::InvalidModel(model))
                }
            }
            Err(e) => {
                warn!("Failed to detect model: {}", e);
                Err(e)
            }
        }
    }

    /// Auto-detects and connects to a supported Razer laptop.
    ///
    /// Combines [`enumerate`](Self::enumerate) with the [`SUPPORTED`] device list
    /// to find and open a compatible device.
    pub fn detect() -> Result<Device> {
        let enumeration = Device::enumerate()?;
        trace!("Looking for support for model: {}", enumeration.model);

        match SUPPORTED
            .iter()
            .find(|supported| enumeration.model.starts_with(supported.model_number_prefix))
        {
            Some(supported) => {
                debug!("Found supported device: {}", supported.name);
                Device::new(supported.clone())
            }
            None => {
                warn!(
                    "Model {} with PIDs {:0>4x?} is not supported",
                    enumeration.model, enumeration.pids
                );
                Err(RazerError::UnsupportedModel {
                    model: enumeration.model,
                    pids: enumeration.pids,
                })
            }
        }
    }

    /// Creates a fallback descriptor for an unrecognized Razer laptop PID.
    pub const fn generic_descriptor(pid: u16) -> Descriptor {
        Descriptor {
            model_number_prefix: "RZ09-UNKNOWN",
            name: "Unrecognized Razer Laptop",
            pid,
            features: &[],
            fan_rpm_range: (2000, 5000),
            perf_modes: &[
                PerfMode::Silent,
                PerfMode::Balanced,
                PerfMode::Performance,
                PerfMode::Custom,
                PerfMode::BatterySaver,
                PerfMode::BatteryBalanced,
            ],
            exit_perf_mode_ac: PerfMode::Balanced,
            exit_perf_mode_battery: PerfMode::Balanced,
            matrix_protocol: None,
            keyboard_effects: None,
        }
    }

    /// Probes which features this device supports using safe, read-only EC queries.
    pub fn probe_features(&self) -> Vec<&'static str> {
        let mut detected = Vec::new();

        if command::get_battery_charge_limit(self).is_ok() {
            detected.push(feature::BATTERYCARE);
        }
        if command::get_fan_rpm(self, FanZone::Zone1).is_ok()
            || command::get_fan_rpm_actual(self, FanZone::Zone1).is_ok()
        {
            detected.push(feature::FAN);
        }
        if command::get_fn_key_mode(self).is_ok() {
            detected.push(feature::FNKEYROW);
        }
        if command::get_keyboard_brightness(self).is_ok() {
            detected.push(feature::KBDBACKLIGHT);
        }
        if crate::probe::has_hid_lamparray_for_vid_pid(self.vid, self.info.pid) {
            detected.push(feature::KBDRGB);
        }
        if command::get_logo_mode(self).is_ok() {
            detected.push(feature::LIDLOGO);
        }
        if command::get_perf_mode(self).is_ok() {
            detected.push(feature::PERF);
        }

        detected
    }

    /// Connects to an unrecognized Razer laptop by enumerating USB HID devices,
    /// filtering out non-laptop Razer peripherals (mice, external keyboards, etc.)
    /// via read-only laptop EC commands, and falling back to full USB HID enumeration
    /// if no Razer (`VID 0x1532`) laptop EC responds.
    pub fn detect_unrecognized() -> Result<ProbedDevice> {
        let model = Device::read_model().unwrap_or_else(|_| "RZ09-UNKNOWN".to_string());
        let discovered = crate::probe::discover_laptop_device(&model, false, false)?;
        let mut device = discovered.device;
        if let Ok(limits) = command::get_fan_rpm_limits(&device) {
            device.info.fan_rpm_range = (limits.min_rpm, limits.max_rpm);
        }
        let features = device.probe_features();
        Ok(ProbedDevice {
            device,
            model,
            features,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_generic_descriptor() {
        let desc = Device::generic_descriptor(0x02ab);
        assert_eq!(desc.pid, 0x02ab);
        assert_eq!(desc.name, "Unrecognized Razer Laptop");
        assert_eq!(desc.fan_rpm_range, (2000, 5000));
        assert!(desc.features.is_empty());
    }
}
