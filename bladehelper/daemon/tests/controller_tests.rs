use bladehelper_core::{CachedHardwareProfile, DaemonConfig, DisplayRefreshTarget, HardwareCache};
use bladehelper_daemon::controller::{
    display_refresh_for_config_toggle, display_refresh_for_resume, display_refresh_for_transition,
    effective_lid_logo_mode, keyboard_action_for_resume, keyboard_action_for_transition,
    lid_logo_action_for_resume, lid_logo_action_for_transition, needs_normal_device_mode_reset,
    resolve_cached_features, resolve_cached_keyboard_effects, resolve_keyboard_effect,
    should_defer_lid_logo_change, target_mode_for_drift, target_mode_for_resume,
    target_mode_for_transition, DeviceController, KeyboardLightingAction,
};
use librazer::feature;
use librazer::types::{
    KeyboardEffect, KeyboardEffectKind, LightsAlwaysOn, LogoMode, MatrixProtocol, PerfMode,
    PowerSource, Rgb,
};

#[test]
fn test_target_mode_for_transition() {
    let cfg = DaemonConfig {
        auto_switch_power_profile: true,
        ac_perf_mode: PerfMode::Performance,
        battery_perf_mode: PerfMode::BatterySaver,
        poll_interval_ms: 2000,
        disable_lid_logo_on_battery: false,
        saved_lid_logo_mode: None,
        ..DaemonConfig::default()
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
        target_mode_for_transition(Some(PowerSource::Battery), PowerSource::UsbC(100), &cfg),
        Some(PerfMode::Performance)
    );
    // USB-C -> Other AC adapter -> still AC, no switch
    assert_eq!(
        target_mode_for_transition(Some(PowerSource::UsbC(100)), PowerSource::Ac(200), &cfg),
        None
    );
    // AC -> Battery -> BatterySaver
    assert_eq!(
        target_mode_for_transition(Some(PowerSource::UsbC(100)), PowerSource::Battery, &cfg),
        Some(PerfMode::BatterySaver)
    );

    // Disabled auto-switch -> never switches
    let disabled = DaemonConfig {
        auto_switch_power_profile: false,
        ..cfg
    };
    assert_eq!(
        target_mode_for_transition(
            Some(PowerSource::UsbC(100)),
            PowerSource::Battery,
            &disabled
        ),
        None
    );
}

#[test]
fn test_lid_logo_action_for_transition() {
    let mut cfg = DaemonConfig {
        disable_lid_logo_on_battery: true,
        saved_lid_logo_mode: None,
        ..DaemonConfig::default()
    };

    // AC -> Battery while Static: saves Static and sets Off
    let action = lid_logo_action_for_transition(
        Some(PowerSource::UsbC(100)),
        PowerSource::Battery,
        Some(LogoMode::Static),
        &cfg,
    )
    .unwrap();
    assert_eq!(action.set_mode, Some(LogoMode::Off));
    assert_eq!(action.next_saved_mode, Some(LogoMode::Static));
    cfg.saved_lid_logo_mode = action.next_saved_mode;

    // Staying on battery -> no action
    assert_eq!(
        lid_logo_action_for_transition(
            Some(PowerSource::Battery),
            PowerSource::Battery,
            Some(LogoMode::Off),
            &cfg,
        ),
        None
    );

    // Battery -> AC: restores Static and clears saved mode
    let restore = lid_logo_action_for_transition(
        Some(PowerSource::Battery),
        PowerSource::UsbC(100),
        Some(LogoMode::Off),
        &cfg,
    )
    .unwrap();
    assert_eq!(restore.set_mode, Some(LogoMode::Static));
    assert_eq!(restore.next_saved_mode, None);

    // AC -> Battery when already Off: saves Off, no redundant EC write
    cfg.saved_lid_logo_mode = None;
    let already_off = lid_logo_action_for_transition(
        Some(PowerSource::UsbC(100)),
        PowerSource::Battery,
        Some(LogoMode::Off),
        &cfg,
    )
    .unwrap();
    assert_eq!(already_off.set_mode, None);
    assert_eq!(already_off.next_saved_mode, Some(LogoMode::Off));

    // Feature disabled -> no action
    cfg.disable_lid_logo_on_battery = false;
    assert_eq!(
        lid_logo_action_for_transition(
            Some(PowerSource::UsbC(100)),
            PowerSource::Battery,
            Some(LogoMode::Breathing),
            &cfg,
        ),
        None
    );
}

