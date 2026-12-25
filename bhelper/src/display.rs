use crate::device::BladeDevice;
use crate::settings::{
    DeviceState, JsonDeviceInfo, JsonDeviceState, JsonProbedDeviceInfo, JsonSettingValue,
    SettingValue,
};
use colored::*;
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
