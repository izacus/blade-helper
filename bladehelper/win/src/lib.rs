pub mod battery_power;
pub mod capabilities;
pub mod color_picker;
pub mod display;
pub mod tray;
pub mod window_layout;

#[cfg(windows)]
pub mod ui {
    slint::include_modules!();
}
