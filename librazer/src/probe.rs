use crate::command;
use crate::descriptor::SUPPORTED;
use crate::device::Device;
use crate::error::{RazerError, Result};
use crate::feature;
use crate::types::{FanZone, KeyboardEffectKind, MatrixProtocol, PerfMode};

use log::debug;
use serde::Serialize;
use std::cmp::Reverse;
use std::collections::BTreeMap;
use std::ffi::CString;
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

/// Summary of a single USB HID interface exposed by the detected device.
#[derive(Debug, Clone, Serialize)]
pub struct HidInterfaceInfo {
    pub interface_number: i32,
    pub usage_page: u16,
    pub usage: u16,
}

/// Lists all USB HID interfaces exposed for `(vid, pid)`.
fn list_hid_interfaces(vid: u16, pid: u16) -> Vec<HidInterfaceInfo> {
    let mut interfaces: Vec<HidInterfaceInfo> = hidapi::HidApi::new()
        .map(|api| {
            api.device_list()
                .filter(|info| info.vendor_id() == vid && info.product_id() == pid)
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

/// Checks whether a HID LampArray interface (Usage Page 0x0059) exists for this device.
fn has_hid_lamparray(interfaces: &[HidInterfaceInfo]) -> bool {
    interfaces.iter().any(|info| info.usage_page == 0x0059)
}

/// Returns `true` if a HID LampArray interface (Usage Page `0x0059`) is exposed for `(vid, pid)`.
pub fn has_hid_lamparray_for_vid_pid(vid: u16, pid: u16) -> bool {
    has_hid_lamparray(&list_hid_interfaces(vid, pid))
}

/// Returns `true` if a HID LampArray interface (Usage Page `0x0059`) is exposed for Razer `pid`.
pub fn has_hid_lamparray_for_pid(pid: u16) -> bool {
    has_hid_lamparray_for_vid_pid(Device::RAZER_VID, pid)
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
        && has_hid_lamparray_for_vid_pid(device.vid(), device.info.pid);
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

/// How the probed laptop EC device was discovered on USB.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum DiscoveryMethod {
    /// Matched a known descriptor in `SUPPORTED` by BIOS/DMI model prefix and USB PID.
    KnownDescriptor,
    /// Found by enumerating Razer (`VID 0x1532`) USB HID devices and identifying the laptop EC.
    RazerUsbEnumeration,
    /// Found via full USB HID enumeration across all vendor IDs after no Razer VID laptop EC responded.
    FullUsbEnumeration,
}

/// A USB HID device that was inspected during discovery and skipped because it did not
/// respond to Razer laptop EC commands (for example, a Razer mouse or external keyboard).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SkippedDevice {
    pub vid: u16,
    pub pid: u16,
    pub product_string: Option<String>,
    pub reason: String,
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
    pub discovery_method: DiscoveryMethod,
    pub skipped_devices: Vec<SkippedDevice>,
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
        let vid_note = if self.vid != Device::RAZER_VID {
            format!(
                "// Note: detected non-standard USB VID 0x{:04x} (librazer Descriptor defaults to 0x{:04x})\n",
                self.vid,
                Device::RAZER_VID
            )
        } else {
            String::new()
        };
        format!(
            "{}Descriptor {{\n    model_number_prefix: \"{}\",\n    name: \"{}\",\n    pid: 0x{:04x},\n    features: &[\n{}    ],\n    fan_rpm_range: ({}, {}),\n    perf_modes: &[\n{}    ],\n    exit_perf_mode_ac: PerfMode::{:?},\n    exit_perf_mode_battery: PerfMode::{:?},\n    matrix_protocol: {},\n    keyboard_effects: {},\n}},",
            vid_note,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum HidBusKind {
    Usb,
    Unknown,
    Other,
}

fn map_bus_type(bus: hidapi::BusType) -> HidBusKind {
    match bus {
        hidapi::BusType::Usb => HidBusKind::Usb,
        hidapi::BusType::Unknown => HidBusKind::Unknown,
        _ => HidBusKind::Other,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HidCandidateMeta {
    pub vid: u16,
    pub pid: u16,
    pub interface_number: i32,
    pub usage_page: u16,
    pub usage: u16,
    pub bus_type: HidBusKind,
    pub manufacturer: Option<String>,
    pub product: Option<String>,
    pub raw_path: CString,
}

fn collect_hid_candidates(api: &hidapi::HidApi) -> Vec<HidCandidateMeta> {
    api.device_list()
        .map(|info| HidCandidateMeta {
            vid: info.vendor_id(),
            pid: info.product_id(),
            interface_number: info.interface_number(),
            usage_page: info.usage_page(),
            usage: info.usage(),
            bus_type: map_bus_type(info.bus_type()),
            manufacturer: info.manufacturer_string().map(str::to_string),
            product: info.product_string().map(str::to_string),
            raw_path: info.path().to_owned(),
        })
        .collect()
}

fn str_mentions_razer_laptop(s: &str) -> bool {
    let lower = s.to_ascii_lowercase();
    lower.contains("blade") || lower.contains("razer book")
}

fn str_mentions_razer_brand(s: &str) -> bool {
    let lower = s.to_ascii_lowercase();
    lower.contains("razer") || lower.contains("blade")
}

fn mentions_razer_laptop(meta: &HidCandidateMeta) -> bool {
    meta.product
        .as_deref()
        .is_some_and(str_mentions_razer_laptop)
}

fn mentions_razer_brand(meta: &HidCandidateMeta) -> bool {
    meta.manufacturer
        .as_deref()
        .is_some_and(str_mentions_razer_brand)
        || meta
            .product
            .as_deref()
            .is_some_and(str_mentions_razer_brand)
}

/// Returns `true` if a non-Razer-VID HID interface is safe to test with read-only 91-byte
/// laptop EC feature-report queries during fallback USB enumeration.
///
/// Strictly skips non-USB buses (Bluetooth/I2C/SPI) and sensitive or unrelated standard HID
/// classes (UPS/Power, FIDO/Security keys, mice, touchscreens, sensors, LampArray, consumer).
pub(crate) fn is_safe_fallback_hid_interface(meta: &HidCandidateMeta) -> bool {
    if meta.bus_type == HidBusKind::Other {
        return false;
    }

    // Explicitly exclude sensitive or non-EC standard HID usage pages.
    if matches!(
        meta.usage_page,
        0x000B // Telephony
        | 0x000C // Consumer / Media
        | 0x000D // Digitizer / Touch / Pen
        | 0x000E // Haptics
        | 0x000F // PID / Force Feedback
        | 0x0020 // Sensors
        | 0x0059 // Lighting / HID LampArray
        | 0x0084 // Power Device (UPS)
        | 0x0085 // Battery System (UPS)
        | 0xF1D0 // FIDO Alliance (security keys)
    ) {
        return false;
    }

    // Vendor-defined usage pages (0xFF00..=0xFFFF) are the standard home for vendor EC control.
    if meta.usage_page >= 0xFF00 {
        return true;
    }

    // Standard keyboard collection (some Blades attach 90-byte feature reports to MI_00 keyboard).
    if meta.usage_page == 0x0001 && meta.usage == 0x0006 {
        return true;
    }

    // Unknown usage page (e.g. Linux hidraw backends where descriptor usage_page is 0).
    if meta.usage_page == 0x0000 {
        return true;
    }

    // If manufacturer/product explicitly names Razer/Blade, also allow undefined Generic Desktop.
    if mentions_razer_brand(meta) && meta.usage_page == 0x0001 && meta.usage == 0x0000 {
        return true;
    }

    false
}

/// Deterministic priority key for ordering HID interfaces belonging to the same `(vid, pid)`.
pub(crate) fn interface_priority(
    usage_page: u16,
    usage: u16,
    interface_number: i32,
) -> (u8, i32, u16, u16) {
    let tier = if usage_page >= 0xFF00 {
        0
    } else if usage_page == 0x0001 && usage == 0x0006 {
        1
    } else if usage_page == 0x0000 {
        2
    } else if usage_page == 0x0059 {
        4
    } else {
        3
    };
    (tier, interface_number, usage_page, usage)
}

type CandidateGroup = ((u16, u16), Vec<HidCandidateMeta>);

/// Groups and orders `VID 0x1532` (Razer) HID candidates deterministically:
/// 1. PID matching the detected BIOS/DMI model in `SUPPORTED`,
/// 2. Any other known Razer Blade PID in `SUPPORTED`,
/// 3. Any PID whose HID product string mentions `"Blade"` / `"Razer Book"`,
/// 4. Remaining `VID 0x1532` PIDs (sorted ascending).
pub(crate) fn group_and_order_razer_candidates(
    all: &[HidCandidateMeta],
    expected_pid: Option<u16>,
) -> Vec<CandidateGroup> {
    let mut grouped: BTreeMap<(u16, u16), Vec<HidCandidateMeta>> = BTreeMap::new();
    for meta in all.iter().filter(|m| m.vid == Device::RAZER_VID) {
        grouped
            .entry((meta.vid, meta.pid))
            .or_default()
            .push(meta.clone());
    }

    let mut groups: Vec<CandidateGroup> = grouped
        .into_iter()
        .map(|(id, mut ifaces)| {
            ifaces.sort_by_key(|m| interface_priority(m.usage_page, m.usage, m.interface_number));
            (id, ifaces)
        })
        .collect();

    groups.sort_by_key(|((vid, pid), ifaces)| {
        let tier = if expected_pid == Some(*pid) {
            0u8
        } else if SUPPORTED.iter().any(|d| d.pid == *pid) {
            1u8
        } else if ifaces.iter().any(mentions_razer_laptop) {
            2u8
        } else {
            3u8
        };
        (tier, *vid, *pid)
    });

    groups
}

/// Groups and orders non-Razer-VID USB HID fallback candidates deterministically:
/// 1. Devices whose manufacturer/product string mentions `"Razer"` or `"Blade"`,
/// 2. Devices exposing a vendor-defined HID usage page (`>= 0xFF00`),
/// 3. Remaining safe USB HID interfaces (keyboard / unknown usage page).
pub(crate) fn group_and_order_fallback_usb_candidates(
    all: &[HidCandidateMeta],
) -> Vec<CandidateGroup> {
    let mut grouped: BTreeMap<(u16, u16), Vec<HidCandidateMeta>> = BTreeMap::new();
    for meta in all
        .iter()
        .filter(|m| m.vid != Device::RAZER_VID && is_safe_fallback_hid_interface(m))
    {
        grouped
            .entry((meta.vid, meta.pid))
            .or_default()
            .push(meta.clone());
    }

    let mut groups: Vec<CandidateGroup> = grouped
        .into_iter()
        .map(|(id, mut ifaces)| {
            ifaces.sort_by_key(|m| interface_priority(m.usage_page, m.usage, m.interface_number));
            (id, ifaces)
        })
        .collect();

    groups.sort_by_key(|((vid, pid), ifaces)| {
        let tier = if ifaces.iter().any(mentions_razer_brand) {
            0u8
        } else if ifaces.iter().any(|m| m.usage_page >= 0xFF00) {
            1u8
        } else {
            2u8
        };
        (tier, *vid, *pid)
    });

    groups
}

/// Read-only laptop-exclusive EC signature collected when evaluating a candidate HID interface.
///
/// Razer peripherals (mice, external keyboards, headsets, docks) share the 90-byte HID protocol
/// and may answer firmware (`0x0087`), device mode (`0x0084`), brightness (`0x0383`), or logo
/// (`0x0380`/`0x0382`), but never answer laptop EC thermal/power commands (`0x0d*`, `0x0792`, `0x078c`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct LaptopEcProbe {
    pub has_perf: bool,
    pub has_fan: bool,
    pub has_battery_care: bool,
    pub has_power_source: bool,
    pub feature_report_accepted: bool,
}

impl LaptopEcProbe {
    pub fn score(&self) -> u8 {
        (if self.has_perf { 4 } else { 0 })
            + (if self.has_fan { 4 } else { 0 })
            + (if self.has_battery_care { 3 } else { 0 })
            + (if self.has_power_source { 2 } else { 0 })
    }

    pub fn is_laptop_ec(&self) -> bool {
        self.score() > 0
    }
}

/// Deterministic ranking key for choosing the best laptop EC among responding candidates.
///
/// Fields are ordered from highest priority to lowest priority for `Ord` comparison.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct LaptopCandidateRank {
    score: u8,
    matches_expected: bool,
    is_razer_vid: bool,
    is_supported_pid: bool,
    is_named_laptop: bool,
    interface_number: Reverse<i32>,
    vid_pid: Reverse<(u16, u16)>,
}

/// Computes the deterministic ranking key for a responding laptop EC candidate.
pub(crate) fn laptop_candidate_rank(
    ec: &LaptopEcProbe,
    vid: u16,
    pid: u16,
    interface_number: i32,
    product_string: Option<&str>,
    expected_pid: Option<u16>,
) -> LaptopCandidateRank {
    let is_razer_vid = vid == Device::RAZER_VID;
    let matches_expected = is_razer_vid && expected_pid == Some(pid);
    let is_supported_pid = is_razer_vid && SUPPORTED.iter().any(|d| d.pid == pid);
    let is_named_laptop = product_string.is_some_and(str_mentions_razer_laptop);
    LaptopCandidateRank {
        score: ec.score(),
        matches_expected,
        is_razer_vid,
        is_supported_pid,
        is_named_laptop,
        interface_number: Reverse(interface_number),
        vid_pid: Reverse((vid, pid)),
    }
}

/// Issues fast, strictly read-only laptop EC queries against an opened HID device to determine
/// whether it is a Razer laptop embedded controller (as opposed to a Razer peripheral or unrelated
/// USB device).
fn probe_laptop_ec_signature(device: &Device) -> LaptopEcProbe {
    let mut out = LaptopEcProbe::default();

    // 1. Performance mode (0x0d82) — laptop-exclusive thermal EC command.
    // Also acts as our 91-byte feature report transport check: if the OS HID layer rejects
    // the feature report with HidError (e.g. wrong FeatureReportByteLength), abort immediately.
    let mut perf_res = command::get_perf_mode(device);
    if matches!(
        perf_res,
        Err(RazerError::DeviceBusy | RazerError::ResponseMismatch)
    ) {
        std::thread::sleep(std::time::Duration::from_millis(15));
        perf_res = command::get_perf_mode(device);
    }
    match perf_res {
        Ok(_) => {
            out.feature_report_accepted = true;
            out.has_perf = true;
        }
        Err(RazerError::Hid(_)) => return out,
        Err(_) => {
            out.feature_report_accepted = true;
        }
    }

    // 2. Fan queries (0x0d88 actual RPM, 0x0d81 target RPM, 0x0d83 EC RPM limits).
    match command::get_fan_rpm_actual(device, FanZone::Zone1) {
        Ok(_) => out.has_fan = true,
        Err(RazerError::Hid(_)) => return out,
        Err(_) => match command::get_fan_rpm(device, FanZone::Zone1) {
            Ok(_) => out.has_fan = true,
            Err(RazerError::Hid(_)) => return out,
            Err(_) => match command::get_fan_rpm_limits(device) {
                Ok(_) => out.has_fan = true,
                Err(RazerError::Hid(_)) => return out,
                Err(_) => {}
            },
        },
    }

    // 3. Battery charge limit (0x0792) — laptop-exclusive Battery Health Optimizer.
    match command::get_battery_charge_limit(device) {
        Ok(_) => out.has_battery_care = true,
        Err(RazerError::Hid(_)) => return out,
        Err(_) => {}
    }

    // 4. Charger / power source (0x078c) — laptop-exclusive wattage tier query.
    if command::get_charger_info(device).is_ok() {
        out.has_power_source = true;
    }

    out
}

/// Checks whether a candidate answers any generic Razer HID command (firmware, brightness, logo,
/// or device mode). Used only as a last-resort fallback for explicitly named Razer Blade/Book
/// devices when no laptop EC command responded anywhere.
fn responds_to_basic_razer_protocol(device: &Device) -> bool {
    command::get_firmware_version(device).is_ok()
        || command::get_keyboard_brightness(device).is_ok()
        || command::get_logo_mode(device).is_ok()
        || command::get_lights_always_on(device).is_ok()
}

pub(crate) struct DiscoveredDevice<D = Device> {
    pub device: D,
    pub discovery_method: DiscoveryMethod,
    pub skipped_devices: Vec<SkippedDevice>,
}

struct MatchedCandidate<D> {
    device: D,
    vid: u16,
    pid: u16,
    interface_number: i32,
    product: Option<String>,
    ec: LaptopEcProbe,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct DiscoveryOptions<'a> {
    pub model: &'a str,
    pub scan_all_razer: bool,
    pub allow_named_blade_fallback: bool,
}

/// Discovers a connected Razer laptop EC across USB HID devices.
///
/// Discovery proceeds in two stages:
/// 1. **Razer USB (`VID 0x1532`)**: probes all enumerated Razer HID devices (and their interfaces)
///    in deterministic priority order, using read-only laptop EC commands (`0x0d82`, `0x0d81`/`0x0d88`/`0x0d83`,
///    `0x0792`, `0x078c`) so other Razer peripherals (mice, external keyboards, headsets, docks)
///    that also speak the 90-byte HID protocol are skipped rather than misidentified as the laptop.
/// 2. **Full USB HID fallback**: if no `VID 0x1532` device answered laptop EC commands (including
///    when no `VID 0x1532` devices are present at all), enumerates safe USB HID interfaces across
///    all vendor IDs and probes them for a laptop EC response.
pub(crate) fn discover_laptop_device(
    model: &str,
    scan_all_razer: bool,
    allow_named_blade_fallback: bool,
) -> Result<DiscoveredDevice> {
    let api = hidapi::HidApi::new()?;
    let all_candidates = collect_hid_candidates(&api);

    discover_laptop_device_with(
        &all_candidates,
        DiscoveryOptions {
            model,
            scan_all_razer,
            allow_named_blade_fallback,
        },
        |meta| {
            let desc = Device::generic_descriptor(meta.pid);
            Device::open_raw_path(&api, &meta.raw_path, meta.vid, meta.product.clone(), desc)
        },
        probe_laptop_ec_signature,
        responds_to_basic_razer_protocol,
    )
}

pub(crate) fn discover_laptop_device_with<D, FOpen, FProbeEc, FBasic>(
    all_candidates: &[HidCandidateMeta],
    opts: DiscoveryOptions<'_>,
    mut open_iface: FOpen,
    mut probe_ec: FProbeEc,
    mut probe_basic: FBasic,
) -> Result<DiscoveredDevice<D>>
where
    FOpen: FnMut(&HidCandidateMeta) -> Result<D>,
    FProbeEc: FnMut(&D) -> LaptopEcProbe,
    FBasic: FnMut(&D) -> bool,
{
    let DiscoveryOptions {
        model,
        scan_all_razer,
        allow_named_blade_fallback,
    } = opts;
    let expected_pid = SUPPORTED
        .iter()
        .find(|d| model.starts_with(d.model_number_prefix))
        .map(|d| d.pid);

    let razer_groups = group_and_order_razer_candidates(all_candidates, expected_pid);
    let razer_pids: Vec<u16> = razer_groups.iter().map(|((_, pid), _)| *pid).collect();

    let mut laptop_matches: Vec<MatchedCandidate<D>> = Vec::new();
    let mut skipped_devices: Vec<SkippedDevice> = Vec::new();
    let mut named_blade_fallback: Option<MatchedCandidate<D>> = None;
    let mut last_razer_open_err: Option<RazerError> = None;
    let mut any_razer_opened = false;

    // Stage 1: Probe Razer (VID 0x1532) USB HID candidates.
    for ((vid, pid), ifaces) in &razer_groups {
        let group_product = ifaces.iter().find_map(|m| m.product.clone());
        let mut group_match: Option<MatchedCandidate<D>> = None;
        let mut accepted_non_ec: Option<(D, HidCandidateMeta)> = None;
        let mut group_open_err: Option<RazerError> = None;
        let mut group_opened_any = false;

        for meta in ifaces {
            match open_iface(meta) {
                Ok(dev) => {
                    group_opened_any = true;
                    any_razer_opened = true;
                    let ec = probe_ec(&dev);
                    if ec.is_laptop_ec() {
                        debug!(
                            "Laptop EC matched on {:04x}:{:04x} MI_{:02} (score={})",
                            meta.vid,
                            meta.pid,
                            meta.interface_number,
                            ec.score()
                        );
                        group_match = Some(MatchedCandidate {
                            device: dev,
                            vid: meta.vid,
                            pid: meta.pid,
                            interface_number: meta.interface_number,
                            product: meta.product.clone().or_else(|| group_product.clone()),
                            ec,
                        });
                        break;
                    } else if ec.feature_report_accepted && accepted_non_ec.is_none() {
                        accepted_non_ec = Some((dev, meta.clone()));
                    }
                }
                Err(e) => {
                    debug!(
                        "Failed to open {:04x}:{:04x} MI_{:02}: {}",
                        meta.vid, meta.pid, meta.interface_number, e
                    );
                    group_open_err = Some(e);
                }
            }
        }

        if let Some(matched) = group_match {
            let strong = matched.ec.has_perf && matched.ec.has_fan;
            laptop_matches.push(matched);
            if !scan_all_razer && strong {
                break;
            }
        } else if let Some((dev, meta)) = accepted_non_ec {
            let is_named_blade = SUPPORTED.iter().any(|d| d.pid == *pid)
                || group_product
                    .as_deref()
                    .is_some_and(str_mentions_razer_laptop);
            if allow_named_blade_fallback
                && named_blade_fallback.is_none()
                && is_named_blade
                && probe_basic(&dev)
            {
                named_blade_fallback = Some(MatchedCandidate {
                    device: dev,
                    vid: meta.vid,
                    pid: meta.pid,
                    interface_number: meta.interface_number,
                    product: meta.product.clone().or_else(|| group_product.clone()),
                    ec: LaptopEcProbe {
                        feature_report_accepted: true,
                        ..Default::default()
                    },
                });
            }
            debug!(
                "Skipping Razer device {:04x}:{:04x} ({:?}): accepted HID feature reports but no laptop EC commands responded",
                vid, pid, group_product
            );
            skipped_devices.push(SkippedDevice {
                vid: *vid,
                pid: *pid,
                product_string: group_product,
                reason: "no laptop EC commands supported (likely a Razer peripheral)".to_string(),
            });
        } else if !group_opened_any {
            if let Some(err) = group_open_err {
                skipped_devices.push(SkippedDevice {
                    vid: *vid,
                    pid: *pid,
                    product_string: group_product,
                    reason: format!("failed to open HID interface ({})", err),
                });
                last_razer_open_err = Some(err);
            }
        } else {
            skipped_devices.push(SkippedDevice {
                vid: *vid,
                pid: *pid,
                product_string: group_product,
                reason: "no HID interface accepted 91-byte Razer feature reports".to_string(),
            });
        }
    }

    // Stage 2: Full USB HID enumeration fallback if no Razer VID laptop EC responded.
    if laptop_matches.is_empty() {
        let fallback_groups = group_and_order_fallback_usb_candidates(all_candidates);
        debug!(
            "No Razer (VID 0x{:04x}) laptop EC responded; scanning {} fallback USB HID device(s)",
            Device::RAZER_VID,
            fallback_groups.len()
        );
        for ((vid, pid), ifaces) in &fallback_groups {
            let group_product = ifaces.iter().find_map(|m| m.product.clone());
            for meta in ifaces {
                match open_iface(meta) {
                    Ok(dev) => {
                        let ec = probe_ec(&dev);
                        if ec.is_laptop_ec() {
                            debug!(
                                "Fallback USB enumeration found laptop EC on {:04x}:{:04x} MI_{:02} (score={})",
                                vid,
                                pid,
                                meta.interface_number,
                                ec.score()
                            );
                            laptop_matches.push(MatchedCandidate {
                                device: dev,
                                vid: meta.vid,
                                pid: meta.pid,
                                interface_number: meta.interface_number,
                                product: meta.product.clone().or_else(|| group_product.clone()),
                                ec,
                            });
                            break;
                        }
                    }
                    Err(e) => {
                        debug!(
                            "Fallback USB open failed on {:04x}:{:04x} MI_{:02}: {}",
                            vid, pid, meta.interface_number, e
                        );
                    }
                }
            }
            if !scan_all_razer && laptop_matches.iter().any(|m| m.ec.has_perf && m.ec.has_fan) {
                break;
            }
        }
    }

    if !laptop_matches.is_empty() {
        let best_idx = laptop_matches
            .iter()
            .enumerate()
            .max_by_key(|(_, m)| {
                laptop_candidate_rank(
                    &m.ec,
                    m.vid,
                    m.pid,
                    m.interface_number,
                    m.product.as_deref(),
                    expected_pid,
                )
            })
            .map(|(i, _)| i)
            .unwrap();

        let winner = laptop_matches.swap_remove(best_idx);
        for other in laptop_matches {
            if other.vid == Device::RAZER_VID {
                skipped_devices.push(SkippedDevice {
                    vid: other.vid,
                    pid: other.pid,
                    product_string: other.product,
                    reason: format!(
                        "lower laptop EC score ({}) than selected {:04x}:{:04x} ({})",
                        other.ec.score(),
                        winner.vid,
                        winner.pid,
                        winner.ec.score()
                    ),
                });
            }
        }

        let discovery_method = if winner.vid != Device::RAZER_VID {
            DiscoveryMethod::FullUsbEnumeration
        } else if expected_pid == Some(winner.pid) {
            DiscoveryMethod::KnownDescriptor
        } else {
            DiscoveryMethod::RazerUsbEnumeration
        };

        return Ok(DiscoveredDevice {
            device: winner.device,
            discovery_method,
            skipped_devices,
        });
    }

    if let Some(fb) = named_blade_fallback {
        skipped_devices.retain(|s| !(s.vid == fb.vid && s.pid == fb.pid));
        let discovery_method = if expected_pid == Some(fb.pid) {
            DiscoveryMethod::KnownDescriptor
        } else {
            DiscoveryMethod::RazerUsbEnumeration
        };
        return Ok(DiscoveredDevice {
            device: fb.device,
            discovery_method,
            skipped_devices,
        });
    }

    if razer_groups.is_empty() {
        return Err(RazerError::NoDevicesFound);
    }

    if any_razer_opened && !skipped_devices.is_empty() {
        let summary: Vec<String> = skipped_devices
            .iter()
            .map(|s| match &s.product_string {
                Some(name) => format!("{:04x}:{:04x} ({} — {})", s.vid, s.pid, name, s.reason),
                None => format!("{:04x}:{:04x} ({})", s.vid, s.pid, s.reason),
            })
            .collect();
        return Err(RazerError::Other(format!(
            "No Razer laptop EC responded to probe (skipped {} non-laptop Razer USB device(s): {}; full USB HID enumeration also found no laptop EC)",
            skipped_devices.len(),
            summary.join(", ")
        )));
    }

    Err(last_razer_open_err.unwrap_or(RazerError::UnsupportedModel {
        model: model.to_string(),
        pids: razer_pids,
    }))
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
///
/// Automatically filters out non-laptop Razer peripherals (mice, external keyboards, headsets,
/// docks) by verifying laptop EC command responses, and falls back to full USB HID enumeration
/// across all vendor IDs if no Razer (`VID 0x1532`) laptop EC responds.
pub fn probe_device() -> Result<ProbeReport> {
    let model = Device::read_model().unwrap_or_else(|_| "RZ09-UNKNOWN".to_string());
    let discovered = discover_laptop_device(&model, true, true)?;
    let device = discovered.device;
    let vid = device.vid();
    let pid = device.info.pid;

    let device_name = read_device_name()
        .or_else(|| device.product_string().map(|s| s.to_string()))
        .unwrap_or_else(|| "Razer Blade".to_string());

    let firmware = command::get_firmware_version(&device)
        .ok()
        .map(|v| v.to_string());

    let (fan_rpm_range, fan_rpm_range_probed) = match command::get_fan_rpm_limits(&device) {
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

    let hid_interfaces = list_hid_interfaces(vid, pid);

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
            detail: "no HID LampArray interface (0x030b/0x030a is write-only)".to_string(),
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

    let matched_desc = SUPPORTED.iter().find(|d| {
        (vid == Device::RAZER_VID && d.pid == pid) || model.starts_with(d.model_number_prefix)
    });
    let already_supported = vid == Device::RAZER_VID && matched_desc.is_some_and(|d| d.pid == pid);
    let is_modern_ec = fan_rpm_range_probed
        || features.contains(&feature::FNKEYROW)
        || features.contains(&feature::KBDRGB);
    let (perf_modes, exit_perf_mode_ac, exit_perf_mode_battery) =
        infer_perf_modes(matched_desc, current_perf, is_modern_ec);

    Ok(ProbeReport {
        device_name,
        model,
        vid,
        pid,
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
        discovery_method: discovered.discovery_method,
        skipped_devices: discovered.skipped_devices,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[allow(clippy::too_many_arguments)]
    fn mk_meta(
        vid: u16,
        pid: u16,
        iface: i32,
        usage_page: u16,
        usage: u16,
        bus_type: HidBusKind,
        manufacturer: Option<&str>,
        product: Option<&str>,
    ) -> HidCandidateMeta {
        HidCandidateMeta {
            vid,
            pid,
            interface_number: iface,
            usage_page,
            usage,
            bus_type,
            manufacturer: manufacturer.map(str::to_string),
            product: product.map(str::to_string),
            raw_path: CString::new(format!("/dev/hidraw-{:04x}-{:04x}-{}", vid, pid, iface))
                .unwrap(),
        }
    }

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
            discovery_method: DiscoveryMethod::RazerUsbEnumeration,
            skipped_devices: vec![],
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
        assert!(!snippet.contains("non-standard USB VID"));

        // Non-standard VID adds an explanatory comment
        let mut fallback_report = report.clone();
        fallback_report.vid = 0x048d;
        fallback_report.discovery_method = DiscoveryMethod::FullUsbEnumeration;
        assert!(fallback_report
            .descriptor_snippet()
            .contains("non-standard USB VID 0x048d"));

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

    #[test]
    fn test_razer_candidate_ordering_prioritizes_laptop_over_peripherals() {
        let candidates = vec![
            // Razer mouse (peripheral)
            mk_meta(
                0x1532,
                0x00b6,
                0,
                0x0001,
                0x0002,
                HidBusKind::Usb,
                Some("Razer"),
                Some("Razer Viper V3 Pro"),
            ),
            // Unknown Razer Blade laptop (not in SUPPORTED)
            mk_meta(
                0x1532,
                0x02f1,
                3,
                0x0059,
                0x0001,
                HidBusKind::Usb,
                Some("Razer"),
                Some("Razer Blade"),
            ),
            mk_meta(
                0x1532,
                0x02f1,
                0,
                0x0001,
                0x0006,
                HidBusKind::Usb,
                Some("Razer"),
                Some("Razer Blade"),
            ),
            mk_meta(
                0x1532,
                0x02f1,
                2,
                0xff00,
                0x0001,
                HidBusKind::Usb,
                Some("Razer"),
                Some("Razer Blade"),
            ),
            // Known supported Blade PID (not matching expected_pid)
            mk_meta(
                0x1532,
                0x02c5,
                2,
                0xff00,
                0x0001,
                HidBusKind::Usb,
                Some("Razer"),
                Some("Razer Blade"),
            ),
            // External Razer keyboard
            mk_meta(
                0x1532,
                0x0287,
                2,
                0xff00,
                0x0001,
                HidBusKind::Usb,
                Some("Razer"),
                Some("Razer BlackWidow V4"),
            ),
            // Non-Razer USB device (excluded from Stage 1)
            mk_meta(
                0x046d,
                0xc548,
                0,
                0xff00,
                0x0001,
                HidBusKind::Usb,
                Some("Logitech"),
                Some("USB Receiver"),
            ),
        ];

        // When expected_pid matches 0x02f1 (unknown to SUPPORTED) -> 0x02f1 first, then supported 0x02c5, then peripherals
        let groups = group_and_order_razer_candidates(&candidates, None);
        let pids: Vec<u16> = groups.iter().map(|((_, pid), _)| *pid).collect();
        assert_eq!(pids, vec![0x02c5, 0x02f1, 0x00b6, 0x0287]);

        // Within 0x02f1, vendor-defined 0xff00 comes before keyboard 0x0001/0x0006, and LampArray 0x0059 comes last
        let blade_ifaces: Vec<u16> = groups[1].1.iter().map(|m| m.usage_page).collect();
        assert_eq!(blade_ifaces, vec![0xff00, 0x0001, 0x0059]);

        // When expected_pid is 0x02c5, it is prioritized first
        let groups_with_expected = group_and_order_razer_candidates(&candidates, Some(0x02c5));
        assert_eq!(groups_with_expected[0].0, (0x1532, 0x02c5));
    }

    #[test]
    fn test_fallback_usb_safety_filter_and_ordering() {
        let candidates = vec![
            // Razer VID is skipped in Stage 2 (already tried in Stage 1)
            mk_meta(
                0x1532,
                0x02c5,
                2,
                0xff00,
                0x0001,
                HidBusKind::Usb,
                Some("Razer"),
                Some("Razer Blade"),
            ),
            // UPS battery device -> MUST be excluded
            mk_meta(
                0x051d,
                0x0002,
                0,
                0x0084,
                0x0004,
                HidBusKind::Usb,
                Some("APC"),
                Some("Back-UPS"),
            ),
            // FIDO security key -> MUST be excluded
            mk_meta(
                0x1050,
                0x0407,
                1,
                0xf1d0,
                0x0001,
                HidBusKind::Usb,
                Some("Yubico"),
                Some("YubiKey"),
            ),
            // Bluetooth HID -> MUST be excluded
            mk_meta(
                0x048d,
                0x8297,
                0,
                0xff00,
                0x0001,
                HidBusKind::Other,
                Some("ITE"),
                Some("BT Controller"),
            ),
            // Mouse -> MUST be excluded
            mk_meta(
                0x046d,
                0xc094,
                0,
                0x0001,
                0x0002,
                HidBusKind::Usb,
                Some("Logitech"),
                Some("G Pro Mouse"),
            ),
            // LampArray -> MUST be excluded
            mk_meta(
                0x048d,
                0x8910,
                3,
                0x0059,
                0x0001,
                HidBusKind::Usb,
                Some("ITE"),
                Some("RGB LampArray"),
            ),
            // Non-Razer VID generic keyboard -> safe, tier 2
            mk_meta(
                0x048d,
                0x8911,
                0,
                0x0001,
                0x0006,
                HidBusKind::Usb,
                Some("ITE"),
                Some("Laptop Keyboard"),
            ),
            // Non-Razer VID vendor-defined interface -> safe, tier 1
            mk_meta(
                0x048d,
                0x8910,
                2,
                0xff00,
                0x0001,
                HidBusKind::Usb,
                Some("ITE"),
                Some("Embedded Controller"),
            ),
            // Non-Razer VID explicitly branded Razer/Blade -> safe, tier 0 (highest priority)
            mk_meta(
                0x1234,
                0x5678,
                0,
                0xff00,
                0x0001,
                HidBusKind::Usb,
                Some("Razer Inc."),
                Some("Blade EC Bridge"),
            ),
        ];

        let fallback = group_and_order_fallback_usb_candidates(&candidates);
        let ids: Vec<(u16, u16)> = fallback.iter().map(|(id, _)| *id).collect();
        assert_eq!(
            ids,
            vec![(0x1234, 0x5678), (0x048d, 0x8910), (0x048d, 0x8911)]
        );
    }

    #[test]
    fn test_laptop_ec_scoring_and_ranking_beats_peripherals() {
        let peripheral = LaptopEcProbe {
            has_perf: false,
            has_fan: false,
            has_battery_care: false,
            has_power_source: false,
            feature_report_accepted: true,
        };
        assert!(!peripheral.is_laptop_ec());
        assert_eq!(peripheral.score(), 0);

        let laptop_ec = LaptopEcProbe {
            has_perf: true,
            has_fan: true,
            has_battery_care: true,
            has_power_source: true,
            feature_report_accepted: true,
        };
        assert!(laptop_ec.is_laptop_ec());
        assert_eq!(laptop_ec.score(), 13);

        // Full laptop EC on unknown PID beats partial EC or fallback non-Razer VID
        let partial_ec = LaptopEcProbe {
            has_perf: true,
            has_fan: false,
            has_battery_care: false,
            has_power_source: false,
            feature_report_accepted: true,
        };
        let rank_unknown_blade =
            laptop_candidate_rank(&laptop_ec, 0x1532, 0x02f1, 2, Some("Razer Blade"), None);
        let rank_partial_known = laptop_candidate_rank(
            &partial_ec,
            0x1532,
            0x02c5,
            2,
            Some("Razer Blade"),
            Some(0x02c5),
        );
        assert!(rank_unknown_blade > rank_partial_known);

        // On equal EC score, Razer VID beats non-Razer VID
        let rank_fallback_vid =
            laptop_candidate_rank(&laptop_ec, 0x048d, 0x8910, 2, Some("Blade EC"), None);
        assert!(rank_unknown_blade > rank_fallback_vid);
    }

    #[test]
    fn test_discover_skips_razer_peripherals_and_finds_unknown_laptop() {
        let candidates = vec![
            // Razer mouse answering 91-byte feature reports, no laptop EC commands
            mk_meta(
                0x1532,
                0x00b6,
                2,
                0xff00,
                0x0001,
                HidBusKind::Usb,
                Some("Razer"),
                Some("Razer Viper V3 Pro"),
            ),
            // Razer external keyboard answering 91-byte feature reports, no laptop EC commands
            mk_meta(
                0x1532,
                0x0287,
                2,
                0xff00,
                0x0001,
                HidBusKind::Usb,
                Some("Razer"),
                Some("Razer BlackWidow V4"),
            ),
            // Unknown Razer laptop with no product string (sorted AFTER mouse 0x00b6!)
            // MI_00 accepts feature reports without EC, MI_02 answers laptop EC
            mk_meta(
                0x1532,
                0x02f9,
                0,
                0x0001,
                0x0006,
                HidBusKind::Usb,
                Some("Razer"),
                None,
            ),
            mk_meta(
                0x1532,
                0x02f9,
                2,
                0x0001,
                0x0006,
                HidBusKind::Usb,
                Some("Razer"),
                None,
            ),
        ];

        let discovered = discover_laptop_device_with(
            &candidates,
            DiscoveryOptions {
                model: "RZ09-0999",
                scan_all_razer: true,
                allow_named_blade_fallback: true,
            },
            |m| Ok((m.vid, m.pid, m.interface_number)),
            |&(vid, pid, iface)| {
                if (vid, pid, iface) == (0x1532, 0x02f9, 2) {
                    LaptopEcProbe {
                        has_perf: true,
                        has_fan: true,
                        has_battery_care: true,
                        has_power_source: true,
                        feature_report_accepted: true,
                    }
                } else {
                    // Peripherals & MI_00 accept 91-byte feature reports, but no laptop EC
                    LaptopEcProbe {
                        feature_report_accepted: true,
                        ..Default::default()
                    }
                }
            },
            |_| true,
        )
        .unwrap();

        assert_eq!(discovered.device, (0x1532, 0x02f9, 2));
        assert_eq!(
            discovered.discovery_method,
            DiscoveryMethod::RazerUsbEnumeration
        );
        let skipped_pids: Vec<u16> = discovered.skipped_devices.iter().map(|s| s.pid).collect();
        assert_eq!(skipped_pids, vec![0x00b6, 0x0287]);
    }

    #[test]
    fn test_discover_falls_back_to_full_usb_enumeration_when_no_razer_laptop_responds() {
        let candidates = vec![
            // Razer mouse on VID 0x1532 (not a laptop)
            mk_meta(
                0x1532,
                0x00b6,
                2,
                0xff00,
                0x0001,
                HidBusKind::Usb,
                Some("Razer"),
                Some("Razer Viper V3 Pro"),
            ),
            // Non-Razer USB HID controller speaking Razer laptop EC protocol
            mk_meta(
                0x048d,
                0x8910,
                2,
                0xff00,
                0x0001,
                HidBusKind::Usb,
                Some("ITE"),
                Some("Laptop EC"),
            ),
            // Unsafe UPS device (must never be opened)
            mk_meta(
                0x051d,
                0x0002,
                0,
                0x0084,
                0x0004,
                HidBusKind::Usb,
                Some("APC"),
                Some("Back-UPS"),
            ),
        ];

        let mut opened = Vec::new();
        let discovered = discover_laptop_device_with(
            &candidates,
            DiscoveryOptions {
                model: "RZ09-UNKNOWN",
                scan_all_razer: true,
                allow_named_blade_fallback: true,
            },
            |m| {
                opened.push((m.vid, m.pid));
                Ok((m.vid, m.pid, m.interface_number))
            },
            |&(vid, pid, _)| {
                if (vid, pid) == (0x048d, 0x8910) {
                    LaptopEcProbe {
                        has_perf: true,
                        has_fan: true,
                        has_battery_care: false,
                        has_power_source: false,
                        feature_report_accepted: true,
                    }
                } else {
                    LaptopEcProbe {
                        feature_report_accepted: true,
                        ..Default::default()
                    }
                }
            },
            |_| true,
        )
        .unwrap();

        assert_eq!(discovered.device, (0x048d, 0x8910, 2));
        assert_eq!(
            discovered.discovery_method,
            DiscoveryMethod::FullUsbEnumeration
        );
        // Razer mouse was recorded as skipped; UPS was never opened
        assert_eq!(discovered.skipped_devices.len(), 1);
        assert_eq!(discovered.skipped_devices[0].pid, 0x00b6);
        assert!(!opened.contains(&(0x051d, 0x0002)));
    }

    #[test]
    fn test_discover_falls_back_when_zero_razer_vid_devices_exist() {
        let candidates = vec![mk_meta(
            0x048d,
            0x8910,
            1,
            0xff00,
            0x0001,
            HidBusKind::Usb,
            Some("ODM"),
            Some("EC HID"),
        )];

        let discovered = discover_laptop_device_with(
            &candidates,
            DiscoveryOptions {
                model: "RZ09-UNKNOWN",
                scan_all_razer: false,
                allow_named_blade_fallback: false,
            },
            |m| Ok((m.vid, m.pid, m.interface_number)),
            |_| LaptopEcProbe {
                has_perf: true,
                has_fan: true,
                has_battery_care: false,
                has_power_source: false,
                feature_report_accepted: true,
            },
            |_| false,
        )
        .unwrap();

        assert_eq!(discovered.device, (0x048d, 0x8910, 1));
        assert_eq!(
            discovered.discovery_method,
            DiscoveryMethod::FullUsbEnumeration
        );
        assert!(discovered.skipped_devices.is_empty());
    }

    #[test]
    fn test_discover_rejects_only_razer_peripherals_and_reports_them() {
        let candidates = vec![mk_meta(
            0x1532,
            0x00b6,
            2,
            0xff00,
            0x0001,
            HidBusKind::Usb,
            Some("Razer"),
            Some("Razer Viper V3 Pro"),
        )];

        let err = discover_laptop_device_with(
            &candidates,
            DiscoveryOptions {
                model: "NON-RAZER-DESKTOP",
                scan_all_razer: true,
                allow_named_blade_fallback: true,
            },
            |m| Ok((m.vid, m.pid)),
            |_| LaptopEcProbe {
                feature_report_accepted: true,
                ..Default::default()
            },
            |_| true,
        )
        .err()
        .expect("should reject peripheral-only setup");

        let msg = err.to_string();
        assert!(msg.contains("1532:00b6"));
        assert!(msg.contains("Razer Viper V3 Pro"));
    }

    #[test]
    fn test_discover_returns_no_devices_found_when_nothing_matches() {
        let err = discover_laptop_device_with(
            &[],
            DiscoveryOptions {
                model: "RZ09-UNKNOWN",
                scan_all_razer: true,
                allow_named_blade_fallback: true,
            },
            |m| Ok((m.vid, m.pid)),
            |_| LaptopEcProbe::default(),
            |_| false,
        )
        .err()
        .expect("empty bus should fail");

        assert!(matches!(err, RazerError::NoDevicesFound));
    }
}
