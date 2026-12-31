use crate::display_switch::DisplaySwitchWorker;
use bladehelper_core::{
    is_dynamic_lighting_enabled_for_pid, CachedHardwareProfile, DaemonConfig, DeviceSnapshot,
    DisplayRefreshTarget, HardwareCache, Request, Response,
};
use librazer::command;
use librazer::device::Device;
use librazer::feature;
use librazer::types::{
    FanMode, FanZone, KeyboardEffect, KeyboardEffectKind, LightsAlwaysOn, LogoMode, MatrixProtocol,
    PerfMode, PowerSource, Rgb,
};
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

/// Determines whether the EC's live performance mode has drifted away from the configured
/// mode for `current` power source (e.g. after a Modern Standby `506`/`507` lid-open cycle or
/// a brief USB-C unplug/replug / PD renegotiation that caused EC firmware to reset to its
/// default `Performance` mode). Returns `Some(target_mode)` only when `auto_switch_power_profile`
/// is enabled and the EC is not already in `target_mode` (preserving Manual fan RPM when no
/// drift occurred).
pub fn target_mode_for_drift(
    current: PowerSource,
    live_perf_mode: Option<PerfMode>,
    config: &DaemonConfig,
) -> Option<PerfMode> {
    let expected = target_mode_for_resume(current, config)?;
    if live_perf_mode == Some(expected) {
        None
    } else {
        Some(expected)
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

/// Computes the target display refresh tier on an AC ↔ Battery transition when
/// `config.switch_refresh_rate_on_battery` is enabled.
///
/// Only triggers on an actual AC ↔ Battery transition (or initial detection), leaving
/// same-side power changes (e.g. AC ↔ USB-C) untouched.
pub fn display_refresh_for_transition(
    previous: Option<PowerSource>,
    current: PowerSource,
    config: &DaemonConfig,
) -> Option<DisplayRefreshTarget> {
    if !config.switch_refresh_rate_on_battery {
        return None;
    }
    let was_battery = previous.map(|p| p == PowerSource::Battery);
    let is_battery = current == PowerSource::Battery;
    if was_battery == Some(is_battery) {
        return None;
    }
    Some(if is_battery {
        DisplayRefreshTarget::Min
    } else {
        DisplayRefreshTarget::Max
    })
}

/// Computes the target display refresh tier to reconcile on startup or system resume
/// when `config.switch_refresh_rate_on_battery` is enabled.
pub fn display_refresh_for_resume(
    current: PowerSource,
    config: &DaemonConfig,
) -> Option<DisplayRefreshTarget> {
    if !config.switch_refresh_rate_on_battery {
        return None;
    }
    Some(if current == PowerSource::Battery {
        DisplayRefreshTarget::Min
    } else {
        DisplayRefreshTarget::Max
    })
}

/// Computes the immediate display refresh action when `switch_refresh_rate_on_battery`
/// is toggled in `UpdateConfig`:
/// - Newly enabled while on battery → immediately switch down to `Min` (e.g. 60Hz).
/// - Newly disabled while on battery → immediately restore `Max` (e.g. 120Hz).
/// - Unchanged or currently on AC → no immediate forced switch.
pub fn display_refresh_for_config_toggle(
    was_enabled: bool,
    now_enabled: bool,
    power_source: Option<PowerSource>,
) -> Option<DisplayRefreshTarget> {
    if was_enabled == now_enabled || power_source != Some(PowerSource::Battery) {
        return None;
    }
    Some(if now_enabled {
        DisplayRefreshTarget::Min
    } else {
        DisplayRefreshTarget::Max
    })
}

/// Action to take for keyboard RGB effect and/or backlight brightness on a power-source
/// transition, performance mode change, or resume. Only populated when configured in `daemon.toml`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyboardLightingAction {
    pub set_effect: Option<KeyboardEffect>,
    pub set_brightness: Option<u8>,
}

/// Resolves the desired [`KeyboardEffect`] for the given power source and performance mode
/// according to the configuration precedence:
/// 1. `mode_keyboard_effects[perf_mode]`
/// 2. `ac_keyboard_effect` / `battery_keyboard_effect`
/// 3. `keyboard_effect` (user-selected UI effect)
/// 4. Legacy `ac_keyboard_color` / `battery_keyboard_color` (as `Static`)
/// 5. `None` (leave keyboard RGB untouched so Windows Dynamic Lighting remains in control)
pub fn resolve_keyboard_effect(
    current: PowerSource,
    perf_mode: Option<PerfMode>,
    config: &DaemonConfig,
) -> Option<KeyboardEffect> {
    if let Some(mode) = perf_mode {
        if let Some(effect) = config.mode_keyboard_effects.get(&mode) {
            return Some(*effect);
        }
    }

    let is_battery = current == PowerSource::Battery;
    let power_effect = if is_battery {
        config.battery_keyboard_effect
    } else {
        config.ac_keyboard_effect
    };
    if let Some(effect) = power_effect {
        return Some(effect);
    }

    if let Some(effect) = config.keyboard_effect {
        return Some(effect);
    }

    let color_str = if is_battery {
        config.battery_keyboard_color.as_deref()
    } else {
        config.ac_keyboard_color.as_deref()
    };
    color_str.and_then(|s| match s.parse::<Rgb>() {
        Ok(color) => Some(KeyboardEffect::Static { color }),
        Err(e) => {
            warn!(
                "Ignoring invalid keyboard color '{}' in daemon.toml: {}",
                s, e
            );
            None
        }
    })
}

/// Computes the keyboard RGB effect & brightness to apply on an AC ↔ Battery transition.
/// Returns `None` if no transition occurred or if neither effect nor brightness is configured
/// for the target power state (e.g. default Windows setups where these fields are unset).
pub fn keyboard_action_for_transition(
    previous: Option<PowerSource>,
    current: PowerSource,
    perf_mode: Option<PerfMode>,
    config: &DaemonConfig,
) -> Option<KeyboardLightingAction> {
    let was_battery = previous.map(|p| p == PowerSource::Battery);
    let is_battery = current == PowerSource::Battery;
    if was_battery == Some(is_battery) {
        return None;
    }
    keyboard_action_for_resume(current, perf_mode, config)
}

/// Computes the keyboard RGB effect & brightness to reconcile for the given power source
/// and performance mode.
pub fn keyboard_action_for_resume(
    current: PowerSource,
    perf_mode: Option<PerfMode>,
    config: &DaemonConfig,
) -> Option<KeyboardLightingAction> {
    let is_battery = current == PowerSource::Battery;
    let set_effect = resolve_keyboard_effect(current, perf_mode, config);
    let set_brightness = if is_battery {
        config.battery_keyboard_brightness
    } else {
        config.ac_keyboard_brightness
    };
    if set_effect.is_none() && set_brightness.is_none() {
        None
    } else {
        Some(KeyboardLightingAction {
            set_effect,
            set_brightness,
        })
    }
}

/// Resolves cached or descriptor-provided keyboard matrix protocol and supported effects,
/// invoking `probe_effects` at most once when `allow_probe` is `true` and neither the
/// descriptor nor the hardware cache contains them yet.
#[allow(clippy::too_many_arguments)]
pub fn resolve_cached_keyboard_effects<FProbe>(
    model: &str,
    pid: u16,
    firmware: Option<&str>,
    descriptor_protocol: Option<MatrixProtocol>,
    descriptor_effects: Option<&'static [KeyboardEffectKind]>,
    allow_probe: bool,
    cache: &mut HardwareCache,
    probe_effects: FProbe,
) -> (
    Option<MatrixProtocol>,
    Option<Vec<KeyboardEffectKind>>,
    bool,
)
where
    FProbe: FnOnce() -> Option<(MatrixProtocol, Vec<KeyboardEffectKind>)>,
{
    if let (Some(proto), Some(effects)) = (descriptor_protocol, descriptor_effects) {
        return (Some(proto), Some(effects.to_vec()), false);
    }

    if let Some(entry) = cache.get_valid(model, pid, firmware) {
        if let (Some(proto), Some(effects)) =
            (entry.matrix_protocol, entry.keyboard_effects.clone())
        {
            return (Some(proto), Some(effects), false);
        }
    }

    if !allow_probe {
        return (None, None, false);
    }

    let Some((proto, effects)) = probe_effects() else {
        return (None, None, false);
    };

    let mut entry = cache
        .get_valid(model, pid, firmware)
        .cloned()
        .unwrap_or_else(|| CachedHardwareProfile {
            pid,
            firmware: firmware.map(str::to_string),
            fn_key_row: None,
            kbd_rgb: None,
            matrix_protocol: None,
            keyboard_effects: None,
        });
    entry.matrix_protocol = Some(proto);
    entry.keyboard_effects = Some(effects.clone());
    cache.upsert(model.to_string(), entry);
    (Some(proto), Some(effects), true)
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
            matrix_protocol: None,
            keyboard_effects: None,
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
    matrix_protocol: Option<MatrixProtocol>,
    supported_keyboard_effects: Option<Vec<KeyboardEffectKind>>,
    firmware: Option<String>,
    fan_rpm_range: (u16, u16),
    last_power_source: Option<PowerSource>,
    display_worker: DisplaySwitchWorker,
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
            matrix_protocol: None,
            supported_keyboard_effects: None,
            firmware: None,
            fan_rpm_range: (2000, 5000),
            last_power_source: None,
            display_worker: DisplaySwitchWorker::start(),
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
        Self::new_unconnected_with_display_mock(config, false)
    }

    /// Creates an unconnected controller with a configurable mock display worker
    /// (for unit testing deferred/retry display refresh state machines).
    pub fn new_unconnected_with_display_mock(config: DaemonConfig, mock_defer: bool) -> Self {
        Self {
            device: None,
            model_override: None,
            probed_features: None,
            matrix_protocol: None,
            supported_keyboard_effects: None,
            firmware: None,
            fan_rpm_range: (2000, 5000),
            last_power_source: None,
            display_worker: DisplaySwitchWorker::new_mock(mock_defer),
            paused: false,
            suspended: false,
            hardware_cache: HardwareCache::default(),
            config,
        }
    }

    /// Returns `true` if a deferred/failed display refresh switch is waiting for retry.
    pub fn has_pending_display_refresh(&self) -> bool {
        self.display_worker.has_pending_retry()
    }

    /// Returns the display refresh targets scheduled in test mock mode.
    pub fn recorded_display_targets(&self) -> Vec<DisplayRefreshTarget> {
        self.display_worker.recorded_targets()
    }

    /// Seeds `last_power_source` in unit tests without touching USB hardware.
    pub fn set_last_power_source_for_test(&mut self, power_source: Option<PowerSource>) {
        self.last_power_source = power_source;
    }

    /// Schedules a display refresh target on the worker in unit tests.
    pub fn schedule_display_refresh_for_test(
        &self,
        target: DisplayRefreshTarget,
        retry_on_failure: bool,
    ) {
        self.display_worker.schedule(target, retry_on_failure);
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

    /// Drops any open USB HID handle and resets connection-scoped cached EC state so the
    /// next reconnect/resume starts cleanly and reconciles hardware effects.
    fn drop_device(&mut self) {
        self.device = None;
        self.matrix_protocol = None;
        self.supported_keyboard_effects = None;
    }

    /// Marks the controller as paused/inert and releases any open USB HID device handle.
    pub fn enter_paused_mode(&mut self) {
        self.paused = true;
        self.display_worker.clear_retries();
        self.drop_device();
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
                self.resolve_keyboard_effects(false);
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
                    self.resolve_keyboard_effects(false);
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

    /// Resolves `matrix_protocol` and `supported_keyboard_effects` from the static descriptor,
    /// `hardware_cache.toml`, or (when `allow_live_probe` is `true` and Windows Dynamic Lighting
    /// is disabled for this PID) a one-time flicker-free hardware probe.
    fn resolve_keyboard_effects(&mut self, allow_live_probe: bool) {
        let Some(dev) = self.device.as_ref() else {
            return;
        };
        if !self.supports(dev, feature::KBDRGB) {
            self.matrix_protocol = None;
            self.supported_keyboard_effects = None;
            return;
        }

        let model = self
            .model_override
            .clone()
            .unwrap_or_else(|| dev.info.model_number_prefix.to_string());
        let pid = dev.info.pid;
        let desc_proto = dev.info.matrix_protocol;
        let desc_effects = dev.info.keyboard_effects;
        let dl_active = is_dynamic_lighting_enabled_for_pid(pid);
        let can_probe = allow_live_probe && !dl_active;
        let restore_eff = {
            let ps = command::get_power_source(dev)
                .ok()
                .or(self.last_power_source)
                .unwrap_or(PowerSource::Ac(200));
            let pm = command::get_perf_mode(dev).ok().map(|(p, _)| p);
            resolve_keyboard_effect(ps, pm, &self.config)
        };

        let (proto, effects, cache_updated) = resolve_cached_keyboard_effects(
            &model,
            pid,
            self.firmware.as_deref(),
            desc_proto,
            desc_effects,
            can_probe,
            &mut self.hardware_cache,
            || command::probe_keyboard_effects(dev, restore_eff),
        );
        if cache_updated {
            info!(
                "Probed keyboard RGB effects for {} ({:?}): {:?}",
                model, proto, effects
            );
            if let Err(e) = self.hardware_cache.save() {
                warn!("Failed to save hardware capability cache: {}", e);
            }
        }
        if proto.is_some() {
            self.matrix_protocol = proto;
        }
        if effects.is_some() {
            self.supported_keyboard_effects = effects;
        }
    }

    /// Polls power source (`0x078c`) and switches performance mode / lid logo on AC ↔ Battery
    /// transitions or reconciles EC drift on power reconfigurations (e.g., dual-charger or
    /// USB-C PD handoffs).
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
        let current = match self.device.as_ref().map(command::get_power_source) {
            Some(Ok(p)) => p,
            Some(Err(e)) => {
                debug!("Power source read failed ({}); reconnecting once", e);
                self.drop_device();
                if !self.try_connect() {
                    return;
                }
                match self.device.as_ref().map(command::get_power_source) {
                    Some(Ok(p)) => p,
                    Some(Err(e2)) => {
                        debug!(
                            "Power source read failed after reconnect ({}); dropping stale HID handle",
                            e2
                        );
                        self.drop_device();
                        return;
                    }
                    None => return,
                }
            }
            None => return,
        };
        let dev = match self.device.as_ref() {
            Some(d) => d,
            None => return,
        };

        let mut applied_perf_mode: Option<PerfMode> = None;
        let transition_target =
            target_mode_for_transition(self.last_power_source, current, &self.config);
        let live_perf = if transition_target.is_none() {
            command::get_perf_mode(dev).ok().map(|(p, _)| p)
        } else {
            None
        };
        let target_mode =
            transition_target.or_else(|| target_mode_for_drift(current, live_perf, &self.config));

        if let Some(target_mode) = target_mode {
            if transition_target.is_some() {
                info!(
                    "Power source changed ({:?} -> {:?}), auto-switching perf mode to {:?}",
                    self.last_power_source, current, target_mode
                );
            } else {
                info!(
                    "Power source event ({:?} -> {:?}) detected EC perf mode drift ({:?} != {:?}); restoring {:?}",
                    self.last_power_source, current, live_perf, target_mode, target_mode
                );
            }
            if let Err(e) = command::set_perf_mode(dev, target_mode) {
                warn!(
                    "Failed to auto-switch perf mode to {:?}: {}",
                    target_mode, e
                );
                let fallback = dev.info.exit_perf_mode(current == PowerSource::Battery);
                if target_mode != fallback {
                    info!("Falling back to {:?} on {:?} power", fallback, current);
                    if command::set_perf_mode(dev, fallback).is_ok() {
                        applied_perf_mode = Some(fallback);
                    }
                }
            } else {
                applied_perf_mode = Some(target_mode);
            }
        }
        let active_perf = applied_perf_mode
            .or(live_perf)
            .or_else(|| command::get_perf_mode(dev).ok().map(|(p, _)| p));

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

        let ec_drifted = transition_target.is_none() && target_mode.is_some();
        let kbd_action = if ec_drifted {
            keyboard_action_for_resume(current, active_perf, &self.config)
        } else {
            keyboard_action_for_transition(
                self.last_power_source,
                current,
                active_perf,
                &self.config,
            )
        };
        if let Some(action) = kbd_action {
            self.apply_keyboard_action(action, "power transition");
        }
        if let Some(target) =
            display_refresh_for_transition(self.last_power_source, current, &self.config)
        {
            self.display_worker.schedule(target, true);
        } else if self.config.switch_refresh_rate_on_battery {
            self.display_worker.retry_if_needed();
        }
        self.last_power_source = Some(current);
    }

    /// Retries any deferred display refresh switch when an interactive Windows session
    /// logs on, unlocks, or reconnects to the physical console.
    pub fn handle_session_active(&mut self) {
        if self.is_inert() || !self.config.switch_refresh_rate_on_battery {
            return;
        }
        self.display_worker.retry_if_needed();
    }

    fn apply_keyboard_action(&mut self, action: KeyboardLightingAction, context: &str) {
        if let Some(effect) = action.set_effect {
            let pid = match self.device.as_ref() {
                Some(dev) if self.supports(dev, feature::KBDRGB) => dev.info.pid,
                _ => {
                    debug!(
                        "Skipping configured keyboard effect {:?} on {}: device does not support kbd-rgb",
                        effect, context
                    );
                    0
                }
            };
            if pid != 0 {
                if is_dynamic_lighting_enabled_for_pid(pid) {
                    debug!(
                        "Skipping keyboard effect {:?} on {}: Windows Dynamic Lighting is active for PID 0x{:04x}",
                        effect, context, pid
                    );
                } else {
                    if self.matrix_protocol.is_none() {
                        self.resolve_keyboard_effects(true);
                    }
                    let proto = self.matrix_protocol.unwrap_or(MatrixProtocol::CustomFrame);
                    if let Some(dev) = self.device.as_ref() {
                        info!(
                            "Setting keyboard effect {:?} ({:?}) on {}",
                            effect, proto, context
                        );
                        let mut attempt = command::set_keyboard_effect(dev, proto, effect);
                        if matches!(attempt, Err(librazer::error::RazerError::DeviceBusy)) {
                            std::thread::sleep(std::time::Duration::from_millis(25));
                            attempt = command::set_keyboard_effect(dev, proto, effect);
                        }
                        if let Err(e) = attempt {
                            warn!(
                                "Failed to set keyboard effect {:?} on {}: {}",
                                effect, context, e
                            );
                        }
                    }
                }
            }
        }
        if let Some(brightness) = action.set_brightness {
            if let Some(dev) = self.device.as_ref() {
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
                self.drop_device();
                return;
            }
        };

        let mut applied_perf_mode: Option<PerfMode> = None;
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
                    if command::set_perf_mode(dev, fallback).is_ok() {
                        applied_perf_mode = Some(fallback);
                    }
                }
            } else {
                applied_perf_mode = Some(target_mode);
            }
        }
        let active_perf =
            applied_perf_mode.or_else(|| command::get_perf_mode(dev).ok().map(|(p, _)| p));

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

        if let Some(action) = keyboard_action_for_resume(current, active_perf, &self.config) {
            self.apply_keyboard_action(action, reason);
        }
        if let Some(target) = display_refresh_for_resume(current, &self.config) {
            self.display_worker.schedule(target, true);
        }
        self.last_power_source = Some(current);
    }

    /// Places the controller into inert standby when entering S0 Modern Standby / sleep:
    /// drops the USB HID device handle cleanly without sending any EC packets so the USB
    /// controller can power down, and suppresses all daemon activity until system resume.
    pub fn handle_system_suspend(&mut self) {
        info!("System entering sleep/S0 standby; releasing USB HID handle and going inert");
        self.suspended = true;
        self.display_worker.cancel();
        self.drop_device();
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
        self.drop_device();
        self.reconcile_state("resume");
    }

    /// Reconciles EC state after a console display `Off` → `On` transition (e.g. exiting an
    /// AC Modern Standby `506`/`507` or lid-open cycle where Windows did not emit
    /// `PBT_APMRESUMEAUTOMATIC`). Non-destructive: only writes `set_perf_mode` if the EC
    /// actually drifted away from the configured profile (preserving Manual fan RPM when no
    /// EC hardware reset occurred).
    pub fn handle_display_resume(&mut self) {
        if self.is_inert() {
            debug!(
                "Ignoring display resume while daemon is inert (paused={}, suspended={})",
                self.paused, self.suspended
            );
            return;
        }
        if !self.try_connect() {
            debug!("Skipping display resume reconciliation: no Razer device connected");
            return;
        }
        let current = match self.device.as_ref().map(command::get_power_source) {
            Some(Ok(p)) => p,
            Some(Err(e)) => {
                debug!(
                    "Power source read failed during display resume ({}); reconnecting once",
                    e
                );
                self.drop_device();
                if !self.try_connect() {
                    warn!("Failed to reconnect to Razer device during display resume");
                    return;
                }
                match self.device.as_ref().map(command::get_power_source) {
                    Some(Ok(p)) => p,
                    Some(Err(e2)) => {
                        warn!(
                            "Failed to read power source during display resume after reconnect: {}",
                            e2
                        );
                        self.drop_device();
                        return;
                    }
                    None => return,
                }
            }
            None => return,
        };
        let dev = match self.device.as_ref() {
            Some(d) => d,
            None => return,
        };
        Self::ensure_normal_mode(dev, "display resume");

        let live_perf = command::get_perf_mode(dev).ok().map(|(p, _)| p);
        let mut applied_perf_mode: Option<PerfMode> = None;
        if let Some(target_mode) = target_mode_for_drift(current, live_perf, &self.config) {
            info!(
                "Display/Modern Standby wake detected EC perf mode drift ({:?} != {:?}); restoring {:?} (power_source={:?})",
                live_perf, target_mode, target_mode, current
            );
            if let Err(e) = command::set_perf_mode(dev, target_mode) {
                warn!(
                    "Failed to restore perf mode {:?} on display resume: {}",
                    target_mode, e
                );
                let fallback = dev.info.exit_perf_mode(current == PowerSource::Battery);
                if target_mode != fallback {
                    info!("Falling back to {:?} on display resume", fallback);
                    if command::set_perf_mode(dev, fallback).is_ok() {
                        applied_perf_mode = Some(fallback);
                    }
                }
            } else {
                applied_perf_mode = Some(target_mode);
            }
        }
        let active_perf = applied_perf_mode.or(live_perf);

        if self.supports(dev, "lid-logo") {
            let current_logo = command::get_logo_mode(dev).ok();
            if let Some(action) = lid_logo_action_for_resume(current, current_logo, &self.config) {
                let mut ec_ok = true;
                if let Some(mode) = action.set_mode {
                    info!(
                        "Reconciling lid logo {:?} on display resume (power_source={:?})",
                        mode, current
                    );
                    if let Err(e) = command::set_logo_mode(dev, mode) {
                        warn!(
                            "Failed to reconcile lid logo {:?} on display resume: {}",
                            mode, e
                        );
                        ec_ok = false;
                    }
                }
                if (ec_ok || action.next_saved_mode.is_some())
                    && self.config.saved_lid_logo_mode != action.next_saved_mode
                {
                    self.config.saved_lid_logo_mode = action.next_saved_mode;
                    if let Err(e) = self.config.save() {
                        warn!(
                            "Failed to persist saved lid logo mode on display resume: {}",
                            e
                        );
                    }
                }
            }
        }

        if let Some(action) = keyboard_action_for_resume(current, active_perf, &self.config) {
            self.apply_keyboard_action(action, "display resume");
        }
        if let Some(target) =
            display_refresh_for_transition(self.last_power_source, current, &self.config)
        {
            self.display_worker.schedule(target, true);
        } else if self.config.switch_refresh_rate_on_battery {
            self.display_worker.retry_if_needed();
        }
        self.last_power_source = Some(current);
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
        if self.config.switch_refresh_rate_on_battery && on_battery {
            // One-shot restore to Max Hz on exit so Windows isn't left downclocked after BladeHelper exits
            self.display_worker
                .schedule(DisplayRefreshTarget::Max, false);
        }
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
            self.drop_device();
            return Err("Lost connection to Razer laptop EC".to_string());
        }
        let logo_mode = effective_lid_logo_mode(ec_logo_mode, power_source, &self.config);
        let keyboard_effect = resolve_keyboard_effect(
            power_source.unwrap_or(PowerSource::Ac(200)),
            perf_mode,
            &self.config,
        );
        let supported_keyboard_effects =
            self.supported_keyboard_effects.clone().unwrap_or_default();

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
            supported_keyboard_effects,
            keyboard_effect,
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
            } else if !self.is_inert() && self.config.switch_refresh_rate_on_battery {
                // Retry any display refresh deferred at boot before user logon
                self.display_worker.retry_if_needed();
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

        if matches!(request, Request::DisplayTopologyChanged) {
            self.handle_session_active();
            return Response::Pong;
        }

        if let Request::UpdateConfig { mut config } = request {
            let was_disable_lid = self.config.disable_lid_logo_on_battery;
            let was_switch_refresh = self.config.switch_refresh_rate_on_battery;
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
            if config.keyboard_effect.is_none() {
                config.keyboard_effect = self.config.keyboard_effect;
            }
            if config.ac_keyboard_effect.is_none() {
                config.ac_keyboard_effect = self.config.ac_keyboard_effect;
            }
            if config.battery_keyboard_effect.is_none() {
                config.battery_keyboard_effect = self.config.battery_keyboard_effect;
            }
            if config.mode_keyboard_effects.is_empty() {
                config.mode_keyboard_effects = self.config.mode_keyboard_effects.clone();
            }
            self.config = config;

            if was_switch_refresh && !self.config.switch_refresh_rate_on_battery {
                self.display_worker.cancel();
            }

            let mut live_ps = None;
            if self.try_connect() {
                let dev = self.device.as_ref().unwrap();
                live_ps = command::get_power_source(dev).ok();
                let effective_ps = live_ps.or(self.last_power_source);
                if self.supports(dev, "lid-logo") {
                    let on_battery = effective_ps == Some(PowerSource::Battery);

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

            let save_ok = match self.config.save() {
                Ok(()) => {
                    info!(
                        "Committed settings to {}: ac={:?}, battery={:?}, auto_switch={}, disable_lid_logo_on_battery={}, switch_refresh_rate_on_battery={}",
                        DaemonConfig::default_path()
                            .map(|p| p.display().to_string())
                            .unwrap_or_else(|| "<unknown>".to_string()),
                        self.config.ac_perf_mode,
                        self.config.battery_perf_mode,
                        self.config.auto_switch_power_profile,
                        self.config.disable_lid_logo_on_battery,
                        self.config.switch_refresh_rate_on_battery,
                    );
                    true
                }
                Err(e) => {
                    warn!("Failed to persist daemon config: {}", e);
                    false
                }
            };

            if save_ok {
                if let Some(target) = display_refresh_for_config_toggle(
                    was_switch_refresh,
                    self.config.switch_refresh_rate_on_battery,
                    live_ps,
                ) {
                    // Only retry on failure while the feature remains enabled (never leave zombie retry on disable)
                    self.display_worker
                        .schedule(target, self.config.switch_refresh_rate_on_battery);
                }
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

        if matches!(request, Request::ProbeKeyboardEffects) {
            if self.supported_keyboard_effects.is_none() {
                self.resolve_keyboard_effects(true);
            }
            return match self.read_snapshot() {
                Ok(snapshot) => Response::Status {
                    snapshot: Box::new(snapshot),
                },
                Err(message) => Response::Error { message },
            };
        }

        if let Request::SetKeyboardEffect { effect } = request {
            return self.apply_user_keyboard_effect(effect);
        }

        if let Request::SetKeyboardColor { color } = request {
            return self.apply_user_keyboard_effect(KeyboardEffect::Static { color });
        }

        let clear_saved_logo = matches!(request, Request::SetLogoMode { .. });
        let new_perf_mode = match &request {
            Request::SetPerfMode { mode } => Some(*mode),
            _ => None,
        };
        let apply_result: Result<(), String> = {
            let dev = self.device.as_ref().unwrap();
            match &request {
                Request::Ping
                | Request::UpdateConfig { .. }
                | Request::RestoreExitMode
                | Request::ResumeControl
                | Request::DisplayTopologyChanged
                | Request::ProbeKeyboardEffects
                | Request::SetKeyboardEffect { .. }
                | Request::SetKeyboardColor { .. } => Ok(()),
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

        if let Some(mode) = new_perf_mode {
            if !self.config.mode_keyboard_effects.is_empty() {
                let ps = self
                    .device
                    .as_ref()
                    .and_then(|dev| command::get_power_source(dev).ok())
                    .or(self.last_power_source)
                    .unwrap_or(PowerSource::Ac(200));
                if let Some(eff) = resolve_keyboard_effect(ps, Some(mode), &self.config) {
                    self.apply_keyboard_action(
                        KeyboardLightingAction {
                            set_effect: Some(eff),
                            set_brightness: None,
                        },
                        "perf mode change",
                    );
                }
            }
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

    fn apply_user_keyboard_effect(&mut self, effect: KeyboardEffect) -> Response {
        let (supports_rgb, pid) = match self.device.as_ref() {
            Some(dev) => (self.supports(dev, feature::KBDRGB), dev.info.pid),
            None => (false, 0),
        };
        if !supports_rgb {
            return Response::Error {
                message: "Keyboard RGB is not supported on this device".to_string(),
            };
        }
        if is_dynamic_lighting_enabled_for_pid(pid) {
            return Response::Error {
                message: "Keyboard lighting is controlled by Windows Dynamic Lighting".to_string(),
            };
        }
        if self.matrix_protocol.is_none() {
            self.resolve_keyboard_effects(true);
        }
        let proto = self.matrix_protocol.unwrap_or(MatrixProtocol::CustomFrame);
        let res = {
            let dev = self.device.as_ref().unwrap();
            command::set_keyboard_effect(dev, proto, effect).map_err(|e| e.to_string())
        };
        if let Err(message) = res {
            warn!("Failed to apply keyboard effect {:?}: {}", effect, message);
            return Response::Error { message };
        }
        info!("Committed keyboard effect {:?} via {:?}", effect, proto);
        self.config.keyboard_effect = Some(effect);
        if let Err(e) = self.config.save() {
            warn!("Failed to persist keyboard effect to daemon.toml: {}", e);
        }
        match self.read_snapshot() {
            Ok(snapshot) => Response::Status {
                snapshot: Box::new(snapshot),
            },
            Err(message) => Response::Error { message },
        }
    }
}
