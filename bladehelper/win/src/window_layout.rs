/// Logical margin (in DIPs at 96 DPI) between the flyout window and the monitor's work-area edges.
pub const FLYOUT_LOGICAL_MARGIN: i32 = 12;

/// Default logical width of the flyout window (in DIPs).
pub const FLYOUT_DEFAULT_WIDTH: f32 = 436.0;

/// Minimum logical dimensions clamped even on very small or extreme-DPI displays.
pub const FLYOUT_MIN_LOGICAL_WIDTH: f32 = 320.0;
pub const FLYOUT_MIN_LOGICAL_HEIGHT: f32 = 240.0;

/// Monitor work area in physical pixels (`rcWork` from `GetMonitorInfoW`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PhysicalRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl PhysicalRect {
    pub fn width(self) -> i32 {
        (self.right - self.left).max(0)
    }

    pub fn height(self) -> i32 {
        (self.bottom - self.top).max(0)
    }
}

/// Logical max-size bounds (in DIPs) for the Slint window on a specific monitor.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LogicalWindowBounds {
    pub max_width: f32,
    pub max_height: f32,
}

/// Converts a logical margin in DIPs into physical pixels for the given monitor DPI.
/// Falls back to 96 DPI if `dpi == 0`.
pub fn scaled_margin_px(logical_margin: i32, dpi: u32) -> i32 {
    let eff_dpi = if dpi == 0 { 96 } else { dpi } as i64;
    ((logical_margin as i64 * eff_dpi + 48) / 96).max(1) as i32
}

/// Computes the maximum logical width and height (in DIPs) that fit comfortably inside
/// `work_area` at `dpi`, leaving a DPI-scaled margin on all sides.
pub fn compute_logical_bounds(work_area: PhysicalRect, dpi: u32) -> LogicalWindowBounds {
    let eff_dpi = if dpi == 0 { 96 } else { dpi };
    let scale = eff_dpi as f32 / 96.0;
    let margin_px = scaled_margin_px(FLYOUT_LOGICAL_MARGIN, eff_dpi);

    let avail_w_px = (work_area.width() - 2 * margin_px).max(1);
    let avail_h_px = (work_area.height() - 2 * margin_px).max(1);

    let max_width = (avail_w_px as f32 / scale)
        .floor()
        .clamp(FLYOUT_MIN_LOGICAL_WIDTH, FLYOUT_DEFAULT_WIDTH);
    let max_height = (avail_h_px as f32 / scale)
        .floor()
        .max(FLYOUT_MIN_LOGICAL_HEIGHT);

    LogicalWindowBounds {
        max_width,
        max_height,
    }
}

/// Computes the bottom-right physical `(x, y)` coordinates for a window of physical size
/// `(win_w, win_h)` inside `work_area` at `target_dpi`, clamping strictly inside `work_area`.
///
/// If the window is currently on a monitor with `current_dpi != target_dpi`, its physical
/// size is rescaled to `target_dpi` so cross-monitor mixed-DPI openings land near the
/// correct bottom-right corner immediately instead of jumping to the middle of the screen.
pub fn compute_flyout_position(
    work_area: PhysicalRect,
    win_w: i32,
    win_h: i32,
    current_dpi: u32,
    target_dpi: u32,
) -> (i32, i32) {
    let eff_cur = if current_dpi == 0 { 96 } else { current_dpi } as i64;
    let eff_tgt = if target_dpi == 0 { 96 } else { target_dpi } as i64;

    let proj_w = if eff_cur == eff_tgt {
        win_w.max(100)
    } else {
        ((win_w.max(100) as i64 * eff_tgt + eff_cur / 2) / eff_cur) as i32
    };
    let proj_h = if eff_cur == eff_tgt {
        win_h.max(100)
    } else {
        ((win_h.max(100) as i64 * eff_tgt + eff_cur / 2) / eff_cur) as i32
    };

    let margin = scaled_margin_px(FLYOUT_LOGICAL_MARGIN, eff_tgt as u32);
    let max_x = (work_area.right - proj_w).max(work_area.left);
    let max_y = (work_area.bottom - proj_h).max(work_area.top);

    let x = (work_area.right - proj_w - margin).clamp(work_area.left, max_x);
    let y = (work_area.bottom - proj_h - margin).clamp(work_area.top, max_y);
    (x, y)
}

/// Clamps an existing user-dragged window position `(cur_x, cur_y)` strictly inside `work_area`
/// without snapping it back to the bottom-right corner. Used when dynamic content changes
/// (e.g., expanding Custom mode) resize the window while it has been dragged elsewhere.
pub fn compute_clamped_position(
    work_area: PhysicalRect,
    cur_x: i32,
    cur_y: i32,
    win_w: i32,
    win_h: i32,
) -> (i32, i32) {
    let w = win_w.max(100);
    let h = win_h.max(100);
    let max_x = (work_area.right - w).max(work_area.left);
    let max_y = (work_area.bottom - h).max(work_area.top);
    (
        cur_x.clamp(work_area.left, max_x),
        cur_y.clamp(work_area.top, max_y),
    )
}

/// Computes an ease-out cubic opacity value (`0..=255`) for normalized progress `t` in `0.0..=1.0`
/// between `from_alpha` and `to_alpha`.
pub fn ease_out_alpha(t: f32, from_alpha: u8, to_alpha: u8) -> u8 {
    let clamped = t.clamp(0.0, 1.0);
    let inv = 1.0 - clamped;
    let eased = 1.0 - inv * inv * inv;
    let value = from_alpha as f32 + (to_alpha as f32 - from_alpha as f32) * eased;
    value.round().clamp(0.0, 255.0) as u8
}
