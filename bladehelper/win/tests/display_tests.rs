use bladehelper_win::display::{
    is_internal_output_technology, select_min_max_hz, OUTPUT_TECH_DISPLAYPORT_EMBEDDED,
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
    assert_eq!(select_min_max_hz(&[60, 120]), Some((60, 120)));
    assert_eq!(select_min_max_hz(&[48, 60, 120, 240]), Some((60, 240)));
    assert_eq!(select_min_max_hz(&[48, 144]), Some((48, 144)));
}

#[test]
fn test_default_display_state_hides_section_and_drr() {
    let state = bladehelper_win::display::InternalDisplayState::default();
    assert!(!state.available);
    assert!(!state.drr_supported);
    assert!(!state.drr_enabled);
}
