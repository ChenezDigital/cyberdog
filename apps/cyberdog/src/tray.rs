//! The tray icon the window closes to (Preferences › General › Window): the window hides instead of closing, and the
//! icon in the notification area brings it back. A double click opens it (Windows; on Linux the desktop's activate, a
//! left click, does); the right-click menu opens it, checks for updates or quits.
//!
//! The icon's events come on other threads. Each one is queued for the app and wakes the UI, which runs for a hidden
//! window too (eframe paints invisible windows directly, a few times a second at most), so the app answers it there.

use crate::i18n::tr;
use std::sync::mpsc;
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

/// What the tray icon asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayAction {
    /// Show the window again.
    Open,
    /// Show the window and look for a newer release.
    CheckUpdates,
    /// Quit the app.
    Quit,
}

/// The tray icon while it shows; dropping it removes it.
pub struct Tray {
    _icon: TrayIcon,
    actions: mpsc::Receiver<TrayAction>,
}

impl Tray {
    /// Puts the icon (`png`, the app's icon) in the notification area, `tooltip` its hover text.
    pub fn new(ctx: &egui::Context, png: &[u8], tooltip: &str) -> Result<Tray, String> {
        let image = image::load_from_memory(png).map_err(|e| format!("the tray icon does not decode: {e}"))?.into_rgba8();
        let (width, height) = image.dimensions();
        let icon = tray_icon::Icon::from_rgba(image.into_raw(), width, height).map_err(|e| e.to_string())?;
        let open = MenuItem::new(tr("Open Cyberdog"), true, None);
        let check = MenuItem::new(tr("Check for updates"), true, None);
        let quit = MenuItem::new(tr("Quit"), true, None);
        let menu = Menu::new();
        menu.append_items(&[&open, &check, &PredefinedMenuItem::separator(), &quit]).map_err(|e| e.to_string())?;
        let (send, actions) = mpsc::channel();
        let ids = [(open.id().clone(), TrayAction::Open), (check.id().clone(), TrayAction::CheckUpdates), (quit.id().clone(), TrayAction::Quit)];
        let (to_app, wake) = (send.clone(), ctx.clone());
        MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |event: MenuEvent| {
            if let Some((_, action)) = ids.iter().find(|(id, _)| *id == event.id) {
                let _ = to_app.send(*action);
                wake.request_repaint();
            }
        })));
        let wake = ctx.clone();
        TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
            let opens = match event {
                TrayIconEvent::DoubleClick { button: MouseButton::Left, .. } => true,
                // Linux sends no double click: the desktop's activate, a left click, opens.
                TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } => cfg!(target_os = "linux"),
                _ => false,
            };
            if opens {
                let _ = send.send(TrayAction::Open);
                wake.request_repaint();
            }
        }));
        let icon = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            // The menu on a right click only: a left click's menu (on by default) also came up on a double click, over
            // the window it opened.
            .with_menu_on_left_click(false)
            .with_tooltip(tooltip)
            .with_icon(icon)
            .build()
            .map_err(|e| e.to_string())?;
        Ok(Tray { _icon: icon, actions })
    }

    /// The next thing the icon asked for, if any.
    pub fn take(&self) -> Option<TrayAction> {
        self.actions.try_recv().ok()
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        // The handlers hold the UI's context and a queue nobody reads once the icon is gone.
        MenuEvent::set_event_handler(None);
        TrayIconEvent::set_event_handler(None::<fn(TrayIconEvent)>);
    }
}
