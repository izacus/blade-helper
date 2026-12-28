use crate::device::BladeDevice;
use crate::settings::{
    DeviceState, JsonDeviceInfo, JsonDeviceState, JsonProbedDeviceInfo, JsonSettingValue,
    SettingValue,
};
use colored::*;
use librazer::probe::{DiscoveryMethod, ProbeReport};
use librazer::types::PerfMode;

fn build_json_device_info(device: &BladeDevice) -> JsonDeviceInfo {
    JsonDeviceInfo {
        name: device.name().to_string(),
        model: device.model().to_string(),
        pid: format!("{:#06x}", device.pid()),
        firmware: device.firmware_version().map(|v| v.to_string()),
        fan_rpm_range: device.fan_rpm_range(),
        features: device.features().iter().map(|s| s.to_string()).collect(),
    }
}

pub fn print_device_info(device: &BladeDevice) {
    println!("{}", "Device Information".bold().cyan());
    println!("  {}     {}", "Name:".dimmed(), device.name());
    println!("  {}    {}", "Model:".dimmed(), device.model());
    println!("  {}      {:#06x}", "PID:".dimmed(), device.pid());
    if let Some(fw) = device.firmware_version() {
        println!("  {} {}", "Firmware:".dimmed(), fw);
    }
    let (min_rpm, max_rpm) = device.fan_rpm_range();
    println!("  {} {}-{} RPM", "Fan Range:".dimmed(), min_rpm, max_rpm);
    println!();
    println!("{}", "Supported Features:".bold().cyan());
    for feature in device.features() {
        println!("  {} {}", "•".green(), feature);
    }
}

pub fn print_device_info_json(device: &BladeDevice) {
    let info = build_json_device_info(device);
    println!("{}", serde_json::to_string_pretty(&info).unwrap());
}

pub fn print_probed_device_info(device: &BladeDevice, state: &DeviceState) {
    println!(
        "{}",
        "Device Information (Unrecognized — Probed)".bold().yellow()
    );
    println!("  {}     {}", "Name:".dimmed(), device.name());
    println!("  {}    {}", "Model:".dimmed(), device.model());
    println!("  {}      {:#06x}", "PID:".dimmed(), device.pid());
    if let Some(fw) = device.firmware_version() {
        println!("  {} {}", "Firmware:".dimmed(), fw);
    }
    let (min_rpm, max_rpm) = device.fan_rpm_range();
    println!("  {} {}-{} RPM", "Fan Range:".dimmed(), min_rpm, max_rpm);
    println!();
    println!("{}", "Detected Features:".bold().cyan());
    if device.features().is_empty() {
        println!("  {}", "(none detected)".dimmed());
    } else {
        for feature in device.features() {
            println!("  {} {}", "•".green(), feature);
        }
    }
    println!();
    println!("{}", "Detected Settings:".bold().cyan());
    print_state_lines(state);
}

pub fn print_probed_device_info_json(device: &BladeDevice, state: &DeviceState) {
    let output = JsonProbedDeviceInfo {
        device: build_json_device_info(device),
        recognized: false,
        detected_settings: JsonDeviceState::from(state),
    };
    println!("{}", serde_json::to_string_pretty(&output).unwrap());
}

