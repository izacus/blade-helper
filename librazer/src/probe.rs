use crate::command;
use crate::descriptor::SUPPORTED;
use crate::device::Device;
use crate::error::{RazerError, Result};
use crate::feature;
use crate::types::{FanZone, KeyboardEffectKind, MatrixProtocol, PerfMode};

use log::debug;
use serde::Serialize;
#[cfg(target_os = "linux")]
use std::fs;

#[cfg(target_os = "windows")]
fn read_device_name() -> Option<String> {
    let hklm = winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE);
    let bios = hklm
        .open_subkey("HARDWARE\\DESCRIPTION\\System\\BIOS")
        .ok()?;
    let name: String = bios.get_value("SystemProductName").ok()?;
    let trimmed = name.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

#[cfg(target_os = "linux")]
fn read_device_name() -> Option<String> {
    let name = fs::read_to_string("/sys/devices/virtual/dmi/id/product_name").ok()?;
    let trimmed = name.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

#[cfg(not(any(target_os = "windows", target_os = "linux")))]
fn read_device_name() -> Option<String> {
    None
}

/// Summary of a single USB HID interface exposed by the detected Razer PID.
#[derive(Debug, Clone, Serialize)]
pub struct HidInterfaceInfo {
    pub interface_number: i32,
    pub usage_page: u16,
    pub usage: u16,
}

/// Lists all USB HID interfaces exposed for `pid`.
fn list_hid_interfaces(pid: u16) -> Vec<HidInterfaceInfo> {
    let mut interfaces: Vec<HidInterfaceInfo> = hidapi::HidApi::new()
        .map(|api| {
            api.device_list()
                .filter(|info| info.vendor_id() == Device::RAZER_VID && info.product_id() == pid)
                .map(|info| HidInterfaceInfo {
                    interface_number: info.interface_number(),
                    usage_page: info.usage_page(),
                    usage: info.usage(),
                })
                .collect()
        })
        .unwrap_or_default();
    interfaces.sort_by_key(|i| (i.interface_number, i.usage_page, i.usage));
    interfaces
}

/// Checks whether a HID LampArray interface (Usage Page 0x0059) exists for this PID.
fn has_hid_lamparray(interfaces: &[HidInterfaceInfo]) -> bool {
    interfaces.iter().any(|info| info.usage_page == 0x0059)
}

/// Returns `true` if a HID LampArray interface (Usage Page `0x0059`) is exposed for `pid`.
pub fn has_hid_lamparray_for_pid(pid: u16) -> bool {
    has_hid_lamparray(&list_hid_interfaces(pid))
}

/// Pure helper that appends runtime-detected `fn-key-row` / `kbd-rgb` features to a base
/// descriptor feature list without duplicates.
pub fn merge_extra_features(
    base: &[&'static str],
    has_fn_key_row: bool,
    has_kbd_rgb: bool,
) -> Vec<&'static str> {
    let mut out = base.to_vec();
    if has_fn_key_row && !out.contains(&feature::FNKEYROW) {
        out.push(feature::FNKEYROW);
    }
    if has_kbd_rgb && !out.contains(&feature::KBDRGB) {
        out.push(feature::KBDRGB);
    }
    out
}

/// Performs a one-time read-only check for `fn-key-row` (`0x0286`) and `kbd-rgb` (HID LampArray
/// `UP:0x0059`) if they are not already listed in `device.info.features`.
pub fn augment_descriptor_features(device: &Device) -> Vec<&'static str> {
    let probe_fn = !device.info.features.contains(&feature::FNKEYROW)
        && command::get_fn_key_mode(device).is_ok();
    let probe_rgb = !device.info.features.contains(&feature::KBDRGB)
        && has_hid_lamparray_for_pid(device.info.pid);
    merge_extra_features(device.info.features, probe_fn, probe_rgb)
}

/// Extracts the 9-character base SKU prefix (`RZ09-XXXX`) when a longer SKU with
/// region/color suffix (e.g. `RZ09-05306`) is reported by BIOS/DMI.
fn suggested_model_prefix(model: &str) -> &str {
    if model.starts_with("RZ09-") && model.len() > 9 && model.is_char_boundary(9) {
        &model[..9]
    } else {
        model
    }
}

