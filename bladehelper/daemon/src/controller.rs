use bladehelper_core::{
    CachedHardwareProfile, DaemonConfig, DeviceSnapshot, HardwareCache, Request, Response,
};
use librazer::command;
use librazer::device::Device;
use librazer::feature;
use librazer::types::{FanMode, FanZone, LightsAlwaysOn, LogoMode, PerfMode, PowerSource, Rgb};
use log::{debug, info, warn};

/// Returns the lid logo mode to report to the UI: when suppressed on battery
/// (`disable_lid_logo_on_battery == true`), reports the user's saved AC preference
/// rather than the forced hardware `Off` state.
pub fn effective_lid_logo_mode(
    ec_mode: Option<LogoMode>,
    power_source: Option<PowerSource>,
    config: &DaemonConfig,
) -> Option<LogoMode> {
    if config.disable_lid_logo_on_battery && power_source == Some(PowerSource::Battery) {
        config.saved_lid_logo_mode.or(ec_mode)
    } else {
        ec_mode
    }
}

/// Returns `true` if a user-initiated `SetLogoMode` request should be deferred into
/// `saved_lid_logo_mode` rather than written to the EC (because the laptop is on battery
/// and `disable_lid_logo_on_battery` is active).
pub fn should_defer_lid_logo_change(
    power_source: Option<PowerSource>,
    config: &DaemonConfig,
) -> bool {
    config.disable_lid_logo_on_battery && power_source == Some(PowerSource::Battery)
}

/// Returns `true` when the EC device mode (`0x0084`) is in Synapse Driver mode (`0x03`)
/// and should be reset to Normal mode (`0x00`) so hardware `Fn` hotkeys work natively.
pub fn needs_normal_device_mode_reset(current: Option<LightsAlwaysOn>) -> bool {
    matches!(current, Some(LightsAlwaysOn::Enable))
}

/// Action to take for the lid logo light on a power-source transition.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LidLogoAction {
    /// Lid logo mode to write to the EC, if a change is needed.
    pub set_mode: Option<LogoMode>,
    /// Updated `saved_lid_logo_mode` to store in config.
    pub next_saved_mode: Option<LogoMode>,
}

/// Computes the lid logo action on an AC ↔ Battery transition when
/// `config.disable_lid_logo_on_battery` is enabled.
pub fn lid_logo_action_for_transition(
    previous: Option<PowerSource>,
    current: PowerSource,
    current_logo: Option<LogoMode>,
    config: &DaemonConfig,
) -> Option<LidLogoAction> {
    if !config.disable_lid_logo_on_battery {
        return None;
    }
    let was_battery = previous.map(|p| p == PowerSource::Battery);
    let is_battery = current == PowerSource::Battery;

    if was_battery == Some(is_battery) {
        return None;
    }

    if is_battery {
        let saved = config.saved_lid_logo_mode.or(current_logo);
        let set_mode = if current_logo == Some(LogoMode::Off) {
            None
        } else {
            Some(LogoMode::Off)
        };
        Some(LidLogoAction {
            set_mode,
            next_saved_mode: saved,
        })
    } else {
        Some(LidLogoAction {
            set_mode: config.saved_lid_logo_mode,
            next_saved_mode: None,
        })
    }
}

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

/// Returns the performance mode to restore after waking from sleep/hibernate, regardless
/// of whether the power source changed while suspended (since EC state may reset across sleep).
pub fn target_mode_for_resume(current: PowerSource, config: &DaemonConfig) -> Option<PerfMode> {
    if !config.auto_switch_power_profile {
        return None;
    }
    if current == PowerSource::Battery {
        Some(config.battery_perf_mode)
    } else {
        Some(config.ac_perf_mode)
    }
}

/// Computes the lid logo reconciliation action after waking from sleep/hibernate.
pub fn lid_logo_action_for_resume(
    current: PowerSource,
    current_logo: Option<LogoMode>,
    config: &DaemonConfig,
) -> Option<LidLogoAction> {
    if !config.disable_lid_logo_on_battery {
        return None;
    }
    if current == PowerSource::Battery {
        let saved = config.saved_lid_logo_mode.or(current_logo);
        let set_mode = if current_logo == Some(LogoMode::Off) {
            None
        } else {
            Some(LogoMode::Off)
        };
        Some(LidLogoAction {
            set_mode,
            next_saved_mode: saved,
        })
    } else {
        config.saved_lid_logo_mode.map(|prev| LidLogoAction {
            set_mode: Some(prev),
            next_saved_mode: None,
        })
    }
}

