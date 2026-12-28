//! Native Windows color picker dialog (`ChooseColorW`) and `COLORREF` conversion helpers.
//!
//! IMPORTANT: `ChooseColorW` runs its own Win32 modal message loop. Calling it synchronously
//! on Winit/Slint's UI thread causes Winit `EventLoopRunner` re-entrancy panics/hangs when
//! Windows dispatches `WM_ENABLE`/`WM_ACTIVATE`/`WM_PAINT` back into the owner window.
//! Always invoke [`pick_color`] from a dedicated background OS thread with no cross-thread
//! `hwndOwner`; our `CC_ENABLEHOOK` projects mixed-DPI dimensions, positions the dialog
//! cleanly next to BladeHelper at `HWND_TOPMOST`, and hands foreground focus back to
//! BladeHelper on `WM_DESTROY` while the picker thread still holds foreground privilege.

use librazer::types::Rgb;

/// Physical screen-pixel rectangle `(left, top, right, bottom)`.
pub type ScreenRect = (i32, i32, i32, i32);

/// Converts an [`Rgb`] color into a Win32 `COLORREF` (`0x00BBGGRR`).
pub const fn rgb_to_colorref(rgb: Rgb) -> u32 {
    ((rgb.b as u32) << 16) | ((rgb.g as u32) << 8) | (rgb.r as u32)
}

/// Converts a Win32 `COLORREF` (`0x00BBGGRR`) into an [`Rgb`] color.
pub const fn colorref_to_rgb(colorref: u32) -> Rgb {
    Rgb::new(
        (colorref & 0xff) as u8,
        ((colorref >> 8) & 0xff) as u8,
        ((colorref >> 16) & 0xff) as u8,
    )
}

/// Default 16 custom color slots seeded into the Windows Color Picker palette.
pub const fn default_custom_colors() -> [u32; 16] {
    [
        rgb_to_colorref(Rgb::RAZER_GREEN),
        rgb_to_colorref(Rgb::new(0xff, 0xff, 0xff)),
        rgb_to_colorref(Rgb::new(0xff, 0xdd, 0xaa)),
        rgb_to_colorref(Rgb::new(0x00, 0xd4, 0xff)),
        rgb_to_colorref(Rgb::new(0x20, 0x70, 0xff)),
        rgb_to_colorref(Rgb::new(0x9b, 0x30, 0xff)),
        rgb_to_colorref(Rgb::new(0xff, 0x20, 0x70)),
        rgb_to_colorref(Rgb::new(0xff, 0x28, 0x00)),
        rgb_to_colorref(Rgb::new(0xff, 0x88, 0x00)),
        rgb_to_colorref(Rgb::new(0xff, 0xd0, 0x00)),
        rgb_to_colorref(Rgb::new(0x00, 0xff, 0x90)),
        rgb_to_colorref(Rgb::new(0x00, 0x99, 0x99)),
        rgb_to_colorref(Rgb::new(0x40, 0x40, 0x40)),
        rgb_to_colorref(Rgb::new(0x80, 0x80, 0x80)),
        rgb_to_colorref(Rgb::new(0xc0, 0xc0, 0xc0)),
        rgb_to_colorref(Rgb::new(0x00, 0x00, 0x00)),
    ]
}

/// Projects a physical dimension measured at `source_dpi` to `target_dpi`.
pub fn project_dpi_size(size: i32, source_dpi: u32, target_dpi: u32) -> i32 {
    if source_dpi == 0 || target_dpi == 0 || source_dpi == target_dpi {
        return size;
    }
    ((size as i64 * target_dpi as i64 + (source_dpi as i64 / 2)) / source_dpi as i64) as i32
}

/// Computes a screen position `(x, y)` for a `dlg_w x dlg_h` color dialog anchored next to
/// `anchor` (BladeHelper's window rect), preferring placement to its left and clamping
/// strictly inside `work_area`.
pub fn compute_picker_position(
    anchor: ScreenRect,
    dlg_w: i32,
    dlg_h: i32,
    work_area: ScreenRect,
) -> (i32, i32) {
    const GAP: i32 = 8;
    let (aleft, _atop, aright, abottom) = anchor;
    let (wleft, wtop, wright, wbottom) = work_area;

    let preferred_left = aleft - dlg_w - GAP;
    let x = if preferred_left >= wleft {
        preferred_left
    } else if aright + GAP + dlg_w <= wright {
        aright + GAP
    } else {
        aleft + ((aright - aleft) - dlg_w) / 2
    };
    let y = abottom - dlg_h;

    let max_x = (wright - dlg_w).max(wleft);
    let max_y = (wbottom - dlg_h).max(wtop);
    (x.clamp(wleft, max_x), y.clamp(wtop, max_y))
}