#[test]
fn test_target_mode_for_resume() {
    let cfg = DaemonConfig {
        auto_switch_power_profile: true,
        ac_perf_mode: PerfMode::Performance,
        battery_perf_mode: PerfMode::BatteryBalanced,
        ..DaemonConfig::default()
    };

    assert_eq!(
        target_mode_for_resume(PowerSource::UsbC(100), &cfg),
        Some(PerfMode::Performance)
    );
    assert_eq!(
        target_mode_for_resume(PowerSource::Battery, &cfg),
        Some(PerfMode::BatteryBalanced)
    );

    let disabled = DaemonConfig {
        auto_switch_power_profile: false,
        ..cfg
    };
    assert_eq!(
        target_mode_for_resume(PowerSource::UsbC(100), &disabled),
        None
    );
}

#[test]
fn test_target_mode_for_drift_restores_only_when_ec_diverges() {
    let cfg = DaemonConfig {
        auto_switch_power_profile: true,
        ac_perf_mode: PerfMode::Silent,
        battery_perf_mode: PerfMode::BatteryBalanced,
        ..DaemonConfig::default()
    };

    // EC hardware reset to Performance while AC config is Silent -> restore Silent
    assert_eq!(
        target_mode_for_drift(PowerSource::UsbC(100), Some(PerfMode::Performance), &cfg),
        Some(PerfMode::Silent)
    );
    // Already in Silent -> no-op (preserves manual fan state & avoids redundant EC write)
    assert_eq!(
        target_mode_for_drift(PowerSource::UsbC(100), Some(PerfMode::Silent), &cfg),
        None
    );
    // Unreadable live EC mode -> reconcile to configured mode
    assert_eq!(
        target_mode_for_drift(PowerSource::Battery, None, &cfg),
        Some(PerfMode::BatteryBalanced)
    );
    // Disabled auto-switch -> never overrides
    let disabled = DaemonConfig {
        auto_switch_power_profile: false,
        ..cfg
    };
    assert_eq!(
        target_mode_for_drift(
            PowerSource::UsbC(100),
            Some(PerfMode::Performance),
            &disabled
        ),
        None
    );
}

#[test]
fn test_lid_logo_action_for_resume() {
    let cfg_battery = DaemonConfig {
        disable_lid_logo_on_battery: true,
        saved_lid_logo_mode: Some(LogoMode::Breathing),
        ..DaemonConfig::default()
    };

    // Resumed on battery after hibernate reset lid logo to Static -> force back Off, keep Breathing saved
    let on_bat =
        lid_logo_action_for_resume(PowerSource::Battery, Some(LogoMode::Static), &cfg_battery)
            .unwrap();
    assert_eq!(on_bat.set_mode, Some(LogoMode::Off));
    assert_eq!(on_bat.next_saved_mode, Some(LogoMode::Breathing));

    // Resumed on AC (plugged in while hibernated) -> restore Breathing and clear saved mode
    let on_ac =
        lid_logo_action_for_resume(PowerSource::UsbC(100), Some(LogoMode::Off), &cfg_battery)
            .unwrap();
    assert_eq!(on_ac.set_mode, Some(LogoMode::Breathing));
    assert_eq!(on_ac.next_saved_mode, None);

    // Resumed on AC with nothing saved -> no action
    let cfg_clean = DaemonConfig {
        disable_lid_logo_on_battery: true,
        saved_lid_logo_mode: None,
        ..DaemonConfig::default()
    };
    assert_eq!(
        lid_logo_action_for_resume(PowerSource::UsbC(100), Some(LogoMode::Static), &cfg_clean),
        None
    );
}

#[test]
fn test_needs_normal_device_mode_reset() {
    assert!(needs_normal_device_mode_reset(Some(LightsAlwaysOn::Enable)));
    assert!(!needs_normal_device_mode_reset(Some(
        LightsAlwaysOn::Disable
    )));
    assert!(!needs_normal_device_mode_reset(None));
}

