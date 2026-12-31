//! Windows implementation of the platform layer: Win32 foreground-window
//! identity and focus, SendInput keystrokes, and the raw clipboard.

mod call_app;
mod clipboard_loan;
mod file_description;
mod foreground;
mod key_events;
mod layouts;
#[cfg(test)]
mod letter_keys_proof;
mod mic_state;
mod mic_users;
mod pc_state;

pub use self::clipboard_loan::{lend_clipboard_file, lend_clipboard_text, ClipboardLoan};
pub use self::file_description::file_description;
pub(crate) use self::key_events::{hears_keys, keys, listen_for_keys};
pub(crate) use self::layouts::types_a_character;
pub use self::mic_state::{capture_endpoint_muted, microphone_privacy_block};
#[cfg(test)]
pub(crate) use self::mic_users::TestList;
pub(crate) use self::mic_users::TheseMicrophones;
pub(crate) use self::pc_state::ThisPc;
#[cfg(test)]
pub(crate) use self::pc_state::Watch;
use super::{
    app_process, choose_stop_target, file_drop::file_list, in_front_for_the_paste, window_kind,
    PasteTarget, SeenWindow, StackedWindow, StopTarget, WindowId, WindowKind, UWP_FRAME_CLASS,
};
use crate::error::CommandError;
use std::{collections::HashMap, ffi::c_void, mem::size_of, thread, time::Duration};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, GlobalFree, HANDLE, HGLOBAL, HWND};
use windows::Win32::Graphics::Dwm::{DwmGetWindowAttribute, DWMWA_CLOAKED};
use windows::Win32::Security::{
    GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation, TokenIntegrityLevel,
    TOKEN_MANDATORY_LABEL, TOKEN_QUERY,
};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, EnumClipboardFormats, GetClipboardData,
    GetClipboardSequenceNumber, OpenClipboard, RegisterClipboardFormatW, SetClipboardData,
};
use windows::Win32::System::Memory::{
    GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE,
};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetCurrentProcessId, OpenProcess, OpenProcessToken,
    PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS,
    KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, VIRTUAL_KEY, VK_C, VK_CONTROL,
    VK_LCONTROL, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_MENU, VK_RCONTROL, VK_RMENU, VK_RSHIFT, VK_RWIN,
    VK_SHIFT, VK_V,
};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, GetClassNameW, GetForegroundWindow, GetWindow, GetWindowLongPtrW,
    GetWindowTextLengthW, GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible,
    SetForegroundWindow, GWL_EXSTYLE, GW_HWNDNEXT, GW_OWNER, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
};

/// Every modifier whose held state would otherwise combine with injected
/// characters. Includes the generic (`VK_CONTROL`) and side-specific
/// (`VK_LCONTROL`/`VK_RCONTROL`) virtual keys so an explicit key-up is
/// emitted for whichever one Windows is actually tracking.
const MODIFIER_KEYS: [VIRTUAL_KEY; 11] = [
    VK_CONTROL,
    VK_LCONTROL,
    VK_RCONTROL,
    VK_MENU,
    VK_LMENU,
    VK_RMENU,
    VK_SHIFT,
    VK_LSHIFT,
    VK_RSHIFT,
    VK_LWIN,
    VK_RWIN,
];

/// Window classes of console hosts, where a bare Ctrl+C with nothing selected
/// interrupts the running program instead of copying. Those get Ctrl+Shift+C.
const CONSOLE_WINDOW_CLASSES: [&str; 3] = [
    "ConsoleWindowClass",
    "CASCADIA_HOSTING_WINDOW_CLASS",
    "mintty",
];

/// Window classes of the other terminals that can be told by theirs. They
/// copy with keys of their own, so they are not in the list above.
/// Alacritty's class is one that many other apps share.
const OTHER_TERMINAL_WINDOW_CLASSES: [&str; 3] = [
    "org.wezfurlong.wezterm",
    "PuTTY",
    // ConEmu and Cmder.
    "VirtualConsoleClass",
];

/// A full-fidelity copy of the clipboard: every captured format as raw bytes.
#[derive(Debug, Default)]
pub struct ClipboardSnapshot(Vec<(u32, Vec<u8>)>);

pub fn ensure_foreign_focus() -> Result<(), CommandError> {
    let foreground = unsafe { GetForegroundWindow() };
    if foreground.is_invalid() || !is_own_hwnd(foreground) {
        return Ok(());
    }

    // Refocusing another window is allowed because our process currently
    // owns the foreground window. Only an app (`super::app_to_refocus`): a
    // remembered desktop gives way to the first app below.
    let remembered = foreground::last_window().map(|window| {
        let kind = window_kind_of(window);
        (window.0 as WindowId, kind)
    });
    let candidate = super::app_to_refocus(remembered, stacked_below(foreground))
        .map(|window| HWND(window as *mut _));
    if let Some(candidate) = candidate {
        if unsafe { SetForegroundWindow(candidate) }.as_bool() {
            // The target needs time to take keyboard focus before SendInput.
            thread::sleep(Duration::from_millis(100));
            return Ok(());
        }
    }

    log::warn!("Focus guard found no other app window; skipping paste.");
    Err(CommandError::new(
        "paste_target_unavailable",
        "Could not find another app window to paste into. Click into the target app and try again.",
    ))
}

/// The window behind Scribe's own (`top`) for the stop
/// ([`paste_target_at_stop`]), by the same rule the focus guard
/// ([`ensure_foreign_focus`]) uses (`super::window_behind_scribe`): the newest
/// window the foreground hook remembers that still fits; without one, the
/// first app window below `top` that takes a paste, is not minimized and is
/// not always on top.
fn window_behind_scribe(top: HWND) -> Option<HWND> {
    let remembered = foreground::last_window().map(|window| window.0 as WindowId);
    super::window_behind_scribe(remembered, stacked_below(top)).map(|window| HWND(window as *mut _))
}