pub fn print_probe_report(report: &ProbeReport) {
    println!("{}", "Razer Device Probe Report".bold().cyan());
    println!("{}", "─".repeat(50).dimmed());
    println!("  {}      {}", "Name:".dimmed(), report.device_name);
    println!("  {}     {}", "Model:".dimmed(), report.model);
    println!(
        "  {}   {:04x}:{:04x}",
        "VID:PID:".dimmed(),
        report.vid,
        report.pid
    );
    println!("  {}  {}", "USB Node:".dimmed(), report.usb_path);
    let discovery_label = match report.discovery_method {
        DiscoveryMethod::KnownDescriptor => "Known descriptor".green(),
        DiscoveryMethod::RazerUsbEnumeration => "Razer USB enumeration".cyan(),
        DiscoveryMethod::FullUsbEnumeration => "USB HID enumeration fallback".yellow(),
    };
    println!("  {} {}", "Discovery:".dimmed(), discovery_label);
    if let Some(fw) = &report.firmware {
        println!("  {}  {}", "Firmware:".dimmed(), fw);
    } else {
        println!("  {}  {}", "Firmware:".dimmed(), "(unavailable)".dimmed());
    }
    let range_src = if report.fan_rpm_range_probed {
        "EC 0x0d83"
    } else {
        "default fallback"
    };
    println!(
        "  {} {}-{} RPM ({})",
        "Fan Range:".dimmed(),
        report.fan_rpm_range.0,
        report.fan_rpm_range.1,
        range_src.dimmed()
    );
    if let Some(ps) = &report.power_source {
        println!("  {}     {}", "Power:".dimmed(), ps);
    }
    println!(
        "  {} {}",
        "In Database:".dimmed(),
        if report.already_supported {
            "Yes".green()
        } else {
            "No (new device)".yellow()
        }
    );
    let ac_modes: Vec<String> = report
        .perf_modes
        .iter()
        .filter(|m| !matches!(m, PerfMode::BatterySaver | PerfMode::BatteryBalanced))
        .map(|m| format!("{:?}", m))
        .collect();
    let bat_modes: Vec<String> = report
        .perf_modes
        .iter()
        .filter(|m| matches!(m, PerfMode::BatterySaver | PerfMode::BatteryBalanced))
        .map(|m| format!("{:?}", m))
        .collect();
    println!(
        "  {} {}",
        "AC Profiles:".dimmed(),
        if ac_modes.is_empty() {
            "(none)".to_string()
        } else {
            ac_modes.join(", ")
        }
    );
    println!(
        "  {} {}",
        "Battery Profiles:".dimmed(),
        if bat_modes.is_empty() {
            "(none)".to_string()
        } else {
            bat_modes.join(", ")
        }
    );

    println!();
    println!("{}", "Feature Probes:".bold().cyan());
    for probe in &report.probes {
        let icon = if probe.supported {
            "✓".green()
        } else {
            "✗".red()
        };
        println!("  {} {:<16} {}", icon, probe.feature, probe.detail.dimmed());
    }

    if !report.hid_interfaces.is_empty() {
        println!();
        println!("{}", "HID Interfaces:".bold().cyan());
        for iface in &report.hid_interfaces {
            println!(
                "  • MI_{:02}  usage_page=0x{:04x}  usage=0x{:04x}",
                iface.interface_number, iface.usage_page, iface.usage
            );
        }
    }

    if !report.skipped_devices.is_empty() {
        println!();
        println!("{}", "Skipped USB Devices:".bold().cyan());
        for skipped in &report.skipped_devices {
            let label = skipped.product_string.as_deref().unwrap_or("(unnamed)");
            println!(
                "  • {:04x}:{:04x}  {} — {}",
                skipped.vid,
                skipped.pid,
                label,
                skipped.reason.dimmed()
            );
        }
    }

    println!();
    println!(
        "{}",
        "Suggested librazer/src/descriptor.rs entry:".bold().cyan()
    );
    println!("{}", report.descriptor_snippet());
}

pub fn print_probe_report_json(report: &ProbeReport) {
    #[derive(serde::Serialize)]
    struct JsonProbeOutput<'a> {
        #[serde(flatten)]
        report: &'a ProbeReport,
        descriptor_snippet: String,
    }
    let out = JsonProbeOutput {
        report,
        descriptor_snippet: report.descriptor_snippet(),
    };
    println!("{}", serde_json::to_string_pretty(&out).unwrap());
}

pub fn print_status(device: &BladeDevice, state: &DeviceState) {
    println!(
        "{} {}",
        device.name().bold(),
        format!("({})", device.model()).dimmed()
    );
    println!("{}", "─".repeat(40).dimmed());
    print_state_lines(state);
}