#[cfg(windows)]
mod win32 {
    use super::{
        colorref_to_rgb, compute_picker_position, default_custom_colors, project_dpi_size,
        rgb_to_colorref, ScreenRect,
    };
    use librazer::types::Rgb;
    use std::sync::atomic::{AtomicIsize, Ordering};
    use std::sync::Mutex;
    use windows_sys::Win32::Foundation::{HWND, LPARAM, POINT, RECT, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };
    use windows_sys::Win32::UI::Controls::Dialogs::{
        ChooseColorW, CC_ANYCOLOR, CC_ENABLEHOOK, CC_FULLOPEN, CC_RGBINIT, CHOOSECOLORW,
    };
    use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, GetDpiForWindow, MDT_EFFECTIVE_DPI};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindowRect, PostMessageW, SetForegroundWindow, SetWindowPos, HWND_TOPMOST, IDCANCEL,
        SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, WM_COMMAND, WM_DESTROY, WM_INITDIALOG,
    };

    static CUSTOM_COLORS: Mutex<[u32; 16]> = Mutex::new(default_custom_colors());
    static ACTIVE_PICKER_HWND: AtomicIsize = AtomicIsize::new(0);
    static RETURN_FOCUS_HWND: AtomicIsize = AtomicIsize::new(0);

    struct PickerHookData {
        anchor_rect: Option<ScreenRect>,
    }

    unsafe extern "system" fn color_dialog_hook(
        hdlg: HWND,
        msg: u32,
        _wparam: WPARAM,
        lparam: LPARAM,
    ) -> usize {
        if msg == WM_INITDIALOG {
            ACTIVE_PICKER_HWND.store(hdlg as isize, Ordering::Release);

            let mut x = 0i32;
            let mut y = 0i32;
            let mut flags = SWP_NOSIZE | SWP_SHOWWINDOW | SWP_NOMOVE;

            let cc = lparam as *const CHOOSECOLORW;
            if !cc.is_null() {
                let data = (*cc).lCustData as *const PickerHookData;
                if !data.is_null() {
                    if let Some(anchor) = (*data).anchor_rect {
                        let mut dlg_rect = RECT {
                            left: 0,
                            top: 0,
                            right: 0,
                            bottom: 0,
                        };
                        if GetWindowRect(hdlg, &mut dlg_rect) != 0 {
                            let raw_w = dlg_rect.right - dlg_rect.left;
                            let raw_h = dlg_rect.bottom - dlg_rect.top;
                            let pt = POINT {
                                x: (anchor.0 + anchor.2) / 2,
                                y: (anchor.1 + anchor.3) / 2,
                            };
                            let hmon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
                            let mut mi = MONITORINFO {
                                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                                rcMonitor: RECT {
                                    left: 0,
                                    top: 0,
                                    right: 0,
                                    bottom: 0,
                                },
                                rcWork: RECT {
                                    left: 0,
                                    top: 0,
                                    right: 0,
                                    bottom: 0,
                                },
                                dwFlags: 0,
                            };
                            if !hmon.is_null() && GetMonitorInfoW(hmon, &mut mi) != 0 {
                                let cur_dpi = GetDpiForWindow(hdlg);
                                let mut target_dpi_x: u32 = cur_dpi;
                                let mut target_dpi_y: u32 = cur_dpi;
                                let hr = GetDpiForMonitor(
                                    hmon,
                                    MDT_EFFECTIVE_DPI,
                                    &mut target_dpi_x,
                                    &mut target_dpi_y,
                                );
                                let target_dpi = if hr == 0 && target_dpi_x > 0 {
                                    target_dpi_x
                                } else {
                                    cur_dpi
                                };
                                let dlg_w = project_dpi_size(raw_w, cur_dpi, target_dpi);
                                let dlg_h = project_dpi_size(raw_h, cur_dpi, target_dpi);
                                let work = (
                                    mi.rcWork.left,
                                    mi.rcWork.top,
                                    mi.rcWork.right,
                                    mi.rcWork.bottom,
                                );
                                let (px, py) = compute_picker_position(anchor, dlg_w, dlg_h, work);
                                x = px;
                                y = py;
                                flags = SWP_NOSIZE | SWP_SHOWWINDOW;
                            }
                        }
                    }
                }
            }

            SetWindowPos(hdlg, HWND_TOPMOST, x, y, 0, 0, flags);
            SetForegroundWindow(hdlg);
        } else if msg == WM_DESTROY {
            ACTIVE_PICKER_HWND.store(0, Ordering::Release);
            // Hand foreground focus back to BladeHelper while this thread still holds foreground privilege
            let return_hwnd = RETURN_FOCUS_HWND.swap(0, Ordering::AcqRel);
            if return_hwnd != 0 {
                SetForegroundWindow(return_hwnd as HWND);
            }
        }
        0
    }

    /// Brings an already-open Color Picker dialog back to the foreground, if one exists.
    pub fn focus_active_picker() {
        let raw = ACTIVE_PICKER_HWND.load(Ordering::Acquire);
        if raw != 0 {
            unsafe {
                SetForegroundWindow(raw as HWND);
            }
        }
    }

    /// Cancels and closes an active Color Picker dialog, if one is currently open
    /// (used when BladeHelper hides, exits, or Windows Dynamic Lighting takes over).
    pub fn close_active_picker() {
        RETURN_FOCUS_HWND.store(0, Ordering::Release);
        let raw = ACTIVE_PICKER_HWND.load(Ordering::Acquire);
        if raw != 0 {
            unsafe {
                PostMessageW(raw as HWND, WM_COMMAND, IDCANCEL as usize, 0);
            }
        }
    }

    /// Opens the native Windows Color Picker dialog (`ChooseColorW`) safely without an owner
    /// `HWND` (suitable for running on a dedicated OS thread so Winit's UI thread never blocks
    /// or re-enters). Positions the dialog next to `anchor_rect`, elevates it above topmost
    /// flyouts, and returns foreground focus to `return_focus_hwnd` on close.
    pub fn pick_color(
        initial: Rgb,
        anchor_rect: Option<ScreenRect>,
        return_focus_hwnd: isize,
    ) -> Option<Rgb> {
        RETURN_FOCUS_HWND.store(return_focus_hwnd, Ordering::Release);

        let mut custom = CUSTOM_COLORS
            .lock()
            .map(|g| *g)
            .unwrap_or_else(|_| default_custom_colors());
        let hook_data = PickerHookData { anchor_rect };

        let mut cc = CHOOSECOLORW {
            lStructSize: std::mem::size_of::<CHOOSECOLORW>() as u32,
            hwndOwner: std::ptr::null_mut(),
            hInstance: std::ptr::null_mut(),
            rgbResult: rgb_to_colorref(initial),
            lpCustColors: custom.as_mut_ptr(),
            Flags: CC_RGBINIT | CC_FULLOPEN | CC_ANYCOLOR | CC_ENABLEHOOK,
            lCustData: (&hook_data as *const PickerHookData) as isize,
            lpfnHook: Some(color_dialog_hook),
            lpTemplateName: std::ptr::null(),
        };

        let accepted = unsafe { ChooseColorW(&mut cc) };
        ACTIVE_PICKER_HWND.store(0, Ordering::Release);
        RETURN_FOCUS_HWND.store(0, Ordering::Release);

        if let Ok(mut guard) = CUSTOM_COLORS.lock() {
            *guard = custom;
        }

        if accepted != 0 {
            Some(colorref_to_rgb(cc.rgbResult))
        } else {
            None
        }
    }
}