/// The windows below `top` in the Z-order, top first, as the walk behind
/// Scribe's window sees them: only an app window takes a paste (not Start or
/// Search, which stay "visible" but cloaked once closed, nor the desktop).
fn stacked_below(top: HWND) -> impl Iterator<Item = StackedWindow> {
    std::iter::successors(Some(top), |window| unsafe {
        GetWindow(*window, GW_HWNDNEXT).ok()
    })
    .skip(1)
    .map(|window| StackedWindow {
        window: window.0 as WindowId,
        takes_paste: window_kind_of(window) == WindowKind::App
            && is_paste_target(window)
            && !unsafe { IsIconic(window) }.as_bool(),
        topmost: is_topmost(window),
    })
}

/// Whether a paste could go to `window`, for the foreground hook to remember
/// it and to answer with it later: still open and not minimized (focusing a
/// minimized window leaves it minimized, and the paste goes nowhere visible),
/// and either an app window that takes a paste (shown, titled, not a tool
/// window, not cloaked: Start and Search stay "visible" but cloaked once
/// closed) or the desktop. Not the taskbar, nor the shell's passing windows
/// (`super::remembered_by_the_hook`).
fn fits_behind_scribe(window: HWND) -> bool {
    if !unsafe { IsWindow(window) }.as_bool() || unsafe { IsIconic(window) }.as_bool() {
        return false;
    }
    let kind = window_kind_of(window);
    if !super::remembered_by_the_hook(kind) {
        return false;
    }
    kind == WindowKind::Desktop || is_paste_target(window)
}

fn is_topmost(window: HWND) -> bool {
    let ex_style = unsafe { GetWindowLongPtrW(window, GWL_EXSTYLE) } as u32;
    ex_style & WS_EX_TOPMOST.0 != 0
}

fn class_name(window: HWND) -> String {
    let mut buffer = [0u16; 128];
    let length = unsafe { GetClassNameW(window, &mut buffer) };
    if length <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buffer[..length as usize])
}

/// What kind of window `window` is for the stop (`super::window_kind`).
fn window_kind_of(window: HWND) -> WindowKind {
    window_kind(is_own_hwnd(window), &class_name(window))
}

/// The window as a paste target: its handle, and the process it counts as for
/// the same-app rule (a Universal Windows app's frame counts as the app inside
/// it, `super::app_process`).
fn target_of(window: HWND) -> PasteTarget {
    let mut process_id = 0u32;
    unsafe { GetWindowThreadProcessId(window, Some(&mut process_id)) };
    let class = class_name(window);
    let core_child = if class == UWP_FRAME_CLASS {
        unsafe {
            FindWindowExW(
                window,
                HWND::default(),
                w!("Windows.UI.Core.CoreWindow"),
                PCWSTR::null(),
            )
        }
        .ok()
        .map(|child| {
            let mut child_process = 0u32;
            unsafe { GetWindowThreadProcessId(child, Some(&mut child_process)) };
            child_process
        })
    } else {
        None
    };
    PasteTarget {
        window: window.0 as isize,
        process_id: app_process(process_id, &class, core_child),
    }
}

/// The app window in front, for the paste's check against the stop's target.
/// `None` for anything else (Scribe's own, the desktop, the taskbar, the
/// shell's passing windows: `super::in_front_for_the_paste`), which never
/// matches a target, so the paste is skipped; File Explorer's process draws
/// the desktop and the taskbar too, and they must not pass as Explorer.
pub fn foreground_target() -> Option<PasteTarget> {
    let foreground = unsafe { GetForegroundWindow() };
    if foreground.is_invalid() || !in_front_for_the_paste(window_kind_of(foreground)) {
        return None;
    }
    Some(target_of(foreground))
}

/// Starts following the foreground for [`paste_target_at_stop`], once per
/// process (`foreground::follow`). Called when the engine starts.
pub fn follow_foreground() {
    foreground::follow();
}

/// Where a dictation stopped now pastes (`super::choose_stop_target`): the
/// app in front; when Scribe's own window is in front (a click can activate
/// the Tauri pill; the dashboard; the tray menu), the window behind it
/// ([`window_behind_scribe`]), the same one [`ensure_foreign_focus`] brings
/// back before the paste; the desktop or the taskbar is not an app; no
/// window, or a passing shell window (Alt+Tab), is unknown.
pub fn paste_target_at_stop() -> StopTarget {
    let seen = |window: HWND| SeenWindow {
        target: target_of(window),
        kind: window_kind_of(window),
    };
    let top = unsafe { GetForegroundWindow() };
    let foreground = (!top.is_invalid()).then(|| seen(top));
    let behind = foreground
        .filter(|window| window.kind == WindowKind::Own)
        .and_then(|_| window_behind_scribe(top))
        .map(seen);
    choose_stop_target(foreground, behind)
}

/// Whether a paste meant for `target` may go to `current`, another window:
/// only a dialog of that window (one it owns, directly or through another
/// dialog), such as its Save As. Another window of the same app is another
/// document or conversation.
pub fn belongs_to(current: PasteTarget, target: PasteTarget) -> bool {
    /// Dialogs over dialogs; also ends a chain that never would.
    const DEEPEST: usize = 8;
    let owner = |window: &HWND| {
        unsafe { GetWindow(*window, GW_OWNER) }
            .ok()
            .filter(|owner| !owner.is_invalid())
    };
    std::iter::successors(owner(&HWND(current.window as *mut _)), owner)
        .take(DEEPEST)
        .any(|owner| owner.0 as WindowId == target.window)
}

