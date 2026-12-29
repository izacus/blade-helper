use bladehelper_win::display::{
    is_internal_output_technology, resolve_display_refresh_hz, select_min_max_hz,
    DisplayRefreshTarget, InternalDisplayState, OUTPUT_TECH_DISPLAYPORT_EMBEDDED,
    OUTPUT_TECH_INTERNAL, OUTPUT_TECH_LVDS,
};

#[test]
fn test_is_internal_output_technology() {
    assert!(is_internal_output_technology(OUTPUT_TECH_INTERNAL));
    assert!(is_internal_output_technology(
        OUTPUT_TECH_DISPLAYPORT_EMBEDDED
    ));
    assert!(is_internal_output_technology(OUTPUT_TECH_LVDS));
    // External HDMI (5) / DisplayPort (10) are not internal panels
    assert!(!is_internal_output_technology(5));
    assert!(!is_internal_output_technology(10));
}

#[test]
fn test_select_min_max_hz() {
    assert_eq!(select_min_max_hz(&[]), None);
    assert_eq!(select_min_max_hz(&[60]), None);
    assert_eq!(select_min_max_hz(&[60, 60]), None);
    assert_eq!(select_min_max_hz(&[48, 60]), Some((48, 60)));
    assert_eq!(select_min_max_hz(&[60, 120]), Some((60, 120)));
    assert_eq!(select_min_max_hz(&[48, 60, 120, 240]), Some((60, 240)));
    assert_eq!(select_min_max_hz(&[48, 144]), Some((48, 144)));
}

#[test]
fn test_default_display_state_hides_section_and_drr() {
    let state = InternalDisplayState::default();
    assert!(!state.available);
    assert!(!state.drr_supported);
    assert!(!state.drr_enabled);
}

#[test]
fn test_resolve_display_refresh_hz_skips_when_unavailable_or_vrr_supported() {
    // Unavailable (e.g. clamshell / lid closed) -> no-op
    let unavailable = InternalDisplayState::default();
    assert_eq!(
        resolve_display_refresh_hz(&unavailable, DisplayRefreshTarget::Min),
        None
    );
    assert_eq!(
        resolve_display_refresh_hz(&unavailable, DisplayRefreshTarget::Max),
        None
    );

    // Panel supports Windows Dynamic Refresh Rate (VRR) -> never manually switch Hz
    let vrr_panel = InternalDisplayState {
        available: true,
        min_hz: 60,
        max_hz: 120,
        current_hz: 120,
        drr_supported: true,
        drr_enabled: false,
    };
    assert_eq!(
        resolve_display_refresh_hz(&vrr_panel, DisplayRefreshTarget::Min),
        None
    );
    assert_eq!(
        resolve_display_refresh_hz(&vrr_panel, DisplayRefreshTarget::Max),
        None
    );
}

#[test]
fn test_resolve_display_refresh_hz_switches_only_when_needed_on_non_vrr_panel() {
    let non_vrr_at_120 = InternalDisplayState {
        available: true,
        min_hz: 60,
        max_hz: 120,
        current_hz: 120,
        drr_supported: false,
        drr_enabled: false,
    };
    // Battery target switches 120Hz -> 60Hz; AC target is a no-op (already 120Hz)
    assert_eq!(
        resolve_display_refresh_hz(&non_vrr_at_120, DisplayRefreshTarget::Min),
        Some(60)
    );
    assert_eq!(
        resolve_display_refresh_hz(&non_vrr_at_120, DisplayRefreshTarget::Max),
        None
    );

    let non_vrr_at_60 = InternalDisplayState {
        current_hz: 60,
        ..non_vrr_at_120
    };
    // Battery target is a no-op (already 60Hz); AC target switches 60Hz -> 120Hz
    assert_eq!(
        resolve_display_refresh_hz(&non_vrr_at_60, DisplayRefreshTarget::Min),
        None
    );
    assert_eq!(
        resolve_display_refresh_hz(&non_vrr_at_60, DisplayRefreshTarget::Max),
        Some(120)
    );

    // Works for 240Hz panels as well
    let non_vrr_240 = InternalDisplayState {
        available: true,
        min_hz: 60,
        max_hz: 240,
        current_hz: 60,
        drr_supported: false,
        drr_enabled: false,
    };
    assert_eq!(
        resolve_display_refresh_hz(&non_vrr_240, DisplayRefreshTarget::Max),
        Some(240)
    );

    // Fractional timings (59.94Hz reported as 59, 119.88Hz reported as 119) do not flicker
    let fractional_59 = InternalDisplayState {
        current_hz: 59,
        ..non_vrr_at_120
    };
    assert_eq!(
        resolve_display_refresh_hz(&fractional_59, DisplayRefreshTarget::Min),
        None
    );
    let fractional_119 = InternalDisplayState {
        current_hz: 119,
        ..non_vrr_at_120
    };
    assert_eq!(
        resolve_display_refresh_hz(&fractional_119, DisplayRefreshTarget::Max),
        None
    );
}

#[test]
fn test_display_refresh_target_cli_arg_roundtrip() {
    assert_eq!(
        DisplayRefreshTarget::parse_arg(DisplayRefreshTarget::Min.as_arg()),
        Some(DisplayRefreshTarget::Min)
    );
    assert_eq!(
        DisplayRefreshTarget::parse_arg(DisplayRefreshTarget::Max.as_arg()),
        Some(DisplayRefreshTarget::Max)
    );
    assert_eq!(
        DisplayRefreshTarget::parse_arg("MIN"),
        Some(DisplayRefreshTarget::Min)
    );
    assert_eq!(DisplayRefreshTarget::parse_arg("60"), None);
}
