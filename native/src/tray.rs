//! The tray icon and its menu on Windows (`tray-icon`, the crate the Tauri
//! tray is built on), as `app/src-tauri/src/tray.rs` has them, but with a
//! plain microphone for a picture (`tray_picture.rs`), white or dark as the
//! taskbar needs: the tooltip with the status and the speech model, a left
//! click that opens Scribe, and the eight items of [`MENU`] on a right
//! click, each doing what [`perform`] says. Once all-day listening is set
//! up, the picture has a mark, the tooltip a line of its own, and the menu a
//! part above dictation's items ([`Part`]).
//!
//! The icon lives on the UI thread, whose event loop also pumps the tray's
//! messages. It must be removed with [`stop`] before the process ends,
//! or Windows keeps a dead icon in the tray until the mouse passes over it.
#![forbid(unsafe_code)]

use std::cell::RefCell;
use std::sync::Arc;

use scribe_core::ambient::shown::{Mark, Shown};
use scribe_core::host::Host;
use tray_icon::menu::{CheckMenuItem, IsMenuItem, Menu, MenuEvent, MenuId, MenuItem};
use tray_icon::menu::{PredefinedMenuItem, Submenu};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

use crate::host::NativeHost;
use crate::state::View;
use crate::tray_menu::{Entry, Line, MENU, TrayAction, listening_menu};
use crate::tray_menu::{follow_windows_switch, perform, tooltip_text};
use crate::tray_picture::{self, Look};
use crate::win::{self, Hwnd};

struct Tray {
    icon: TrayIcon,
    menu: Menu,
    /// Dictation's own items.
    ids: Vec<(MenuId, TrayAction)>,
    /// All-day listening's, once it is set up.
    listening: Option<Part>,
    launch_at_startup: CheckMenuItem,
    app_name: &'static str,
    /// What the picture was last drawn for, so it is drawn again only when
    /// the taskbar or the mark needs another.
    look: Look,
    /// The mark it should have, also while Windows refuses the picture.
    mark: Mark,
    /// The tooltip as last set, so an unchanged one is not set again.
    tooltip: String,
}

thread_local! {
    static TRAY: RefCell<Option<Tray>> = const { RefCell::new(None) };
}

/// All-day listening's part of the menu, as it stands there.
struct Part {
    lines: Vec<Line>,
    items: Vec<Made>,
}

/// One made [`Line`].
enum Made {
    Words(MenuItem),
    Item(MenuItem, TrayAction),
    More(Submenu, Vec<Made>),
    Separator(PredefinedMenuItem),
}

impl Made {
    fn new(line: &Line) -> Result<Self, String> {
        Ok(match line {
            Line::Words(words) => Self::Words(MenuItem::new(in_a_menu(words), false, None)),
            Line::Item { action, enabled } => {
                Self::Item(MenuItem::new(action.label(), *enabled, None), *action)
            }
            Line::More { words, lines } => {
                let more = Submenu::new(words, true);
                let made: Vec<Self> = lines.iter().map(Self::new).collect::<Result<_, _>>()?;
                let refs: Vec<&dyn IsMenuItem> = made.iter().map(Self::item).collect();
                more.append_items(&refs)
                    .map_err(|error| error.to_string())?;
                Self::More(more, made)
            }
            Line::Separator => Self::Separator(PredefinedMenuItem::separator()),
        })
    }

    fn item(&self) -> &dyn IsMenuItem {
        match self {
            Self::Words(item) | Self::Item(item, _) => item,
            Self::More(more, _) => more,
            Self::Separator(separator) => separator,
        }
    }

    /// Brings the item in line with `now`. `false` when that is another kind
    /// of line, so the part has to be made anew.
    fn follow(&mut self, now: &Line) -> bool {
        match (self, now) {
            (Self::Words(item), Line::Words(words)) => item.set_text(in_a_menu(words)),
            (Self::Item(item, does), Line::Item { action, enabled }) => {
                if does != action {
                    item.set_text(action.label());
                    *does = *action;
                }
                if item.is_enabled() != *enabled {
                    item.set_enabled(*enabled);
                }
            }
            (Self::More(_, made), Line::More { lines, .. }) => return follow_all(made, lines),
            (Self::Separator(_), Line::Separator) => {}
            _ => return false,
        }
        true
    }

    fn action(&self, id: &MenuId) -> Option<TrayAction> {
        match self {
            Self::Item(item, action) => (item.id() == id).then_some(*action),
            Self::More(_, made) => made.iter().find_map(|made| made.action(id)),
            Self::Words(_) | Self::Separator(_) => None,
        }
    }
}

fn follow_all(made: &mut [Made], lines: &[Line]) -> bool {
    made.len() == lines.len()
        && made
            .iter_mut()
            .zip(lines)
            .all(|(made, line)| made.follow(line))
}

