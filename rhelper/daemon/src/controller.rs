use librazer::command;
use librazer::device::Device;
use librazer::types::{FanMode, FanZone, PerfMode, PowerSource};
use log::{debug, info, warn};
use rhelper_core::{DaemonConfig, DeviceSnapshot, Request, Response};

/// Determines whether a power-source transition should trigger an automatic performance mode switch.
pub fn target_mode_for_transition(
    previous: Option<PowerSource>,
    current: PowerSource,
    config: &DaemonConfig,
) -> Option<PerfMode> {
    if !config.auto_switch_power_profile {
        return None;
    }
    let was_battery = previous.map(|p| p == PowerSource::Battery);
    let is_battery = current == PowerSource::Battery;

    // Only switch on an actual AC <-> Battery transition (or initial detection)
    if was_battery == Some(is_battery) {
        return None;
    }

    if is_battery {
        Some(config.battery_perf_mode)
    } else {
        Some(config.ac_perf_mode)
    }
}

pub struct DeviceController {
    device: Option<Device>,
    model_override: Option<String>,
    probed_features: Option<Vec<&'static str>>,
    firmware: Option<String>,
    fan_rpm_range: (u16, u16),
    last_power_source: Option<PowerSource>,
    pub config: DaemonConfig,
}

impl DeviceController {
    pub fn new(config: DaemonConfig) -> Self {
        let mut ctrl = Self {
            device: None,
            model_override: None,
            probed_features: None,
            firmware: None,
            fan_rpm_range: (2000, 5000),
            last_power_source: None,
            config,
        };
        ctrl.try_connect();
        ctrl
    }

    fn try_connect(&mut self) -> bool {
        if self.device.is_some() {
            return true;
        }
        match Device::detect() {
            Ok(dev) => {
                info!("Connected to {} (PID 0x{:04x})", dev.info.name, dev.info.pid);
                self.firmware = command::get_firmware_version(&dev)
                    .ok()
                    .map(|v| v.to_string());
                self.fan_rpm_range = command::get_fan_rpm_limits(&dev)
                    .map(|l| (l.min_rpm, l.max_rpm))
                    .unwrap_or(dev.info.fan_rpm_range);
                self.model_override = None;
                self.probed_features = None;
                self.device = Some(dev);
                true
            }
            Err(_) => match Device::detect_unrecognized() {
                Ok(probed) => {
                    info!(
                        "Connected to unrecognized Razer laptop {} (PID 0x{:04x})",
                        probed.model, probed.device.info.pid
                    );
                    self.firmware = command::get_firmware_version(&probed.device)
                        .ok()
                        .map(|v| v.to_string());
                    self.fan_rpm_range = probed.device.info.fan_rpm_range;
                    self.model_override = Some(probed.model);
                    self.probed_features = Some(probed.features);
                    self.device = Some(probed.device);
                    true
                }
                Err(e) => {
                    debug!("No Razer device connected yet: {}", e);
                    false
                }
            },
        }
    }

    fn features(&self, dev: &Device) -> Vec<String> {
        self.probed_features
            .as_deref()
            .unwrap_or(dev.info.features)
            .iter()
            .map(|s| s.to_string())
            .collect()
    }

    fn supports(&self, dev: &Device, feat: &str) -> bool {
        self.probed_features
            .as_deref()
            .unwrap_or(dev.info.features)
            .contains(&feat)
    }

    /// Polls power source (`0x078c`) and switches performance mode on AC ↔ Battery transitions.
    pub fn poll_power_source(&mut self) {
        if !self.try_connect() {
            return;
        }
        let dev = match self.device.as_ref() {
            Some(d) => d,
            None => return,
        };
        let current = match command::get_power_source(dev) {
            Ok(p) => p,
            Err(e) => {
                debug!("Power source poll failed: {}", e);
                return;
            }
        };

        if let Some(target_mode) =
            target_mode_for_transition(self.last_power_source, current, &self.config)
        {
            info!(
                "Power source changed ({:?} -> {:?}), auto-switching perf mode to {:?}",
                self.last_power_source, current, target_mode
            );
            if let Err(e) = command::set_perf_mode(dev, target_mode) {
                warn!("Failed to auto-switch perf mode to {:?}: {}", target_mode, e);
            }
        }
        self.last_power_source = Some(current);
    }

