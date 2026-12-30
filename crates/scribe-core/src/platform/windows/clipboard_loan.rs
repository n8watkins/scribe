//! Lending the clipboard to one paste, and knowing when the paste target has
//! actually read it (issue #105).
//!
//! Scribe pastes by putting the dictation on the clipboard, sending Ctrl+V and
//! then putting the user's own clipboard back. The restore used to follow a
//! fixed 180 ms timer, so an app that handled the keystroke later (a loaded
//! PC, a large Electron app, a remote desktop) read the clipboard after the
//! restore and pasted the user's old text instead of the dictation.
//!
//! The clipboard sequence number can't tell when that read happens: it only
//! moves on writes. So the dictation is published with delayed rendering:
//! the clipboard announces `CF_UNICODETEXT` but holds no bytes yet, and the
//! first app to ask for them makes Windows send the clipboard owner
//! `WM_RENDERFORMAT`. Scribe hands the text over right there, and the paste
//! has been taken. Only then is the user's clipboard put back. When nothing
//! asks for the text before a generous timeout, no app took the paste, and
//! the text stays on the clipboard for the user ([`ClipboardLoan::leave`]).
//!
//! Other programs ask too: a clipboard manager or remote-control tool that
//! ignores the privacy formats set below reads every change. Once the text is
//! handed to anyone Windows keeps it, and later readers go unseen, so those
//! reads must not pass for the paste:
//!
//! - Before the keystroke ([`ClipboardLoan::keys_next`]) nobody the paste is
//!   for has a reason to ask. Every reader is turned away with nothing, which
//!   leaves the format waiting for the next one.
//! - After it, everyone is served, and the window the clipboard was opened
//!   with says whose read it is. A read by the process of the window in front
//!   (or its known helper) is the paste, and ends the loan soon after.
//! - So is a read without a window. Windows Terminal, Chrome, Edge and
//!   Electron apps read on a background thread that opens the clipboard with
//!   none: 41 of 41 pastes measured on one PC were read like that, all within
//!   40 ms of the keystroke. A program that watches the clipboard needs a
//!   window to be told of changes. One without a window that happens to read
//!   between the keystroke and the app costs nothing, unless the app is slower
//!   than [`MIN_HOLD`] or takes no files when one is lent.
//! - A read by any other process is another program's. It holds the text for
//!   the whole timeout, so a slow app still finds it.
//!
//! The owner is a message-only window on its own thread, because
//! `WM_RENDERFORMAT` arrives synchronously while the reader waits inside
//! `GetClipboardData`; the thread that sends Ctrl+V and then waits for the
//! read can't also be the one answering it.

use super::mark_clipboard_private;
use crate::error::CommandError;
use crate::platform::LoanOutcome;
use std::{
    ffi::c_void,
    mem::size_of,
    sync::{mpsc, Condvar, Mutex, OnceLock},
    thread,
    time::{Duration, Instant},
};
use windows::core::w;
use windows::Win32::Foundation::{
    CloseHandle, GlobalFree, HANDLE, HINSTANCE, HWND, LPARAM, LRESULT, WPARAM,
};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardOwner, GetOpenClipboardWindow,
    IsClipboardFormatAvailable, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetForegroundWindow, GetGUIThreadInfo,
    GetMessageW, GetWindowThreadProcessId, RegisterClassW, SendMessageW, TranslateMessage,
    GUITHREADINFO, HWND_MESSAGE, MSG, WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP, WM_DESTROYCLIPBOARD,
    WM_RENDERALLFORMATS, WM_RENDERFORMAT, WNDCLASSW,
};

const CF_UNICODETEXT: u32 = 13;
/// Sent to the owner window to publish the pending text from its own thread.
const WM_LEND: u32 = WM_APP + 1;
/// Sent to the owner window to put the lent text itself on the clipboard, in
/// place of the promise of it.
const WM_LEAVE: u32 = WM_APP + 2;

/// What a paste offers: a dictation's text, or its recording as a file.
struct Content {
    /// `CF_UNICODETEXT` or `CF_HDROP`.
    format: u32,
    /// Rendered on the first request: UTF-16 that ends with a zero, or a file
    /// list.
    bytes: Vec<u8>,
    /// For a file, the format that says what a paste does with it, and
    /// "copy". It is there from the start: reading it takes nothing.
    effect: Option<(u32, [u8; 4])>,
}