/// `&` underlines the next letter in a menu, and an app's name may have one.
fn in_a_menu(words: &str) -> String {
    words.replace('&', "&&")
}

impl Tray {
    fn action(&self, id: &MenuId) -> Option<TrayAction> {
        let own = self.ids.iter().find(|(known, _)| known == id);
        own.map(|(_, action)| *action).or_else(|| {
            let part = self.listening.as_ref()?;
            part.items.iter().find_map(|made| made.action(id))
        })
    }

    /// Brings all-day listening's part in line, in place while its shape
    /// stays, so a menu that is open stays open.
    fn follow_listening(&mut self, shown: Option<&Shown>) {
        let lines = shown.map(listening_menu).unwrap_or_default();
        if let Some(part) = &mut self.listening {
            if part.lines == lines {
                return;
            }
            if follow_all(&mut part.items, &lines) {
                part.lines = lines;
                return;
            }
            for made in &part.items {
                if let Err(error) = self.menu.remove(made.item()) {
                    log::warn!("A line of the tray menu could not be removed. {error}");
                }
            }
            self.listening = None;
        }
        if lines.is_empty() {
            return;
        }
        let made: Result<Vec<Made>, String> = lines.iter().map(Made::new).collect();
        let put = made.and_then(|items| {
            let refs: Vec<&dyn IsMenuItem> = items.iter().map(Made::item).collect();
            self.menu
                .insert_items(&refs, 0)
                .map_err(|error| error.to_string())?;
            Ok(items)
        });
        match put {
            Ok(items) => self.listening = Some(Part { lines, items }),
            Err(error) => log::error!("All-day listening is not in the tray menu: {error}"),
        }
    }

    /// Draws the icon for `look`, unless it is drawn so already.
    fn redraw(&mut self, look: Look) {
        if look == self.look {
            return;
        }
        // Refused while there is no taskbar: the look stays the old one, so
        // the new taskbar's own message brings this back here.
        let set = picture(look)
            .and_then(|icon| self.icon.set_icon(Some(icon)).map_err(|e| e.to_string()));
        match set {
            Ok(()) => {
                self.look = look;
                log::info!("{}", drawn_for(look));
            }
            Err(error) => log::warn!("The tray icon could not be drawn again. {error}"),
        }
    }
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
        // What the item said as it was clicked, whatever it says later.
        let clicked = TRAY.with(|tray| {
            let tray = tray.try_borrow().ok()?;
            tray.as_ref()?.action(&event.id)
        });
        let Some(action) = clicked else {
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
    let look = win::taskbar_look(mark_of(&view));
    let icon = TrayIconBuilder::new()
        .with_menu(Box::new(menu.clone()))
        .with_menu_on_left_click(false)
        .with_tooltip(&tooltip)
        .with_icon(picture(look)?)
        .build()
        .map_err(|error| error.to_string())?;
    log::info!("{}", drawn_for(look));
    win::watch_taskbar(Hwnd(icon.window_handle() as isize));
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
            menu,
            ids,
            listening: None,
            launch_at_startup,
            app_name,
            look,
            mark: look.mark,
            tooltip,
        });
    });
    follow(&view);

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

/// The tooltip, the check mark and all that is shown of all-day listening,
/// from the shell's state.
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
        tray.follow_listening(view.listening.as_ref());
        tray.mark = mark_of(view);
        tray.redraw(Look {
            mark: tray.mark,
            ..tray.look
        });
    });
}

fn mark_of(view: &View) -> Mark {
    view.listening
        .as_ref()
        .map_or(Mark::None, |shown| shown.mark)
}

fn tooltip_for(app_name: &str, view: &View) -> String {
    let engine = (!view.engine.is_empty()).then_some(view.engine.as_str());
    let listening = view.listening.as_ref().map(|shown| shown.text.as_str());
    tooltip_text(app_name, &view.status, listening, engine)
}

/// Draws the icon again when the taskbar's theme or scale changed
/// (`win::watch_taskbar`).
pub fn taskbar_changed() {
    TRAY.with(|tray| {
        let mut tray = tray.borrow_mut();
        let Some(tray) = tray.as_mut() else { return };
        tray.redraw(win::taskbar_look(tray.mark));
    });
}

/// The log's line for a drawn icon, which CI's proofs read.
fn drawn_for(look: Look) -> String {
    let taskbar = if look.light_taskbar { "light" } else { "dark" };
    let mark = match look.mark {
        Mark::None => String::new(),
        mark => format!(", with the mark {mark:?}"),
    };
    format!(
        "Drew the tray icon for a {taskbar} taskbar, {} pixels{mark}",
        look.size
    )
}

fn picture(look: Look) -> Result<Icon, String> {
    Icon::from_rgba(tray_picture::draw(look), look.size, look.size)
        .map_err(|error| error.to_string())
}