#[test]
fn test_effective_lid_logo_mode_and_deferred_change_on_battery() {
    let cfg = DaemonConfig {
        disable_lid_logo_on_battery: true,
        saved_lid_logo_mode: Some(LogoMode::Static),
        ..DaemonConfig::default()
    };

    // On battery with disable_lid_logo_on_battery: reports saved Static instead of hardware Off
    assert_eq!(
        effective_lid_logo_mode(Some(LogoMode::Off), Some(PowerSource::Battery), &cfg),
        Some(LogoMode::Static)
    );
    // Changing lid logo on battery must defer rather than turn hardware on
    assert!(should_defer_lid_logo_change(
        Some(PowerSource::Battery),
        &cfg
    ));
    // Plugged in -> reports live EC state and applies changes immediately
    assert_eq!(
        effective_lid_logo_mode(
            Some(LogoMode::Breathing),
            Some(PowerSource::UsbC(100)),
            &cfg
        ),
        Some(LogoMode::Breathing)
    );
    assert!(!should_defer_lid_logo_change(
        Some(PowerSource::UsbC(100)),
        &cfg
    ));

    // When disable_lid_logo_on_battery is unchecked, never defer even on battery
    let disabled_cfg = DaemonConfig {
        disable_lid_logo_on_battery: false,
        ..cfg
    };
    assert!(!should_defer_lid_logo_change(
        Some(PowerSource::Battery),
        &disabled_cfg
    ));
    assert_eq!(
        effective_lid_logo_mode(
            Some(LogoMode::Off),
            Some(PowerSource::Battery),
            &disabled_cfg
        ),
        Some(LogoMode::Off)
    );
}

#[test]
fn test_controller_pause_and_resume_lifecycle() {
    let mut ctrl = DeviceController::new_unconnected(DaemonConfig::default());
    assert!(!ctrl.is_paused());

    // Backing off on UI exit puts daemon into inert paused state
    ctrl.enter_paused_mode();
    assert!(ctrl.is_paused());

    // Non-lifecycle requests must be rejected while paused (never re-opening USB HID)
    assert!(matches!(
        ctrl.handle_request(bladehelper_core::Request::GetStatus),
        bladehelper_core::Response::Error { .. }
    ));

    // Duplicate restore_exit_mode while already paused is a clean no-op
    assert!(ctrl.restore_exit_mode().is_ok());

    // Resuming transitions back to active once
    assert!(ctrl.resume_from_paused());
    assert!(!ctrl.is_paused());
    assert!(!ctrl.is_inert());
    assert!(!ctrl.resume_from_paused());
}

#[test]
fn test_controller_suspend_goes_inert_and_respects_user_pause_on_resume() {
    let mut ctrl = DeviceController::new_unconnected(DaemonConfig::default());
    assert!(!ctrl.is_inert());
    assert!(!ctrl.is_suspended());

    // Entering S0 sleep makes daemon inert (reusing the same inert guard as UI-exit pause)
    ctrl.handle_system_suspend();
    assert!(ctrl.is_suspended());
    assert!(ctrl.is_inert());

    // Non-lifecycle IPC is rejected while suspended without re-opening USB HID
    assert!(matches!(
        ctrl.handle_request(bladehelper_core::Request::GetStatus),
        bladehelper_core::Response::Error { .. }
    ));

    // If user had also exited UI (paused == true), waking from sleep clears suspended
    // but keeps the daemon paused/inert
    ctrl.enter_paused_mode();
    ctrl.handle_system_resume();
    assert!(!ctrl.is_suspended());
    assert!(ctrl.is_paused());
    assert!(ctrl.is_inert());
}

#[test]
fn test_keyboard_lighting_action_noop_when_unset() {
    let cfg = DaemonConfig::default();
    assert_eq!(
        keyboard_action_for_transition(None, PowerSource::UsbC(100), None, &cfg),
        None
    );
    assert_eq!(
        keyboard_action_for_transition(
            Some(PowerSource::UsbC(100)),
            PowerSource::Battery,
            None,
            &cfg
        ),
        None
    );
    assert_eq!(
        keyboard_action_for_resume(PowerSource::Battery, None, &cfg),
        None
    );
}

