use crate::config::ConfigManager;
use crate::error::{Error, Result};
use crate::settings::{DeviceState, Setting, SettingValue};
use librazer::{command, descriptor, device, types};
use log::debug;

/// Check if a Razer USB device is physically connected (Linux only).
/// This checks /sys directly, bypassing hidapi permissions.
#[cfg(target_os = "linux")]
fn razer_device_exists() -> bool {
    use std::fs;
    use std::path::Path;

    let usb_devices = Path::new("/sys/bus/usb/devices");
    if let Ok(entries) = fs::read_dir(usb_devices) {
        for entry in entries.flatten() {
            let vendor_path = entry.path().join("idVendor");
            if let Ok(vendor) = fs::read_to_string(&vendor_path) {
                if vendor.trim().eq_ignore_ascii_case("1532") {
                    return true;
                }
            }
        }
    }
    false
}

#[cfg(not(target_os = "linux"))]
fn razer_device_exists() -> bool {
    false
}

pub struct BladeDevice {
    inner: device::Device,
    model_override: Option<String>,
    probed_features: Option<Vec<&'static str>>,
}

impl BladeDevice {
    fn map_detect_error(e: librazer::error::RazerError) -> Error {
        let err_msg = e.to_string().to_lowercase();

        // Skip permission check if the error is about invalid arguments (protocol issue)
        if err_msg.contains("einval") || err_msg.contains("invalid argument") {
            return Error::DeviceNotFound;
        }

        // Check for permission-related errors
        if err_msg.contains("permission")
            || err_msg.contains("access denied")
            || err_msg.contains("operation not permitted")
        {
            return Error::PermissionDenied;
        }

        // On Linux, if device exists in /sys but hidapi can't see it, likely permissions
        if razer_device_exists() {
            return Error::PermissionDenied;
        }

        Error::DeviceNotFound
    }

    pub fn detect() -> Result<Self> {
        let inner = device::Device::detect().map_err(Self::map_detect_error)?;
        let augmented = librazer::probe::augment_descriptor_features(&inner);
        let probed_features = (augmented.len() > inner.info.features.len()).then_some(augmented);
        Ok(Self {
            inner,
            model_override: None,
            probed_features,
        })
    }

    /// Probes an unrecognized Razer laptop and detects its supported features at runtime.
    pub fn probe_unrecognized() -> Result<Self> {
        let probed = device::Device::detect_unrecognized().map_err(Self::map_detect_error)?;
        Ok(Self {
            inner: probed.device,
            model_override: Some(probed.model),
            probed_features: Some(probed.features),
        })
    }

    pub fn detect_with_cache() -> Result<Self> {
        // Try to load config and use cached PID
        if let Ok(config_mgr) = ConfigManager::load() {
            if let Some(cached_pid) = config_mgr.get_cached_pid() {
                debug!("Trying cached PID: {:#06x}", cached_pid);
                if let Some(desc) = descriptor::SUPPORTED.iter().find(|d| d.pid == cached_pid) {
                    if let Ok(inner) = device::Device::new(desc.clone()) {
                        debug!("Successfully connected using cached PID");
                        let augmented = librazer::probe::augment_descriptor_features(&inner);
                        let probed_features =
                            (augmented.len() > inner.info.features.len()).then_some(augmented);
                        return Ok(Self {
                            inner,
                            model_override: None,
                            probed_features,
                        });
                    }
                }
                debug!("Cached PID failed, falling back to full detection");
            }
        }

        // Fall back to full detection
        let device = Self::detect()?;

        // Cache the detected device
        if let Ok(mut config_mgr) = ConfigManager::load() {
            let _ = config_mgr.set_cached_device(device.pid(), device.name(), device.model());
        }

        Ok(device)
    }

    pub fn name(&self) -> &str {
        self.inner.info.name
    }

    pub fn model(&self) -> &str {
        self.model_override
            .as_deref()
            .unwrap_or(self.inner.info.model_number_prefix)
    }

    pub fn pid(&self) -> u16 {
        self.inner.info.pid
    }

    pub fn features(&self) -> &[&str] {
        self.probed_features
            .as_deref()
            .unwrap_or(self.inner.info.features)
    }

    pub fn supports(&self, feature: &str) -> bool {
        self.features().contains(&feature)
    }

    pub fn firmware_version(&self) -> Option<types::FirmwareVersion> {
        command::get_firmware_version(&self.inner).ok()
    }

    pub fn fan_rpm_range(&self) -> (u16, u16) {
        command::get_fan_rpm_limits(&self.inner)
            .map(|l| (l.min_rpm, l.max_rpm))
            .unwrap_or(self.inner.info.fan_rpm_range)
    }

