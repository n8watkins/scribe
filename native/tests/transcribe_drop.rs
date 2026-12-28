//! A file dropped on the Transcribe a file page, as Windows does it: the main
//! window on the winit backend, and its registered drop target (winit's own
//! `IDropTarget`, which Windows calls during a drag) handed files the way
//! Explorer hands them. The headless tests (`transcribe.rs`) start one step
//! later, at the events this test shows arriving.
//!
//! A window opens, and the pointer is moved out of its way, so it runs on a
//! GitHub-hosted Windows runner only. It has its own `main`
//! (`harness = false`): winit's event loop runs on the process's first
//! thread.

#[cfg(not(windows))]
fn main() {
    println!("Dropping files is checked on Windows only");
}

#[cfg(windows)]
fn main() {
    if std::env::var("GITHUB_ACTIONS").as_deref() != Ok("true") {
        println!("This test opens a window: it runs on a GitHub-hosted runner only");
        return;
    }
    proof::run();
}

#[cfg(windows)]
mod proof {
    use std::cell::{Cell, RefCell};
    use std::path::PathBuf;
    use std::rc::Rc;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use scribe_native::{
        nav::Page,
        pages::transcribe::{
            fixtures::FixtureTranscribe,
            model::{DROP_SEVERAL, Dragged, TranscribeModel},
        },
        state::ShellState,
        ui::TranscribeData,
        win,
        window::{MainWindow, select_backend},
    };
    use slint::{ComponentHandle, Timer, TimerMode};

    use super::drag::DropTarget;

    const STEP_WAIT: Duration = Duration::from_secs(60);

    /// What the page must show, whether the sign is drawn, and what the
    /// drag does then.
    struct Step {
        what: &'static str,
        model: fn(&TranscribeModel, &str) -> bool,
        sign: bool,
        then: Then,
    }

    enum Then {
        Enter(Vec<PathBuf>),
        Leave,
        Drop(Vec<PathBuf>),
        /// Let go with the mouse still moving: from the moment the button is
        /// up Windows sends the moves to the window, so one comes before the
        /// drop.
        DropMoving(Vec<PathBuf>),
        MoveMouse,
        Done,
    }