#[test]
fn test_keyboard_lighting_action_for_ac_and_battery_transitions() {
    let cfg = DaemonConfig {
        ac_keyboard_color: Some("#44d62c".to_string()),
        battery_keyboard_color: Some("ff8800".to_string()),
        ac_keyboard_brightness: Some(220),
        battery_keyboard_brightness: Some(50),
        ..DaemonConfig::default()
    };

    // Initial detection / AC transition applies AC color & brightness
    assert_eq!(
        keyboard_action_for_transition(None, PowerSource::UsbC(100), None, &cfg),
        Some(KeyboardLightingAction {
            set_effect: Some(KeyboardEffect::Static {
                color: Rgb::new(0x44, 0xd6, 0x2c)
            }),
            set_brightness: Some(220),
        })
    );

    // Same power state (AC -> AC) is a no-op
    assert_eq!(
        keyboard_action_for_transition(
            Some(PowerSource::UsbC(100)),
            PowerSource::Ac(200),
            None,
            &cfg
        ),
        None
    );

    // AC -> Battery applies battery color & brightness
    assert_eq!(
        keyboard_action_for_transition(
            Some(PowerSource::UsbC(100)),
            PowerSource::Battery,
            None,
            &cfg
        ),
        Some(KeyboardLightingAction {
            set_effect: Some(KeyboardEffect::Static {
                color: Rgb::new(0xff, 0x88, 0x00)
            }),
            set_brightness: Some(50),
        })
    );

    // Resume on battery reconciles battery color & brightness
    assert_eq!(
        keyboard_action_for_resume(PowerSource::Battery, None, &cfg),
        Some(KeyboardLightingAction {
            set_effect: Some(KeyboardEffect::Static {
                color: Rgb::new(0xff, 0x88, 0x00)
            }),
            set_brightness: Some(50),
        })
    );

    // Invalid hex color is ignored without blocking brightness
    let bad_hex_cfg = DaemonConfig {
        ac_keyboard_color: Some("not-a-hex".to_string()),
        ac_keyboard_brightness: Some(128),
        ..DaemonConfig::default()
    };
    assert_eq!(
        keyboard_action_for_resume(PowerSource::UsbC(100), None, &bad_hex_cfg),
        Some(KeyboardLightingAction {
            set_effect: None,
            set_brightness: Some(128),
        })
    );
}

#[test]
fn test_keyboard_effect_precedence() {
    let mut cfg = DaemonConfig {
        ac_keyboard_color: Some("#112233".to_string()),
        keyboard_effect: Some(KeyboardEffect::Breathing {
            color: Rgb::new(0x44, 0xd6, 0x2c),
            color2: None,
        }),
        ac_keyboard_effect: Some(KeyboardEffect::Spectrum),
        ..DaemonConfig::default()
    };
    cfg.mode_keyboard_effects.insert(
        PerfMode::Performance,
        KeyboardEffect::Static {
            color: Rgb::new(0xff, 0x00, 0x00),
        },
    );

    // 1. Per-mode override wins
    assert_eq!(
        resolve_keyboard_effect(PowerSource::UsbC(100), Some(PerfMode::Performance), &cfg),
        Some(KeyboardEffect::Static {
            color: Rgb::new(0xff, 0x00, 0x00)
        })
    );
    // 2. AC power-source override wins over global keyboard_effect
    assert_eq!(
        resolve_keyboard_effect(PowerSource::UsbC(100), Some(PerfMode::Balanced), &cfg),
        Some(KeyboardEffect::Spectrum)
    );
    // 3. Global keyboard_effect wins on battery when battery_keyboard_effect is unset
    assert_eq!(
        resolve_keyboard_effect(PowerSource::Battery, Some(PerfMode::BatterySaver), &cfg),
        cfg.keyboard_effect
    );
}

