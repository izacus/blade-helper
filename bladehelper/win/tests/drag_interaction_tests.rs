use bladehelper_win::window_layout::{
    compute_clamped_position, compute_flyout_position, PhysicalRect,
};

#[test]
fn test_window_drag_clamping_across_all_edges_and_monitors() {
    // Secondary monitor to the right of a 1920x1080 primary monitor
    let secondary_work = PhysicalRect {
        left: 1920,
        top: 0,
        right: 3840,
        bottom: 1040,
    };
    let win_w = 436;
    let win_h = 620;

    // Dragging cleanly inside secondary monitor preserves exact coordinates
    assert_eq!(
        compute_clamped_position(secondary_work, 2200, 150, win_w, win_h),
        (2200, 150)
    );

    // Dragging past left/top edges clamps to monitor work-area origin
    assert_eq!(
        compute_clamped_position(secondary_work, 1800, -40, win_w, win_h),
        (1920, 0)
    );

    // Dragging past right/bottom edges clamps flush inside rcWork
    assert_eq!(
        compute_clamped_position(secondary_work, 3600, 900, win_w, win_h),
        (3840 - win_w, 1040 - win_h)
    );

    // Re-opening from tray on a 96-DPI monitor projects size from 144 DPI and anchors inside rcWork
    let (rx, ry) = compute_flyout_position(secondary_work, win_w, win_h, 144, 96);
    let projected_w = (win_w * 96) / 144;
    let projected_h = (win_h * 96) / 144;
    assert!(rx >= secondary_work.left && rx + projected_w <= secondary_work.right);
    assert!(ry >= secondary_work.top && ry + projected_h <= secondary_work.bottom);
}

#[cfg(windows)]
mod slint_drag_tests {
    use bladehelper_win::ui::MainWindow;
    use slint::platform::software_renderer::MinimalSoftwareWindow;
    use slint::platform::{Platform, PointerEventButton, WindowAdapter, WindowEvent};
    use slint::{ComponentHandle, LogicalPosition, PhysicalSize};
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;
    use std::sync::Once;

    struct HeadlessPlatform;