/// Action to take for keyboard RGB color and/or backlight brightness on a power-source
/// transition or resume. Only populated when configured in `daemon.toml`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyboardLightingAction {
    pub set_color: Option<Rgb>,
    pub set_brightness: Option<u8>,
}

/// Computes the keyboard RGB color & brightness to apply on an AC ↔ Battery transition.
/// Returns `None` if no transition occurred or if neither color nor brightness is configured
/// for the target power state (e.g. default Windows setups where these fields are unset).
pub fn keyboard_action_for_transition(
    previous: Option<PowerSource>,
    current: PowerSource,
    config: &DaemonConfig,
) -> Option<KeyboardLightingAction> {
    let was_battery = previous.map(|p| p == PowerSource::Battery);
    let is_battery = current == PowerSource::Battery;
    if was_battery == Some(is_battery) {
        return None;
    }
    keyboard_action_for_resume(current, config)
}

/// Computes the keyboard RGB color & brightness to reconcile for the given power source.
/// Invalid hex color strings are logged and ignored without blocking brightness updates.
pub fn keyboard_action_for_resume(
    current: PowerSource,
    config: &DaemonConfig,
) -> Option<KeyboardLightingAction> {
    let is_battery = current == PowerSource::Battery;
    let color_str = if is_battery {
        config.battery_keyboard_color.as_deref()
    } else {
        config.ac_keyboard_color.as_deref()
    };
    let set_color = color_str.and_then(|s| match s.parse::<Rgb>() {
        Ok(rgb) => Some(rgb),
        Err(e) => {
            warn!(
                "Ignoring invalid keyboard color '{}' in daemon.toml: {}",
                s, e
            );
            None
        }
    });
    let set_brightness = if is_battery {
        config.battery_keyboard_brightness
    } else {
        config.ac_keyboard_brightness
    };
    if set_color.is_none() && set_brightness.is_none() {
        None
    } else {
        Some(KeyboardLightingAction {
            set_color,
            set_brightness,
        })
    }
}