#[test]
fn test_resolve_cached_keyboard_effects_respects_allow_probe_and_caches() {
    let mut cache = HardwareCache::default();
    let mut probes = 0;

    // When Dynamic Lighting is enabled (allow_probe = false), zero probes occur
    let (proto, effects, updated) = resolve_cached_keyboard_effects(
        "RZ09-0530",
        0x02c5,
        Some("1.4.0.0"),
        None,
        None,
        false,
        &mut cache,
        || {
            probes += 1;
            Some((MatrixProtocol::Standard, vec![KeyboardEffectKind::Static]))
        },
    );
    assert_eq!(proto, None);
    assert_eq!(effects, None);
    assert!(!updated);
    assert_eq!(probes, 0);

    // Once Dynamic Lighting is disabled (allow_probe = true), probes once and caches
    let (proto2, effects2, updated2) = resolve_cached_keyboard_effects(
        "RZ09-0530",
        0x02c5,
        Some("1.4.0.0"),
        None,
        None,
        true,
        &mut cache,
        || {
            probes += 1;
            Some((
                MatrixProtocol::Standard,
                vec![
                    KeyboardEffectKind::Static,
                    KeyboardEffectKind::Breathing,
                    KeyboardEffectKind::Spectrum,
                ],
            ))
        },
    );
    assert_eq!(proto2, Some(MatrixProtocol::Standard));
    assert_eq!(
        effects2,
        Some(vec![
            KeyboardEffectKind::Static,
            KeyboardEffectKind::Breathing,
            KeyboardEffectKind::Spectrum,
        ])
    );
    assert!(updated2);
    assert_eq!(probes, 1);

    // Subsequent call serves from cache even when allow_probe is false
    let (proto3, effects3, updated3) = resolve_cached_keyboard_effects(
        "RZ09-0530",
        0x02c5,
        Some("1.4.0.0"),
        None,
        None,
        false,
        &mut cache,
        || panic!("should serve keyboard effects from cache"),
    );
    assert_eq!(proto3, proto2);
    assert_eq!(effects3, effects2);
    assert!(!updated3);
}

#[test]
fn test_resolve_cached_features_probes_once_then_uses_cache() {
    let mut cache = HardwareCache::default();
    let base = &[feature::FAN, feature::PERF];

    let mut fn_probes = 0;
    let mut rgb_probes = 0;

    // 1. Cache miss: probes both fn-key-row (true) and kbd-rgb (false)
    let (feats, updated) = resolve_cached_features(
        "RZ09-0427",
        0x028c,
        Some("1.1.0.0"),
        base,
        &mut cache,
        || {
            fn_probes += 1;
            true
        },
        || {
            rgb_probes += 1;
            false
        },
    );
    assert!(updated);
    assert_eq!(fn_probes, 1);
    assert_eq!(rgb_probes, 1);
    assert_eq!(feats, vec![feature::FAN, feature::PERF, feature::FNKEYROW]);

    // 2. Cache hit (including negative Some(false) for kbd-rgb): zero probes
    let (feats2, updated2) = resolve_cached_features(
        "RZ09-0427",
        0x028c,
        Some("1.1.0.0"),
        base,
        &mut cache,
        || {
            fn_probes += 1;
            panic!("fn-key-row should be served from cache");
        },
        || {
            rgb_probes += 1;
            panic!("kbd-rgb should be served from cache");
        },
    );
    assert!(!updated2);
    assert_eq!(feats2, feats);

    // 3. Firmware change invalidates cache and re-probes
    let (feats3, updated3) = resolve_cached_features(
        "RZ09-0427",
        0x028c,
        Some("1.2.0.0"),
        base,
        &mut cache,
        || {
            fn_probes += 1;
            true
        },
        || {
            rgb_probes += 1;
            true
        },
    );
    assert!(updated3);
    assert_eq!(fn_probes, 2);
    assert_eq!(rgb_probes, 2);
    assert_eq!(
        feats3,
        vec![
            feature::FAN,
            feature::PERF,
            feature::FNKEYROW,
            feature::KBDRGB
        ]
    );
}

