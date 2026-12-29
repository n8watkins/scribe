//! The note key on a real keyboard, in front of real windows with a menu bar:
//! neither a tap on Alt while a dictation records nor Alt+backquote may open
//! the menu, move the keyboard focus or type anything.
//!
//! It presses keys and takes the foreground, so it runs on a GitHub-hosted
//! machine only. The keys go in as scan codes, as a keyboard's do. The windows
//! are Notepad and a plain one of this test, a menu bar over a text box. Each
//! is first tapped without Scribe watching: the menu must open then, or the
//! rest would prove nothing.

use std::io::Write;
use std::mem::size_of;
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    mpsc, Mutex, PoisonError,
};
use std::thread;
use std::time::{Duration, Instant};

use global_hotkey::{
    hotkey::{Code, HotKey, Modifiers},
    GlobalHotKeyEvent, GlobalHotKeyManager,
};
use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{BOOL, HINSTANCE, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, SendInput, SetFocus, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT,
    KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE, MOUSEEVENTF_LEFTDOWN,
    MOUSEEVENTF_LEFTUP, MOUSEINPUT, MOUSE_EVENT_FLAGS,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreateMenu, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyWindow,
    DispatchMessageW, EnumChildWindows, EnumWindows, GetClassNameW, GetClientRect,
    GetForegroundWindow, GetGUIThreadInfo, GetMenu, GetMessageW, GetWindowRect, GetWindowTextW,
    GetWindowThreadProcessId, IsWindowVisible, MoveWindow, PostMessageW, PostQuitMessage,
    RegisterClassExW, SendMessageTimeoutW, SetCursorPos, SetForegroundWindow, SetWindowPos,
    TranslateMessage, GUITHREADINFO, GUI_INMENUMODE, HMENU, HWND_TOPMOST, MF_POPUP, MF_STRING, MSG,
    SMTO_ABORTIFHUNG, SWP_SHOWWINDOW, WINDOW_EX_STYLE, WINDOW_STYLE, WM_CLOSE, WM_DESTROY,
    WM_GETTEXT, WM_SETFOCUS, WM_SIZE, WNDCLASSEXW, WS_CHILD, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
};

use crate::{
    app_state::AppEvent,
    core::{test_core::TestCore, Core},
    dictation_worker::Intent,
    hotkeys,
    key_watch::KEYS_IN_A_TEST,
    send_voice,
    settings::{HotkeySettings, TriggerEdge},
};

/// Scan codes.
const ALT: u16 = 0x38;
const BACKQUOTE: u16 = 0x29;
const ESCAPE: u16 = 0x01;

/// How long Alt is down, in milliseconds. People take 50 to 150.
const TAPS: [u64; 8] = [5, 10, 20, 30, 50, 80, 150, 300];
/// The shortest tap that must work each time; the shorter ones are told of.
const SURE: u64 = 30;
const ROUNDS: usize = 5;

/// Says it past the test harness, which hides what a passing test prints.
fn say(line: &str) {
    let _ = writeln!(std::io::stderr(), "note key: {line}");
}

fn send(input: INPUT) {
    // SAFETY: one initialized input, its size given.
    let sent = unsafe { SendInput(&[input], size_of::<INPUT>() as i32) };
    assert_eq!(sent, 1, "Windows took the input");
}

fn key(scan: u16, up: bool) {
    let up = if up {
        KEYEVENTF_KEYUP
    } else {
        KEYBD_EVENT_FLAGS::default()
    };
    send(INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wScan: scan,
                dwFlags: KEYEVENTF_SCANCODE | up,
                ..Default::default()
            },
        },
    });
}

fn down(scan: u16) {
    key(scan, false);
}

fn up(scan: u16) {
    key(scan, true);
}

fn mouse(flags: MOUSE_EVENT_FLAGS) {
    send(INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dwFlags: flags,
                ..Default::default()
            },
        },
    });
}

fn millis(time: u64) {
    thread::sleep(Duration::from_millis(time));
}

fn wait_for(what: &str, right: impl Fn() -> bool) {
    let start = Instant::now();
    while !right() {
        assert!(start.elapsed() < Duration::from_secs(10), "{what}: not yet");
        millis(5);
    }
}