/// Result of probing a single capability on a Razer laptop.
#[derive(Debug, Clone, Serialize)]
pub struct FeatureProbe {
    pub feature: &'static str,
    pub supported: bool,
    pub detail: String,
}

/// Complete report from probing a connected Razer laptop for codebase support.
#[derive(Debug, Clone, Serialize)]
pub struct ProbeReport {
    pub device_name: String,
    pub model: String,
    pub vid: u16,
    pub pid: u16,
    pub usb_path: String,
    pub firmware: Option<String>,
    pub fan_rpm_range: (u16, u16),
    pub fan_rpm_range_probed: bool,
    pub power_source: Option<String>,
    pub device_mode: Option<String>,
    pub hid_interfaces: Vec<HidInterfaceInfo>,
    pub perf_modes: Vec<PerfMode>,
    pub exit_perf_mode_ac: PerfMode,
    pub exit_perf_mode_battery: PerfMode,
    pub matrix_protocol: Option<MatrixProtocol>,
    pub keyboard_effects: Vec<KeyboardEffectKind>,
    pub features: Vec<&'static str>,
    pub probes: Vec<FeatureProbe>,
    pub already_supported: bool,
}

impl ProbeReport {
    /// Formats a copy-paste-ready `Descriptor` entry for `librazer/src/descriptor.rs`.
    pub fn descriptor_snippet(&self) -> String {
        let mut features_lines = String::new();
        for f in &self.features {
            if let Some(const_path) = feature::const_name(f) {
                features_lines.push_str(&format!("        {},\n", const_path));
            }
        }
        let mut modes_lines = String::new();
        for m in &self.perf_modes {
            modes_lines.push_str(&format!("        PerfMode::{:?},\n", m));
        }
        let protocol_snippet = match self.matrix_protocol {
            Some(proto) => format!("Some(MatrixProtocol::{:?})", proto),
            None => "None".to_string(),
        };
        let effects_snippet = if self.keyboard_effects.is_empty() {
            "None".to_string()
        } else {
            let items: Vec<String> = self
                .keyboard_effects
                .iter()
                .map(|k| format!("KeyboardEffectKind::{:?}", k))
                .collect();
            format!("Some(&[{}])", items.join(", "))
        };
        format!(
            "Descriptor {{\n    model_number_prefix: \"{}\",\n    name: \"{}\",\n    pid: 0x{:04x},\n    features: &[\n{}    ],\n    fan_rpm_range: ({}, {}),\n    perf_modes: &[\n{}    ],\n    exit_perf_mode_ac: PerfMode::{:?},\n    exit_perf_mode_battery: PerfMode::{:?},\n    matrix_protocol: {},\n    keyboard_effects: {},\n}},",
            suggested_model_prefix(&self.model),
            self.device_name.replace('"', "\\\""),
            self.pid,
            features_lines,
            self.fan_rpm_range.0,
            self.fan_rpm_range.1,
            modes_lines,
            self.exit_perf_mode_ac,
            self.exit_perf_mode_battery,
            protocol_snippet,
            effects_snippet,
        )
    }
}

fn infer_perf_modes(
    matched: Option<&crate::descriptor::Descriptor>,
    current_perf: Option<PerfMode>,
    is_modern_ec: bool,
) -> (Vec<PerfMode>, PerfMode, PerfMode) {
    if let Some(d) = matched {
        return (
            d.perf_modes.to_vec(),
            d.exit_perf_mode_ac,
            d.exit_perf_mode_battery,
        );
    }
    let (mut modes, exit_ac, exit_bat) = if is_modern_ec {
        (
            vec![
                PerfMode::Silent,
                PerfMode::Balanced,
                PerfMode::Performance,
                PerfMode::Custom,
                PerfMode::BatterySaver,
                PerfMode::BatteryBalanced,
            ],
            PerfMode::Performance,
            PerfMode::BatteryBalanced,
        )
    } else {
        (
            vec![
                PerfMode::Silent,
                PerfMode::Balanced,
                PerfMode::Custom,
                PerfMode::BatterySaver,
            ],
            PerfMode::Balanced,
            PerfMode::Balanced,
        )
    };
    if let Some(active) = current_perf {
        if !modes.contains(&active) {
            modes.push(active);
        }
    }
    (modes, exit_ac, exit_bat)
}