impl Content {
    fn text(text: &str) -> Self {
        Self {
            format: CF_UNICODETEXT,
            bytes: text
                .encode_utf16()
                .chain(Some(0))
                .flat_map(u16::to_le_bytes)
                .collect(),
            effect: None,
        }
    }
}

/// The content currently lent to the clipboard, shared with the owner thread.
struct Loan {
    content: Content,
    state: LoanState,
    /// The processes the paste is for, known once the keystroke is next.
    targets: Vec<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LoanState {
    /// Announced, and the paste keystroke has not been sent: readers are
    /// turned away.
    Announced,
    /// The keystroke is on its way; nobody has read the text yet.
    Lent,
    /// Read: by the app the paste is for ([`reads_for_the_paste`]), or by
    /// another program.
    Read {
        by_target: bool,
    },
    Replaced,
}

#[derive(Default)]
struct Shared {
    /// Content waiting for `WM_LEND` to publish it.
    pending: Option<Content>,
    loan: Option<Loan>,
}

static SHARED: Mutex<Shared> = Mutex::new(Shared {
    pending: None,
    loan: None,
});
static CHANGED: Condvar = Condvar::new();
/// The owner window's handle (as an integer, since `HWND` isn't `Send`), or
/// why it couldn't be created.
static OWNER: OnceLock<Result<isize, String>> = OnceLock::new();

/// A dictation lent to the clipboard for one paste. Call `keys_next` right
/// before sending the paste keystroke and `wait_for_read` right after it, then
/// restore the user's clipboard if the paste was taken; or `leave` the text
/// there when there is no paste after all.
pub struct ClipboardLoan {
    watched: bool,
}

/// Puts `text` on the clipboard for one paste, privately (kept out of
/// Clipboard History, the cloud clipboard and clipboard managers), in a way
/// that lets `wait_for_read` see the paste target read it.
pub fn lend_clipboard_text(text: &str) -> Result<ClipboardLoan, CommandError> {
    match lend(Content::text(text)) {
        Ok(()) => return Ok(ClipboardLoan { watched: true }),
        Err(error) => log::warn!("{error}; using a timed paste"),
    }
    crate::output::set_private_clipboard_text(text)?;
    Ok(ClipboardLoan { watched: false })
}

/// The same for the file at `path` (absolute), offered as Explorer's Copy
/// does. Only when its read can be watched: a file no app took must be told
/// from one that was, or nothing would be typed in its place.
pub fn lend_clipboard_file(path: &std::path::Path) -> Result<ClipboardLoan, CommandError> {
    let not_lent = |error: String| CommandError::new("clipboard_write_failed", error);
    let content = Content {
        format: super::CF_HDROP,
        bytes: super::file_list_of(path),
        effect: Some((
            super::drop_effect_format()?,
            super::DROPEFFECT_COPY.to_le_bytes(),
        )),
    };
    lend(content).map_err(not_lent)?;
    Ok(ClipboardLoan { watched: true })
}

/// Has the owner window announce `content`.
fn lend(content: Content) -> Result<(), String> {
    let owner = owner_window().map_err(|error| format!("No clipboard owner window ({error})"))?;
    lock_shared().pending = Some(content);
    let published = unsafe { SendMessageW(owner, WM_LEND, WPARAM(0), LPARAM(0)) };
    if published.0 == 1 {
        return Ok(());
    }
    lock_shared().pending = None;
    Err("Could not lend the clipboard with delayed rendering".to_string())
}

impl ClipboardLoan {
    /// The paste keystroke goes to the window in front now: from here on
    /// readers get the text, and that window's app is the one it is for.
    pub fn keys_next(&self) {
        if !self.watched {
            return;
        }
        let targets = processes_in_front();
        if let Some(loan) = lock_shared().loan.as_mut() {
            if loan.state == LoanState::Announced {
                loan.state = LoanState::Lent;
            }
            loan.targets = targets;
        }
    }