/// The current foreground window as a plain HWND value.
pub fn foreground_window() -> WindowId {
    unsafe { GetForegroundWindow() }.0 as isize
}

/// True when the window belongs to this process (the main window or pill).
pub fn is_own_window(window: WindowId) -> bool {
    if window == 0 {
        return false;
    }
    is_own_hwnd(HWND(window as *mut _))
}

/// True when the window is a console host (see `CONSOLE_WINDOW_CLASSES`).
pub fn is_console_window(window: WindowId) -> bool {
    window != 0 && is_console_window_class(&class_name(HWND(window as *mut _)))
}

/// True when the window is a terminal, where a line break can run a command:
/// a console host or one of `OTHER_TERMINAL_WINDOW_CLASSES`. A terminal inside
/// another app (an editor's panel) can't be told from the app.
pub fn is_terminal_window(window: WindowId) -> bool {
    window != 0 && is_terminal_window_class(&class_name(HWND(window as *mut _)))
}

fn is_console_window_class(class_name: &str) -> bool {
    CONSOLE_WINDOW_CLASSES.contains(&class_name)
}

fn is_terminal_window_class(class_name: &str) -> bool {
    is_console_window_class(class_name) || OTHER_TERMINAL_WINDOW_CLASSES.contains(&class_name)
}

/// True when `process_id` runs at a higher integrity level than Scribe
/// (an app started as administrator while Scribe isn't). Windows drops
/// SendInput into such windows without an error. When either level can't
/// be read, assumes not, which keeps today's behavior.
pub fn runs_elevated_above_us(process_id: u32) -> bool {
    let Some(ours) = integrity_level(unsafe { GetCurrentProcess() }) else {
        return false;
    };
    let Ok(process) =
        (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process_id) })
    else {
        return false;
    };
    let theirs = integrity_level(process);
    let _ = unsafe { CloseHandle(process) };
    theirs.is_some_and(|theirs| theirs > ours)
}

/// The mandatory integrity level RID of a process (for example 0x2000 for
/// medium, 0x3000 for high).
fn integrity_level(process: HANDLE) -> Option<u32> {
    let mut token = HANDLE::default();
    unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) }.ok()?;

    let mut needed = 0u32;
    let _ = unsafe { GetTokenInformation(token, TokenIntegrityLevel, None, 0, &mut needed) };
    let mut buffer = vec![0u8; needed as usize];
    let read = unsafe {
        GetTokenInformation(
            token,
            TokenIntegrityLevel,
            Some(buffer.as_mut_ptr() as *mut c_void),
            needed,
            &mut needed,
        )
    };
    let _ = unsafe { CloseHandle(token) };
    if read.is_err() || buffer.len() < size_of::<TOKEN_MANDATORY_LABEL>() {
        return None;
    }

    let label = unsafe { &*(buffer.as_ptr() as *const TOKEN_MANDATORY_LABEL) };
    let sid = label.Label.Sid;
    unsafe {
        let count = *GetSidSubAuthorityCount(sid);
        if count == 0 {
            return None;
        }
        Some(*GetSidSubAuthority(sid, u32::from(count - 1)))
    }
}

fn is_own_hwnd(hwnd: HWND) -> bool {
    let mut process_id = 0u32;
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut process_id)) };
    process_id == unsafe { GetCurrentProcessId() }
}

fn is_paste_target(hwnd: HWND) -> bool {
    if is_own_hwnd(hwnd) || !unsafe { IsWindowVisible(hwnd) }.as_bool() {
        return false;
    }

    // Tool windows (tray flyouts, floating palettes) never take typed input.
    let ex_style = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32;
    if ex_style & WS_EX_TOOLWINDOW.0 != 0 {
        return false;
    }

    // Untitled top-level windows are almost always invisible helpers.
    if unsafe { GetWindowTextLengthW(hwnd) } == 0 {
        return false;
    }

    // Suspended UWP apps stay "visible" in the Z-order but are cloaked by
    // DWM; focusing one would swallow the paste. A failed query means the
    // window predates cloaking and is safe to use.
    let mut cloaked = 0u32;
    let cloak_query = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_CLOAKED,
            &mut cloaked as *mut u32 as *mut _,
            size_of::<u32>() as u32,
        )
    };
    !(cloak_query.is_ok() && cloaked != 0)
}

fn is_down(key: VIRTUAL_KEY) -> bool {
    (unsafe { GetAsyncKeyState(key.0 as i32) } as u16) & 0x8000 != 0
}

/// The keys and mouse buttons that are down, for `send_voice`. Not
/// `VK_PACKET`, which is text another program types.
pub fn keys_down() -> Option<crate::send_voice::Keys> {
    const LAST: u8 = 0xFE;
    const PACKET: u8 = 0xE7;
    let mut keys = crate::send_voice::Keys::default();
    for key in (1..=LAST).filter(|key| *key != PACKET) {
        if is_down(VIRTUAL_KEY(key.into())) {
            keys.press(key);
        }
    }
    Some(keys)
}

/// Longest wait for a held Paste last hotkey (Ctrl+Alt+V) to be let go.
const PASTE_KEY_TIMEOUT: Duration = Duration::from_secs(3);

/// Waits while V is held down together with a modifier, the way a hotkey is.
/// The paste sends a V of its own: with the user's still down, Windows takes
/// the key's next repeat for a new press, so the hotkey would fire over and
/// over. Returns false when V is still down after [`PASTE_KEY_TIMEOUT`]. Only
/// V: a hotkey on any other key stays held for Windows throughout the paste
/// (`with_modifiers_lifted`), which goes ahead at once.
pub fn paste_key_let_go() -> bool {
    let deadline = std::time::Instant::now() + PASTE_KEY_TIMEOUT;
    while is_down(VK_V) && MODIFIER_KEYS.iter().any(|key| is_down(*key)) {
        if std::time::Instant::now() >= deadline {
            log::warn!("The paste hotkey is still held down; not pasting");
            return false;
        }
        thread::sleep(Duration::from_millis(10));
    }
    true
}