    pub fn read_state(&self) -> Result<DeviceState> {
        let mut state = DeviceState::default();

        // Performance mode
        if let Ok((perf_mode, fan_mode)) = command::get_perf_mode(&self.inner) {
            state.perf_mode = Some(perf_mode);
            state.fan_mode = Some(fan_mode);

            if perf_mode == types::PerfMode::Custom {
                state.cpu_boost = command::get_cpu_boost(&self.inner).ok();
                state.gpu_boost = command::get_gpu_boost(&self.inner).ok();
            }

            if fan_mode == types::FanMode::Manual {
                state.fan_rpm = command::get_fan_rpm(&self.inner, types::FanZone::Zone1).ok();
            }
        }

        // Actual fan speeds (if supported; handles single-fan and dual-fan laptops)
        let mut rpms = Vec::new();
        for zone in types::FanZone::ALL {
            if let Ok(rpm) = command::get_fan_rpm_actual(&self.inner, zone) {
                rpms.push(rpm);
            }
        }
        if !rpms.is_empty() {
            state.fan_rpm_actual = Some(rpms);
        }

        // Max fan speed mode
        state.max_fan_speed = command::get_max_fan_speed_mode(&self.inner).ok();

        // Keyboard brightness
        if self.supports("kbd-backlight") {
            state.keyboard_brightness = command::get_keyboard_brightness(&self.inner).ok();
        }

        // Function/multimedia key row mode
        if self.supports("fn-key-row") {
            state.fn_key_mode = command::get_fn_key_mode(&self.inner).ok();
        }

        // Battery care, one-time charge, wear & power source
        if self.supports("battery-care") {
            state.battery_care = command::get_battery_charge_limit(&self.inner).ok();
            state.one_time_charge = command::get_one_time_charge(&self.inner).ok();
        }
        state.battery_health = librazer::battery::read_battery_health();
        state.power_source = command::get_power_source(&self.inner).ok();

        // Logo mode
        if self.supports("lid-logo") {
            state.logo_mode = command::get_logo_mode(&self.inner).ok();
        }

        // Lights always on
        if self.supports("lights-always-on") {
            state.lights_always_on = command::get_lights_always_on(&self.inner).ok();
        }

        Ok(state)
    }

    pub fn get_setting(&self, setting: Setting) -> Result<SettingValue> {
        match setting {
            Setting::PerfMode => {
                let (mode, fan_mode) = command::get_perf_mode(&self.inner)?;
                Ok(SettingValue::PerfMode { mode, fan_mode })
            }
            Setting::CpuBoost => {
                let boost = command::get_cpu_boost(&self.inner)?;
                Ok(SettingValue::CpuBoost(boost))
            }
            Setting::GpuBoost => {
                let boost = command::get_gpu_boost(&self.inner)?;
                Ok(SettingValue::GpuBoost(boost))
            }
            Setting::FanMode => {
                let (_, fan_mode) = command::get_perf_mode(&self.inner)?;
                let (rpm, gpu_rpm) = if fan_mode == types::FanMode::Manual {
                    let z1 = command::get_fan_rpm(&self.inner, types::FanZone::Zone1)?;
                    let z2 = command::get_fan_rpm(&self.inner, types::FanZone::Zone2).ok();
                    (Some(z1), z2)
                } else {
                    (None, None)
                };
                Ok(SettingValue::Fan {
                    mode: fan_mode,
                    rpm,
                    gpu_rpm,
                })
            }
            Setting::MaxFanSpeed => {
                let mode = command::get_max_fan_speed_mode(&self.inner)?;
                Ok(SettingValue::MaxFanSpeed(mode))
            }
            Setting::KeyboardBrightness => {
                if !self.supports("kbd-backlight") {
                    return Err(Error::FeatureNotSupported("kbd-backlight".to_string()));
                }
                let brightness = command::get_keyboard_brightness(&self.inner)?;
                Ok(SettingValue::KeyboardBrightness(brightness))
            }
            Setting::FnKeyMode => {
                if !self.supports("fn-key-row") {
                    return Err(Error::FeatureNotSupported("fn-key-row".to_string()));
                }
                let mode = command::get_fn_key_mode(&self.inner)?;
                Ok(SettingValue::FnKeyMode(mode))
            }
            Setting::LogoMode => {
                if !self.supports("lid-logo") {
                    return Err(Error::FeatureNotSupported("lid-logo".to_string()));
                }
                let mode = command::get_logo_mode(&self.inner)?;
                Ok(SettingValue::LogoMode(mode))
            }
            Setting::BatteryCare => {
                if !self.supports("battery-care") {
                    return Err(Error::FeatureNotSupported("battery-care".to_string()));
                }
                let care = command::get_battery_charge_limit(&self.inner)?;
                Ok(SettingValue::BatteryCare(care))
            }
            Setting::BatteryHealth => {
                let health = librazer::battery::read_battery_health()
                    .ok_or_else(|| Error::FeatureNotSupported("battery-health".to_string()))?;
                Ok(SettingValue::BatteryHealth(health))
            }
            Setting::OneTimeCharge => {
                if !self.supports("battery-care") {
                    return Err(Error::FeatureNotSupported("battery-care".to_string()));
                }
                let mode = command::get_one_time_charge(&self.inner)?;
                Ok(SettingValue::OneTimeCharge(mode))
            }
            Setting::Charger => {
                let source = command::get_power_source(&self.inner)?;
                Ok(SettingValue::Charger(source))
            }
            Setting::LightsAlwaysOn => {
                if !self.supports("lights-always-on") {
                    return Err(Error::FeatureNotSupported("lights-always-on".to_string()));
                }
                let lights = command::get_lights_always_on(&self.inner)?;
                Ok(SettingValue::LightsAlwaysOn(lights))
            }
        }
    }