    pub fn run() {
        let folder = tempfile::tempdir().unwrap();
        let clip = folder.path().join("team meeting.mp3");
        std::fs::write(&clip, b"not read").unwrap();
        let one = vec![clip.clone()];
        let two = vec![clip.clone(), folder.path().join("second.mp3")];

        // A window that opens under the pointer is told of a mouse move a
        // moment later, and a mouse move takes the sign away (`FileDrag::of`):
        // it did so with the first one here in about one run of eleven. While
        // a real button is held Windows sends none.
        super::drag::park_pointer();

        select_backend().unwrap();
        let main = MainWindow::new(true, Arc::new(ShellState::new()), None);
        let engine = Arc::new(FixtureTranscribe::new(None));
        main.use_transcribe(engine.clone());
        main.open_without_focus().unwrap();
        main.navigate(Page::TranscribeFile);

        let steps = [
            Step {
                what: "the page, empty",
                model: |m, _| m.path.is_empty(),
                sign: false,
                then: Then::Enter(one.clone()),
            },
            Step {
                what: "one file dragged in",
                model: |m, _| m.dragged == Some(Dragged::Media),
                sign: true,
                then: Then::Leave,
            },
            Step {
                what: "the drag gone",
                model: |m, _| m.dragged.is_none() && m.path.is_empty(),
                sign: false,
                then: Then::Enter(one.clone()),
            },
            // The app dragging the file ends here, so no leave is said.
            Step {
                what: "a file dragged in, and its app closed",
                model: |m, _| m.dragged == Some(Dragged::Media),
                sign: true,
                then: Then::MoveMouse,
            },
            Step {
                what: "that drag gone at the next mouse move",
                model: |m, _| m.dragged.is_none() && m.path.is_empty(),
                sign: false,
                then: Then::Enter(one.clone()),
            },
            Step {
                what: "the file dragged in again",
                model: |m, _| m.dragged == Some(Dragged::Media),
                sign: true,
                then: Then::DropMoving(one),
            },
            Step {
                what: "the dropped file in the field",
                model: |m, clip| m.path == clip && m.problem().is_none(),
                sign: false,
                then: Then::Enter(two.clone()),
            },
            Step {
                what: "two files dragged in",
                model: |m, _| m.dragged == Some(Dragged::Several),
                sign: true,
                then: Then::Drop(two),
            },
            Step {
                what: "two files refused",
                model: |m, clip| m.problem() == Some(DROP_SEVERAL) && m.path == clip,
                sign: false,
                then: Then::Done,
            },
        ];

        let clip = clip.to_string_lossy().into_owned();
        let at = Cell::new(0);
        let since = Cell::new(Instant::now());
        let failed: Rc<RefCell<Option<String>>> = Rc::default();
        let failure = failed.clone();
        let timer = Timer::default();
        timer.start(TimerMode::Repeated, Duration::from_millis(50), move || {
            let step = &steps[at.get()];
            let ready = main.window().and_then(|ui| {
                let target = DropTarget::of(win::hwnd_of(ui.window())?.0)?;
                let model = main.transcribe()?.model();
                let sign = ui.global::<TranscribeData>().get_dragging();
                ((step.model)(&model, &clip) && sign == step.sign).then_some(target)
            });
            let Some(target) = ready else {
                if since.get().elapsed() > STEP_WAIT {
                    let page = main.transcribe().map(|page| page.model());
                    *failure.borrow_mut() = Some(format!("never came: {}; {page:?}", step.what));
                    let _ = slint::quit_event_loop();
                }
                return;
            };
            println!("ok: {}", step.what);
            match &step.then {
                Then::Enter(files) => target.enter(files),
                Then::Leave => target.leave(),
                Then::Drop(files) => target.drop(files),
                Then::DropMoving(files) => {
                    target.move_mouse(300);
                    target.drop(files);
                }
                Then::MoveMouse => target.move_mouse(200),
                Then::Done => {
                    let _ = slint::quit_event_loop();
                    return;
                }
            }
            at.set(at.get() + 1);
            since.set(Instant::now());
        });
        slint::run_event_loop().unwrap();
        drop(timer);
        if let Some(failure) = failed.borrow().as_ref() {
            panic!("{failure}");
        }
        assert!(engine.calls().is_empty(), "a drop starts nothing");
    }
}

/// The two COM objects of a drag, as far as winit uses them.
#[cfg(windows)]
#[allow(unsafe_code)]
mod drag {
    use std::os::windows::ffi::OsStrExt;
    use std::path::PathBuf;
    use std::ptr;