    /// Reads a full [`DeviceSnapshot`] from the EC.
    pub fn read_snapshot(&mut self) -> Result<DeviceSnapshot, String> {
        if !self.try_connect() {
            return Err("No Razer laptop detected".to_string());
        }
        let dev = self.device.as_ref().unwrap();

        let (perf_mode, fan_mode) = match command::get_perf_mode(dev) {
            Ok((p, f)) => (Some(p), Some(f)),
            Err(_) => (None, None),
        };

        let cpu_boost = if perf_mode == Some(PerfMode::Custom) {
            command::get_cpu_boost(dev).ok()
        } else {
            None
        };
        let gpu_boost = if perf_mode == Some(PerfMode::Custom) {
            command::get_gpu_boost(dev).ok()
        } else {
            None
        };
        let fan_rpm_target = if fan_mode == Some(FanMode::Manual) {
            command::get_fan_rpm(dev, FanZone::Zone1).ok()
        } else {
            None
        };

        let mut rpms = Vec::new();
        for zone in FanZone::ALL {
            if let Ok(r) = command::get_fan_rpm_actual(dev, zone) {
                rpms.push(r);
            }
        }
        let fan_rpm_actual = if rpms.is_empty() { None } else { Some(rpms) };

        let max_fan_speed = command::get_max_fan_speed_mode(dev).ok();
        let keyboard_brightness = if self.supports(dev, "kbd-backlight") {
            command::get_keyboard_brightness(dev).ok()
        } else {
            None
        };
        let fn_key_mode = if self.supports(dev, "fn-key-row") {
            command::get_fn_key_mode(dev).ok()
        } else {
            None
        };
        let logo_mode = if self.supports(dev, "lid-logo") {
            command::get_logo_mode(dev).ok()
        } else {
            None
        };
        let (battery_care, one_time_charge) = if self.supports(dev, "battery-care") {
            (
                command::get_battery_charge_limit(dev).ok(),
                command::get_one_time_charge(dev).ok(),
            )
        } else {
            (None, None)
        };
        let power_source = command::get_power_source(dev).ok();
        if let Some(ps) = power_source {
            self.last_power_source = Some(ps);
        }

        Ok(DeviceSnapshot {
            device_name: dev.info.name.to_string(),
            model: self
                .model_override
                .clone()
                .unwrap_or_else(|| dev.info.model_number_prefix.to_string()),
            pid: dev.info.pid,
            firmware: self.firmware.clone(),
            features: self.features(dev),
            supported_perf_modes: dev.info.perf_modes.to_vec(),
            exit_perf_mode_ac: dev.info.exit_perf_mode_ac,
            exit_perf_mode_battery: dev.info.exit_perf_mode_battery,
            fan_rpm_range: self.fan_rpm_range,
            perf_mode,
            fan_mode,
            fan_rpm_target,
            fan_rpm_actual,
            max_fan_speed,
            cpu_boost,
            gpu_boost,
            keyboard_brightness,
            fn_key_mode,
            logo_mode,
            battery_care,
            one_time_charge,
            power_source,
            config: self.config.clone(),
        })
    }