/// Lets every key go when the test ends, however it does.
struct KeysUp;

impl Drop for KeysUp {
    fn drop(&mut self) {
        for (scan, virtual_key) in [(ALT, 0x12), (BACKQUOTE, 0xC0)] {
            // SAFETY: takes a key's number.
            if unsafe { GetAsyncKeyState(virtual_key) } as u16 & 0x8000 != 0 {
                up(scan);
            }
        }
    }
}

/// A window on the screen and the text box in it.
#[derive(Clone, Copy)]
struct Target {
    name: &'static str,
    window: isize,
    text: isize,
}

/// What the person would notice.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Seen {
    in_front: bool,
    focus_in_text: bool,
    menu_open: bool,
    text: String,
}

impl Target {
    fn window(self) -> HWND {
        HWND(self.window as *mut _)
    }

    fn look(self) -> Seen {
        let mut info = GUITHREADINFO {
            cbSize: size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        // SAFETY: a window handle, and a structure with its size set.
        let in_front = unsafe {
            let thread = GetWindowThreadProcessId(self.window(), None);
            GetGUIThreadInfo(thread, &mut info).expect("the window's thread");
            GetForegroundWindow() == self.window()
        };
        Seen {
            in_front,
            focus_in_text: info.hwndFocus.0 as isize == self.text,
            menu_open: info.flags.0 & GUI_INMENUMODE.0 != 0,
            text: self.typed(),
        }
    }

    fn typed(self) -> String {
        let mut text = [0u16; 256];
        // SAFETY: Windows carries WM_GETTEXT's buffer between processes; its
        // length is given.
        unsafe {
            SendMessageTimeoutW(
                HWND(self.text as *mut _),
                WM_GETTEXT,
                WPARAM(text.len()),
                LPARAM(text.as_mut_ptr() as isize),
                SMTO_ABORTIFHUNG,
                2_000,
                None,
            );
        }
        let end = text.iter().position(|unit| *unit == 0).unwrap_or(0);
        String::from_utf16_lossy(&text[..end])
    }

    /// Nothing happened to it, as far as the person can tell.
    fn untouched() -> Seen {
        Seen {
            in_front: true,
            focus_in_text: true,
            menu_open: false,
            text: String::new(),
        }
    }

    /// Clicks into its text, as a person does, and waits for the keyboard.
    fn bring_to_front(self) {
        let mut place = RECT::default();
        // SAFETY: a window handle and plain values.
        unsafe {
            let _ = SetWindowPos(
                self.window(),
                HWND_TOPMOST,
                60,
                60,
                640,
                420,
                SWP_SHOWWINDOW,
            );
            let _ = SetForegroundWindow(self.window());
            millis(200);
            GetWindowRect(HWND(self.text as *mut _), &mut place).expect("the text's place");
            let _ = SetCursorPos(
                (place.left + place.right) / 2,
                (place.top + place.bottom) / 2,
            );
        }
        mouse(MOUSEEVENTF_LEFTDOWN);
        mouse(MOUSEEVENTF_LEFTUP);
        let start = Instant::now();
        while self.look() != Self::untouched() {
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "{} never got the keyboard: {:?}",
                self.name,
                self.look()
            );
            millis(20);
        }
    }

    /// Closes a menu that opened, for the next round.
    fn recover(self) {
        for _ in 0..3 {
            if !self.look().menu_open {
                break;
            }
            down(ESCAPE);
            up(ESCAPE);
            millis(100);
        }
        if self.look() != Self::untouched() {
            self.bring_to_front();
        }
    }
}

// The plain window.

static TEXT_BOX: Mutex<isize> = Mutex::new(0);
/// How often its menu took the keyboard, however briefly.
static MENUS: AtomicUsize = AtomicUsize::new(0);
const WM_ENTERMENULOOP: u32 = 0x0211;

fn text_box() -> HWND {
    HWND(*TEXT_BOX.lock().unwrap_or_else(PoisonError::into_inner) as *mut _)
}

