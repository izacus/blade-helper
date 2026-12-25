#[cfg(windows)]
use tray_icon::{
    menu::{Menu, MenuId, MenuItem, PredefinedMenuItem},
    Icon, TrayIcon, TrayIconBuilder,
};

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