    /// Processes a single IPC [`Request`] and returns a [`Response`].
    pub fn handle_request(&mut self, request: Request) -> Response {
        if matches!(request, Request::Ping) {
            return Response::Pong;
        }

        if let Request::UpdateConfig { config } = request {
            self.config = config;
            if let Err(e) = self.config.save() {
                warn!("Failed to persist daemon config: {}", e);
            }
            return match self.read_snapshot() {
                Ok(snapshot) => Response::Status {
                    snapshot: Box::new(snapshot),
                },
                Err(message) => Response::Error { message },
            };
        }

        if !self.try_connect() {
            return Response::Error {
                message: "No Razer laptop detected".to_string(),
            };
        }

        let apply_result: Result<(), String> = {
            let dev = self.device.as_ref().unwrap();
            match request {
                Request::Ping | Request::UpdateConfig { .. } => Ok(()),
                Request::GetStatus => Ok(()),
                Request::SetPerfMode { mode } => {
                    command::set_perf_mode(dev, mode).map_err(|e| e.to_string())
                }
                Request::SetCpuBoost { boost } => {
                    command::set_cpu_boost(dev, boost).map_err(|e| e.to_string())
                }
                Request::SetGpuBoost { boost } => {
                    command::set_gpu_boost(dev, boost).map_err(|e| e.to_string())
                }
                Request::SetFan { mode, rpm, gpu_rpm } => {
                    if gpu_rpm.is_some() {
                        if let Err(e) = command::get_fan_rpm(dev, FanZone::Zone2) {
                            return Response::Error {
                                message: format!("GPU fan zone unavailable: {}", e),
                            };
                        }
                    }
                    command::set_fan_mode(dev, mode)
                        .and_then(|_| match (rpm, gpu_rpm) {
                            (Some(cpu), Some(gpu)) => {
                                command::set_fan_rpm_zone(dev, FanZone::Zone1, cpu)?;
                                command::set_fan_rpm_zone(dev, FanZone::Zone2, gpu)
                            }
                            (Some(rpm), None) => command::set_fan_rpm(dev, rpm),
                            _ => Ok(()),
                        })
                        .map_err(|e| e.to_string())
                }
                Request::SetMaxFanSpeed { mode } => {
                    command::set_max_fan_speed_mode(dev, mode).map_err(|e| e.to_string())
                }
                Request::SetKeyboardBrightness { brightness } => {
                    command::set_keyboard_brightness(dev, brightness).map_err(|e| e.to_string())
                }
                Request::SetKeyboardColor { color } => {
                    command::set_keyboard_color(dev, color).map_err(|e| e.to_string())
                }
                Request::SetFnKeyMode { mode } => {
                    command::set_fn_key_mode(dev, mode).map_err(|e| e.to_string())
                }
                Request::SetLogoMode { mode } => {
                    command::set_logo_mode(dev, mode).map_err(|e| e.to_string())
                }
                Request::SetBatteryCare { limit } => {
                    command::set_battery_charge_limit(dev, limit).map_err(|e| e.to_string())
                }
                Request::SetOneTimeCharge { mode } => {
                    command::set_one_time_charge(dev, mode).map_err(|e| e.to_string())
                }
                Request::RestoreExitMode => {
                    let on_battery = command::get_power_source(dev)
                        .ok()
                        .or(self.last_power_source)
                        == Some(PowerSource::Battery);
                    let mode = dev.info.exit_perf_mode(on_battery);
                    info!(
                        "Restoring descriptor exit mode {:?} (on_battery={})",
                        mode, on_battery
                    );
                    command::set_perf_mode(dev, mode).map_err(|e| e.to_string())
                }
            }
        };

        if let Err(message) = apply_result {
            return Response::Error { message };
        }

        match self.read_snapshot() {
            Ok(snapshot) => Response::Status {
                snapshot: Box::new(snapshot),
            },
            Err(message) => Response::Error { message },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_target_mode_for_transition() {
        let cfg = DaemonConfig {
            auto_switch_power_profile: true,
            ac_perf_mode: PerfMode::Performance,
            battery_perf_mode: PerfMode::BatterySaver,
            poll_interval_ms: 2000,
        };

        // Initial detection on battery -> BatterySaver
        assert_eq!(
            target_mode_for_transition(None, PowerSource::Battery, &cfg),
            Some(PerfMode::BatterySaver)
        );
        // Staying on battery -> no switch
        assert_eq!(
            target_mode_for_transition(Some(PowerSource::Battery), PowerSource::Battery, &cfg),
            None
        );
        // Battery -> USB-C -> Performance
        assert_eq!(
            target_mode_for_transition(Some(PowerSource::Battery), PowerSource::UsbC, &cfg),
            Some(PerfMode::Performance)
        );
        // USB-C -> Other AC adapter -> still AC, no switch
        assert_eq!(
            target_mode_for_transition(Some(PowerSource::UsbC), PowerSource::Other(0x01), &cfg),
            None
        );
        // AC -> Battery -> BatterySaver
        assert_eq!(
            target_mode_for_transition(Some(PowerSource::UsbC), PowerSource::Battery, &cfg),
            Some(PerfMode::BatterySaver)
        );

        // Disabled auto-switch -> never switches
        let disabled = DaemonConfig {
            auto_switch_power_profile: false,
            ..cfg
        };
        assert_eq!(
            target_mode_for_transition(Some(PowerSource::UsbC), PowerSource::Battery, &disabled),
            None
        );
    }
}