unsafe extern "system" fn procedure(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match message {
        WM_ENTERMENULOOP => {
            MENUS.fetch_add(1, Ordering::SeqCst);
        }
        WM_SETFOCUS => {
            let _ = SetFocus(text_box());
            return LRESULT(0);
        }
        WM_SIZE => {
            let mut inside = RECT::default();
            let _ = GetClientRect(window, &mut inside);
            let _ = MoveWindow(text_box(), 0, 0, inside.right, inside.bottom, true);
            return LRESULT(0);
        }
        WM_DESTROY => {
            PostQuitMessage(0);
            return LRESULT(0);
        }
        WM_CLOSE => {
            let _ = DestroyWindow(window);
            return LRESULT(0);
        }
        _ => {}
    }
    DefWindowProcW(window, message, wparam, lparam)
}

/// Shows the plain window and runs it until it is closed.
fn run_plain_window(ready: &mpsc::Sender<Target>) {
    // SAFETY: a window class, a menu and two windows of this thread, made and
    // run as Windows documents it; every string is a literal.
    unsafe {
        let module: HINSTANCE = GetModuleHandleW(None).expect("this module").into();
        let class = w!("ScribeNoteKeyProof");
        let registered = RegisterClassExW(&WNDCLASSEXW {
            cbSize: size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(procedure),
            hInstance: module,
            lpszClassName: class,
            ..Default::default()
        });
        assert_ne!(registered, 0, "the window class");
        let bar = CreateMenu().expect("a menu bar");
        for (title, entry) in [(w!("&File"), w!("&Open")), (w!("&Edit"), w!("&Copy"))] {
            let menu = CreatePopupMenu().expect("a menu");
            AppendMenuW(menu, MF_STRING, 1, entry).expect("an entry");
            AppendMenuW(bar, MF_POPUP, menu.0 as usize, title).expect("a title");
        }
        let window = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class,
            w!("Scribe note key proof"),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            60,
            60,
            640,
            420,
            None,
            bar,
            module,
            None,
        )
        .expect("the window");
        let text = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("EDIT"),
            PCWSTR::null(),
            WS_CHILD | WS_VISIBLE | WINDOW_STYLE(0x0004),
            0,
            0,
            600,
            340,
            window,
            HMENU::default(),
            module,
            None,
        )
        .expect("the text box");
        *TEXT_BOX.lock().unwrap_or_else(PoisonError::into_inner) = text.0 as isize;
        let _ = ready.send(Target {
            name: "plain window",
            window: window.0 as isize,
            text: text.0 as isize,
        });
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).0 > 0 {
            let _ = TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

// Notepad.

struct Search {
    title: String,
    window: isize,
}

unsafe extern "system" fn by_title(window: HWND, search: LPARAM) -> BOOL {
    let search = &mut *(search.0 as *mut Search);
    let mut title = [0u16; 256];
    let length = GetWindowTextW(window, &mut title) as usize;
    let title = String::from_utf16_lossy(&title[..length]);
    if IsWindowVisible(window).as_bool() && title.contains(&search.title) {
        search.window = window.0 as isize;
        return BOOL(0);
    }
    BOOL(1)
}

unsafe extern "system" fn text_child(window: HWND, found: LPARAM) -> BOOL {
    let mut class = [0u16; 64];
    let length = GetClassNameW(window, &mut class) as usize;
    let class = String::from_utf16_lossy(&class[..length]);
    if class == "Edit" || class.starts_with("RichEdit") {
        *(found.0 as *mut isize) = window.0 as isize;
        return BOOL(0);
    }
    BOOL(1)
}

/// Notepad, started by this test with an empty file of its own.
struct Notepad {
    process: std::process::Child,
    _folder: tempfile::TempDir,
}

impl Drop for Notepad {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

fn open_notepad() -> Option<(Notepad, Target)> {
    let folder = tempfile::tempdir().expect("a folder");
    let file = folder.path().join("scribe-note-key.txt");
    std::fs::write(&file, "").expect("an empty file");
    let process = std::process::Command::new("notepad.exe")
        .arg(&file)
        .spawn()
        .expect("Notepad");
    let notepad = Notepad {
        process,
        _folder: folder,
    };
    let mut search = Search {
        title: "scribe-note-key".into(),
        window: 0,
    };
    let mut text = 0isize;
    let start = Instant::now();
    while text == 0 && start.elapsed() < Duration::from_secs(20) {
        millis(100);
        // SAFETY: both callbacks write only what they are handed here, and
        // are done when the calls return.
        unsafe {
            let _ = EnumWindows(Some(by_title), LPARAM(&mut search as *mut Search as isize));
            if search.window != 0 {
                let _ = EnumChildWindows(
                    HWND(search.window as *mut _),
                    Some(text_child),
                    LPARAM(&mut text as *mut isize as isize),
                );
            }
        }
    }
    if text == 0 {
        say(&format!(
            "Notepad not used: window {:#x}, no text box known here",
            search.window
        ));
        return None;
    }
    // SAFETY: a window handle.
    let menu = unsafe { GetMenu(HWND(search.window as *mut _)) };
    say(&format!("Notepad has a menu bar: {}", !menu.is_invalid()));
    let target = Target {
        name: "Notepad",
        window: search.window,
        text,
    };
    Some((notepad, target))
}

// Scribe.

/// What went wrong, told of together at the end.
#[derive(Default)]
struct Failures(Vec<String>);

impl Failures {
    fn check(&mut self, right: bool, what: String) {
        if !right {
            say(&format!("WRONG: {what}"));
            self.0.push(what);
        }
    }
}

/// Alt alone, for `hold` milliseconds, repeating as a keyboard does.
fn tap_alt(hold: u64) {
    let start = Instant::now();
    let hold = Duration::from_millis(hold);
    down(ALT);
    let mut repeat = Duration::from_millis(500);
    while start.elapsed() < hold {
        if start.elapsed() >= repeat {
            down(ALT);
            repeat += Duration::from_millis(33);
        }
        let next = hold.min(repeat);
        thread::sleep(next.saturating_sub(start.elapsed()));
    }
    up(ALT);
}

/// Without Scribe: whether a lone tap opens the menu.
fn menu_opens_by_itself(target: Target) -> bool {
    let menus = MENUS.load(Ordering::SeqCst);
    tap_alt(80);
    millis(200);
    let seen = target.look();
    say(&format!("{}, no Scribe, Alt tapped: {seen:?}", target.name));
    let opened = seen.menu_open || MENUS.load(Ordering::SeqCst) != menus;
    target.recover();
    opened
}

/// Taps on Alt while a dictation records, with and without the key held that
/// started it.
fn taps(core: &Core, target: Target, failures: &mut Failures) {
    let choices = core.backend().send_voice();
    for held in [false, true] {
        for hold in TAPS {
            let session = format!("{} {held} {hold}", target.name);
            if held {
                down(BACKQUOTE);
                millis(60);
            }
            send_voice::began(core, &session);
            thread::scope(|scope| {
                scope.spawn(|| send_voice::watch(core, &session));
                // Past the time the watcher looks more often because a key
                // moved: a tap comes in the middle of talking.
                millis(700);
                let (mut switched, mut quiet) = (0, 0);
                for _ in 0..ROUNDS {
                    let menus = MENUS.load(Ordering::SeqCst);
                    let before = choices.is_note(&session);
                    tap_alt(hold);
                    millis(150);
                    let seen = target.look();
                    let shut = seen == Target::untouched() && MENUS.load(Ordering::SeqCst) == menus;
                    quiet += usize::from(shut);
                    switched += usize::from(choices.is_note(&session) != before);
                    if !shut {
                        say(&format!("{session}: {seen:?}"));
                        target.recover();
                    }
                    millis(600);
                }
                let line = format!(
                    "{}, backquote held {held}, Alt for {hold} ms: note switched {switched} \
                     of {ROUNDS}, no menu, focus or character {quiet} of {ROUNDS}",
                    target.name
                );
                say(&line);
                if hold >= SURE {
                    failures.check(switched == ROUNDS && quiet == ROUNDS, line);
                }
                send_voice::asked(core, Intent::Cancel);
            });
            if held {
                up(BACKQUOTE);
                millis(60);
            }
        }
        // Too long for a tap: told of only.
        let session = format!("{} {held} long", target.name);
        send_voice::began(core, &session);
        thread::scope(|scope| {
            scope.spawn(|| send_voice::watch(core, &session));
            millis(100);
            tap_alt(900);
            millis(150);
            let note = choices.is_note(&session);
            say(&format!(
                "{}, Alt for 900 ms: note {note}, {:?}",
                target.name,
                target.look()
            ));
            failures.check(!note, format!("{}: a long Alt made a note", target.name));
            target.recover();
            send_voice::asked(core, Intent::Cancel);
        });
    }
}

/// The ways Alt+backquote is let go.
#[derive(Debug, Clone, Copy)]
enum LetGo {
    BackquoteFirst,
    AltFirst,
    /// Alt first, with backquote repeating alone for a while.
    AltFirstAndRepeating,
    /// Both at once.
    Together,
}

fn press_note_key(let_go: LetGo) {
    down(ALT);
    millis(40);
    down(BACKQUOTE);
    if !matches!(let_go, LetGo::Together) {
        millis(60);
    }
    match let_go {
        LetGo::BackquoteFirst | LetGo::Together => {
            up(BACKQUOTE);
            if matches!(let_go, LetGo::BackquoteFirst) {
                millis(40);
            }
            up(ALT);
        }
        LetGo::AltFirst => {
            up(ALT);
            millis(40);
            up(BACKQUOTE);
        }
        LetGo::AltFirstAndRepeating => {
            up(ALT);
            for _ in 0..15 {
                millis(33);
                down(BACKQUOTE);
            }
            up(BACKQUOTE);
        }
    }
}

const LET_GO: [LetGo; 4] = [
    LetGo::BackquoteFirst,
    LetGo::AltFirst,
    LetGo::AltFirstAndRepeating,
    LetGo::Together,
];

/// Alt+backquote, with nothing recording. `scribe` off: the hotkey is taken,
/// and nobody keeps the menu shut.
fn note_key(test: &TestCore, target: Target, scribe: &AtomicBool, failures: &mut Failures) {
    let ran = || test.ran.lock().unwrap().clone();
    for on in [false, true] {
        scribe.store(on, Ordering::SeqCst);
        for let_go in LET_GO {
            let (mut quiet, mut notes) = (0, 0);
            for _ in 0..ROUNDS {
                let menus = MENUS.load(Ordering::SeqCst);
                test.ran.lock().unwrap().clear();
                press_note_key(let_go);
                millis(300);
                let seen = target.look();
                let shut = seen == Target::untouched() && MENUS.load(Ordering::SeqCst) == menus;
                quiet += usize::from(shut);
                if ran() == ["StartNote"] {
                    notes += 1;
                } else if on {
                    say(&format!("{let_go:?} ran {:?}", ran()));
                }
                if !shut {
                    say(&format!("{}, {let_go:?}: {seen:?}", target.name));
                    target.recover();
                }
            }
            let line = format!(
                "{}, Alt+backquote, {let_go:?}, Scribe {on}: one note {notes} of {ROUNDS}, no \
                 menu, focus or character {quiet} of {ROUNDS}",
                target.name
            );
            say(&line);
            if on {
                failures.check(notes == ROUNDS && quiet == ROUNDS, line);
            }
        }
    }
}

#[test]
fn neither_alt_nor_the_note_key_opens_a_menu() {
    if std::env::var("GITHUB_ACTIONS").as_deref() != Ok("true") {
        return;
    }
    let _alone = KEYS_IN_A_TEST
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let _keys_up = KeysUp;

    let test = TestCore::new();
    test.host.turn_voice(true);
    test.host.turn_note_key_on();
    let core = &test.core;
    let on_real_keys = &core.backend().send_voice().test_on_real_keys;
    on_real_keys.store(true, Ordering::SeqCst);

    let (ready, opened) = mpsc::channel();
    let plain_window = thread::spawn(move || run_plain_window(&ready));
    let plain = opened.recv_timeout(Duration::from_secs(10)).expect("shown");
    let notepad = open_notepad();
    let targets: Vec<Target> = std::iter::once(plain)
        .chain(notepad.as_ref().map(|(_, target)| *target))
        .collect();

    // The two hotkeys, registered as the app does, by a thread that gets its
    // messages. What the test host registers is only written down.
    let scribe = AtomicBool::new(true);
    let end = AtomicBool::new(false);
    let mut failures = Failures::default();
    let toggle = HotKey::new(None, Code::Backquote);
    let note = HotKey::new(Some(Modifiers::ALT), Code::Backquote);
    let (told, hotkeys_ready) = mpsc::channel();
    let messages = thread::spawn(move || {
        let manager = GlobalHotKeyManager::new().expect("a hotkey manager");
        for key in [toggle, note] {
            manager.register(key).expect("the hotkey is free");
        }
        // SAFETY: asks for this thread's number.
        let thread = unsafe { windows::Win32::System::Threading::GetCurrentThreadId() };
        told.send(thread).expect("the test waits");
        let mut message = MSG::default();
        // SAFETY: the usual message loop of this thread.
        unsafe {
            while GetMessageW(&mut message, None, 0, 0).0 > 0 {
                let _ = TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        for key in [toggle, note] {
            let _ = manager.unregister(key);
        }
    });
    let message_thread = hotkeys_ready
        .recv_timeout(Duration::from_secs(10))
        .expect("registered");
    let settings = HotkeySettings {
        hold_to_talk: "Ctrl+Alt+H".into(),
        toggle_dictation: "Backquote".into(),
        toggle_dictation_trigger: TriggerEdge::Release,
        paste_last_transcript: "Ctrl+Alt+V".into(),
        open_dashboard: "Ctrl+Alt+D".into(),
        discard_dictation: "Ctrl+Alt+X".into(),
        ..Default::default()
    };
    hotkeys::setup(core, &settings, false).expect("the hotkeys");
    wait_for("the key events", crate::platform::hears_keys);

    thread::scope(|scope| {
        scope.spawn(|| {
            while !end.load(Ordering::SeqCst) {
                let events = GlobalHotKeyEvent::receiver();
                let Ok(event) = events.recv_timeout(Duration::from_millis(50)) else {
                    continue;
                };
                let key = if event.id == note.id() { note } else { toggle };
                if scribe.load(Ordering::SeqCst) {
                    hotkeys::handle_shortcut(core, &key, event);
                }
            }
        });
        // The threads must end even when a check below fails.
        let checked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            for target in targets {
                target.bring_to_front();
                let opens = menu_opens_by_itself(target);
                failures.check(
                    opens || target.name != "plain window",
                    format!("{}: Alt alone opens no menu here", target.name),
                );
                note_key(&test, target, &scribe, &mut failures);

                core.backend()
                    .transition_app_state(AppEvent::StartRecording)
                    .expect("records");
                taps(core, target, &mut failures);
                core.backend()
                    .transition_app_state(AppEvent::CancelRecording)
                    .expect("idle again");
            }
        }));
        end.store(true, Ordering::SeqCst);
        // SAFETY: asks a thread of this test, and its window, to end.
        unsafe {
            let _ = windows::Win32::UI::WindowsAndMessaging::PostThreadMessageW(
                message_thread,
                windows::Win32::UI::WindowsAndMessaging::WM_QUIT,
                WPARAM(0),
                LPARAM(0),
            );
            let _ = PostMessageW(plain.window(), WM_CLOSE, WPARAM(0), LPARAM(0));
        }
        if let Err(panic) = checked {
            send_voice::asked(core, Intent::Cancel);
            std::panic::resume_unwind(panic);
        }
    });
    messages.join().expect("the hotkeys' thread");
    plain_window.join().expect("the window's thread");
    // The watchers end with a set registered in a copy without hotkeys.
    test.host.turn_hotkeys_off();
    hotkeys::replace_hotkeys(core, &settings, &settings).expect("the watchers end");
    test.core.shutdown();
    assert!(failures.0.is_empty(), "{:#?}", failures.0);
}