#[cfg(windows)]
pub use win32::{close_active_picker, focus_active_picker, pick_color};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_colorref_roundtrip_and_byte_order() {
        let rgb = Rgb::new(0x12, 0x34, 0x56);
        let cref = rgb_to_colorref(rgb);
        // Win32 COLORREF is 0x00BBGGRR
        assert_eq!(cref, 0x0056_3412);
        assert_eq!(colorref_to_rgb(cref), rgb);

        let green = Rgb::RAZER_GREEN;
        assert_eq!(colorref_to_rgb(rgb_to_colorref(green)), green);
        assert_eq!(rgb_to_colorref(Rgb::new(0xff, 0x00, 0x00)), 0x0000_00ff);
        assert_eq!(rgb_to_colorref(Rgb::new(0x00, 0x00, 0xff)), 0x00ff_0000);
    }

    #[test]
    fn test_project_dpi_size() {
        assert_eq!(project_dpi_size(450, 96, 96), 450);
        assert_eq!(project_dpi_size(900, 192, 96), 450);
        assert_eq!(project_dpi_size(450, 96, 144), 675);
        assert_eq!(project_dpi_size(450, 0, 96), 450);
    }

    #[test]
    fn test_compute_picker_position_prefers_left_and_clamps_to_work_area() {
        let work = (0, 0, 1920, 1040);
        // Flyout anchored at bottom-right (1472..1908, 280..1028)
        let anchor = (1472, 280, 1908, 1028);
        let (x, y) = compute_picker_position(anchor, 450, 330, work);
        assert_eq!(x, 1472 - 450 - 8);
        assert_eq!(y, 1028 - 330);

        // Flyout dragged to far-left edge -> places dialog to its right
        let left_anchor = (10, 200, 446, 940);
        let (rx, ry) = compute_picker_position(left_anchor, 450, 330, work);
        assert_eq!(rx, 446 + 8);
        assert_eq!(ry, 940 - 330);
    }
}