/// Probes any connected Razer laptop (recognized or unrecognized) and builds a detailed
/// [`ProbeReport`] suitable for adding new device support to `librazer/src/descriptor.rs`.
pub fn probe_device() -> Result<ProbeReport> {
    let pids = Device::enumerate_pids()?;
    let model = Device::read_model().unwrap_or_else(|_| "RZ09-UNKNOWN".to_string());
    let mut last_err = None;

    for pid in &pids {
        let desc = Device::generic_descriptor(*pid);
        match Device::new(desc) {
            Ok(device) => {
                let device_name = read_device_name()
                    .or_else(|| device.product_string().map(|s| s.to_string()))
                    .unwrap_or_else(|| "Razer Blade".to_string());

                let firmware = command::get_firmware_version(&device)
                    .ok()
                    .map(|v| v.to_string());

                let (fan_rpm_range, fan_rpm_range_probed) =
                    match command::get_fan_rpm_limits(&device) {
                        Ok(limits) => ((limits.min_rpm, limits.max_rpm), true),
                        Err(_) => (device.info.fan_rpm_range, false),
                    };

                let power_source = command::get_charger_info(&device)
                    .ok()
                    .map(|c| c.to_string());

                let device_mode = command::get_lights_always_on(&device)
                    .ok()
                    .map(|m| match m {
                        crate::types::LightsAlwaysOn::Disable => "Normal (0x00)".to_string(),
                        crate::types::LightsAlwaysOn::Enable => "Driver/Synapse (0x03)".to_string(),
                    });

                let hid_interfaces = list_hid_interfaces(*pid);

                let mut probes = Vec::new();
                let mut features = Vec::new();

                // battery-care
                match command::get_battery_charge_limit(&device) {
                    Ok(bcl) => {
                        features.push(feature::BATTERYCARE);
                        let otc = command::get_one_time_charge(&device)
                            .map(|m| format!(", one-time charge: {:?}", m))
                            .unwrap_or_default();
                        probes.push(FeatureProbe {
                            feature: feature::BATTERYCARE,
                            supported: true,
                            detail: format!(
                                "{} (limit: {}%){}",
                                if bcl.enabled { "Enable" } else { "Disable" },
                                bcl.limit,
                                otc
                            ),
                        });
                    }
                    Err(e) => probes.push(FeatureProbe {
                        feature: feature::BATTERYCARE,
                        supported: false,
                        detail: e.to_string(),
                    }),
                }

                // fan
                let actual_z1 = command::get_fan_rpm_actual(&device, FanZone::Zone1).ok();
                let actual_z2 = command::get_fan_rpm_actual(&device, FanZone::Zone2).ok();
                let target_z1 = command::get_fan_rpm(&device, FanZone::Zone1).ok();
                if actual_z1.is_some() || target_z1.is_some() {
                    features.push(feature::FAN);
                    let rpm_info = match (actual_z1, actual_z2) {
                        (Some(z1), Some(z2)) => format!("live: {} / {} RPM", z1, z2),
                        (Some(z1), None) => format!("live: {} RPM (single-fan)", z1),
                        _ => format!("target: {} RPM", target_z1.unwrap_or(0)),
                    };
                    let range_note = if fan_rpm_range_probed {
                        format!(", EC limits: {}-{} RPM", fan_rpm_range.0, fan_rpm_range.1)
                    } else {
                        String::new()
                    };
                    let max_fan_note = command::get_max_fan_speed_mode(&device)
                        .map(|m| format!(", max-fan: {:?}", m))
                        .unwrap_or_default();
                    probes.push(FeatureProbe {
                        feature: feature::FAN,
                        supported: true,
                        detail: format!("{}{}{}", rpm_info, range_note, max_fan_note),
                    });
                } else {
                    probes.push(FeatureProbe {
                        feature: feature::FAN,
                        supported: false,
                        detail: "0x0d81 and 0x0d88 unsupported".to_string(),
                    });
                }

                // fn-key-row
                match command::get_fn_key_mode(&device) {
                    Ok(mode) => {
                        features.push(feature::FNKEYROW);
                        probes.push(FeatureProbe {
                            feature: feature::FNKEYROW,
                            supported: true,
                            detail: format!("{:?}", mode),
                        });
                    }
                    Err(e) => probes.push(FeatureProbe {
                        feature: feature::FNKEYROW,
                        supported: false,
                        detail: e.to_string(),
                    }),
                }

                // kbd-backlight
                match command::get_keyboard_brightness(&device) {
                    Ok(b) => {
                        features.push(feature::KBDBACKLIGHT);
                        probes.push(FeatureProbe {
                            feature: feature::KBDBACKLIGHT,
                            supported: true,
                            detail: format!("brightness: {}", b),
                        });
                    }
                    Err(e) => probes.push(FeatureProbe {
                        feature: feature::KBDBACKLIGHT,
                        supported: false,
                        detail: e.to_string(),
                    }),
                }

                // kbd-rgb (via native HID LampArray UP:0059 presence + flicker-free effect probe)
                let (matrix_protocol, keyboard_effects) = if has_hid_lamparray(&hid_interfaces) {
                    features.push(feature::KBDRGB);
                    if let Some((proto, effects)) = command::probe_keyboard_effects(&device, None) {
                        let names: Vec<&str> = effects.iter().map(|k| k.display_name()).collect();
                        probes.push(FeatureProbe {
                            feature: feature::KBDRGB,
                            supported: true,
                            detail: format!(
                                "HID LampArray (UP:0059), {:?} protocol: {}",
                                proto,
                                names.join(", ")
                            ),
                        });
                        (Some(proto), effects)
                    } else {
                        probes.push(FeatureProbe {
                            feature: feature::KBDRGB,
                            supported: true,
                            detail: "HID LampArray interface (UP:0059) detected".to_string(),
                        });
                        (None, Vec::new())
                    }
                } else {
                    probes.push(FeatureProbe {
                        feature: feature::KBDRGB,
                        supported: false,
                        detail: "no HID LampArray interface (0x030b/0x030a is write-only)"
                            .to_string(),
                    });
                    (None, Vec::new())
                };

                // lid-logo
                match command::get_logo_mode(&device) {
                    Ok(mode) => {
                        features.push(feature::LIDLOGO);
                        probes.push(FeatureProbe {
                            feature: feature::LIDLOGO,
                            supported: true,
                            detail: format!("{:?}", mode),
                        });
                    }
                    Err(e) => probes.push(FeatureProbe {
                        feature: feature::LIDLOGO,
                        supported: false,
                        detail: e.to_string(),
                    }),
                }

                // perf (+ cpu/gpu boost readback)
                let current_perf = match command::get_perf_mode(&device) {
                    Ok((perf, fan)) => {
                        features.push(feature::PERF);
                        let cpu_note = command::get_cpu_boost(&device)
                            .map(|b| format!(", CPU: {:?}", b))
                            .unwrap_or_default();
                        let gpu_note = command::get_gpu_boost(&device)
                            .map(|b| format!(", GPU: {:?}", b))
                            .unwrap_or_default();
                        probes.push(FeatureProbe {
                            feature: feature::PERF,
                            supported: true,
                            detail: format!("{:?} (Fan: {:?}{}{})", perf, fan, cpu_note, gpu_note),
                        });
                        Some(perf)
                    }
                    Err(e) => {
                        probes.push(FeatureProbe {
                            feature: feature::PERF,
                            supported: false,
                            detail: e.to_string(),
                        });
                        None
                    }
                };

                // device-mode (0x0084 / lights-always-on)
                probes.push(FeatureProbe {
                    feature: "device-mode",
                    supported: device_mode.is_some(),
                    detail: device_mode
                        .clone()
                        .unwrap_or_else(|| "0x0084 unsupported".to_string()),
                });

                let matched_desc = SUPPORTED
                    .iter()
                    .find(|d| d.pid == *pid || model.starts_with(d.model_number_prefix));
                let already_supported = matched_desc.is_some();
                let is_modern_ec = fan_rpm_range_probed
                    || features.contains(&feature::FNKEYROW)
                    || features.contains(&feature::KBDRGB);
                let (perf_modes, exit_perf_mode_ac, exit_perf_mode_battery) =
                    infer_perf_modes(matched_desc, current_perf, is_modern_ec);

                return Ok(ProbeReport {
                    device_name,
                    model,
                    vid: Device::RAZER_VID,
                    pid: *pid,
                    usb_path: device.path().to_string(),
                    firmware,
                    fan_rpm_range,
                    fan_rpm_range_probed,
                    power_source,
                    device_mode,
                    hid_interfaces,
                    perf_modes,
                    exit_perf_mode_ac,
                    exit_perf_mode_battery,
                    matrix_protocol,
                    keyboard_effects,
                    features,
                    probes,
                    already_supported,
                });
            }
            Err(e) => {
                debug!("Failed to open PID 0x{:04X}: {}", pid, e);
                last_err = Some(e);
            }
        }
    }

    Err(last_err.unwrap_or(RazerError::UnsupportedModel { model, pids }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_probe_report_descriptor_snippet() {
        let report = ProbeReport {
            device_name: "Razer Blade 16\" (2025)".to_string(),
            model: "RZ09-0540".to_string(),
            vid: 0x1532,
            pid: 0x02c9,
            usb_path: "/dev/hidraw0".to_string(),
            firmware: Some("1.2.0.0".to_string()),
            fan_rpm_range: (2300, 5700),
            fan_rpm_range_probed: true,
            power_source: Some("USB-C".to_string()),
            device_mode: Some("Normal (0x00)".to_string()),
            hid_interfaces: vec![HidInterfaceInfo {
                interface_number: 2,
                usage_page: 0xff00,
                usage: 0x0001,
            }],
            perf_modes: vec![
                PerfMode::Silent,
                PerfMode::Balanced,
                PerfMode::Performance,
                PerfMode::Custom,
                PerfMode::BatterySaver,
                PerfMode::BatteryBalanced,
            ],
            exit_perf_mode_ac: PerfMode::Performance,
            exit_perf_mode_battery: PerfMode::BatteryBalanced,
            matrix_protocol: Some(MatrixProtocol::Standard),
            keyboard_effects: vec![KeyboardEffectKind::Static, KeyboardEffectKind::Breathing],
            features: vec![feature::BATTERYCARE, feature::FAN, feature::PERF],
            probes: vec![],
            already_supported: false,
        };
        let snippet = report.descriptor_snippet();
        assert!(snippet.contains("model_number_prefix: \"RZ09-0540\""));
        assert!(snippet.contains("name: \"Razer Blade 16\\\" (2025)\""));
        assert!(snippet.contains("pid: 0x02c9"));
        assert!(snippet.contains("feature::BATTERYCARE,"));
        assert!(snippet.contains("feature::FAN,"));
        assert!(snippet.contains("feature::PERF,"));
        assert!(snippet.contains("fan_rpm_range: (2300, 5700)"));
        assert!(snippet.contains("PerfMode::BatterySaver,"));
        assert!(snippet.contains("PerfMode::BatteryBalanced,"));
        assert!(snippet.contains("exit_perf_mode_ac: PerfMode::Performance,"));
        assert!(snippet.contains("exit_perf_mode_battery: PerfMode::BatteryBalanced,"));
        assert!(snippet.contains("matrix_protocol: Some(MatrixProtocol::Standard),"));
        assert!(snippet.contains(
            "keyboard_effects: Some(&[KeyboardEffectKind::Static, KeyboardEffectKind::Breathing]),"
        ));

        assert_eq!(suggested_model_prefix("RZ09-05306"), "RZ09-0530");
        assert_eq!(suggested_model_prefix("RZ09-0482"), "RZ09-0482");

        let merged = merge_extra_features(&[feature::PERF, feature::FAN], true, true);
        assert_eq!(
            merged,
            vec![
                feature::PERF,
                feature::FAN,
                feature::FNKEYROW,
                feature::KBDRGB
            ]
        );
        // Must not duplicate already-listed features
        let no_dup = merge_extra_features(
            &[feature::PERF, feature::FNKEYROW, feature::KBDRGB],
            true,
            true,
        );
        assert_eq!(
            no_dup,
            vec![feature::PERF, feature::FNKEYROW, feature::KBDRGB]
        );
    }
}
