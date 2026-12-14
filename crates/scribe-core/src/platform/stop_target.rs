//! Where a dictation's text goes, decided when the user stops it: the rules,
//! kept apart from the system calls that feed them so they are tested on
//! every system. The Windows layer (`windows.rs`, `windows/foreground.rs`)
//! reads the windows and passes their facts in.

use super::{PasteTarget, WindowId};

/// What a stop found to paste into.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopTarget {
    /// An app: the text goes there, and only there.
    App(PasteTarget),
    /// The desktop or the taskbar was in front: no app to paste into, so the
    /// text stays on the clipboard and the user is told.
    NotAnApp,
    /// No window could be read (Alt+Tab in the middle of a switch, the lock
    /// screen), even after the last word's grace, on a system that does tell
    /// windows apart: the text stays on the clipboard and the user is told,
    /// never pasted wherever it lands later.
    Unknown,
    /// This system can't tell windows apart at all (Linux on Wayland, an X
    /// window manager without `_NET_ACTIVE_WINDOW`): there is nothing to hold
    /// the paste to, so it goes wherever the keystrokes land, as it always
    /// did there.
    Untracked,
}

/// What kind of window is in front, as far as the stop cares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowKind {
    /// Another app's window.
    App,
    /// One of Scribe's own windows (the pill, the dashboard, the tray menu).
    Own,
    /// The desktop (Explorer's `Progman` or `WorkerW`).
    Desktop,
    /// The taskbar and its notification area, which a click on Scribe's tray
    /// icon passes through on its way to Scribe's menu.
    Taskbar,
    /// A passing piece of the Windows shell that is in front only between
    /// two apps: the Alt+Tab and Task View switchers, and the window Windows
    /// stages a switch in. Never where the text goes; in front at a stop, the
    /// user is on the way to an app.
    Passing,
    /// Start or Windows Search (a top-level `Windows.UI.Core.CoreWindow`; a
    /// Universal app's sits inside its `ApplicationFrameWindow`). In front, it
    /// takes the text like an app (a dictation into the search box), but once
    /// closed it stays "visible" and cloaked, so it is never remembered as
    /// where the user was, nor brought back.
    StartOrSearch,
}

/// The kind of a window from whether Scribe owns it and its class name.
pub fn window_kind(own: bool, class_name: &str) -> WindowKind {
    if own {
        return WindowKind::Own;
    }
    match class_name {
        "Progman" | "WorkerW" => WindowKind::Desktop,
        "Shell_TrayWnd"
        | "Shell_SecondaryTrayWnd"
        | "NotifyIconOverflowWindow"
        | "TopLevelWindowForOverflowXamlIsland" => WindowKind::Taskbar,
        "MultitaskingViewFrame" | "XamlExplorerHostIslandWindow" | "ForegroundStaging" => {
            WindowKind::Passing
        }
        "Windows.UI.Core.CoreWindow" => WindowKind::StartOrSearch,
        _ => WindowKind::App,
    }
}

/// Whether the foreground hook remembers a window as the last one the user
/// was in before a Scribe window came in front. Apps and the desktop are
/// remembered; the taskbar is not (a click on Scribe's tray icon goes through
/// it, and the app before it is the one the user means), nor are the shell's
/// passing windows, Start and Search, or Scribe's own.
pub fn remembered_by_the_hook(kind: WindowKind) -> bool {
    matches!(kind, WindowKind::App | WindowKind::Desktop)
}

/// Whether a window takes the text when it is itself in front (at the stop,
/// and at the paste for the check against the stop's target): an app, and
/// Start or Search. Not the desktop or the taskbar: with either in front the
/// user left the app, even when the app is File Explorer, whose process also
/// draws the desktop and the taskbar.
pub fn in_front_for_the_paste(kind: WindowKind) -> bool {
    matches!(kind, WindowKind::App | WindowKind::StartOrSearch)
}

/// A window the foreground hook remembers, with its process then: a window
/// handle Windows gives again to a new window after the old one closed then
/// belongs to another process, and no longer counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Remembered {
    pub window: WindowId,
    pub process_id: u32,
}

/// The last few windows the user was in, newest first. More than one, so
/// when the newest has since closed, been minimized or been hidden, the one
/// before it still answers.
#[derive(Debug, Default)]
pub struct RecentWindows(std::collections::VecDeque<Remembered>);