/// Hotkey-triggered pastes can start while the user still physically
/// holds the chord (e.g. Ctrl+Alt+V). Injected keystrokes then combine
/// with the held modifiers in the target app — terminals turn a typed
/// "," into Ctrl+Alt+"," and open their settings JSON — so wait for
/// every modifier to come back up before sending input.
pub fn wait_for_modifier_release() {
    let deadline = std::time::Instant::now() + Duration::from_millis(1_500);
    loop {
        let held = MODIFIER_KEYS.iter().any(|key| is_down(*key));
        if !held {
            return;
        }
        if std::time::Instant::now() >= deadline {
            log::warn!("Pasting with modifier keys still held after 1.5 s");
            return;
        }
        thread::sleep(Duration::from_millis(15));
    }
}

/// A key Windows has no use for. Tapped after the modifiers go back down, it
/// keeps letting go of them from opening the Start menu or a menu bar, or
/// from switching the keyboard layout, as those keys do when pressed alone.
const UNASSIGNED_KEY: VIRTUAL_KEY = VIRTUAL_KEY(0xE8);

/// Whether Windows wants a modifier marked as an extended key, which tells the
/// right Ctrl and Alt from the left ones.
fn is_extended(key: VIRTUAL_KEY) -> bool {
    [VK_RCONTROL, VK_RMENU, VK_LWIN, VK_RWIN].contains(&key)
}

/// `keys`, with the modifiers in `held` let go before them and put back down
/// after them, all for one `SendInput` call.
///
/// Let go, so a held Ctrl+Alt can't combine with what is sent (which
/// scrambles Windows Terminal and opens its settings JSON). Put back, because
/// the user is still holding them: with Windows thinking they are up, a held
/// Ctrl+Alt+R types "rrr" over the selection as the R repeats, and a second
/// tap of V types "v". One call, because Windows lets no real key press in
/// between, so the hotkey's own key never sees them up, and a real release
/// that comes later still counts.
fn with_modifiers_lifted(held: &[VIRTUAL_KEY], keys: Vec<INPUT>) -> Vec<INPUT> {
    let press = |key: VIRTUAL_KEY, up: bool| {
        let mut flags = KEYBD_EVENT_FLAGS::default();
        if is_extended(key) {
            flags |= KEYEVENTF_EXTENDEDKEY;
        }
        if up {
            flags |= KEYEVENTF_KEYUP;
        }
        keyboard_input(key, 0, flags)
    };
    let mut inputs: Vec<INPUT> = held.iter().map(|key| press(*key, true)).collect();
    inputs.extend(keys);
    // The keys by side only: Ctrl is down because its left or right key is.
    let sided = |key: &&VIRTUAL_KEY| ![VK_CONTROL, VK_MENU, VK_SHIFT].contains(key);
    let back: Vec<INPUT> = held
        .iter()
        .filter(sided)
        .map(|key| press(*key, false))
        .collect();
    if !back.is_empty() {
        inputs.extend(back);
        inputs.push(press(UNASSIGNED_KEY, false));
        inputs.push(press(UNASSIGNED_KEY, true));
    }
    inputs
}

/// Sends a shortcut past any modifiers the user holds
/// ([`with_modifiers_lifted`]). They are read right before the call: one let
/// go in between would be put back down with nobody holding it.
fn send_shortcut(keys: Vec<INPUT>, error_code: &str, context: &str) -> Result<(), CommandError> {
    let held = held_modifiers();
    send_inputs(&with_modifiers_lifted(&held, keys), error_code, context)
}

fn held_modifiers() -> Vec<VIRTUAL_KEY> {
    MODIFIER_KEYS
        .into_iter()
        .filter(|key| is_down(*key))
        .collect()
}

/// Maximum INPUT events per `SendInput` call. The whole transcript is sent
/// in a single call so it lands as one atomic insert (not a visible crawl);
/// only pathologically long text is split, and then into large chunks so it
/// still appears as at most a couple of bursts. Each UTF-16 unit is two
/// INPUTs (key-down + key-up), so this caps a chunk at ~2000 characters.
const MAX_INPUTS_PER_BURST: usize = 4000;

/// Types `text` into the window in front. `stop` is asked right before each
/// burst of keys and ends the typing with its reason, which is returned.
pub fn type_text_while<T>(
    text: &str,
    stop: impl Fn() -> Option<T>,
) -> Result<Option<T>, CommandError> {
    wait_for_modifier_release();

    // Build the INPUTs for the entire transcript up front so the common case
    // is a single SendInput call (one atomic insert).
    let mut inputs: Vec<INPUT> = Vec::with_capacity(text.len().saturating_mul(2));
    for unit in text.encode_utf16() {
        inputs.push(keyboard_input(VIRTUAL_KEY(0), unit, KEYEVENTF_UNICODE));
        inputs.push(keyboard_input(
            VIRTUAL_KEY(0),
            unit,
            KEYEVENTF_UNICODE | KEYEVENTF_KEYUP,
        ));
    }

    // One call for normal-length transcripts; large chunks only if huge.
    for chunk in inputs.chunks(MAX_INPUTS_PER_BURST) {
        if let Some(reason) = stop() {
            return Ok(Some(reason));
        }
        // Past anything still held, so the characters cannot combine into
        // shortcuts in the target app.
        send_shortcut(chunk.to_vec(), PASTE_FAILED, "direct insert input")?;
    }

    Ok(None)
}