    pub fn apply_setting(&self, value: SettingValue) -> Result<()> {
        match value {
            SettingValue::PerfMode { mode, .. } => {
                command::set_perf_mode(&self.inner, mode)?;
            }
            SettingValue::CpuBoost(boost) => {
                command::set_cpu_boost(&self.inner, boost)?;
            }
            SettingValue::GpuBoost(boost) => {
                command::set_gpu_boost(&self.inner, boost)?;
            }
            SettingValue::Fan { mode, rpm, gpu_rpm } => {
                if gpu_rpm.is_some() {
                    // Verify the device has a second fan zone before switching to Manual mode
                    command::get_fan_rpm(&self.inner, types::FanZone::Zone2)?;
                }
                command::set_fan_mode(&self.inner, mode)?;
                match (rpm, gpu_rpm) {
                    (Some(cpu), Some(gpu)) => {
                        command::set_fan_rpm_zone(&self.inner, types::FanZone::Zone1, cpu)?;
                        command::set_fan_rpm_zone(&self.inner, types::FanZone::Zone2, gpu)?;
                    }
                    (Some(rpm), None) => {
                        command::set_fan_rpm(&self.inner, rpm)?;
                    }
                    _ => {}
                }
            }
            SettingValue::MaxFanSpeed(mode) => {
                command::set_max_fan_speed_mode(&self.inner, mode)?;
            }
            SettingValue::KeyboardBrightness(brightness) => {
                if !self.supports("kbd-backlight") {
                    return Err(Error::FeatureNotSupported("kbd-backlight".to_string()));
                }
                command::set_keyboard_brightness(&self.inner, brightness)?;
            }
            SettingValue::KeyboardColor(color) => {
                if !self.supports("kbd-rgb") {
                    return Err(Error::FeatureNotSupported("kbd-rgb".to_string()));
                }
                command::set_keyboard_color(&self.inner, color)?;
            }
            SettingValue::KeyboardEffect(effect) => {
                if !self.supports("kbd-rgb") {
                    return Err(Error::FeatureNotSupported("kbd-rgb".to_string()));
                }
                if let Some(protocol) = self.inner.info.matrix_protocol {
                    command::set_keyboard_effect(&self.inner, protocol, effect)?;
                } else if command::probe_keyboard_effects(&self.inner, Some(effect)).is_none() {
                    // Fallback to standard protocol if probing returned None
                    command::set_keyboard_effect(
                        &self.inner,
                        types::MatrixProtocol::Standard,
                        effect,
                    )?;
                }
            }
            SettingValue::FnKeyMode(mode) => {
                if !self.supports("fn-key-row") {
                    return Err(Error::FeatureNotSupported("fn-key-row".to_string()));
                }
                command::set_fn_key_mode(&self.inner, mode)?;
            }
            SettingValue::LogoMode(mode) => {
                if !self.supports("lid-logo") {
                    return Err(Error::FeatureNotSupported("lid-logo".to_string()));
                }
                command::set_logo_mode(&self.inner, mode)?;
            }
            SettingValue::BatteryCare(care) => {
                if !self.supports("battery-care") {
                    return Err(Error::FeatureNotSupported("battery-care".to_string()));
                }
                command::set_battery_charge_limit(&self.inner, care)?;
            }
            SettingValue::BatteryHealth(_) => {
                return Err(Error::FeatureNotSupported(
                    "battery-health is read-only".to_string(),
                ));
            }
            SettingValue::OneTimeCharge(mode) => {
                if !self.supports("battery-care") {
                    return Err(Error::FeatureNotSupported("battery-care".to_string()));
                }
                command::set_one_time_charge(&self.inner, mode)?;
            }
            SettingValue::Charger(_) => {
                return Err(Error::FeatureNotSupported(
                    "charger is read-only".to_string(),
                ));
            }
            SettingValue::LightsAlwaysOn(lights) => {
                if !self.supports("lights-always-on") {
                    return Err(Error::FeatureNotSupported("lights-always-on".to_string()));
                }
                command::set_lights_always_on(&self.inner, lights)?;
            }
        }
        Ok(())
    }
}
