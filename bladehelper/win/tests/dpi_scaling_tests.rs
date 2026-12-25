use bladehelper_win::window_layout::{
    compute_clamped_position, compute_flyout_position, compute_logical_bounds, ease_out_alpha,
    scaled_margin_px, PhysicalRect, FLYOUT_DEFAULT_WIDTH, FLYOUT_LOGICAL_MARGIN,
};

#[test]
fn scaled_margin_tracks_dpi_factor() {
    assert_eq!(scaled_margin_px(FLYOUT_LOGICAL_MARGIN, 96), 12); // 100%
    assert_eq!(scaled_margin_px(FLYOUT_LOGICAL_MARGIN, 120), 15); // 125%
    assert_eq!(scaled_margin_px(FLYOUT_LOGICAL_MARGIN, 144), 18); // 150%
    assert_eq!(scaled_margin_px(FLYOUT_LOGICAL_MARGIN, 168), 21); // 175%
    assert_eq!(scaled_margin_px(FLYOUT_LOGICAL_MARGIN, 192), 24); // 200%
    assert_eq!(scaled_margin_px(FLYOUT_LOGICAL_MARGIN, 216), 27); // 225%
    assert_eq!(scaled_margin_px(FLYOUT_LOGICAL_MARGIN, 240), 30); // 250%
    assert_eq!(scaled_margin_px(FLYOUT_LOGICAL_MARGIN, 0), 12); // fallback
}

#[test]
fn logical_bounds_fit_inside_work_area_across_common_dpi_scales() {
    // Razer Blade 14" 2025: 2880x1800 with 48px-logical taskbar
    let cases = [
        // (width, height, dpi, expected_min_logical_h, expected_max_logical_h)
        (1920, 1032, 96),  // 1080p @ 100% -> 1008 logical px
        (1920, 1020, 120), // 1080p @ 125% -> 792 logical px
        (1920, 1008, 144), // 1080p @ 150% -> 648 logical px (scroll activates!)
        (1920, 996, 168),  // 1080p @ 175% -> 545 logical px (scroll activates!)
        (1920, 984, 192),  // 1080p @ 200% -> 468 logical px (scroll activates!)
        (2880, 1728, 144), // 2880x1800 @ 150% -> 1128 logical px
        (2880, 1704, 192), // 2880x1800 @ 200% -> 828 logical px
        (2880, 1692, 216), // 2880x1800 @ 225% -> 728 logical px (scroll activates!)
        (2880, 1680, 240), // 2880x1800 @ 250% -> 648 logical px (scroll activates!)
        (3840, 2064, 192), // 4K @ 200% -> 1008 logical px
        (3840, 2016, 288), // 4K @ 300% -> 648 logical px (scroll activates!)
    ];

    for (w, h, dpi) in cases {
        let work = PhysicalRect {
            left: 0,
            top: 0,
            right: w,
            bottom: h,
        };
        let bounds = compute_logical_bounds(work, dpi);
        let scale = dpi as f32 / 96.0;
        let margin = scaled_margin_px(FLYOUT_LOGICAL_MARGIN, dpi);

        assert_eq!(bounds.max_width, FLYOUT_DEFAULT_WIDTH);
        // Physical height of a capped window plus top & bottom margins must never exceed work area
        let phys_h = (bounds.max_height * scale).ceil() as i32;
        assert!(
            phys_h + 2 * margin <= h + 1,
            "overflow at {w}x{h} @ {dpi} DPI: phys_h={phys_h}, margin={margin}, work_h={h}"
        );
    }
}

#[test]
fn flyout_position_stays_within_work_area_on_same_and_mixed_dpi_monitors() {
    // Secondary monitor at 100% DPI (1920x1032) positioned to the right of primary 200% monitor
    let secondary_work = PhysicalRect {
        left: 2880,
        top: 0,
        right: 2880 + 1920,
        bottom: 1032,
    };

    // Window was last rendered at 200% DPI (872x1600 physical px), now opening on 100% DPI monitor
    let (x, y) = compute_flyout_position(secondary_work, 872, 1600, 192, 96);

    // Projected size at 100% DPI is 436x800, margin is 12px
    assert_eq!(x, secondary_work.right - 436 - 12);
    assert_eq!(y, secondary_work.bottom - 800 - 12);
    assert!(x >= secondary_work.left);
    assert!(y >= secondary_work.top);
}

#[test]
fn flyout_position_clamps_gracefully_if_window_exceeds_work_area() {
    let small_work = PhysicalRect {
        left: 0,
        top: 0,
        right: 800,
        bottom: 600,
    };
    let (x, y) = compute_flyout_position(small_work, 436, 900, 96, 96);
    assert_eq!(x, 800 - 436 - 12);
    assert_eq!(y, 0);
}

#[test]
fn clamped_position_preserves_dragged_coords_and_nudges_only_on_overflow() {
    let work = PhysicalRect {
        left: 0,
        top: 0,
        right: 1920,
        bottom: 1032,
    };
    // Comfortably inside work area -> preserved untouched
    assert_eq!(
        compute_clamped_position(work, 300, 120, 436, 700),
        (300, 120)
    );
    // Expanded past bottom edge -> nudged upward just enough to fit
    assert_eq!(
        compute_clamped_position(work, 300, 400, 436, 700),
        (300, 1032 - 700)
    );
    // Dragged partially off top-left -> clamped to work-area origin
    assert_eq!(compute_clamped_position(work, -50, -20, 436, 700), (0, 0));
}

#[test]
fn ease_out_alpha_interpolates_monotonically_for_fade_in_and_out() {
    assert_eq!(ease_out_alpha(0.0, 0, 255), 0);
    assert_eq!(ease_out_alpha(1.0, 0, 255), 255);
    assert!(ease_out_alpha(0.5, 0, 255) > 200); // ease-out is front-loaded
    assert_eq!(ease_out_alpha(0.0, 255, 0), 255);
    assert_eq!(ease_out_alpha(1.0, 255, 0), 0);
    assert!(ease_out_alpha(0.5, 255, 0) < 55);
}