/// Closes the clipboard on drop so every early return in the snapshot/
/// restore routines still releases it. The OS clipboard is a single global
/// lock — leaking it open would wedge copy/paste for the whole desktop.
struct ClipboardGuard;

impl Drop for ClipboardGuard {
    fn drop(&mut self) {
        // Best effort: nothing useful to do if the close itself fails.
        let _ = unsafe { CloseClipboard() };
    }
}

/// Opens the clipboard, retrying a few times because another app may briefly
/// hold it (Win32 allows only one owner at a time). Returns a guard that
/// closes it on drop.
fn open_clipboard_with_retry() -> Result<ClipboardGuard, CommandError> {
    open_clipboard_within(Duration::from_millis(100))
}

/// How long a restore waits for a program that holds the clipboard. Longer
/// than any other use: giving up loses what the user had copied.
const RESTORE_WAIT: Duration = Duration::from_secs(2);

fn open_clipboard_within(limit: Duration) -> Result<ClipboardGuard, CommandError> {
    let deadline = std::time::Instant::now() + limit;
    loop {
        // HWND::default() (null) ties the clipboard to the current task
        // without associating a specific window, which is fine here.
        if unsafe { OpenClipboard(HWND::default()) }.is_ok() {
            return Ok(ClipboardGuard);
        }
        if std::time::Instant::now() >= deadline {
            return Err(CommandError::new(
                "clipboard_unavailable",
                "Could not open the clipboard; another app may be holding it.",
            ));
        }
        thread::sleep(Duration::from_millis(20));
    }
}

/// Clipboard formats backed by GDI/handle objects rather than HGLOBAL
/// memory. `GlobalLock`/`GlobalSize` are invalid on these handles, so they
/// cannot be byte-captured and are skipped. Images and files are unaffected
/// because they also publish GlobalAlloc-backed variants (CF_DIB/CF_DIBV5
/// for images, CF_HDROP for files) that ARE captured here.
fn is_non_hglobal_format(format: u32) -> bool {
    // CF_BITMAP, CF_METAFILEPICT, CF_PALETTE, CF_ENHMETAFILE, and the
    // owner-display / private display variants.
    matches!(
        format,
        2      // CF_BITMAP
            | 3  // CF_METAFILEPICT
            | 9  // CF_PALETTE
            | 14 // CF_ENHMETAFILE
            | 0x80 // CF_OWNERDISPLAY
            | 0x82 // CF_DSPBITMAP
            | 0x83 // CF_DSPMETAFILEPICT
            | 0x8E // CF_DSPENHMETAFILE
    )
}

/// Snapshots EVERY currently-available clipboard format as raw bytes so the
/// full payload (text, image, files, ...) can be restored after a borrow.
///
/// For each enumerated format: read its data handle (which asks the owner for
/// a format it only promised); a format nobody provides is skipped; raw
/// GDI/handle formats (see `is_non_hglobal_format`) are skipped because they
/// aren't HGLOBAL memory; everything else is treated as HGLOBAL and its bytes
/// are copied out via GlobalLock/GlobalSize.
///
/// Fails when what is there could not be put back, so the caller must not
/// take the clipboard: another program holds it, nothing on it could be read,
/// or it holds files that exist only as a stream (`file_contents`).
pub fn try_save_clipboard_snapshot() -> Result<ClipboardSnapshot, CommandError> {
    let _guard = open_clipboard_with_retry()?;

    let file_contents = unsafe { RegisterClipboardFormatW(w!("FileContents")) };
    let mut offered = Vec::new();
    let mut snapshot: Vec<(u32, Vec<u8>)> = Vec::new();
    let mut format = unsafe { EnumClipboardFormats(0) };
    while format != 0 {
        offered.push(format);
        if !is_non_hglobal_format(format) {
            // A null/invalid handle is GetClipboardData's Err case here: the
            // owner did not provide the format, so there is nothing to copy.
            if let Ok(handle) = unsafe { GetClipboardData(format) } {
                let hglobal = HGLOBAL(handle.0);
                let ptr = unsafe { GlobalLock(hglobal) };
                if !ptr.is_null() {
                    let size = unsafe { GlobalSize(hglobal) };
                    if size > 0 {
                        let mut bytes = vec![0u8; size];
                        unsafe {
                            std::ptr::copy_nonoverlapping(
                                ptr as *const u8,
                                bytes.as_mut_ptr(),
                                size,
                            );
                        }
                        snapshot.push((format, bytes));
                    }
                    // GlobalUnlock returns Err once the lock count hits 0,
                    // which is the normal success case here, so ignore it.
                    let _ = unsafe { GlobalUnlock(hglobal) };
                }
            }
        }

        format = unsafe { EnumClipboardFormats(format) };
    }

    let captured: Vec<u32> = snapshot.iter().map(|(format, _)| *format).collect();
    if can_be_put_back(&offered, &captured, file_contents) {
        Ok(ClipboardSnapshot(snapshot))
    } else {
        Err(CommandError::new(
            "clipboard_unreadable",
            "Scribe couldn't read what is on the clipboard.",
        ))
    }
}

/// Whether a clipboard that offered these formats, of which these were
/// captured, can be put back. An empty one can; one of which nothing was
/// captured can't. Files copied from a zip folder, Outlook or a remote
/// session are a list of names plus a "FileContents" stream only their own
/// app can give: without it (and with no ordinary file list) a paste of them
/// would give nothing.
fn can_be_put_back(offered: &[u32], captured: &[u32], file_contents: u32) -> bool {
    const CF_HDROP: u32 = 15;
    if captured.is_empty() {
        return offered.is_empty();
    }
    !offered.contains(&file_contents)
        || captured.contains(&file_contents)
        || captured.contains(&CF_HDROP)
}

