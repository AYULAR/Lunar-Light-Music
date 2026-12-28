//! The icon in the tray of Windows and macOS.
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

use super::{chosen, MENU};
use crate::{on_ui, App};

pub fn make() -> Result<TrayIcon, String> {
    let menu = Menu::new();
    for (id, label) in MENU {
        let done = if label.is_empty() {
            menu.append(&PredefinedMenuItem::separator())
        } else {
            menu.append(&MenuItem::with_id(id, label, true, None))
        };
        done.map_err(|e| e.to_string())?;
    }
    MenuEvent::set_event_handler(Some(std::sync::Arc::new(|e: MenuEvent| {
        chosen(e.id.as_ref())
    })));
    TrayIconEvent::set_event_handler(Some(|e| {
        if let TrayIconEvent::Click {
            button: MouseButton::Left,
            button_state: MouseButtonState::Up,
            ..
        } = e
        {
            on_ui(App::show_window);
        }
    }));
    let (w, h, rgba) = super::icon();
    let icon = Icon::from_rgba(rgba, w, h).map_err(|e| e.to_string())?;
    TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_tooltip("Lunar Light Music")
        .with_menu_on_left_click(false)
        .with_icon(icon)
        .build()
        .map_err(|e| e.to_string())
}
