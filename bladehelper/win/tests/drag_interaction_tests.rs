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
    use std::sync::{mpsc, OnceLock};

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

    /// Runs a headless Slint test closure on a single dedicated thread so `set_platform`
    /// and all `MainWindow::new()` calls execute on the same thread regardless of Rust's
    /// parallel test runner.
    fn run_on_slint_thread<F: FnOnce() + Send + 'static>(f: F) {
        type Job = Box<dyn FnOnce() + Send>;
        static TX: OnceLock<mpsc::Sender<Job>> = OnceLock::new();
        let tx = TX.get_or_init(|| {
            let (tx, rx) = mpsc::channel::<Job>();
            std::thread::spawn(move || {
                let _ = slint::platform::set_platform(Box::new(HeadlessPlatform));
                while let Ok(job) = rx.recv() {
                    job();
                }
            });
            tx
        });
        let (done_tx, done_rx) = mpsc::channel::<std::thread::Result<()>>();
        tx.send(Box::new(move || {
            let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(f));
            let _ = done_tx.send(res);
        }))
        .expect("headless Slint worker thread should be alive");
        if let Err(payload) = done_rx.recv().expect("headless Slint job should complete") {
            std::panic::resume_unwind(payload);
        }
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
        run_on_slint_thread(|| {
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
        });
    }

    #[test]
    fn test_battery_slider_smooth_drag_snaps_on_release_and_supports_cancel() {
        run_on_slint_thread(|| {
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
        });
    }

    #[test]
    fn test_keyboard_color_button_disabled_when_dynamic_lighting_enabled() {
        run_on_slint_thread(|| {
            let ui = MainWindow::new().expect("MainWindow should instantiate headlessly");
            ui.set_connected(true);
            ui.set_device_name("BladeHelper — Test".into());
            ui.set_device_subtitle("RZ09-0530 • FW 1.4.0.0 • v1.0.4".into());
            ui.set_has_plugged_in_section(false);
            ui.set_has_battery_section(false);
            ui.set_has_fan_section(false);
            ui.set_has_battery_care(false);
            ui.set_has_display_control(false);
            ui.set_has_keyboard_section(true);
            ui.set_has_kbd_backlight(false);
            ui.set_has_fn_key_row(false);
            ui.set_has_kbd_rgb(true);
            ui.set_has_lid_logo(false);
            ui.set_kbd_effect_uses_color(true);

            let picker_clicks: Rc<RefCell<Vec<i32>>> = Rc::new(RefCell::new(Vec::new()));
            {
                let log = picker_clicks.clone();
                ui.on_kbd_color_picker_clicked(move |slot| log.borrow_mut().push(slot));
            }
            let dl_link_clicks = Rc::new(Cell::new(0u32));
            {
                let count = dl_link_clicks.clone();
                ui.on_open_dynamic_lighting(move || count.set(count.get() + 1));
            }

            // Card layout with only keyboard header + Color row:
            // Window width=436 -> card x=12..424, padding=10 -> row x=22..414 (392px).
            // Label=56px + spacing=7px -> controls x=85..414 (329px), split 50/50 with 7px gap:
            // Left 50% (ComboBox): x=85..246 (161px)
            // Right 50% (Color buttons): x=253..414 (161px):
            //   - Single color: spans x=253..414 (center ~333)
            //   - Dual color: Color 1 x=253..331 (center ~292), Color 2 x=336..414 (center ~375)
            // Vertical: top padding 12 + header ~30 + spacing 9 + card padding 10 + section header 18 + spacing 7 + half of 28 = ~100px.
            // Dynamic Lighting link (when visible): below Color row (y=86..114) + spacing 7 -> y=121..145 (center ~133), left-aligned at x=22..
            let color1_pos = LogicalPosition::new(292.0, 100.0);
            let color2_pos = LogicalPosition::new(375.0, 100.0);
            let dl_link_pos = LogicalPosition::new(80.0, 133.0);

            // 1. Dynamic Lighting enabled -> color picker button must be disabled and ignore clicks,
            //    while the Windows Dynamic Lighting link is visible and clickable
            ui.set_dynamic_lighting_enabled(true);
            ui.set_kbd_effect_uses_color2(false);
            ui.window().dispatch_event(WindowEvent::PointerMoved {
                position: color1_pos,
            });
            ui.window().dispatch_event(WindowEvent::PointerPressed {
                position: color1_pos,
                button: PointerEventButton::Left,
            });
            ui.window().dispatch_event(WindowEvent::PointerReleased {
                position: color1_pos,
                button: PointerEventButton::Left,
            });
            assert!(
                picker_clicks.borrow().is_empty(),
                "color picker must stay disabled while Windows Dynamic Lighting is enabled"
            );
            ui.window().dispatch_event(WindowEvent::PointerMoved {
                position: dl_link_pos,
            });
            ui.window().dispatch_event(WindowEvent::PointerPressed {
                position: dl_link_pos,
                button: PointerEventButton::Left,
            });
            ui.window().dispatch_event(WindowEvent::PointerReleased {
                position: dl_link_pos,
                button: PointerEventButton::Left,
            });
            assert_eq!(
                dl_link_clicks.get(),
                1,
                "Windows Dynamic Lighting link must be visible and clickable when enabled"
            );

            // 2. Dynamic Lighting disabled -> link is hidden, and single color button spans the full right 50% area
            ui.set_dynamic_lighting_enabled(false);
            ui.window().dispatch_event(WindowEvent::PointerMoved {
                position: dl_link_pos,
            });
            ui.window().dispatch_event(WindowEvent::PointerPressed {
                position: dl_link_pos,
                button: PointerEventButton::Left,
            });
            ui.window().dispatch_event(WindowEvent::PointerReleased {
                position: dl_link_pos,
                button: PointerEventButton::Left,
            });
            assert_eq!(
                dl_link_clicks.get(),
                1,
                "Windows Dynamic Lighting link must be hidden when Dynamic Lighting is disabled"
            );
            ui.window().dispatch_event(WindowEvent::PointerMoved {
                position: color1_pos,
            });
            ui.window().dispatch_event(WindowEvent::PointerPressed {
                position: color1_pos,
                button: PointerEventButton::Left,
            });
            ui.window().dispatch_event(WindowEvent::PointerReleased {
                position: color1_pos,
                button: PointerEventButton::Left,
            });
            assert_eq!(
                *picker_clicks.borrow(),
                vec![0],
                "single color button must span the right 50% area and fire slot 0"
            );

            // 3. Dual-color effect (e.g. Breathing / Starlight) -> splits right 50% into Color 1 and Color 2
            ui.set_kbd_effect_uses_color2(true);
            ui.window().dispatch_event(WindowEvent::PointerMoved {
                position: color2_pos,
            });
            ui.window().dispatch_event(WindowEvent::PointerPressed {
                position: color2_pos,
                button: PointerEventButton::Left,
            });
            ui.window().dispatch_event(WindowEvent::PointerReleased {
                position: color2_pos,
                button: PointerEventButton::Left,
            });
            assert_eq!(
                *picker_clicks.borrow(),
                vec![0, 1],
                "dual-color effect must expose Color 2 in the right half of the 50% area"
            );

            // 4. Dual-color + speed effect (e.g. Starlight) -> 28px color squares + speed edittext
            //    Color 1 square: x=253..281 (center ~267), Color 2 square: x=286..314 (center ~300)
            ui.set_kbd_effect_uses_speed(true);
            let sq1_pos = LogicalPosition::new(267.0, 100.0);
            let sq2_pos = LogicalPosition::new(300.0, 100.0);
            for pos in [sq1_pos, sq2_pos] {
                ui.window()
                    .dispatch_event(WindowEvent::PointerMoved { position: pos });
                ui.window().dispatch_event(WindowEvent::PointerPressed {
                    position: pos,
                    button: PointerEventButton::Left,
                });
                ui.window().dispatch_event(WindowEvent::PointerReleased {
                    position: pos,
                    button: PointerEventButton::Left,
                });
            }
            assert_eq!(
                *picker_clicks.borrow(),
                vec![0, 1, 0, 1],
                "speed-enabled dual-color effect must expose both 28px color squares"
            );

            // 5. Color-free effect (e.g. Spectrum / Wave) -> color picker button is disabled
            ui.set_kbd_effect_uses_color(false);
            ui.set_kbd_effect_uses_color2(false);
            ui.set_kbd_effect_uses_speed(false);
            ui.window().dispatch_event(WindowEvent::PointerPressed {
                position: color1_pos,
                button: PointerEventButton::Left,
            });
            ui.window().dispatch_event(WindowEvent::PointerReleased {
                position: color1_pos,
                button: PointerEventButton::Left,
            });
            assert_eq!(
                *picker_clicks.borrow(),
                vec![0, 1, 0, 1],
                "color picker must be disabled for color-free effects"
            );
        });
    }

    #[test]
    fn test_display_checkbox_uses_vrr_when_supported_or_battery_switch_fallback() {
        run_on_slint_thread(|| {
            let ui = MainWindow::new().expect("MainWindow should instantiate headlessly");
            ui.set_connected(true);
            ui.set_device_name("BladeHelper — Test".into());
            ui.set_device_subtitle("RZ09-0530 • FW 1.4.0.0 • v1.1.5".into());
            ui.set_has_plugged_in_section(false);
            ui.set_has_battery_section(false);
            ui.set_has_fan_section(false);
            ui.set_has_battery_care(false);
            ui.set_has_display_control(true);
            ui.set_display_min_hz(60);
            ui.set_display_max_hz(120);
            ui.set_display_current_hz(120);
            ui.set_has_keyboard_section(false);
            ui.set_has_lid_logo(false);

            let drr_events: Rc<RefCell<Vec<bool>>> = Rc::new(RefCell::new(Vec::new()));
            let battery_switch_events: Rc<RefCell<Vec<bool>>> = Rc::new(RefCell::new(Vec::new()));
            {
                let log = drr_events.clone();
                ui.on_display_drr_toggled(move |enable| log.borrow_mut().push(enable));
            }
            {
                let log = battery_switch_events.clone();
                ui.on_display_switch_on_battery_toggled(move |enable| {
                    log.borrow_mut().push(enable)
                });
            }

            // Card layout with only Laptop Display card visible:
            // Top padding 12 + header ~30 + spacing 9 + card padding 10 + section header ~18
            // + spacing 7 + pill row 28 + spacing 7 = ~121px -> CheckBox sits around y=121..145 (center ~133)
            let checkbox_pos = LogicalPosition::new(60.0, 133.0);

            // 1. VRR / DRR supported -> checkbox toggles DRR (never battery refresh switch)
            ui.set_has_display_drr(true);
            ui.set_display_drr_enabled(false);
            ui.window().dispatch_event(WindowEvent::PointerMoved {
                position: checkbox_pos,
            });
            ui.window().dispatch_event(WindowEvent::PointerPressed {
                position: checkbox_pos,
                button: PointerEventButton::Left,
            });
            ui.window().dispatch_event(WindowEvent::PointerReleased {
                position: checkbox_pos,
                button: PointerEventButton::Left,
            });
            assert_eq!(*drr_events.borrow(), vec![true]);
            assert!(battery_switch_events.borrow().is_empty());

            // 2. VRR / DRR unavailable -> checkbox switches to "Switch to 60Hz on battery"
            ui.set_has_display_drr(false);
            ui.set_display_switch_on_battery(false);
            ui.window().dispatch_event(WindowEvent::PointerMoved {
                position: checkbox_pos,
            });
            ui.window().dispatch_event(WindowEvent::PointerPressed {
                position: checkbox_pos,
                button: PointerEventButton::Left,
            });
            ui.window().dispatch_event(WindowEvent::PointerReleased {
                position: checkbox_pos,
                button: PointerEventButton::Left,
            });
            assert_eq!(*drr_events.borrow(), vec![true]);
            assert_eq!(*battery_switch_events.borrow(), vec![true]);

            // 3. Unchecking toggles false
            ui.window().dispatch_event(WindowEvent::PointerPressed {
                position: checkbox_pos,
                button: PointerEventButton::Left,
            });
            ui.window().dispatch_event(WindowEvent::PointerReleased {
                position: checkbox_pos,
                button: PointerEventButton::Left,
            });
            assert_eq!(*battery_switch_events.borrow(), vec![true, false]);

            // 4. Disconnected from daemon -> battery-switch checkbox is disabled and ignores clicks
            ui.set_connected(false);
            ui.window().dispatch_event(WindowEvent::PointerPressed {
                position: checkbox_pos,
                button: PointerEventButton::Left,
            });
            ui.window().dispatch_event(WindowEvent::PointerReleased {
                position: checkbox_pos,
                button: PointerEventButton::Left,
            });
            assert_eq!(*battery_switch_events.borrow(), vec![true, false]);
        });
    }
}