    use windows_sys::Win32::Foundation::{HWND, POINTL};
    use windows_sys::Win32::System::Com::{FORMATETC, STGMEDIUM, TYMED_HGLOBAL};
    use windows_sys::Win32::System::Memory::{
        GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock,
    };
    use windows_sys::Win32::UI::Shell::DROPFILES;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetPropW, SendMessageW, SetCursorPos, WM_MOUSEMOVE,
    };
    use windows_sys::core::{HRESULT, w};

    const S_OK: HRESULT = 0;
    const DROPEFFECT_COPY: u32 = 1;

    /// Puts the pointer in the screen's top right corner, where the window
    /// does not reach. It rests in the middle otherwise, under the window.
    pub fn park_pointer() {
        // SAFETY: two numbers; Windows keeps the pointer on the screen.
        let moved = unsafe { SetCursorPos(32_000, 0) };
        assert_ne!(moved, 0, "the pointer could not be moved");
    }

    #[repr(C)]
    struct Target {
        methods: *const TargetMethods,
    }

    #[repr(C)]
    struct TargetMethods {
        unknown: [usize; 3],
        enter: unsafe extern "system" fn(*mut Target, *mut Files, u32, POINTL, *mut u32) -> HRESULT,
        over: usize,
        leave: unsafe extern "system" fn(*mut Target) -> HRESULT,
        drop: unsafe extern "system" fn(*mut Target, *mut Files, u32, POINTL, *mut u32) -> HRESULT,
    }

    /// An `IDataObject` holding a list of files. winit asks it for its data
    /// and nothing else, so its other methods are absent.
    #[repr(C)]
    struct Files {
        methods: *const FilesMethods,
        paths: Vec<PathBuf>,
    }

    #[repr(C)]
    struct FilesMethods {
        unknown: [usize; 3],
        get_data:
            unsafe extern "system" fn(*mut Files, *const FORMATETC, *mut STGMEDIUM) -> HRESULT,
    }

    static FILES: FilesMethods = FilesMethods {
        unknown: [0; 3],
        get_data,
    };

    /// The files as `CF_HDROP`: a header, then each path ended by a zero, and
    /// one more zero after the last.
    unsafe extern "system" fn get_data(
        this: *mut Files,
        _format: *const FORMATETC,
        medium: *mut STGMEDIUM,
    ) -> HRESULT {
        // SAFETY: `this` is the `Files` of `DropTarget::enter` or `drop`,
        // alive for the call; `medium` is the caller's, to be filled.
        unsafe {
            let mut names: Vec<u16> = Vec::new();
            for path in &(*this).paths {
                names.extend(path.as_os_str().encode_wide());
                names.push(0);
            }
            names.push(0);
            let header = size_of::<DROPFILES>();
            let memory = GlobalAlloc(GMEM_MOVEABLE, header + names.len() * 2);
            let start = GlobalLock(memory).cast::<u8>();
            assert!(!start.is_null());
            let mut drop_files: DROPFILES = std::mem::zeroed();
            drop_files.pFiles = header as u32;
            drop_files.fWide = 1;
            start.cast::<DROPFILES>().write_unaligned(drop_files);
            ptr::copy_nonoverlapping(
                names.as_ptr().cast::<u8>(),
                start.add(header),
                names.len() * 2,
            );
            GlobalUnlock(memory);
            (*medium).tymed = TYMED_HGLOBAL as u32;
            (*medium).u.hGlobal = memory;
            (*medium).pUnkForRelease = ptr::null_mut();
        }
        S_OK
    }

    /// The drop target a window registered with Windows, and the window.
    pub struct DropTarget(*mut Target, HWND);

    impl DropTarget {
        /// `RegisterDragDrop` keeps it as a property of the window.
        pub fn of(window: isize) -> Option<Self> {
            // SAFETY: a property read of this process's own window.
            let target = unsafe { GetPropW(window as HWND, w!("OleDropTargetInterface")) };
            (!target.is_null()).then(|| Self(target.cast(), window as HWND))
        }

        /// The message a mouse move in the window is; the pointer stays. Of
        /// two moves to the same place winit reports one.
        pub fn move_mouse(&self, x: isize) {
            let place = (200 << 16) | x;
            // SAFETY: a message with no pointers to this process's own window.
            unsafe { SendMessageW(self.1, WM_MOUSEMOVE, 0, place) };
        }

        pub fn enter(&self, paths: &[PathBuf]) {
            let mut files = Files {
                methods: &FILES,
                paths: paths.to_vec(),
            };
            let mut effect = 0;
            // SAFETY: the window's own drop target, on its thread, and an
            // object that outlives the call.
            let answer = unsafe {
                ((*(*self.0).methods).enter)(
                    self.0,
                    &mut files,
                    0,
                    POINTL { x: 0, y: 0 },
                    &mut effect,
                )
            };
            assert_eq!(answer, S_OK);
            assert_eq!(
                effect, DROPEFFECT_COPY,
                "the pointer says it may be dropped"
            );
        }

        pub fn leave(&self) {
            // SAFETY: as in `enter`.
            assert_eq!(unsafe { ((*(*self.0).methods).leave)(self.0) }, S_OK);
        }

        pub fn drop(&self, paths: &[PathBuf]) {
            let mut files = Files {
                methods: &FILES,
                paths: paths.to_vec(),
            };
            let mut effect = DROPEFFECT_COPY;
            // SAFETY: as in `enter`.
            let answer = unsafe {
                ((*(*self.0).methods).drop)(
                    self.0,
                    &mut files,
                    0,
                    POINTL { x: 0, y: 0 },
                    &mut effect,
                )
            };
            assert_eq!(answer, S_OK);
        }
    }
}