fn print_state_lines(state: &DeviceState) {
    if let Some(perf_mode) = state.perf_mode {
        let mode_color = match perf_mode {
            PerfMode::Silent => "Silent".green(),
            PerfMode::BatterySaver => "BatterySaver".bright_green(),
            PerfMode::Balanced => "Balanced".yellow(),
            PerfMode::BatteryBalanced => "BatteryBalanced".bright_yellow(),
            PerfMode::Performance => "Performance".magenta(),
            PerfMode::Custom => "Custom".red(),
        };
        print!("{} {}", "Performance:".dimmed(), mode_color);
        if let Some(fan_mode) = state.fan_mode {
            print!(" (Fan: {:?}", fan_mode);
            if let Some(rpm) = state.fan_rpm {
                print!(" @ {} RPM", rpm.to_string().cyan());
            }
            print!(")");
        }
        println!();

        if perf_mode == PerfMode::Custom {
            if let Some(cpu) = state.cpu_boost {
                println!("  {} {:?}", "CPU Boost:".dimmed(), cpu);
            }
            if let Some(gpu) = state.gpu_boost {
                println!("  {} {:?}", "GPU Boost:".dimmed(), gpu);
            }
        }
    }

    if let Some(rpms) = &state.fan_rpm_actual {
        let formatted: Vec<String> = rpms
            .iter()
            .map(|r| r.to_string().cyan().to_string())
            .collect();
        println!("{} {} RPM", "Fan Speed:".dimmed(), formatted.join(" / "));
    }

    if let Some(max_fan) = state.max_fan_speed {
        println!("{} {:?}", "Max Fan:".dimmed(), max_fan);
    }

    if let Some(brightness) = state.keyboard_brightness {
        let bar = format_brightness_bar(brightness);
        println!("{} {} {}", "Keyboard:".dimmed(), brightness, bar);
    }

    if let Some(fn_key) = state.fn_key_mode {
        println!("{} {:?}", "Fn Key Row:".dimmed(), fn_key);
    }

    if let Some(logo) = state.logo_mode {
        println!("{} {:?}", "Logo:".dimmed(), logo);
    }

    if let Some(care) = state.battery_care {
        let colored_status = if care.enabled {
            format!("Enable ({}%)", care.limit).green()
        } else {
            "Disable".normal()
        };
        println!("{} {}", "Battery Care:".dimmed(), colored_status);
    }

    if let Some(otc) = state.one_time_charge {
        let status = format!("{:?}", otc);
        let colored_status = if status == "Enable" {
            status.green()
        } else {
            status.normal()
        };
        println!("{} {}", "One-Time Charge:".dimmed(), colored_status);
    }

    if let Some(health) = state.battery_health {
        println!("{} {}", "Battery Health:".dimmed(), health);
    }

    if let Some(source) = state.power_source {
        println!("{} {}", "Power Source:".dimmed(), source.to_string().cyan());
    }

    if let Some(lights) = state.lights_always_on {
        println!("{} {:?}", "Lights On:".dimmed(), lights);
    }
}

pub fn print_status_json(device: &BladeDevice, state: &DeviceState) {
    #[derive(serde::Serialize)]
    struct StatusOutput {
        device: JsonDeviceInfo,
        state: JsonDeviceState,
    }

    let output = StatusOutput {
        device: build_json_device_info(device),
        state: JsonDeviceState::from(state),
    };
    println!("{}", serde_json::to_string_pretty(&output).unwrap());
}

pub fn print_setting(name: &str, value: &SettingValue) {
    println!("{}: {}", name.cyan(), value);
}

pub fn print_setting_json(name: &str, value: &SettingValue) {
    let output = JsonSettingValue {
        setting: name.to_string(),
        value: value.to_string(),
    };
    println!("{}", serde_json::to_string_pretty(&output).unwrap());
}

pub fn print_setting_changed(name: &str, value: &SettingValue) {
    println!(
        "{} {} set to {}",
        "✓".green(),
        name.cyan(),
        value.to_string().bold()
    );
}

pub fn print_setting_changed_json(name: &str, value: &SettingValue) {
    #[derive(serde::Serialize)]
    struct ChangeOutput {
        success: bool,
        setting: String,
        value: String,
    }

    let output = ChangeOutput {
        success: true,
        setting: name.to_string(),
        value: value.to_string(),
    };
    println!("{}", serde_json::to_string_pretty(&output).unwrap());
}

fn format_brightness_bar(brightness: u8) -> String {
    let filled = (brightness as usize * 10) / 255;
    let empty = 10 - filled;
    format!(
        "[{}{}]",
        "█".repeat(filled).cyan(),
        "░".repeat(empty).dimmed()
    )
}