#[test]
fn test_resolve_cached_features_descriptor_wins_and_partial_cache_fills_missing() {
    // Descriptor already has both -> no probes, no cache write
    let mut cache = HardwareCache::default();
    let full = &[feature::PERF, feature::FNKEYROW, feature::KBDRGB];
    let (feats, updated) = resolve_cached_features(
        "RZ09-0530",
        0x02c5,
        Some("1.4.0.0"),
        full,
        &mut cache,
        || panic!("fn-key-row already in descriptor"),
        || panic!("kbd-rgb already in descriptor"),
    );
    assert!(!updated);
    assert_eq!(feats, full.to_vec());
    assert!(cache.models.is_empty());

    // Partial cache (fn_key_row known, kbd_rgb None) -> only probes kbd_rgb
    cache.upsert(
        "RZ09-0530".to_string(),
        CachedHardwareProfile {
            pid: 0x02c5,
            firmware: Some("1.4.0.0".to_string()),
            fn_key_row: Some(true),
            kbd_rgb: None,
            matrix_protocol: None,
            keyboard_effects: None,
        },
    );
    let mut rgb_probes = 0;
    let (feats2, updated2) = resolve_cached_features(
        "RZ09-0530",
        0x02c5,
        Some("1.4.0.0"),
        &[feature::PERF],
        &mut cache,
        || panic!("fn-key-row already cached"),
        || {
            rgb_probes += 1;
            true
        },
    );
    assert!(updated2);
    assert_eq!(rgb_probes, 1);
    assert_eq!(
        feats2,
        vec![feature::PERF, feature::FNKEYROW, feature::KBDRGB]
    );
    let saved = cache
        .get_valid("RZ09-0530", 0x02c5, Some("1.4.0.0"))
        .unwrap();
    assert_eq!(saved.fn_key_row, Some(true));
    assert_eq!(saved.kbd_rgb, Some(true));
}

#[test]
fn test_display_resume_reapplies_keyboard_effect_even_without_perf_drift() {
    let blue = KeyboardEffect::Static {
        color: Rgb::new(0x00, 0xce, 0xce),
    };
    let cfg = DaemonConfig {
        auto_switch_power_profile: true,
        battery_perf_mode: PerfMode::BatteryBalanced,
        keyboard_effect: Some(blue),
        ..DaemonConfig::default()
    };

    // On Battery Modern Standby wake where EC perf mode did NOT drift, keyboard reconciliation
    // still produces the configured effect so it is written directly to the EC.
    assert_eq!(
        target_mode_for_drift(PowerSource::Battery, Some(PerfMode::BatteryBalanced), &cfg),
        None
    );
    assert_eq!(
        keyboard_action_for_resume(PowerSource::Battery, Some(PerfMode::BatteryBalanced), &cfg),
        Some(KeyboardLightingAction {
            set_effect: Some(blue),
            set_brightness: None,
        })
    );

    // While inert (suspended), handle_display_resume remains a clean no-op.
    let mut ctrl = DeviceController::new_unconnected(cfg);
    ctrl.handle_system_suspend();
    ctrl.handle_display_resume();
    assert!(ctrl.is_suspended());
}

#[test]
fn test_display_refresh_for_transition_and_resume() {
    let enabled_cfg = DaemonConfig {
        switch_refresh_rate_on_battery: true,
        ..DaemonConfig::default()
    };

    // Initial detection -> Min on battery, Max on AC
    assert_eq!(
        display_refresh_for_transition(None, PowerSource::Battery, &enabled_cfg),
        Some(DisplayRefreshTarget::Min)
    );
    assert_eq!(
        display_refresh_for_transition(None, PowerSource::UsbC(100), &enabled_cfg),
        Some(DisplayRefreshTarget::Max)
    );

    // AC -> Battery -> Min; Battery -> AC -> Max
    assert_eq!(
        display_refresh_for_transition(
            Some(PowerSource::UsbC(100)),
            PowerSource::Battery,
            &enabled_cfg
        ),
        Some(DisplayRefreshTarget::Min)
    );
    assert_eq!(
        display_refresh_for_transition(
            Some(PowerSource::Battery),
            PowerSource::Ac(200),
            &enabled_cfg
        ),
        Some(DisplayRefreshTarget::Max)
    );

    // Same-side events (Battery -> Battery, AC -> USB-C) -> no-op
    assert_eq!(
        display_refresh_for_transition(
            Some(PowerSource::Battery),
            PowerSource::Battery,
            &enabled_cfg
        ),
        None
    );
    assert_eq!(
        display_refresh_for_transition(
            Some(PowerSource::UsbC(100)),
            PowerSource::Ac(200),
            &enabled_cfg
        ),
        None
    );

    // Resume reconciles to current power source
    assert_eq!(
        display_refresh_for_resume(PowerSource::Battery, &enabled_cfg),
        Some(DisplayRefreshTarget::Min)
    );
    assert_eq!(
        display_refresh_for_resume(PowerSource::UsbC(100), &enabled_cfg),
        Some(DisplayRefreshTarget::Max)
    );

    // Disabled config -> never switches
    let disabled_cfg = DaemonConfig::default();
    assert_eq!(
        display_refresh_for_transition(
            Some(PowerSource::UsbC(100)),
            PowerSource::Battery,
            &disabled_cfg
        ),
        None
    );
    assert_eq!(
        display_refresh_for_resume(PowerSource::Battery, &disabled_cfg),
        None
    );
}