/// Restores a snapshot produced by `try_save_clipboard_snapshot`, unless the
/// clipboard has changed since `sequence`: clears the clipboard, then
/// republishes each captured format from a freshly allocated HGLOBAL. Returns
/// false when something newer is there, which is left alone.
///
/// The memory is made ready before the clipboard is cleared, so running out
/// of it loses nothing, and one format Windows refuses does not cost the
/// others.
///
/// Ownership: after a SUCCESSFUL `SetClipboardData` the system owns the
/// HGLOBAL and will free it, so it must NOT be freed here. The block is only
/// freed when it was never handed off.
pub fn restore_clipboard_if_unchanged(
    snapshot: &ClipboardSnapshot,
    sequence: u32,
) -> Result<bool, CommandError> {
    let mut blocks: Vec<(u32, HGLOBAL)> = Vec::with_capacity(snapshot.0.len());
    let free = |blocks: &[(u32, HGLOBAL)]| {
        for (_, block) in blocks {
            let _ = unsafe { GlobalFree(*block) };
        }
    };
    for (format, bytes) in &snapshot.0 {
        match global_copy(bytes) {
            Ok(block) => blocks.push((*format, block)),
            Err(error) => {
                free(&blocks);
                return Err(error);
            }
        }
    }

    let _guard = match open_clipboard_within(RESTORE_WAIT) {
        Ok(guard) => guard,
        Err(error) => {
            free(&blocks);
            return Err(error);
        }
    };
    // Checked with the clipboard open, so nobody can write to it in between.
    if clipboard_sequence_number() != sequence {
        free(&blocks);
        log::info!(
            "The clipboard changed before it could be put back; keeping the newer contents."
        );
        return Ok(false);
    }

    // Take ownership of the clipboard and drop the transcript that is on it
    // before republishing the saved formats.
    if let Err(error) = unsafe { EmptyClipboard() } {
        free(&blocks);
        return Err(CommandError::new(
            "clipboard_clear_failed",
            format!("Could not clear the clipboard before restore. {}", error),
        ));
    }

    let mut refused = None;
    let mut restored = 0;
    for (format, block) in &blocks {
        // SetClipboardData takes ownership of the HGLOBAL on success.
        match unsafe { SetClipboardData(*format, HANDLE(block.0)) } {
            Ok(_) => restored += 1,
            Err(error) => {
                let _ = unsafe { GlobalFree(*block) };
                log::warn!("Could not restore clipboard format {format}: {error}");
                refused = Some(error);
            }
        }
    }

    // Putting the user's own clipboard back must not add a second copy of
    // it to Clipboard History or upload it again.
    mark_clipboard_private();

    match refused {
        Some(error) if restored == 0 => Err(CommandError::new(
            "clipboard_set_failed",
            format!("Could not restore the clipboard. {}", error),
        )),
        _ => Ok(true),
    }
}

/// `bytes` in a new block of global memory, for `SetClipboardData`.
fn global_copy(bytes: &[u8]) -> Result<HGLOBAL, CommandError> {
    // Allocate at least one byte so GlobalLock is always valid, even for
    // a (rare) zero-length format; only the real bytes are copied in.
    let block = unsafe { GlobalAlloc(GMEM_MOVEABLE, bytes.len().max(1)) }.map_err(|error| {
        CommandError::new(
            "clipboard_alloc_failed",
            format!(
                "Could not allocate memory to restore the clipboard. {}",
                error
            ),
        )
    })?;
    let ptr = unsafe { GlobalLock(block) };
    if ptr.is_null() {
        let _ = unsafe { GlobalFree(block) };
        return Err(CommandError::new(
            "clipboard_lock_failed",
            "Could not lock memory to restore the clipboard.",
        ));
    }
    unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr as *mut u8, bytes.len());
        let _ = GlobalUnlock(block);
    }
    Ok(block)
}

const CF_HDROP: u32 = 15;
const DROPEFFECT_COPY: u32 = 1;

fn clipboard_not_set(error: &dyn std::fmt::Display) -> CommandError {
    CommandError::new(
        "clipboard_write_failed",
        format!("Could not write the clipboard. {error}"),
    )
}

/// The clipboard format that says what a paste does with copied files.
fn drop_effect_format() -> Result<u32, CommandError> {
    let format = unsafe { RegisterClipboardFormatW(w!("Preferred DropEffect")) };
    if format == 0 {
        return Err(clipboard_not_set(&windows::core::Error::from_win32()));
    }
    Ok(format)
}

/// The one file at `path`, as `CF_HDROP` holds it.
fn file_list_of(path: &std::path::Path) -> Vec<u8> {
    use std::os::windows::ffi::OsStrExt;
    let path: Vec<u16> = path.as_os_str().encode_wide().collect();
    file_list(&path)
}

/// Puts the file at `path` (absolute) on the clipboard, as Explorer's Copy
/// does: the file list, and "copy" as what a paste should do, so no app moves
/// the file away. It stays there like any copy: nothing is lent, and a
/// dictation's paste saves and puts back both formats
/// ([`try_save_clipboard_snapshot`]).
pub fn set_clipboard_file(path: &std::path::Path) -> Result<(), CommandError> {
    let not_set = |error: &dyn std::fmt::Display| clipboard_not_set(error);
    let effect_format = drop_effect_format()?;

    // The memory is ready before the clipboard is cleared, so running out of
    // it loses nothing. A block Windows took is Windows' own to free.
    let files = global_copy(&file_list_of(path))?;
    let effect = match global_copy(&DROPEFFECT_COPY.to_le_bytes()) {
        Ok(block) => block,
        Err(error) => {
            let _ = unsafe { GlobalFree(files) };
            return Err(error);
        }
    };
    let mut blocks = vec![(effect_format, effect), (CF_HDROP, files)];
    let result = (|| {
        let _guard = open_clipboard_with_retry()?;
        unsafe { EmptyClipboard() }.map_err(|error| not_set(&error))?;
        while let Some((format, block)) = blocks.first().copied() {
            unsafe { SetClipboardData(format, HANDLE(block.0)) }
                .map_err(|error| not_set(&error))?;
            blocks.remove(0);
        }
        Ok(())
    })();
    for (_, block) in blocks {
        let _ = unsafe { GlobalFree(block) };
    }
    result
}