    impl Platform for HeadlessPlatform {
        fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
            let win = MinimalSoftwareWindow::new(
                slint::platform::software_renderer::RepaintBufferType::ReusedBuffer,
            );
            win.set_size(PhysicalSize::new(436, 700));
            Ok(win)
        }
    }

    fn init_headless_platform() {
        static INIT: Once = Once::new();
        INIT.call_once(|| {
            let _ = slint::platform::set_platform(Box::new(HeadlessPlatform));
        });
    }

    fn configure_battery_only_window(ui: &MainWindow) {
        ui.set_connected(true);
        ui.set_device_name("BladeHelper — Test".into());
        ui.set_device_subtitle("RZ09-0530 • FW 1.0 • v1.0.2".into());
        ui.set_has_plugged_in_section(false);
        ui.set_has_battery_section(false);
        ui.set_has_fan_section(false);
        ui.set_has_battery_care(true);
        ui.set_has_display_control(false);
        ui.set_has_keyboard_section(false);
        ui.set_has_lid_logo(false);
        ui.set_battery_care_enabled(true);
        ui.set_battery_charge_limit(80);
    }

    #[test]
    fn test_header_drag_releases_grab_so_close_button_remains_clickable() {
        init_headless_platform();
        let ui = MainWindow::new().expect("MainWindow should instantiate headlessly");
        configure_battery_only_window(&ui);

        let drag_started = Rc::new(Cell::new(false));
        let close_clicked = Rc::new(Cell::new(false));
        {
            let flag = drag_started.clone();
            ui.on_start_drag(move || flag.set(true));
        }
        {
            let flag = close_clicked.clone();
            ui.on_close_clicked(move || flag.set(true));
        }

        // 1. Click down on the draggable title bar (left side of header)
        let header_pos = LogicalPosition::new(100.0, 24.0);
        ui.window().dispatch_event(WindowEvent::PointerMoved {
            position: header_pos,
        });
        ui.window().dispatch_event(WindowEvent::PointerPressed {
            position: header_pos,
            button: PointerEventButton::Left,
        });
        assert!(drag_started.get(), "header press must trigger start_drag");

        // 2. Simulate post-drag cleanup (as done in invoke_from_event_loop after WM_NCLBUTTONDOWN)
        ui.window().dispatch_event(WindowEvent::PointerReleased {
            position: LogicalPosition::new(-1.0, -1.0),
            button: PointerEventButton::Left,
        });
        ui.window().dispatch_event(WindowEvent::PointerExited);

        // 3. Now hover and click the X close button at top-right of the 436px window:
        //    padding 12px + header right padding 2px = 14px from right edge; button is 26x26 -> center ~(409, 25)
        let close_pos = LogicalPosition::new(409.0, 25.0);
        ui.window().dispatch_event(WindowEvent::PointerMoved {
            position: close_pos,
        });
        ui.window().dispatch_event(WindowEvent::PointerPressed {
            position: close_pos,
            button: PointerEventButton::Left,
        });
        ui.window().dispatch_event(WindowEvent::PointerReleased {
            position: close_pos,
            button: PointerEventButton::Left,
        });

        assert!(
            close_clicked.get(),
            "X close button must still respond to clicks after dragging the header"
        );
    }

    #[test]
    fn test_battery_slider_smooth_drag_snaps_on_release_and_supports_cancel() {
        init_headless_platform();
        let ui = MainWindow::new().expect("MainWindow should instantiate headlessly");
        configure_battery_only_window(&ui);

        let commits: Rc<RefCell<Vec<(bool, i32)>>> = Rc::new(RefCell::new(Vec::new()));
        {
            let log = commits.clone();
            ui.on_battery_care_changed(move |enabled, limit| {
                log.borrow_mut().push((enabled, limit));
            });
        }

        // Layout with only Battery Care card visible:
        // Window width = 436px, outer padding = 12px -> card x=12..424 (412px), card padding = 10px
        // Slider row x=22..324 (width = 412 - 20 - 82(Once button) - 8(spacing) = 302px)
        // Track inside slider: track_x = 9px -> x_start = 31px, track_w = 284px (x_end = 315px)
        // Vertical: top padding 12 + header ~30 + spacing 9 + card padding 10 + section header ~18 + spacing 6 + slider mid 12 = ~97px
        let track_start = 31.0_f32;
        let track_w = 284.0_f32;
        let slider_y = 97.0_f32;

        // 1. Drag smoothly through intermediate 1% points to 63% -> must NOT commit mid-drag,
        //    then snap to 65% on release
        let pos_72 = LogicalPosition::new(track_start + track_w * 0.72, slider_y);
        let pos_63 = LogicalPosition::new(track_start + track_w * 0.63, slider_y);
        ui.window().dispatch_event(WindowEvent::PointerPressed {
            position: pos_72,
            button: PointerEventButton::Left,
        });
        ui.window()
            .dispatch_event(WindowEvent::PointerMoved { position: pos_63 });
        assert!(
            commits.borrow().is_empty(),
            "battery_care_changed must not fire mid-drag"
        );
        ui.window().dispatch_event(WindowEvent::PointerReleased {
            position: pos_63,
            button: PointerEventButton::Left,
        });
        assert_eq!(*commits.borrow(), vec![(true, 65)]);

        // 2. Drag to 94% (>= 90% threshold) -> disables charge limit (Off / 100%) on release
        let pos_94 = LogicalPosition::new(track_start + track_w * 0.94, slider_y);
        ui.window().dispatch_event(WindowEvent::PointerPressed {
            position: pos_63,
            button: PointerEventButton::Left,
        });
        ui.window()
            .dispatch_event(WindowEvent::PointerMoved { position: pos_94 });
        ui.window().dispatch_event(WindowEvent::PointerReleased {
            position: pos_94,
            button: PointerEventButton::Left,
        });
        assert_eq!(
            commits.borrow().last().copied().map(|(e, _)| e),
            Some(false)
        );

        // 3. Start dragging then cancel via drag_cancel_seq (as hide_popup does) -> must NOT commit
        let count_before = commits.borrow().len();
        let pos_55 = LogicalPosition::new(track_start + track_w * 0.55, slider_y);
        ui.window().dispatch_event(WindowEvent::PointerPressed {
            position: pos_55,
            button: PointerEventButton::Left,
        });
        ui.set_drag_cancel_seq(ui.get_drag_cancel_seq().wrapping_add(1));
        ui.window().dispatch_event(WindowEvent::PointerReleased {
            position: LogicalPosition::new(-1.0, -1.0),
            button: PointerEventButton::Left,
        });
        assert_eq!(
            commits.borrow().len(),
            count_before,
            "canceling drag on popup hide must not commit a bogus limit"
        );
    }
}
