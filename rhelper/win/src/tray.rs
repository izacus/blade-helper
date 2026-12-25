#[cfg(windows)]
use tray_icon::{
    menu::{Menu, MenuId, MenuItem, PredefinedMenuItem},
    Icon, TrayIcon, TrayIconBuilder,
};

#[cfg(windows)]
pub struct TrayIds {
    pub show: MenuId,
    pub perf_balanced: MenuId,
    pub perf_performance: MenuId,
    pub perf_silent: MenuId,
    pub perf_battery_saver: MenuId,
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
    let show_item = MenuItem::new("Show RHelper", true, None);
    let balanced_item = MenuItem::new("Mode: Balanced", true, None);
    let perf_item = MenuItem::new("Mode: Performance", true, None);
    let silent_item = MenuItem::new("Mode: Silent", true, None);
    let battery_item = MenuItem::new("Mode: Battery Saver", true, None);
    let quit_item = MenuItem::new("Exit", true, None);

    let ids = TrayIds {
        show: show_item.id().clone(),
        perf_balanced: balanced_item.id().clone(),
        perf_performance: perf_item.id().clone(),
        perf_silent: silent_item.id().clone(),
        perf_battery_saver: battery_item.id().clone(),
        quit: quit_item.id().clone(),
    };

    let menu = Menu::new();
    menu.append(&show_item)?;
    menu.append(&PredefinedMenuItem::separator())?;
    menu.append(&balanced_item)?;
    menu.append(&perf_item)?;
    menu.append(&silent_item)?;
    menu.append(&battery_item)?;
    menu.append(&PredefinedMenuItem::separator())?;
    menu.append(&quit_item)?;

    let tray = TrayIconBuilder::new()
        .with_tooltip("RHelper — Razer Laptop Control")
        .with_icon(build_tray_icon_rgba())
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false)
        .build()?;

    Ok((tray, ids))
}
