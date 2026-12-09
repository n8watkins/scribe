//! The tray icon and its menu on Windows (`tray-icon`, the crate the Tauri
//! tray is built on), as `app/src-tauri/src/tray.rs` has them: the app's
//! icon, the tooltip with the status and the speech model, a left click
//! that opens Scribe, and the eight items of [`MENU`] on a right click,
//! each doing what [`perform`] says.
//!
//! The icon lives on the UI thread, whose event loop also pumps the tray's
//! messages. It must be removed with [`stop`] before the process ends,
//! or Windows keeps a dead icon in the tray until the mouse passes over it.
#![forbid(unsafe_code)]

use std::cell::RefCell;
use std::sync::Arc;

use scribe_core::host::Host;
use tray_icon::menu::PredefinedMenuItem;
use tray_icon::menu::{CheckMenuItem, IsMenuItem, Menu, MenuEvent, MenuId, MenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

use crate::host::NativeHost;
use crate::state::View;
use crate::tray_menu::{Entry, MENU, TrayAction, follow_windows_switch, perform, tooltip_text};

/// The app's own icon, the one the Tauri tray shows (its window icon).
const ICON_PNG: &[u8] = include_bytes!("../../app/src-tauri/icons/32x32.png");

struct Tray {
    icon: TrayIcon,
    launch_at_startup: CheckMenuItem,
    app_name: &'static str,
    /// The tooltip as last set, so an unchanged one is not set again.
    tooltip: String,
}

thread_local! {
    static TRAY: RefCell<Option<Tray>> = const { RefCell::new(None) };
}

/// Puts the icon in the tray, on the UI thread, with the menu wired to the
/// engine through `host`, and keeps its tooltip and check mark following
/// the shell's state.
pub fn start(host: &Arc<NativeHost>) -> Result<(), String> {
    let menu = Menu::new();
    let view = host.state().view();
    let mut ids: Vec<(MenuId, TrayAction)> = Vec::new();
    let mut launch_at_startup = None;
    let mut items: Vec<Box<dyn IsMenuItem>> = Vec::new();
    for entry in MENU {
        match entry {
            Entry::Separator => items.push(Box::new(PredefinedMenuItem::separator())),
            Entry::Item(action) if action.checkable() => {
                let item = CheckMenuItem::new(action.label(), true, view.launch_at_startup, None);
                ids.push((item.id().clone(), action));
                launch_at_startup = Some(item.clone());
                items.push(Box::new(item));
            }
            Entry::Item(action) => {
                let item = MenuItem::new(action.label(), true, None);
                ids.push((item.id().clone(), action));
                items.push(Box::new(item));
            }
        }
    }
    let refs: Vec<&dyn IsMenuItem> = items.iter().map(|item| item.as_ref()).collect();
    menu.append_items(&refs)
        .map_err(|error| error.to_string())?;
    let launch_at_startup = launch_at_startup.ok_or("the menu has no Launch at startup item")?;

    // Menu clicks arrive on the UI thread, inside the tray window's message;
    // each runs once that message is done.
    let menu_host = host.clone();
    MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
        let Some(action) = ids
            .iter()
            .find(|(id, _)| *id == event.id)
            .map(|(_, action)| *action)
        else {
            return;
        };
        let host = menu_host.clone();
        let _ = slint::invoke_from_event_loop(move || {
            let checked = TRAY
                .with(|tray| {
                    tray.borrow()
                        .as_ref()
                        .map(|tray| tray.launch_at_startup.is_checked())
                })
                .unwrap_or(false);
            log::info!("Tray menu: {}", action.label());
            if let Some(writing) = perform(action, &host, checked) {
                // The menu flipped the tick itself. Once the setting is
                // written or refused, the tick shows the stored value again:
                // a refusal stores nothing, so the view does not change and
                // nothing else would put the tick back.
                let _ = std::thread::Builder::new()
                    .name("launch-at-startup-tick".into())
                    .spawn(move || {
                        let _ = writing.join();
                        let _ = slint::invoke_from_event_loop(move || {
                            follow(&host.state().view());
                        });
                    });
            }
        });
    })));
    // A left click opens Scribe; the menu stays on the right button. (The
    // crate keeps the first handler it is given for the process's life.)
    let click_host = host.clone();
    TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
        if let TrayIconEvent::Click {
            button,
            button_state,
            ..
        } = &event
        {
            log::debug!("Tray icon: {button:?} button {button_state:?}");
        }
        // Before the menu opens (on hover, and on the right button going
        // down; the menu opens when it comes up), refresh the "Launch at
        // startup" tick from Windows' Startup apps switch, as the Tauri tray.
        if matches!(
            event,
            TrayIconEvent::Enter { .. }
                | TrayIconEvent::Click {
                    button: MouseButton::Right,
                    button_state: MouseButtonState::Down,
                    ..
                }
        ) {
            follow_windows_switch(click_host.cell().get(), click_host.sign_in_allowed());
        }
        if let TrayIconEvent::Click {
            button: MouseButton::Left,
            button_state: MouseButtonState::Up,
            ..
        } = event
        {
            let host = click_host.clone();
            let _ = slint::invoke_from_event_loop(move || {
                perform(TrayAction::OpenScribe, &host, false);
            });
        }
    }));

    let app_name = host.flavor().display_name();
    let tooltip = tooltip_for(app_name, &view);
    let icon = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false)
        .with_tooltip(&tooltip)
        .with_icon(icon()?)
        .build()
        .map_err(|error| error.to_string())?;
    // `tray-icon` goes on without an error when Windows refuses the icon (it
    // adds it again when a taskbar starts), so ask Windows where it is. For
    // an icon under "Show hidden icons" (where Windows 11 puts a new app's
    // icon) Windows reports the place of that arrow.
    match icon.rect() {
        Some(rect) => log::info!(
            "The tray icon is in the notification area (Windows reports {:.0},{:.0}, {}x{})",
            rect.position.x,
            rect.position.y,
            rect.size.width,
            rect.size.height
        ),
        None => log::warn!(
            "The tray icon is added, but Windows does not say where it is (no taskbar yet?)"
        ),
    }
    TRAY.with(|tray| {
        *tray.borrow_mut() = Some(Tray {
            icon,
            launch_at_startup,
            app_name,
            tooltip,
        });
    });

    host.state().on_change({
        let host = host.clone();
        move || {
            let host = host.clone();
            // The view is read on the UI thread, when the tray is written,
            // so a newer one is never overwritten by an older one.
            let _ = slint::invoke_from_event_loop(move || follow(&host.state().view()));
        }
    });
    Ok(())
}