/// Adds the formats that keep the current clipboard item out of Clipboard
/// History, the cloud clipboard and clipboard managers. Needs the clipboard
/// open. Best effort: a failure only means Windows may keep a copy.
fn mark_clipboard_private() {
    let markers = [
        w!("ExcludeClipboardContentFromMonitorProcessing"),
        w!("CanIncludeInClipboardHistory"),
        w!("CanUploadToCloudClipboard"),
    ];
    for name in markers {
        let format = unsafe { RegisterClipboardFormatW(name) };
        if format == 0 {
            log::warn!("Could not register a clipboard privacy format");
            continue;
        }
        // Each marker is a DWORD of 0 ("no").
        let Ok(hglobal) = (unsafe { GlobalAlloc(GMEM_MOVEABLE, size_of::<u32>()) }) else {
            continue;
        };
        let ptr = unsafe { GlobalLock(hglobal) };
        if ptr.is_null() {
            let _ = unsafe { GlobalFree(hglobal) };
            continue;
        }
        unsafe { std::ptr::write_unaligned(ptr as *mut u32, 0) };
        let _ = unsafe { GlobalUnlock(hglobal) };
        if unsafe { SetClipboardData(format, HANDLE(hglobal.0)) }.is_err() {
            let _ = unsafe { GlobalFree(hglobal) };
            log::warn!("Could not mark the restored clipboard as private");
        }
    }
}

pub fn send_paste_shortcut() -> Result<(), CommandError> {
    // The paste does not wait for the user to let go of the whole paste chord
    // (which made Ctrl+Alt+Shift+V feel like it only worked once every key
    // was released): held modifiers are lifted for the Ctrl+V only.
    let keys = vec![
        keyboard_input(VK_CONTROL, 0, Default::default()),
        keyboard_input(VK_V, 0, Default::default()),
        keyboard_input(VK_V, 0, KEYEVENTF_KEYUP),
        keyboard_input(VK_CONTROL, 0, KEYEVENTF_KEYUP),
    ];

    send_shortcut(keys, PASTE_FAILED, "paste shortcut input")
}

/// Synthesizes the copy shortcut for the current selection: Ctrl+C, or
/// Ctrl+Shift+C in a console, where a bare Ctrl+C interrupts the running
/// program when nothing is selected. Held modifiers are lifted for it, so the
/// chord that triggered the transform doesn't fuse with the injected C.
pub fn send_copy_shortcut(console: bool) -> Result<(), CommandError> {
    let keys: Vec<INPUT> = if console {
        vec![
            keyboard_input(VK_CONTROL, 0, Default::default()),
            keyboard_input(VK_SHIFT, 0, Default::default()),
            keyboard_input(VK_C, 0, Default::default()),
            keyboard_input(VK_C, 0, KEYEVENTF_KEYUP),
            keyboard_input(VK_SHIFT, 0, KEYEVENTF_KEYUP),
            keyboard_input(VK_CONTROL, 0, KEYEVENTF_KEYUP),
        ]
    } else {
        vec![
            keyboard_input(VK_CONTROL, 0, Default::default()),
            keyboard_input(VK_C, 0, Default::default()),
            keyboard_input(VK_C, 0, KEYEVENTF_KEYUP),
            keyboard_input(VK_CONTROL, 0, KEYEVENTF_KEYUP),
        ]
    };
    send_shortcut(keys, SELECTION_COPY_FAILED, "copy shortcut")
}

/// Windows can always send input; elevated windows are handled by
/// `runs_elevated_above_us`.
pub fn paste_unavailable() -> Option<&'static str> {
    None
}

/// Nothing to get ready before a paste here.
pub fn prepare_paste() -> Option<&'static str> {
    None
}

pub fn open_clipboard() -> Result<arboard::Clipboard, arboard::Error> {
    arboard::Clipboard::new()
}

/// Whether `send_copy_shortcut` and the clipboard snapshot work here, so the
/// Transform Selection hotkey can copy the selection out of another app.
pub fn can_capture_selection() -> bool {
    true
}

/// The clipboard's change counter; it moves on every write by any app.
pub fn clipboard_sequence_number() -> u32 {
    unsafe { GetClipboardSequenceNumber() }
}

/// Writes `text` with the formats that keep it out of Clipboard History
/// (Win+V), the cloud clipboard and clipboard managers.
pub fn set_private_clipboard_text(
    clipboard: &mut arboard::Clipboard,
    text: &str,
) -> Result<(), arboard::Error> {
    use arboard::SetExtWindows;
    clipboard
        .set()
        .exclude_from_monitoring()
        .exclude_from_cloud()
        .exclude_from_history()
        .text(text.to_string())
}

/// Error codes for failed keystroke injection, per caller.
const PASTE_FAILED: &str = "paste_failed";
const SELECTION_COPY_FAILED: &str = "selection_copy_failed";