impl RecentWindows {
    /// How many windows are kept.
    pub const KEPT: usize = 8;

    pub const fn new() -> Self {
        Self(std::collections::VecDeque::new())
    }

    /// Puts `window` first (once: a window seen again moves up).
    pub fn remember(&mut self, window: Remembered) {
        self.0.retain(|kept| kept.window != window.window);
        self.0.push_front(window);
        self.0.truncate(Self::KEPT);
    }

    /// The newest window that still `fits` (still open, in the same process,
    /// shown, not minimized: the caller asks the system).
    pub fn newest(&self, fits: impl Fn(Remembered) -> bool) -> Option<Remembered> {
        self.0.iter().copied().find(|window| fits(*window))
    }
}

/// A window as the stop sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SeenWindow {
    pub target: PasteTarget,
    pub kind: WindowKind,
}

/// The stop's target. `foreground` is the window in front (`None`: none
/// could be read); `behind` is the window behind Scribe's
/// ([`window_behind_scribe`]: the one the foreground hook saw last, else the
/// first app below in the Z-order). When Scribe's own window is in front (a
/// click can activate the Tauri pill; the dashboard; the tray menu), `behind`
/// is where the user was. A passing shell window in front (Alt+Tab, Start) is
/// unknown, so the stop reads again after the last word's grace, by when the
/// user has usually landed in an app.
pub fn choose_stop_target(
    foreground: Option<SeenWindow>,
    behind: Option<SeenWindow>,
) -> StopTarget {
    let Some(foreground) = foreground else {
        return StopTarget::Unknown;
    };
    let seen = if foreground.kind == WindowKind::Own {
        match behind {
            Some(behind) => behind,
            None => return StopTarget::Unknown,
        }
    } else {
        foreground
    };
    match seen.kind {
        WindowKind::App | WindowKind::StartOrSearch => StopTarget::App(seen.target),
        WindowKind::Desktop | WindowKind::Taskbar => StopTarget::NotAnApp,
        WindowKind::Own | WindowKind::Passing => StopTarget::Unknown,
    }
}

/// A window below Scribe's in the Z-order, top first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StackedWindow {
    pub window: WindowId,
    /// An app window (not Start or Search, not the desktop) that is not
    /// Scribe's, visible, titled, not a tool window, not cloaked and not
    /// minimized.
    pub takes_paste: bool,
    /// Always on top (`WS_EX_TOPMOST`), like a browser's picture-in-picture
    /// video.
    pub topmost: bool,
}

/// The window behind Scribe's own, one rule for both the stop (where the text
/// goes) and the paste's focus guard (which window it brings forward), so the
/// two always agree: the newest window the foreground hook remembers that
/// still fits (`remembered`); without one (the hook has seen nothing yet, or
/// every window it saw has closed or been minimized since), the first window
/// below that takes a paste and is not always on top. Every always-on-top
/// window sits above every other in the Z-order, so walking down from
/// Scribe's always-on-top pill meets a picture-in-picture video before the
/// app the user was in; it never counts.
pub fn window_behind_scribe(
    remembered: Option<WindowId>,
    below: impl IntoIterator<Item = StackedWindow>,
) -> Option<WindowId> {
    remembered.or_else(|| {
        below
            .into_iter()
            .find(|window| window.takes_paste && !window.topmost)
            .map(|window| window.window)
    })
}

/// The app the paste's focus guard brings forward when Scribe's own window is
/// in front: the window behind Scribe's ([`window_behind_scribe`]) when the
/// hook remembers an app; when it remembers the desktop, the first app below
/// instead, as before the hook. A dictation whose stop found the desktop is
/// never pasted, so this only serves a paste with no stop: Paste last from
/// the dashboard right after a click on the desktop.
pub fn app_to_refocus(
    remembered: Option<(WindowId, WindowKind)>,
    below: impl IntoIterator<Item = StackedWindow>,
) -> Option<WindowId> {
    let remembered_app = remembered
        .filter(|(_, kind)| *kind == WindowKind::App)
        .map(|(window, _)| window);
    window_behind_scribe(remembered_app, below)
}

/// The class of a Universal Windows app's frame. Every such app runs inside
/// one shared `ApplicationFrameHost.exe` frame process; the app itself owns
/// the frame's `Windows.UI.Core.CoreWindow` child.
pub const UWP_FRAME_CLASS: &str = "ApplicationFrameWindow";

