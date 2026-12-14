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
    /// screen), even after the last word's grace: the text stays on the
    /// clipboard and the user is told, never pasted wherever it lands later.
    Unknown,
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
        _ => WindowKind::App,
    }
}

/// Whether the foreground hook remembers a window as the last one the user
/// was in before a Scribe window came in front. Apps and the desktop are
/// remembered; the taskbar is not (a click on Scribe's tray icon goes through
/// it, and the app before it is the one the user means), nor are Scribe's own
/// windows.
pub fn remembered_by_the_hook(kind: WindowKind) -> bool {
    matches!(kind, WindowKind::App | WindowKind::Desktop)
}

/// A window as the stop sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SeenWindow {
    pub target: PasteTarget,
    pub kind: WindowKind,
}

/// The stop's target. `foreground` is the window in front (`None`: none
/// could be read); `last` is the last window the foreground hook saw before
/// any of Scribe's own came in front (`None`: none, or it has closed since).
/// When Scribe's own window is in front (a click can activate the Tauri pill;
/// the dashboard; the tray menu), `last` is where the user was.
pub fn choose_stop_target(foreground: Option<SeenWindow>, last: Option<SeenWindow>) -> StopTarget {
    let Some(foreground) = foreground else {
        return StopTarget::Unknown;
    };
    let seen = if foreground.kind == WindowKind::Own {
        match last {
            Some(last) => last,
            None => return StopTarget::Unknown,
        }
    } else {
        foreground
    };
    match seen.kind {
        WindowKind::App => StopTarget::App(seen.target),
        WindowKind::Desktop | WindowKind::Taskbar => StopTarget::NotAnApp,
        WindowKind::Own => StopTarget::Unknown,
    }
}

/// A window below Scribe's in the Z-order, top first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StackedWindow {
    pub window: WindowId,
    /// Not Scribe's, visible, titled, not a tool window, not cloaked.
    pub takes_paste: bool,
    /// Always on top (`WS_EX_TOPMOST`), like a browser's picture-in-picture
    /// video.
    pub topmost: bool,
}

/// The window the paste's focus guard brings forward when one of Scribe's
/// own is in front: the one the foreground hook remembers (`last_app`, an
/// app window still open), which is the one the stop chose; without one, the
/// first window below that takes a paste and is not always on top. Every
/// always-on-top window sits above every other in the Z-order, so walking
/// down from Scribe's always-on-top pill meets a picture-in-picture video
/// before the app the user was in; it never counts.
pub fn window_to_refocus(
    last_app: Option<WindowId>,
    below: impl IntoIterator<Item = StackedWindow>,
) -> Option<WindowId> {
    last_app.or_else(|| {
        below
            .into_iter()
            .find(|window| window.takes_paste && !window.topmost)
            .map(|window| window.window)
    })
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
            window_to_refocus(Some(EDITOR.window), [pip, hidden, editor]),
            Some(EDITOR.window)
        );
        // Without it, the walk passes over the always-on-top window.
        assert_eq!(
            window_to_refocus(None, [pip, hidden, editor]),
            Some(EDITOR.window)
        );
        assert_eq!(window_to_refocus(None, [pip, hidden]), None);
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