fn keyboard_input(virtual_key: VIRTUAL_KEY, scan_code: u16, flags: KEYBD_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: virtual_key,
                wScan: scan_code,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn send_inputs(inputs: &[INPUT], error_code: &str, context: &str) -> Result<(), CommandError> {
    let sent = unsafe { SendInput(inputs, size_of::<INPUT>() as i32) };

    if sent != inputs.len() as u32 {
        return Err(CommandError::new(
            error_code,
            format!(
                "Could not send {} to the focused app. Sent {} of {} events.",
                context,
                sent,
                inputs.len()
            ),
        ));
    }

    Ok(())
}

/// The Windows endpoint ids of the active capture devices, keyed by their
/// friendly name (the name cpal reports). Several devices can share a name,
/// so each name maps to its ids in enumeration order. Empty when the audio
/// endpoints can't be read.
pub fn audio_endpoint_ids_by_name() -> HashMap<String, Vec<String>> {
    use windows::Win32::{
        Devices::FunctionDiscovery::PKEY_Device_FriendlyName,
        Media::Audio::{
            eCapture, eConsole, IMMDeviceEnumerator, MMDeviceEnumerator, DEVICE_STATE_ACTIVE,
        },
        System::Com::{
            CoCreateInstance, CoInitializeEx, StructuredStorage::PropVariantToStringAlloc,
            CLSCTX_ALL, COINIT_MULTITHREADED, STGM_READ,
        },
    };

    let mut endpoints = HashMap::<String, Vec<String>>::new();
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let Ok(enumerator) =
            CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL)
        else {
            return endpoints;
        };
        let Ok(collection) = enumerator.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE) else {
            return endpoints;
        };
        let Ok(count) = collection.GetCount() else {
            return endpoints;
        };

        for index in 0..count {
            let Ok(device) = collection.Item(index) else {
                continue;
            };
            let Ok(id) = device.GetId() else {
                continue;
            };
            let Ok(store) = device.OpenPropertyStore(STGM_READ) else {
                continue;
            };
            let Ok(value) = store.GetValue(&PKEY_Device_FriendlyName) else {
                continue;
            };
            let Ok(name) = PropVariantToStringAlloc(&value) else {
                continue;
            };

            endpoints
                .entry(name.to_string().unwrap_or_default())
                .or_default()
                .push(id.to_string().unwrap_or_default());
        }

        let _ = enumerator.GetDefaultAudioEndpoint(eCapture, eConsole);
    }

    endpoints
}

/// Every capture device cpal lists on Windows is a real input, shown under
/// its own name.
pub fn microphone_label(device_name: &str) -> Option<String> {
    Some(device_name.to_string())
}

/// Windows ids come from `audio_endpoint_ids_by_name`.
pub fn microphone_id(_device_name: &str) -> Option<String> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn console_hosts_are_recognized_by_window_class() {
        assert!(is_console_window_class("ConsoleWindowClass"));
        assert!(is_console_window_class("CASCADIA_HOSTING_WINDOW_CLASS"));
        assert!(is_console_window_class("mintty"));
        assert!(!is_console_window_class("Chrome_WidgetWin_1"));
        assert!(!is_console_window_class("Notepad"));
        assert!(!is_console_window_class(""));
    }

    #[test]
    fn terminals_are_recognized_by_window_class() {
        for class in CONSOLE_WINDOW_CLASSES
            .iter()
            .chain(&OTHER_TERMINAL_WINDOW_CLASSES)
        {
            assert!(is_terminal_window_class(class), "{class}");
        }
        assert!(!is_console_window_class("PuTTY"));
        assert!(!is_terminal_window_class("Chrome_WidgetWin_1"));
        assert!(!is_terminal_window_class("Notepad"));
        assert!(!is_terminal_window_class(""));
    }

    /// The keys of a burst: (virtual key, up, extended).
    fn keys(inputs: &[INPUT]) -> Vec<(VIRTUAL_KEY, bool, bool)> {
        inputs
            .iter()
            .map(|input| {
                let key = unsafe { input.Anonymous.ki };
                (
                    key.wVk,
                    key.dwFlags.contains(KEYEVENTF_KEYUP),
                    key.dwFlags.contains(KEYEVENTF_EXTENDEDKEY),
                )
            })
            .collect()
    }

    #[test]
    fn held_modifiers_are_lifted_for_a_shortcut_and_put_back() {
        let shortcut = || vec![keyboard_input(VK_C, 0, Default::default())];
        let sent = (VK_C, false, false);

        assert_eq!(keys(&with_modifiers_lifted(&[], shortcut())), [sent]);
        // Ctrl+Alt+R still down, Alt on the right.
        let held = [VK_CONTROL, VK_LCONTROL, VK_MENU, VK_RMENU];
        assert_eq!(
            keys(&with_modifiers_lifted(&held, shortcut())),
            [
                (VK_CONTROL, true, false),
                (VK_LCONTROL, true, false),
                (VK_MENU, true, false),
                (VK_RMENU, true, true),
                sent,
                (VK_LCONTROL, false, false),
                (VK_RMENU, false, true),
                (UNASSIGNED_KEY, false, false),
                (UNASSIGNED_KEY, true, false),
            ]
        );
    }

    #[test]
    fn a_clipboard_that_could_not_be_put_back_is_not_taken() {
        const TEXT: u32 = 13;
        const METAFILE: u32 = 14;
        const FILES: u32 = 15;
        const NAMES: u32 = 0xC001;
        const CONTENTS: u32 = 0xC002;
        let ok = |offered: &[u32], captured: &[u32]| can_be_put_back(offered, captured, CONTENTS);

        assert!(ok(&[], &[]), "an empty clipboard");
        assert!(ok(&[TEXT, METAFILE], &[TEXT]));
        assert!(ok(&[FILES, NAMES, CONTENTS], &[FILES, NAMES]));
        assert!(!ok(&[METAFILE], &[]), "nothing on it could be read");
        assert!(!ok(&[NAMES, CONTENTS], &[NAMES]), "files from a zip folder");
    }
}
