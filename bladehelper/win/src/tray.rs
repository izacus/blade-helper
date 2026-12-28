use librazer::types::{PerfMode, PowerSource};
#[cfg(windows)]
use tray_icon::{
    menu::{Menu, MenuId, MenuItem, PredefinedMenuItem},
    Icon, TrayIcon, TrayIconBuilder,
};

fn perf_mode_name(mode: PerfMode) -> &'static str {
    match mode {
        PerfMode::Balanced => "Balanced",
        PerfMode::Performance => "Performance",
        PerfMode::Silent => "Silent",
        PerfMode::Custom => "Custom",
        PerfMode::BatterySaver => "Battery Saver",
        PerfMode::BatteryBalanced => "Battery Balanced",
    }
}

fn power_source_label(source: PowerSource) -> String {
    match source {
        PowerSource::Battery => "On Battery".to_string(),
        PowerSource::UsbC(watts) => format!("USB-C {}W", watts),
        PowerSource::Ac(watts) => format!("AC {}W", watts),
        PowerSource::Other(code) => format!("Charger (0x{:02x})", code),
    }
}

/// Formats the system tray tooltip showing the active performance profile and power source
/// (charger type or On Battery). Always stays well under Windows' 127-char `szTip` limit.
pub fn format_tray_tooltip(
    perf_mode: Option<PerfMode>,
    power_source: Option<PowerSource>,
) -> String {
    match (perf_mode, power_source) {
        (Some(mode), Some(src)) => {
            format!(
                "BladeHelper — {} ({})",
                perf_mode_name(mode),
                power_source_label(src)
            )
        }
        (Some(mode), None) => format!("BladeHelper — {}", perf_mode_name(mode)),
        (None, Some(src)) => format!("BladeHelper — {}", power_source_label(src)),
        (None, None) => "BladeHelper — Connecting...".to_string(),
    }
}

#[cfg(windows)]
pub struct TrayIds {
    pub show: MenuId,
    pub quit: MenuId,
}

/// Embedded 32x32 RGBA tray icon (dark obsidian badge with neon-green interlocking cyber-blades).
#[cfg(windows)]
const TRAY_ICON_RGBA: &[u8] = include_bytes!("../assets/tray-icon-32.rgba");

#[cfg(windows)]
fn build_tray_icon_rgba() -> Icon {
    Icon::from_rgba(TRAY_ICON_RGBA.to_vec(), 32, 32).expect("valid 32x32 RGBA tray icon")
}

#[cfg(windows)]
pub fn create_tray() -> Result<(TrayIcon, TrayIds), Box<dyn std::error::Error>> {
    let show_item = MenuItem::new("Show BladeHelper", true, None);
    let quit_item = MenuItem::new("Exit", true, None);

    let ids = TrayIds {
        show: show_item.id().clone(),
        quit: quit_item.id().clone(),
    };

    let menu = Menu::new();
    menu.append(&show_item)?;
    menu.append(&PredefinedMenuItem::separator())?;
    menu.append(&quit_item)?;

    let tray = TrayIconBuilder::new()
        .with_tooltip("BladeHelper — Razer Laptop Control")
        .with_icon(build_tray_icon_rgba())
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false)
        .build()?;

    Ok((tray, ids))
}