#[test]
fn test_display_refresh_for_config_toggle() {
    // Checking on battery -> switch down to Min immediately
    assert_eq!(
        display_refresh_for_config_toggle(false, true, Some(PowerSource::Battery)),
        Some(DisplayRefreshTarget::Min)
    );
    // Unchecking on battery -> restore Max immediately
    assert_eq!(
        display_refresh_for_config_toggle(true, false, Some(PowerSource::Battery)),
        Some(DisplayRefreshTarget::Max)
    );
    // Toggling while on AC or unchanged -> no immediate switch
    assert_eq!(
        display_refresh_for_config_toggle(false, true, Some(PowerSource::Ac(200))),
        None
    );
    assert_eq!(
        display_refresh_for_config_toggle(true, false, Some(PowerSource::UsbC(100))),
        None
    );
    assert_eq!(
        display_refresh_for_config_toggle(true, true, Some(PowerSource::Battery)),
        None
    );
    assert_eq!(display_refresh_for_config_toggle(false, true, None), None);
}

#[test]
fn test_controller_display_refresh_retries_on_session_active_and_resume_control() {
    let cfg = DaemonConfig {
        switch_refresh_rate_on_battery: true,
        ..DaemonConfig::default()
    };
    let mut ctrl = DeviceController::new_unconnected_with_display_mock(cfg, true);

    // Simulate boot-on-battery switch deferred before user logon
    ctrl.schedule_display_refresh_for_test(DisplayRefreshTarget::Min, true);
    assert!(ctrl.has_pending_display_refresh());
    assert_eq!(
        ctrl.recorded_display_targets(),
        vec![DisplayRefreshTarget::Min]
    );

    // Session logon/unlock triggers retry while active
    ctrl.handle_session_active();
    assert_eq!(
        ctrl.recorded_display_targets(),
        vec![DisplayRefreshTarget::Min, DisplayRefreshTarget::Min]
    );

    // ResumeControl when !paused also retries pending display refresh
    let _ = ctrl.handle_request(bladehelper_core::Request::ResumeControl);
    assert_eq!(
        ctrl.recorded_display_targets(),
        vec![
            DisplayRefreshTarget::Min,
            DisplayRefreshTarget::Min,
            DisplayRefreshTarget::Min
        ]
    );

    // DisplayTopologyChanged (e.g. Win+P / monitor unplug) retries without requiring EC connection
    assert_eq!(
        ctrl.handle_request(bladehelper_core::Request::DisplayTopologyChanged),
        bladehelper_core::Response::Pong
    );
    assert_eq!(ctrl.recorded_display_targets().len(), 4);

    // Entering S0 suspend cancels pending display switches and suppresses retries
    ctrl.handle_system_suspend();
    assert!(!ctrl.has_pending_display_refresh());
    ctrl.handle_session_active();
    assert!(matches!(
        ctrl.handle_request(bladehelper_core::Request::DisplayTopologyChanged),
        bladehelper_core::Response::Error { .. }
    ));
    assert_eq!(ctrl.recorded_display_targets().len(), 4);
}

#[test]
fn test_controller_one_shot_restore_does_not_leak_pending_retry() {
    let cfg = DaemonConfig {
        switch_refresh_rate_on_battery: false,
        ..DaemonConfig::default()
    };
    let ctrl = DeviceController::new_unconnected_with_display_mock(cfg, true);

    // One-shot restore (retry_on_failure = false) on uncheck / exit must never leave zombie retry
    ctrl.schedule_display_refresh_for_test(DisplayRefreshTarget::Max, false);
    assert!(!ctrl.has_pending_display_refresh());
    assert_eq!(
        ctrl.recorded_display_targets(),
        vec![DisplayRefreshTarget::Max]
    );
}