/// Resolves optional runtime-probed features (`fn-key-row`, `kbd-rgb`) by consulting:
/// 1. The static `descriptor_features` (always authoritative — never probed if already listed),
/// 2. The model-keyed [`HardwareCache`] (when `pid` and `firmware` match),
/// 3. Live probe closures (only for capabilities still missing / `None`).
///
/// Returns `(merged_features, cache_updated)` where `cache_updated` is `true` if the cache
/// was mutated and should be persisted to disk.
pub fn resolve_cached_features<FFn, FRgb>(
    model: &str,
    pid: u16,
    firmware: Option<&str>,
    descriptor_features: &[&'static str],
    cache: &mut HardwareCache,
    probe_fn_key_row: FFn,
    probe_kbd_rgb: FRgb,
) -> (Vec<&'static str>, bool)
where
    FFn: FnOnce() -> bool,
    FRgb: FnOnce() -> bool,
{
    let desc_has_fn = descriptor_features.contains(&feature::FNKEYROW);
    let desc_has_rgb = descriptor_features.contains(&feature::KBDRGB);

    let mut entry = cache
        .get_valid(model, pid, firmware)
        .cloned()
        .unwrap_or_else(|| CachedHardwareProfile {
            pid,
            firmware: firmware.map(str::to_string),
            fn_key_row: None,
            kbd_rgb: None,
        });
    let mut cache_updated = false;

    let add_fn = if desc_has_fn {
        false
    } else if let Some(cached) = entry.fn_key_row {
        cached
    } else {
        let probed = probe_fn_key_row();
        entry.fn_key_row = Some(probed);
        cache_updated = true;
        probed
    };

    let add_rgb = if desc_has_rgb {
        false
    } else if let Some(cached) = entry.kbd_rgb {
        cached
    } else {
        let probed = probe_kbd_rgb();
        entry.kbd_rgb = Some(probed);
        cache_updated = true;
        probed
    };

    if cache_updated {
        cache.upsert(model.to_string(), entry);
    }

    let merged = librazer::probe::merge_extra_features(descriptor_features, add_fn, add_rgb);
    (merged, cache_updated)
}

pub struct DeviceController {
    device: Option<Device>,
    model_override: Option<String>,
    probed_features: Option<Vec<&'static str>>,
    firmware: Option<String>,
    fan_rpm_range: (u16, u16),
    last_power_source: Option<PowerSource>,
    paused: bool,
    suspended: bool,
    hardware_cache: HardwareCache,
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
            paused: false,
            suspended: false,
            hardware_cache: HardwareCache::load(),
            config,
        };
        ctrl.try_connect();
        ctrl.reconcile_state("startup");
        ctrl
    }

    /// Creates a controller without probing hardware (for unit testing state transitions).
    pub fn new_unconnected(config: DaemonConfig) -> Self {
        Self {
            device: None,
            model_override: None,
            probed_features: None,
            firmware: None,
            fan_rpm_range: (2000, 5000),
            last_power_source: None,
            paused: false,
            suspended: false,
            hardware_cache: HardwareCache::default(),
            config,
        }
    }

    /// Returns `true` when the daemon has backed off into inert standby mode (after UI Exit).
    pub fn is_paused(&self) -> bool {
        self.paused
    }

    /// Returns `true` when the system is currently suspended in S0 Modern Standby / sleep.
    pub fn is_suspended(&self) -> bool {
        self.suspended
    }

    /// Returns `true` whenever the daemon should be completely inert (either paused by UI Exit
    /// or suspended in S0 sleep), avoiding all USB HID traffic and EC mutations.
    pub fn is_inert(&self) -> bool {
        self.paused || self.suspended
    }

    /// Marks the controller as paused/inert and releases any open USB HID device handle.
    pub fn enter_paused_mode(&mut self) {
        self.paused = true;
        self.device = None;
    }

    /// Re-enables daemon control if it was paused. Returns `true` if transitioning from paused to active.
    pub fn resume_from_paused(&mut self) -> bool {
        if self.paused {
            self.paused = false;
            true
        } else {
            false
        }
    }

    fn try_connect(&mut self) -> bool {
        if self.device.is_some() {
            return true;
        }
        match Device::detect() {
            Ok(mut dev) => {
                info!(
                    "Connected to {} (PID 0x{:04x})",
                    dev.info.name, dev.info.pid
                );
                self.firmware = command::get_firmware_version(&dev)
                    .ok()
                    .map(|v| v.to_string());
                self.fan_rpm_range = command::get_fan_rpm_limits(&dev)
                    .map(|l| (l.min_rpm, l.max_rpm))
                    .unwrap_or(dev.info.fan_rpm_range);
                dev.info.fan_rpm_range = self.fan_rpm_range;
                let (augmented, cache_updated) = resolve_cached_features(
                    dev.info.model_number_prefix,
                    dev.info.pid,
                    self.firmware.as_deref(),
                    dev.info.features,
                    &mut self.hardware_cache,
                    || command::get_fn_key_mode(&dev).is_ok(),
                    || librazer::probe::has_hid_lamparray_for_pid(dev.info.pid),
                );
                if cache_updated {
                    if let Err(e) = self.hardware_cache.save() {
                        warn!("Failed to save hardware capability cache: {}", e);
                    }
                }
                self.probed_features = if augmented.len() > dev.info.features.len() {
                    info!(
                        "Additional features for {} ({}): {:?}",
                        dev.info.name,
                        if cache_updated { "probed" } else { "cached" },
                        &augmented[dev.info.features.len()..]
                    );
                    Some(augmented)
                } else {
                    None
                };
                self.model_override = None;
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
                    let (augmented, cache_updated) = resolve_cached_features(
                        &probed.model,
                        probed.device.info.pid,
                        self.firmware.as_deref(),
                        &probed.features,
                        &mut self.hardware_cache,
                        || command::get_fn_key_mode(&probed.device).is_ok(),
                        || librazer::probe::has_hid_lamparray_for_pid(probed.device.info.pid),
                    );
                    if cache_updated {
                        if let Err(e) = self.hardware_cache.save() {
                            warn!("Failed to save hardware capability cache: {}", e);
                        }
                    }
                    self.model_override = Some(probed.model);
                    self.probed_features = Some(augmented);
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

    /// Polls power source (`0x078c`) and switches performance mode / lid logo on AC ↔ Battery transitions.
    pub fn poll_power_source(&mut self) {
        if self.is_inert() {
            debug!(
                "Ignoring power-source event while daemon is inert (paused={}, suspended={})",
                self.paused, self.suspended
            );
            return;
        }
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
                debug!(
                    "Power source read failed ({}); dropping stale HID handle",
                    e
                );
                self.device = None;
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
                warn!(
                    "Failed to auto-switch perf mode to {:?}: {}",
                    target_mode, e
                );
                let fallback = dev.info.exit_perf_mode(current == PowerSource::Battery);
                if target_mode != fallback {
                    info!("Falling back to {:?} on {:?} power", fallback, current);
                    let _ = command::set_perf_mode(dev, fallback);
                }
            }
        }

        if self.supports(dev, "lid-logo") {
            let current_logo = command::get_logo_mode(dev).ok();
            if let Some(action) = lid_logo_action_for_transition(
                self.last_power_source,
                current,
                current_logo,
                &self.config,
            ) {
                let mut ec_ok = true;
                if let Some(mode) = action.set_mode {
                    info!(
                        "Power source changed ({:?} -> {:?}), setting lid logo to {:?}",
                        self.last_power_source, current, mode
                    );
                    if let Err(e) = command::set_logo_mode(dev, mode) {
                        warn!("Failed to update lid logo to {:?}: {}", mode, e);
                        ec_ok = false;
                    }
                }
                if (ec_ok || action.next_saved_mode.is_some())
                    && self.config.saved_lid_logo_mode != action.next_saved_mode
                {
                    self.config.saved_lid_logo_mode = action.next_saved_mode;
                    if let Err(e) = self.config.save() {
                        warn!("Failed to persist saved lid logo mode: {}", e);
                    }
                }
            }
        }

        if let Some(action) =
            keyboard_action_for_transition(self.last_power_source, current, &self.config)
        {
            self.apply_keyboard_action(dev, action, "power transition");
        }
        self.last_power_source = Some(current);
    }

    fn apply_keyboard_action(&self, dev: &Device, action: KeyboardLightingAction, context: &str) {
        if let Some(color) = action.set_color {
            if self.supports(dev, "kbd-rgb") {
                info!("Setting keyboard color to {} on {}", color, context);
                if let Err(e) = command::set_keyboard_color(dev, color) {
                    warn!(
                        "Failed to set keyboard color {} on {}: {}",
                        color, context, e
                    );
                }
            } else {
                debug!(
                    "Skipping configured keyboard color {} on {}: device does not support kbd-rgb",
                    color, context
                );
            }
        }
        if let Some(brightness) = action.set_brightness {
            if self.supports(dev, "kbd-backlight") {
                info!(
                    "Setting keyboard brightness to {} on {}",
                    brightness, context
                );
                if let Err(e) = command::set_keyboard_brightness(dev, brightness) {
                    warn!(
                        "Failed to set keyboard brightness {} on {}: {}",
                        brightness, context, e
                    );
                }
            } else {
                debug!(
                    "Skipping configured keyboard brightness {} on {}: device does not support kbd-backlight",
                    brightness, context
                );
            }
        }
    }

    fn ensure_normal_mode(dev: &Device, reason: &str) {
        match command::ensure_normal_device_mode(dev) {
            Ok(true) => {
                info!(
                    "Razer EC was in Driver mode (0x03) on {}; switched to Normal mode (0x00)",
                    reason
                );
            }
            Ok(false) => {
                debug!("Razer EC already in Normal mode (0x00) on {}", reason);
            }
            Err(e) => {
                debug!(
                    "Could not ensure Normal device mode (0x0084/0x0004) on {} (ignored): {}",
                    reason, e
                );
            }
        }
    }

    /// Reconciles all daemon-managed EC states (Normal device mode, performance mode for
    /// the current power source, and lid logo state) on startup or after waking from sleep/hibernate.
    pub fn reconcile_state(&mut self, reason: &str) {
        if self.is_inert() {
            debug!(
                "Skipping {} state reconciliation while daemon is inert (paused={}, suspended={})",
                reason, self.paused, self.suspended
            );
            return;
        }
        if !self.try_connect() {
            debug!(
                "Skipping {} state reconciliation: no Razer device connected",
                reason
            );
            return;
        }
        let dev = match self.device.as_ref() {
            Some(d) => d,
            None => return,
        };
        Self::ensure_normal_mode(dev, reason);
        let current = match command::get_power_source(dev) {
            Ok(p) => p,
            Err(e) => {
                warn!("Failed to read power source during {}: {}", reason, e);
                self.device = None;
                return;
            }
        };

        if let Some(target_mode) = target_mode_for_resume(current, &self.config) {
            info!(
                "Reconciling perf mode {:?} on {} (power_source={:?})",
                target_mode, reason, current
            );
            if let Err(e) = command::set_perf_mode(dev, target_mode) {
                warn!(
                    "Failed to reconcile perf mode {:?} on {}: {}",
                    target_mode, reason, e
                );
                let fallback = dev.info.exit_perf_mode(current == PowerSource::Battery);
                if target_mode != fallback {
                    info!("Falling back to {:?} on {}", fallback, reason);
                    let _ = command::set_perf_mode(dev, fallback);
                }
            }
        }

        if self.supports(dev, "lid-logo") {
            let current_logo = command::get_logo_mode(dev).ok();
            if let Some(action) = lid_logo_action_for_resume(current, current_logo, &self.config) {
                let mut ec_ok = true;
                if let Some(mode) = action.set_mode {
                    info!(
                        "Reconciling lid logo {:?} on {} (power_source={:?})",
                        mode, reason, current
                    );
                    if let Err(e) = command::set_logo_mode(dev, mode) {
                        warn!(
                            "Failed to reconcile lid logo {:?} on {}: {}",
                            mode, reason, e
                        );
                        ec_ok = false;
                    }
                }
                if (ec_ok || action.next_saved_mode.is_some())
                    && self.config.saved_lid_logo_mode != action.next_saved_mode
                {
                    self.config.saved_lid_logo_mode = action.next_saved_mode;
                    if let Err(e) = self.config.save() {
                        warn!("Failed to persist saved lid logo mode on {}: {}", reason, e);
                    }
                }
            }
        }

        if let Some(action) = keyboard_action_for_resume(current, &self.config) {
            self.apply_keyboard_action(dev, action, reason);
        }
        self.last_power_source = Some(current);
    }

    /// Places the controller into inert standby when entering S0 Modern Standby / sleep:
    /// drops the USB HID device handle cleanly without sending any EC packets so the USB
    /// controller can power down, and suppresses all daemon activity until system resume.
    pub fn handle_system_suspend(&mut self) {
        info!("System entering sleep/S0 standby; releasing USB HID handle and going inert");
        self.suspended = true;
        self.device = None;
    }

    /// Reconnects to the USB HID device and restores configured EC states (performance mode
    /// and lid logo) after waking from sleep, Modern Standby, or hibernate.
    pub fn handle_system_resume(&mut self) {
        self.suspended = false;
        if self.paused {
            debug!("Ignoring system resume while daemon is paused by UI exit");
            return;
        }
        info!("System resumed from sleep/hibernate; reconnecting and restoring EC state");
        // Drop potentially stale USB HID handle across sleep/hibernate
        self.device = None;
        self.reconcile_state("resume");
    }

    /// Restores the connected laptop descriptor's exit performance mode for the current
    /// power source (matching Razer Synapse exit behavior, used on both tray Exit and
    /// graceful daemon/service shutdown).
    pub fn restore_exit_mode(&mut self) -> Result<(), String> {
        if self.paused {
            debug!("Daemon already paused/inert; skipping duplicate exit mode restore");
            return Ok(());
        }
        if !self.try_connect() {
            return Err("No Razer laptop detected".to_string());
        }
        let dev = self.device.as_ref().unwrap();
        Self::ensure_normal_mode(dev, "shutdown");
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

        let fan_rpm_actual = None;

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
        let ec_logo_mode = if self.supports(dev, "lid-logo") {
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
        if perf_mode.is_none() && power_source.is_none() {
            warn!("Core EC reads failed; dropping stale USB HID handle");
            self.device = None;
            return Err("Lost connection to Razer laptop EC".to_string());
        }
        if let Some(ps) = power_source {
            self.last_power_source = Some(ps);
        }
        let logo_mode = effective_lid_logo_mode(ec_logo_mode, power_source, &self.config);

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

        if matches!(request, Request::RestoreExitMode) {
            let res = self.restore_exit_mode();
            self.enter_paused_mode();
            info!("BladeHelper UI exited; daemon backed off into inert mode until UI restarts");
            return match res {
                Ok(()) => Response::Pong,
                Err(message) => Response::Error { message },
            };
        }

        if matches!(request, Request::ResumeControl) {
            if self.resume_from_paused() {
                info!("BladeHelper UI started; re-enabling daemon control");
                self.reconcile_state("ui resume");
            }
            return match self.read_snapshot() {
                Ok(snapshot) => Response::Status {
                    snapshot: Box::new(snapshot),
                },
                Err(message) => Response::Error { message },
            };
        }

        if self.is_inert() {
            let reason = if self.suspended {
                "System is suspended; daemon is inert until resume"
            } else {
                "Daemon is paused; start BladeHelper UI to re-enable control"
            };
            return Response::Error {
                message: reason.to_string(),
            };
        }

        if let Request::UpdateConfig { mut config } = request {
            let was_disable_lid = self.config.disable_lid_logo_on_battery;
            // Preserve daemon-managed / optional TOML-only fields unless explicitly provided
            if config.saved_lid_logo_mode.is_none() {
                config.saved_lid_logo_mode = self.config.saved_lid_logo_mode;
            }
            if config.ac_keyboard_color.is_none() {
                config.ac_keyboard_color = self.config.ac_keyboard_color.clone();
            }
            if config.battery_keyboard_color.is_none() {
                config.battery_keyboard_color = self.config.battery_keyboard_color.clone();
            }
            if config.ac_keyboard_brightness.is_none() {
                config.ac_keyboard_brightness = self.config.ac_keyboard_brightness;
            }
            if config.battery_keyboard_brightness.is_none() {
                config.battery_keyboard_brightness = self.config.battery_keyboard_brightness;
            }
            self.config = config;

            if self.try_connect() {
                let dev = self.device.as_ref().unwrap();
                if self.supports(dev, "lid-logo") {
                    let on_battery = command::get_power_source(dev)
                        .ok()
                        .or(self.last_power_source)
                        == Some(PowerSource::Battery);

                    if !was_disable_lid && self.config.disable_lid_logo_on_battery && on_battery {
                        // Just enabled while already on battery: save current mode & turn off
                        if let Ok(cur_logo) = command::get_logo_mode(dev) {
                            if self.config.saved_lid_logo_mode.is_none() {
                                self.config.saved_lid_logo_mode = Some(cur_logo);
                            }
                            if cur_logo != LogoMode::Off {
                                info!(
                                    "Disabling lid logo on battery (saved previous mode {:?})",
                                    cur_logo
                                );
                                let _ = command::set_logo_mode(dev, LogoMode::Off);
                            }
                        }
                    } else if was_disable_lid && !self.config.disable_lid_logo_on_battery {
                        // Just disabled: restore saved lid logo mode if we had turned it off
                        if let Some(prev) = self.config.saved_lid_logo_mode.take() {
                            if on_battery {
                                info!("Restoring previous lid logo mode {:?}", prev);
                                let _ = command::set_logo_mode(dev, prev);
                            }
                        }
                    }
                }
            } else if was_disable_lid && !self.config.disable_lid_logo_on_battery {
                // Disconnected when unchecked: clear stale saved preference
                self.config.saved_lid_logo_mode = None;
            }

            match self.config.save() {
                Ok(()) => info!(
                    "Committed settings to {}: ac={:?}, battery={:?}, auto_switch={}, disable_lid_logo_on_battery={}",
                    DaemonConfig::default_path()
                        .map(|p| p.display().to_string())
                        .unwrap_or_else(|| "<unknown>".to_string()),
                    self.config.ac_perf_mode,
                    self.config.battery_perf_mode,
                    self.config.auto_switch_power_profile,
                    self.config.disable_lid_logo_on_battery,
                ),
                Err(e) => warn!("Failed to persist daemon config: {}", e),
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

        if let Request::SetLogoMode { mode } = request {
            let dev = self.device.as_ref().unwrap();
            let current_ps = command::get_power_source(dev)
                .ok()
                .or(self.last_power_source);
            if should_defer_lid_logo_change(current_ps, &self.config) {
                info!(
                    "On battery with disable_lid_logo_on_battery enabled; saving lid logo preference {:?} without turning hardware on",
                    mode
                );
                let _ = command::set_logo_mode(dev, LogoMode::Off);
                self.config.saved_lid_logo_mode = Some(mode);
                if let Err(e) = self.config.save() {
                    warn!("Failed to persist saved lid logo preference: {}", e);
                }
                return match self.read_snapshot() {
                    Ok(snapshot) => Response::Status {
                        snapshot: Box::new(snapshot),
                    },
                    Err(message) => Response::Error { message },
                };
            }
        }

        let clear_saved_logo = matches!(request, Request::SetLogoMode { .. });
        let apply_result: Result<(), String> = {
            let dev = self.device.as_ref().unwrap();
            match &request {
                Request::Ping
                | Request::UpdateConfig { .. }
                | Request::RestoreExitMode
                | Request::ResumeControl => Ok(()),
                Request::GetStatus => Ok(()),
                Request::SetPerfMode { mode } => {
                    command::set_perf_mode(dev, *mode).map_err(|e| e.to_string())
                }
                Request::SetCpuBoost { boost } => {
                    command::set_cpu_boost(dev, *boost).map_err(|e| e.to_string())
                }
                Request::SetGpuBoost { boost } => {
                    command::set_gpu_boost(dev, *boost).map_err(|e| e.to_string())
                }
                Request::SetFan { mode, rpm, gpu_rpm } => {
                    if gpu_rpm.is_some() {
                        if let Err(e) = command::get_fan_rpm(dev, FanZone::Zone2) {
                            return Response::Error {
                                message: format!("GPU fan zone unavailable: {}", e),
                            };
                        }
                    }
                    command::set_fan_mode(dev, *mode)
                        .and_then(|_| match (*rpm, *gpu_rpm) {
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
                    command::set_max_fan_speed_mode(dev, *mode).map_err(|e| e.to_string())
                }
                Request::SetKeyboardBrightness { brightness } => {
                    command::set_keyboard_brightness(dev, *brightness).map_err(|e| e.to_string())
                }
                Request::SetKeyboardColor { color } => {
                    command::set_keyboard_color(dev, *color).map_err(|e| e.to_string())
                }
                Request::SetFnKeyMode { mode } => {
                    command::set_fn_key_mode(dev, *mode).map_err(|e| e.to_string())
                }
                Request::SetLogoMode { mode } => {
                    command::set_logo_mode(dev, *mode).map_err(|e| e.to_string())
                }
                Request::SetBatteryCare { limit } => {
                    command::set_battery_charge_limit(dev, *limit).map_err(|e| e.to_string())
                }
                Request::SetOneTimeCharge { mode } => {
                    command::set_one_time_charge(dev, *mode).map_err(|e| e.to_string())
                }
            }
        };

        if let Err(message) = apply_result {
            warn!("Failed to commit setting change {:?}: {}", request, message);
            return Response::Error { message };
        }

        if !matches!(request, Request::GetStatus | Request::Ping) {
            info!("Committed setting change: {:?}", request);
        }

        if clear_saved_logo && self.config.saved_lid_logo_mode.is_some() {
            self.config.saved_lid_logo_mode = None;
            let _ = self.config.save();
        }

        match self.read_snapshot() {
            Ok(snapshot) => Response::Status {
                snapshot: Box::new(snapshot),
            },
            Err(message) => Response::Error { message },
        }
    }
}