/// Takes the icon out of the tray.
pub fn stop() {
    let tray = TRAY.with(|tray| tray.borrow_mut().take());
    if tray.is_some() {
        MenuEvent::set_event_handler(None);
        drop(tray);
        log::info!("The tray icon is removed");
    }
}

/// The tooltip and the check mark, from the shell's state.
fn follow(view: &View) {
    TRAY.with(|tray| {
        let mut tray = tray.borrow_mut();
        let Some(tray) = tray.as_mut() else { return };
        let tooltip = tooltip_for(tray.app_name, view);
        if tooltip != tray.tooltip {
            if let Err(error) = tray.icon.set_tooltip(Some(&tooltip)) {
                log::warn!("The tray tooltip could not be set. {error}");
            }
            tray.tooltip = tooltip;
        }
        if tray.launch_at_startup.is_checked() != view.launch_at_startup {
            tray.launch_at_startup.set_checked(view.launch_at_startup);
        }
    });
}

fn tooltip_for(app_name: &str, view: &View) -> String {
    let engine = (!view.engine.is_empty()).then_some(view.engine.as_str());
    tooltip_text(app_name, &view.status, engine)
}

/// The icon's picture from the app's 32 px PNG.
fn icon() -> Result<Icon, String> {
    let decoder = png::Decoder::new(std::io::Cursor::new(ICON_PNG));
    let mut reader = decoder.read_info().map_err(|error| error.to_string())?;
    let size = reader
        .output_buffer_size()
        .ok_or("the tray icon is too large")?;
    let mut rgba = vec![0; size];
    let info = reader
        .next_frame(&mut rgba)
        .map_err(|error| error.to_string())?;
    if info.color_type != png::ColorType::Rgba || info.bit_depth != png::BitDepth::Eight {
        return Err("the tray icon is not 8-bit RGBA".into());
    }
    rgba.truncate(info.buffer_size());
    Icon::from_rgba(rgba, info.width, info.height).map_err(|error| error.to_string())
}