/// The process a window counts as for the same-app rule. A Universal Windows
/// app's frame counts as the process of its `CoreWindow` child (`core_child`),
/// so two such apps (Mail and Calculator) never count as one app because
/// they share the frame host; without a child (the app is suspended or
/// minimized), 0, which never matches, so only the same window does.
pub fn app_process(frame_process: u32, class_name: &str, core_child: Option<u32>) -> u32 {
    if class_name != UWP_FRAME_CLASS {
        return frame_process;
    }
    core_child
        .filter(|child| *child != 0 && *child != frame_process)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const EDITOR: PasteTarget = PasteTarget {
        window: 0x10,
        process_id: 100,
    };
    const PILL: PasteTarget = PasteTarget {
        window: 0x20,
        process_id: 1,
    };

    fn seen(target: PasteTarget, kind: WindowKind) -> Option<SeenWindow> {
        Some(SeenWindow { target, kind })
    }

    #[test]
    fn an_app_in_front_at_the_stop_is_the_target() {
        assert_eq!(
            choose_stop_target(seen(EDITOR, WindowKind::App), None),
            StopTarget::App(EDITOR)
        );
    }

    #[test]
    fn scribes_own_window_in_front_means_the_app_the_hook_saw_last() {
        assert_eq!(
            choose_stop_target(seen(PILL, WindowKind::Own), seen(EDITOR, WindowKind::App)),
            StopTarget::App(EDITOR)
        );
        // No app seen (or it closed): unknown, so nothing is pasted.
        assert_eq!(
            choose_stop_target(seen(PILL, WindowKind::Own), None),
            StopTarget::Unknown
        );
        // The desktop was last: not an app.
        assert_eq!(
            choose_stop_target(
                seen(PILL, WindowKind::Own),
                seen(EDITOR, WindowKind::Desktop)
            ),
            StopTarget::NotAnApp
        );
    }

    #[test]
    fn the_desktop_or_the_taskbar_in_front_is_not_an_app() {
        for kind in [WindowKind::Desktop, WindowKind::Taskbar] {
            assert_eq!(
                choose_stop_target(seen(EDITOR, kind), seen(EDITOR, WindowKind::App)),
                StopTarget::NotAnApp,
                "{kind:?}"
            );
        }
    }

    #[test]
    fn no_window_in_front_is_unknown() {
        assert_eq!(
            choose_stop_target(None, seen(EDITOR, WindowKind::App)),
            StopTarget::Unknown
        );
    }

    #[test]
    fn shell_windows_are_known_by_their_class() {
        assert_eq!(window_kind(false, "Progman"), WindowKind::Desktop);
        assert_eq!(window_kind(false, "WorkerW"), WindowKind::Desktop);
        assert_eq!(window_kind(false, "Shell_TrayWnd"), WindowKind::Taskbar);
        assert_eq!(
            window_kind(false, "Shell_SecondaryTrayWnd"),
            WindowKind::Taskbar
        );
        assert_eq!(window_kind(false, "Chrome_WidgetWin_1"), WindowKind::App);
        // Scribe's own windows whatever their class.
        assert_eq!(window_kind(true, "Progman"), WindowKind::Own);
        assert_eq!(window_kind(true, "#32768"), WindowKind::Own);
    }

    #[test]
    fn the_hook_skips_the_taskbar_and_scribes_own_windows() {
        assert!(remembered_by_the_hook(WindowKind::App));
        assert!(remembered_by_the_hook(WindowKind::Desktop));
        assert!(!remembered_by_the_hook(WindowKind::Taskbar));
        assert!(!remembered_by_the_hook(WindowKind::Own));
    }

    /// The review's case: the Tauri pill (always on top) is in front after a
    /// click, a browser's picture-in-picture video (also always on top) is
    /// next in the Z-order, then the editor the user was in.
    #[test]
    fn a_picture_in_picture_window_above_the_app_is_never_refocused() {
        let pip = StackedWindow {
            window: 0x30,
            takes_paste: true,
            topmost: true,
        };
        let hidden = StackedWindow {
            window: 0x31,
            takes_paste: false,
            topmost: false,
        };
        let editor = StackedWindow {
            window: EDITOR.window,
            takes_paste: true,
            topmost: false,
        };
        // The hook's window wins, whatever the Z-order says.
        assert_eq!(
            window_behind_scribe(Some(EDITOR.window), [pip, hidden, editor]),
            Some(EDITOR.window)
        );
        // Without it, the walk passes over the always-on-top window.
        assert_eq!(
            window_behind_scribe(None, [pip, hidden, editor]),
            Some(EDITOR.window)
        );
        assert_eq!(window_behind_scribe(None, [pip, hidden]), None);
    }

    /// The review's case: Scribe started, and the first dictation is started
    /// and stopped from its own dashboard, before the hook has seen any app.
    /// The stop takes the app below (the walk), the same window the focus
    /// guard brings forward, rather than giving up as unknown.
    #[test]
    fn a_first_stop_from_scribes_window_with_nothing_remembered_takes_the_app_below() {
        let editor = StackedWindow {
            window: EDITOR.window,
            takes_paste: true,
            topmost: false,
        };
        let behind = window_behind_scribe(None, [editor]);
        assert_eq!(behind, Some(EDITOR.window));
        let behind = behind.map(|_| SeenWindow {
            target: EDITOR,
            kind: WindowKind::App,
        });
        assert_eq!(
            choose_stop_target(seen(PILL, WindowKind::Own), behind),
            StopTarget::App(EDITOR)
        );
    }

    #[test]
    fn the_shells_passing_windows_are_never_the_target() {
        for class in [
            "MultitaskingViewFrame",
            "XamlExplorerHostIslandWindow",
            "ForegroundStaging",
        ] {
            let kind = window_kind(false, class);
            assert_eq!(kind, WindowKind::Passing, "{class}");
            assert!(!remembered_by_the_hook(kind), "{class}");
            // In front at a stop (Alt+Tab mid-switch): unknown, so the stop
            // reads again after the grace.
            assert_eq!(
                choose_stop_target(seen(EDITOR, kind), None),
                StopTarget::Unknown,
                "{class}"
            );
        }
        // A Universal app's frame is still an app.
        assert_eq!(window_kind(false, UWP_FRAME_CLASS), WindowKind::App);
    }

    const SEARCH: PasteTarget = PasteTarget {
        window: 0x40,
        process_id: 400,
    };

    /// The review's case: a dictation into Start's or Search's box. In front
    /// at the stop it is where the text goes (and the paste check counts it),
    /// but it is never remembered as where the user was, so a closed one
    /// (cloaked, still "visible") is never brought back.
    #[test]
    fn start_or_search_in_front_takes_the_text_but_is_never_remembered() {
        let kind = window_kind(false, "Windows.UI.Core.CoreWindow");
        assert_eq!(kind, WindowKind::StartOrSearch);
        assert_eq!(
            choose_stop_target(seen(SEARCH, kind), None),
            StopTarget::App(SEARCH)
        );
        assert!(in_front_for_the_paste(kind));
        assert!(!remembered_by_the_hook(kind));
    }

    /// Paste last from the dashboard right after a click on the desktop: the
    /// hook remembers the desktop, and the focus guard brings forward the
    /// first app below instead of giving up.
    #[test]
    fn a_remembered_desktop_refocuses_the_first_app_below() {
        let desktop = (0x50, WindowKind::Desktop);
        let editor = StackedWindow {
            window: EDITOR.window,
            takes_paste: true,
            topmost: false,
        };
        assert_eq!(app_to_refocus(Some(desktop), [editor]), Some(EDITOR.window));
        assert_eq!(app_to_refocus(Some(desktop), []), None);
        // A remembered app is brought back, whatever is below.
        assert_eq!(
            app_to_refocus(Some((0x60, WindowKind::App)), [editor]),
            Some(0x60)
        );
        // And the stop, with the desktop behind Scribe's window, is no app.
        assert_eq!(
            choose_stop_target(
                seen(PILL, WindowKind::Own),
                seen(EDITOR, WindowKind::Desktop)
            ),
            StopTarget::NotAnApp
        );
    }

    /// File Explorer's process also draws the desktop and the taskbar: with
    /// either in front at the paste, the user left the app, whatever the
    /// process says.
    #[test]
    fn only_an_app_or_start_in_front_counts_for_the_paste_check() {
        assert!(in_front_for_the_paste(WindowKind::App));
        assert!(in_front_for_the_paste(WindowKind::StartOrSearch));
        for kind in [
            WindowKind::Desktop,
            WindowKind::Taskbar,
            WindowKind::Passing,
            WindowKind::Own,
        ] {
            assert!(!in_front_for_the_paste(kind), "{kind:?}");
        }
    }

    fn remembered(window: WindowId, process_id: u32) -> Remembered {
        Remembered { window, process_id }
    }

    /// The newest window that still fits answers: one closed, minimized,
    /// hidden or whose handle now belongs to another process is passed over
    /// for the one before it.
    #[test]
    fn the_newest_remembered_window_that_still_fits_answers() {
        let mut recent = RecentWindows::default();
        recent.remember(remembered(0x10, 100));
        recent.remember(remembered(0x20, 200));
        recent.remember(remembered(0x30, 300));
        assert_eq!(recent.newest(|_| true), Some(remembered(0x30, 300)));
        // 0x30 minimized or closed since.
        assert_eq!(
            recent.newest(|window| window.window != 0x30),
            Some(remembered(0x20, 200))
        );
        // 0x20's handle reused by process 999: only the process the hook saw
        // counts, so it does not fit either.
        let now_owned_by = |window: Remembered| match window.window {
            0x30 => None,
            0x20 => Some(999),
            _ => Some(100),
        };
        assert_eq!(
            recent.newest(|window| now_owned_by(window) == Some(window.process_id)),
            Some(remembered(0x10, 100))
        );
        assert_eq!(recent.newest(|_| false), None);
    }

    /// The review's case: a window is often activated a moment before it is
    /// shown or titled. The hook keeps it by kind alone, and whether it fits
    /// is asked only when it is read back, by when it does.
    #[test]
    fn a_window_remembered_before_it_shows_answers_once_it_does() {
        let mut recent = RecentWindows::default();
        recent.remember(remembered(0x10, 100));
        // Activated, not yet shown: at the moment it doesn't fit.
        recent.remember(remembered(0x20, 200));
        let shown = std::cell::Cell::new(false);
        let fits = |window: Remembered| window.window != 0x20 || shown.get();
        assert_eq!(recent.newest(fits), Some(remembered(0x10, 100)));
        shown.set(true);
        assert_eq!(recent.newest(fits), Some(remembered(0x20, 200)));
        // What is kept at all is decided by kind alone.
        assert!(remembered_by_the_hook(window_kind(
            false,
            "Chrome_WidgetWin_1"
        )));
        for class in [
            "Shell_TrayWnd",
            "MultitaskingViewFrame",
            "Windows.UI.Core.CoreWindow",
        ] {
            assert!(
                !remembered_by_the_hook(window_kind(false, class)),
                "{class}"
            );
        }
        assert!(!remembered_by_the_hook(window_kind(true, "anything")));
    }

    #[test]
    fn a_window_seen_again_moves_up_and_only_the_last_few_are_kept() {
        let mut recent = RecentWindows::default();
        recent.remember(remembered(0x10, 100));
        recent.remember(remembered(0x20, 200));
        recent.remember(remembered(0x10, 100));
        assert_eq!(recent.newest(|_| true), Some(remembered(0x10, 100)));
        assert_eq!(
            recent.newest(|window| window.window != 0x10),
            Some(remembered(0x20, 200))
        );
        for window in 0..(RecentWindows::KEPT as WindowId + 5) {
            recent.remember(remembered(0x1000 + window, 1));
        }
        assert_eq!(recent.0.len(), RecentWindows::KEPT);
        assert_eq!(
            recent.newest(|window| window.window < 0x1000),
            None,
            "the oldest were dropped"
        );
    }

    #[test]
    fn universal_apps_count_as_their_own_process_not_the_frame_host() {
        // An ordinary window keeps its process.
        assert_eq!(app_process(100, "Notepad", None), 100);
        // A frame counts as the app inside it.
        assert_eq!(app_process(7, UWP_FRAME_CLASS, Some(300)), 300);
        // Two frames of the host never match through the host's process.
        assert_ne!(
            app_process(7, UWP_FRAME_CLASS, Some(300)),
            app_process(7, UWP_FRAME_CLASS, Some(400))
        );
        // No app inside (suspended): unknown, which never matches.
        assert_eq!(app_process(7, UWP_FRAME_CLASS, None), 0);
        assert_eq!(app_process(7, UWP_FRAME_CLASS, Some(7)), 0);
    }
}