    /// Blocks until the paste was taken, someone else replaced the text, or
    /// `timeout` passes (`NotRead`: the text then stays on the clipboard).
    /// After any other outcome the text is no longer served.
    pub fn wait_for_read(self, timeout: Duration) -> LoanOutcome {
        if !self.watched {
            thread::sleep(UNOBSERVED_WAIT);
            return LoanOutcome::Unobserved;
        }
        let (outcome, _) = watch(timeout);
        if outcome == LoanOutcome::NotRead {
            self.leave();
        } else {
            lock_shared().loan = None;
        }
        outcome
    }

    /// [`Self::wait_for_read`] for a file: a read counts only when it is by
    /// the app the paste is for (`NotRead` and `ReadByAnother` otherwise), and
    /// the file is never left on the clipboard, which the caller puts back.
    pub fn wait_for_file_read(self, timeout: Duration) -> LoanOutcome {
        let (outcome, by_target) = watch(timeout);
        lock_shared().loan = None;
        if outcome == LoanOutcome::Read && !by_target {
            return LoanOutcome::ReadByAnother;
        }
        outcome
    }

    /// Leaves the text on the clipboard for the user, still marked private,
    /// unless something newer is there. The text itself replaces the promise
    /// of it, so it outlives Scribe.
    pub fn leave(self) {
        if !self.watched {
            return;
        }
        let owner = {
            let mut shared = lock_shared();
            let Some(loan) = shared.loan.as_mut() else {
                return;
            };
            if loan.state == LoanState::Announced {
                loan.state = LoanState::Lent;
            }
            owner_window()
        };
        let left = owner.is_ok_and(|owner| {
            unsafe { SendMessageW(owner, WM_LEAVE, WPARAM(0), LPARAM(0)) }.0 == 1
        });
        if left {
            lock_shared().loan = None;
        } else {
            // The loan stays, so whoever asks for the text still gets it.
            log::warn!(
                "The text left on the clipboard is served by Scribe until something is copied"
            );
        }
    }
}

/// Waits until the loan was read, replaced, or `timeout` passed, and holds it
/// for a slow reader. Also whether the app the paste is for was the reader.
fn watch(timeout: Duration) -> (LoanOutcome, bool) {
    let started = Instant::now();
    let mut state = wait_while(started + timeout, |state| state == LoanState::Lent);
    let answered = started.elapsed();
    if let Some(LoanState::Read { by_target }) = state {
        // It stays a little longer: the reader still holds the clipboard open
        // while it copies, and some apps read in more than one pass. When the
        // reader was another program, the app the paste is for may still be
        // on its way.
        let until = hold_until(by_target, started, Instant::now(), timeout);
        state = wait_while(until, |state| matches!(state, LoanState::Read { .. }));
    }
    let outcome = match state {
        Some(LoanState::Read { .. }) => LoanOutcome::Read,
        Some(LoanState::Lent | LoanState::Announced) => LoanOutcome::NotRead,
        Some(LoanState::Replaced) | None => LoanOutcome::Replaced,
    };
    log::info!(
        "Paste clipboard: {:?} after {} ms, held for {} ms",
        outcome,
        answered.as_millis(),
        started.elapsed().as_millis()
    );
    (outcome, state == Some(LoanState::Read { by_target: true }))
}

/// Waits while the loan's state is one `keep` accepts, at most to `deadline`;
/// returns the state then (`None`: no loan).
fn wait_while(deadline: Instant, keep: impl Fn(LoanState) -> bool) -> Option<LoanState> {
    let timeout = deadline.saturating_duration_since(Instant::now());
    let (shared, _) = CHANGED
        .wait_timeout_while(
            lock_shared(),
            timeout,
            |shared| matches!(&shared.loan, Some(loan) if keep(loan.state)),
        )
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    shared.loan.as_ref().map(|loan| loan.state)
}

/// Until when the text stays on the clipboard after a read at `read`, for a
/// keystroke sent at `sent`.
fn hold_until(by_target: bool, sent: Instant, read: Instant, timeout: Duration) -> Instant {
    if by_target {
        (sent + MIN_HOLD).max(read + AFTER_READ_SETTLE)
    } else {
        sent + timeout
    }
}

/// Stand-in wait when the read can't be observed (the old fixed delay).
const UNOBSERVED_WAIT: Duration = Duration::from_millis(180);
/// The text stays at least this long after the keystroke, for an app that
/// reads the clipboard more than once.
const MIN_HOLD: Duration = Duration::from_millis(400);
/// Grace after the read before the clipboard is reclaimed.
const AFTER_READ_SETTLE: Duration = Duration::from_millis(150);

/// The processes a keystroke sent now is for: the window in front's, the app
/// inside it when it is a Universal Windows app's frame, and the one that
/// owns the control with the keyboard focus.
fn processes_in_front() -> Vec<u32> {
    let window = unsafe { GetForegroundWindow() };
    if window.is_invalid() {
        return Vec::new();
    }
    let mut process_id = 0u32;
    let thread = unsafe { GetWindowThreadProcessId(window, Some(&mut process_id)) };
    let mut info = GUITHREADINFO {
        cbSize: size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    let mut focused = 0u32;
    if unsafe { GetGUIThreadInfo(thread, &mut info) }.is_ok() && !info.hwndFocus.is_invalid() {
        unsafe { GetWindowThreadProcessId(info.hwndFocus, Some(&mut focused)) };
    }
    let mut processes = vec![process_id, super::target_of(window).process_id, focused];
    processes.retain(|process| *process != 0);
    processes.dedup();
    processes
}

/// Processes that read the clipboard for the app that started them: the web
/// view inside an app, and the host of a classic console window (whose window
/// counts as the program running in it).
const READING_HELPERS: [&str; 3] = ["msedgewebview2.exe", "conhost.exe", "openconsole.exe"];

/// Whether a read by `reader` after the keystroke is the paste being taken.
/// One without a window (0) is: see the top of this file. `describe` gives a
/// process's parent and executable name.
fn reads_for_the_paste(
    reader: u32,
    targets: &[u32],
    describe: impl FnOnce(u32) -> Option<(u32, String)>,
) -> bool {
    reader == 0
        || targets.contains(&reader)
        || describe(reader).is_some_and(|(parent, name)| {
            targets.contains(&parent)
                && READING_HELPERS.contains(&name.to_ascii_lowercase().as_str())
        })
}

/// A running process's parent and executable name.
fn parent_and_name(process_id: u32) -> Option<(u32, String)> {
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }.ok()?;
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut found = None;
    let mut more = unsafe { Process32FirstW(snapshot, &mut entry) }.is_ok();
    while more {
        if entry.th32ProcessID == process_id {
            let length = entry.szExeFile.iter().position(|unit| *unit == 0);
            let name = &entry.szExeFile[..length.unwrap_or(entry.szExeFile.len())];
            found = Some((entry.th32ParentProcessID, String::from_utf16_lossy(name)));
            break;
        }
        more = unsafe { Process32NextW(snapshot, &mut entry) }.is_ok();
    }
    let _ = unsafe { CloseHandle(snapshot) };
    found
}

fn lock_shared() -> std::sync::MutexGuard<'static, Shared> {
    SHARED
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn owner_window() -> Result<HWND, String> {
    OWNER
        .get_or_init(|| {
            let (ready, receive) = mpsc::channel();
            thread::Builder::new()
                .name("clipboard-owner".into())
                .spawn(move || run_owner(ready))
                .map_err(|error| error.to_string())?;
            receive
                .recv_timeout(Duration::from_secs(5))
                .map_err(|_| "the clipboard owner thread did not start".to_string())?
        })
        .clone()
        .map(|handle| HWND(handle as *mut c_void))
}

/// Creates the message-only owner window and pumps its messages for the
/// life of the app.
fn run_owner(ready: mpsc::Sender<Result<isize, String>>) {
    let created = (|| -> Result<HWND, String> {
        let module = unsafe { GetModuleHandleW(None) }.map_err(|error| error.to_string())?;
        let instance = HINSTANCE(module.0);
        let class_name = w!("ScribeClipboardOwner");
        let class = WNDCLASSW {
            lpfnWndProc: Some(owner_proc),
            hInstance: instance,
            lpszClassName: class_name,
            ..Default::default()
        };
        if unsafe { RegisterClassW(&class) } == 0 {
            return Err("could not register the clipboard owner window class".into());
        }
        unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class_name,
                w!("Scribe clipboard"),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                None,
                instance,
                None,
            )
        }
        .map_err(|error| error.to_string())
    })();

    let hwnd = match created {
        Ok(hwnd) => hwnd,
        Err(error) => {
            let _ = ready.send(Err(error));
            return;
        }
    };
    let _ = ready.send(Ok(hwnd.0 as isize));

    let mut message = MSG::default();
    while unsafe { GetMessageW(&mut message, None, 0, 0) }.as_bool() {
        unsafe {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

extern "system" fn owner_proc(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        WM_LEND => LRESULT(publish(hwnd) as isize),
        WM_LEAVE => LRESULT(leave_text(hwnd) as isize),
        WM_RENDERFORMAT => {
            serve_reader(wparam.0 as u32);
            LRESULT(0)
        }
        // The owner window is going away while the text is still announced
        // (it never is destroyed before the app exits): hand it over so the
        // clipboard isn't left with an empty promise.
        WM_RENDERALLFORMATS => {
            if unsafe { OpenClipboard(hwnd) }.is_ok() {
                if unsafe { GetClipboardOwner() }.is_ok_and(|owner| owner == hwnd) {
                    if let Some(loan) = lock_shared().loan.as_ref() {
                        render(loan.content.format, &loan.content.bytes);
                    }
                }
                let _ = unsafe { CloseClipboard() };
            }
            LRESULT(0)
        }
        // Someone emptied the clipboard: another app copied something, or
        // Scribe's own restore (by then the loan has ended).
        WM_DESTROYCLIPBOARD => {
            if let Some(loan) = lock_shared().loan.as_mut() {
                loan.state = LoanState::Replaced;
                CHANGED.notify_all();
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
    }
}

/// Runs on the owner thread: takes the clipboard and announces the pending
/// content for delayed rendering. Returns whether it worked.
fn publish(hwnd: HWND) -> bool {
    let Some(content) = lock_shared().pending.take() else {
        return false;
    };
    if !open_clipboard_with_retry(hwnd) {
        return false;
    }
    // Emptying first: the previous owner (possibly this window, from an
    // earlier paste) gets WM_DESTROYCLIPBOARD now, before the new loan exists.
    let format = content.format;
    let effect = content.effect;
    let published = unsafe { EmptyClipboard() }.is_ok() && {
        lock_shared().loan = Some(Loan {
            content,
            state: LoanState::Announced,
            targets: Vec::new(),
        });
        // A null handle announces the format without data. The binding
        // reports the null return as an error, so check the format instead.
        let _ = unsafe { SetClipboardData(format, HANDLE::default()) };
        unsafe { IsClipboardFormatAvailable(format) }.is_ok()
            && effect.is_none_or(|(format, copy)| render(format, &copy))
    };
    if published {
        mark_clipboard_private();
    } else {
        lock_shared().loan = None;
    }
    let _ = unsafe { CloseClipboard() };
    published
}

/// Runs on the owner thread for `WM_LEAVE`: puts the lent text itself on the
/// clipboard. Returns whether the clipboard needs nothing more from the loan:
/// the text is there, or something newer is.
fn leave_text(hwnd: HWND) -> bool {
    if !open_clipboard_with_retry(hwnd) {
        return false;
    }
    let ours = unsafe { GetClipboardOwner() }.is_ok_and(|owner| owner == hwnd);
    let shared = lock_shared();
    let done = match shared.loan.as_ref() {
        // Read: Windows already holds the text.
        Some(loan) if ours && loan.state == LoanState::Lent => {
            render(loan.content.format, &loan.content.bytes)
        }
        _ => true,
    };
    drop(shared);
    let _ = unsafe { CloseClipboard() };
    done
}

/// Runs on the owner thread inside `WM_RENDERFORMAT`, while the reader has
/// the clipboard open and asks for `format`: hands it the lent content, or
/// turns it away when the paste keystroke has not been sent yet.
fn serve_reader(format: u32) {
    let reader = reader_process();
    let mut shared = lock_shared();
    let Some(loan) = shared
        .loan
        .as_mut()
        .filter(|loan| loan.content.format == format)
    else {
        return;
    };
    if loan.state == LoanState::Announced {
        log::info!("Paste clipboard: process {reader} asked before the paste; turned away");
        return;
    }
    if !render(format, &loan.content.bytes) || loan.state != LoanState::Lent {
        return;
    }
    let by_target = reads_for_the_paste(reader, &loan.targets, parent_and_name);
    loan.state = LoanState::Read { by_target };
    log::info!(
        "Paste clipboard: read by process {reader} ({})",
        match (reader, by_target) {
            (0, _) => "no window, so taken for the app in front",
            (_, true) => "the app in front",
            (_, false) => "another program",
        }
    );
    CHANGED.notify_all();
}

/// Puts `bytes` on the clipboard as `format`; the clipboard is open and owned
/// by Scribe's window.
fn render(format: u32, bytes: &[u8]) -> bool {
    let block = match super::global_copy(bytes) {
        Ok(block) => block,
        Err(error) => {
            log::warn!("Could not hand over the paste: {}", error.message);
            return false;
        }
    };
    if unsafe { SetClipboardData(format, HANDLE(block.0)) }.is_err() {
        let _ = unsafe { GlobalFree(block) };
        log::warn!("Could not hand the paste to the clipboard");
        return false;
    }
    true
}

/// The process that has the clipboard open (the reader), or 0 when it opened
/// it without a window.
fn reader_process() -> u32 {
    let Ok(window) = (unsafe { GetOpenClipboardWindow() }) else {
        return 0;
    };
    let mut process_id = 0u32;
    unsafe { GetWindowThreadProcessId(window, Some(&mut process_id)) };
    process_id
}

fn open_clipboard_with_retry(hwnd: HWND) -> bool {
    for attempt in 0..10 {
        if unsafe { OpenClipboard(hwnd) }.is_ok() {
            return true;
        }
        if attempt < 9 {
            thread::sleep(Duration::from_millis(20));
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::DataExchange::GetClipboardData;
    use windows::Win32::UI::WindowsAndMessaging::DestroyWindow;

    const EDITOR: u32 = 100;

    fn process(parent: u32, name: &str) -> impl FnOnce(u32) -> Option<(u32, String)> {
        let name = name.to_string();
        move |_| Some((parent, name))
    }

    #[test]
    fn only_the_app_in_front_or_its_helper_takes_the_paste() {
        let reads =
            |reader, parent, name| reads_for_the_paste(reader, &[EDITOR], process(parent, name));
        assert!(reads(EDITOR, 1, "editor.exe"));
        assert!(reads(200, EDITOR, "msedgewebview2.exe"));
        assert!(reads(200, EDITOR, "conhost.exe"));
        // No window: how Windows Terminal, Chrome and Electron apps read,
        // whatever Scribe could tell of the window in front.
        assert!(reads_for_the_paste(0, &[EDITOR], |_| None));
        assert!(reads_for_the_paste(0, &[], |_| None));
        // A clipboard manager, even one started from the app in front.
        assert!(!reads(200, 1, "clipboard-manager.exe"));
        assert!(!reads(200, EDITOR, "clipboard-manager.exe"));
        // Another app's web view.
        assert!(!reads(200, 300, "msedgewebview2.exe"));
        // A process that has gone.
        assert!(!reads_for_the_paste(200, &[EDITOR], |_| None));
    }

    /// On the real clipboard, so on a CI machine only: never on the one of
    /// whoever runs the tests. The test itself is the reader: without a
    /// window it counts as the app the paste is for, with one of its own as
    /// another program.
    #[test]
    fn a_lent_file_is_served_after_the_keys_and_only_as_that_file() {
        if std::env::var_os("GITHUB_ACTIONS").is_none() {
            return;
        }
        let read = || super::super::try_save_clipboard_snapshot().map(|copy| copy.0);
        let file = std::path::Path::new(r"C:\voice\Can you check.wav");
        let list = super::super::file_list_of(file);
        let is_list = |(format, bytes): &(u32, Vec<u8>)| {
            *format == super::super::CF_HDROP && bytes.starts_with(&list)
        };
        let timeout = Duration::from_millis(300);

        // Nobody reads it: the text can follow at once.
        let loan = lend_clipboard_file(file).unwrap();
        loan.keys_next();
        assert_eq!(loan.wait_for_file_read(timeout), LoanOutcome::NotRead);

        let loan = lend_clipboard_file(file).unwrap();
        let early = read().unwrap();
        assert!(!early.iter().any(is_list), "turned away before the keys");
        let effect = super::super::drop_effect_format().unwrap();
        assert!(early
            .iter()
            .any(|(format, bytes)| *format == effect && bytes.starts_with(&[1, 0, 0, 0])));
        // `read` opens the clipboard with no window, as the app in front may.
        loan.keys_next();
        assert!(read().unwrap().iter().any(is_list));
        assert_eq!(loan.wait_for_file_read(timeout), LoanOutcome::Read);

        // With a window that is not in front it is another program.
        let window = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                w!("Another program"),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                None,
                None,
                None,
            )
        }
        .unwrap();
        let loan = lend_clipboard_file(file).unwrap();
        loan.keys_next();
        // On a CI machine the console in front can count as this process's.
        let own = std::process::id();
        let mut shared = lock_shared();
        let targets = &mut shared.loan.as_mut().unwrap().targets;
        targets.retain(|process| *process != own);
        drop(shared);
        assert!(open_clipboard_with_retry(window));
        let served = unsafe { GetClipboardData(super::super::CF_HDROP) };
        unsafe { CloseClipboard() }.unwrap();
        assert!(served.is_ok());
        assert_eq!(loan.wait_for_file_read(timeout), LoanOutcome::ReadByAnother);
        unsafe { DestroyWindow(window) }.unwrap();

        // Something newer is there: it is not the app's answer.
        let loan = lend_clipboard_file(file).unwrap();
        loan.keys_next();
        crate::output::set_private_clipboard_text("newer").unwrap();
        assert_eq!(loan.wait_for_file_read(timeout), LoanOutcome::Replaced);

        // What the user had copied waits for a program that is slow to let go
        // of the clipboard. Here, because tests that run at once share it.
        crate::output::set_private_clipboard_text("the user's own").unwrap();
        let own = super::super::try_save_clipboard_snapshot().unwrap();
        crate::output::set_private_clipboard_text("lent").unwrap();
        let (held, wait_held) = mpsc::channel();
        let holder = thread::spawn(move || {
            let window = unsafe {
                CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    w!("STATIC"),
                    w!("Slow program"),
                    WINDOW_STYLE(0),
                    0,
                    0,
                    0,
                    0,
                    HWND_MESSAGE,
                    None,
                    None,
                    None,
                )
            }
            .unwrap();
            assert!(open_clipboard_with_retry(window));
            held.send(()).unwrap();
            thread::sleep(Duration::from_millis(600));
            unsafe { CloseClipboard() }.unwrap();
            unsafe { DestroyWindow(window) }.unwrap();
        });
        wait_held.recv().unwrap();
        let sequence = super::super::clipboard_sequence_number();
        let restored = super::super::restore_clipboard_if_unchanged(&own, sequence);
        holder.join().unwrap();
        assert!(restored.unwrap());
        let text = Content::text("the user's own").bytes;
        assert!(read()
            .unwrap()
            .iter()
            .any(|(format, bytes)| *format == CF_UNICODETEXT && bytes.starts_with(&text)));
    }

    #[test]
    fn a_read_by_another_program_never_shortens_the_loan() {
        let timeout = Duration::from_secs(3);
        let sent = Instant::now();
        let at = |ms| sent + Duration::from_millis(ms);
        // The app itself: a minimum time, then a settle after the read.
        assert_eq!(hold_until(true, sent, at(5), timeout), sent + MIN_HOLD);
        assert_eq!(
            hold_until(true, sent, at(1_000), timeout),
            at(1_000) + AFTER_READ_SETTLE
        );
        // Anyone else: the whole time, whenever they read.
        for read in [1, 1_000, 2_900] {
            assert_eq!(hold_until(false, sent, at(read), timeout), sent + timeout);
        }
    }
}
