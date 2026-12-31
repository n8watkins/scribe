//! What the small windows over other apps share, the dictation pill
//! (`pill_window`), the mark of all-day listening (`mark_window`) and the
//! card with its question (`question_window`): where they are, how big, which
//! monitors there are, and the user's hand moving them. Physical pixels
//! throughout.
#![forbid(unsafe_code)]

use std::cell::{Cell, RefCell};

use slint::Window;

use crate::pill::DRAG_THRESHOLD_PX;
use crate::place::Rect;

thread_local! {
    /// Where a headless test says the pointer is. Never set in Scribe.
    static POINTER: Cell<Option<(i32, i32)>> = const { Cell::new(None) };
    /// The monitors a headless test says there are, the main one first
    /// (none: unknown). Never set in Scribe.
    static MONITORS: RefCell<Option<Vec<Rect>>> = const { RefCell::new(None) };
}

/// The seam of the headless tests: the monitors there are from now on, the
/// main one first.
pub fn set_monitors(monitors: Vec<Rect>) {
    MONITORS.with(|m| *m.borrow_mut() = Some(monitors));
}

/// The seam of the headless tests: says where the pointer is from now on, so
/// also where the next press or move a window handles takes place (physical
/// screen pixels).
pub fn set_pointer(at: (i32, i32)) {
    POINTER.with(|p| p.set(Some(at)));
}

fn test_monitors() -> Option<Vec<Rect>> {
    MONITORS.with(|m| m.borrow().clone())
}

/// Where the press, move or release being handled took place.
pub fn pointer() -> (i32, i32) {
    let test = POINTER.with(Cell::get);
    #[cfg(windows)]
    let at = test.unwrap_or_else(crate::win::message_pos);
    #[cfg(not(windows))]
    let at = test.unwrap_or_default();
    at
}

/// Where the pointer is now, whichever window it is over.
pub fn cursor() -> (i32, i32) {
    let test = POINTER.with(Cell::get);
    #[cfg(windows)]
    let at = test.unwrap_or_else(crate::win::cursor);
    #[cfg(not(windows))]
    let at = test.unwrap_or_default();
    at
}

pub fn monitors() -> Vec<Rect> {
    let test = test_monitors();
    #[cfg(windows)]
    let monitors = test.unwrap_or_else(crate::win::monitors);
    #[cfg(not(windows))]
    let monitors = test.unwrap_or_default();
    monitors
}

/// The main monitor, or a common one while none is known.
pub fn primary() -> Rect {
    let primary = match test_monitors() {
        Some(monitors) => monitors.first().copied(),
        #[cfg(windows)]
        None => crate::win::primary_monitor(),
        #[cfg(not(windows))]
        None => None,
    };
    primary.unwrap_or(Rect {
        x: 0,
        y: 0,
        w: 1920,
        h: 1080,
    })
}

/// Whether such a window keeps out of a full-screen app's way after a look
/// at the app in front (the pill lets clicks through, the others are hidden):
/// `now` is whether it does already, `full_screen` what the app looks like.
/// A settle pass (`only_on`) may only start it: a game in the middle of
/// switching modes can look, for a moment, neither exclusive nor the size of
/// its monitor, and must not get a clickable pill until the next foreground
/// change or show. Ending it is left to the immediate decision at a
/// foreground change and to the next show.
pub fn next_out_of_the_way(now: bool, full_screen: bool, only_on: bool) -> bool {
    full_screen || (only_on && now)
}

/// The first attributes of such a window: inactive, frameless, see-through,
/// on top, off every screen and out of the taskbar until it is styled.
pub fn window_attributes(
    attributes: slint::winit_030::winit::window::WindowAttributes,
) -> slint::winit_030::winit::window::WindowAttributes {
    use slint::winit_030::winit::dpi::PhysicalPosition;
    use slint::winit_030::winit::window::WindowLevel;
    let attributes = attributes
        .with_active(false)
        .with_resizable(false)
        .with_decorations(false)
        .with_transparent(true)
        .with_window_level(WindowLevel::AlwaysOnTop)
        .with_position(PhysicalPosition::new(-32000, -32000));
    #[cfg(windows)]
    let attributes = {
        use slint::winit_030::winit::platform::windows::WindowAttributesExtWindows;
        attributes.with_skip_taskbar(true)
    };
    attributes
}

/// The native side of one such window: Windows' own once it is made, and
/// Slint's on the headless platform of the tests.
#[derive(Default)]
pub struct Floating {
    #[cfg(windows)]
    hwnd: Option<crate::win::Hwnd>,
    /// The headless window keeps no position: this is where it was last put.
    placed: Cell<(i32, i32)>,
}

impl Floating {
    #[cfg(windows)]
    pub fn adopt(&mut self, hwnd: crate::win::Hwnd) {
        self.hwnd = Some(hwnd);
    }

    #[cfg(windows)]
    pub fn hwnd(&self) -> Option<crate::win::Hwnd> {
        self.hwnd
    }

    pub fn scale(&self, window: Option<&Window>) -> f32 {
        #[cfg(windows)]
        if let Some(hwnd) = self.hwnd {
            return crate::win::scale(hwnd);
        }
        window.map_or(1.0, Window::scale_factor)
    }

    /// The scale of the monitor a point is on (the nearest one's when it is
    /// on none).
    pub fn scale_at(&self, window: Option<&Window>, point: (i32, i32)) -> f32 {
        #[cfg(windows)]
        if self.hwnd.is_some() {
            return crate::win::scale_at(point);
        }
        let _ = point;
        self.scale(window)
    }

    pub fn bounds(&self, window: Option<&Window>) -> Rect {
        #[cfg(windows)]
        if let Some(hwnd) = self.hwnd {
            return crate::win::bounds(hwnd);
        }
        let Some(window) = window else {
            return Rect {
                x: 0,
                y: 0,
                w: 0,
                h: 0,
            };
        };
        let (x, y) = self.placed.get();
        let size = window.size();
        Rect {
            x,
            y,
            w: size.width as i32,
            h: size.height as i32,
        }
    }

    pub fn set_bounds(&self, window: Option<&Window>, r: Rect) {
        #[cfg(windows)]
        if let Some(hwnd) = self.hwnd {
            crate::win::set_bounds(hwnd, r);
            return;
        }
        self.placed.set((r.x, r.y));
        if let Some(window) = window {
            window.set_size(slint::PhysicalSize::new(
                r.w.max(1) as u32,
                r.h.max(1) as u32,
            ));
            window.set_position(slint::PhysicalPosition::new(r.x, r.y));
        }
    }

    pub fn move_to(&self, window: Option<&Window>, x: i32, y: i32) {
        #[cfg(windows)]
        if let Some(hwnd) = self.hwnd {
            crate::win::move_to(hwnd, x, y);
            return;
        }
        self.placed.set((x, y));
        if let Some(window) = window {
            window.set_position(slint::PhysicalPosition::new(x, y));
        }
    }
}

/// A press on such a window, which becomes a drag once it moves far enough.
pub struct Press {
    /// Where the button went down, not where the cursor was when the press
    /// was handled.
    anchor: (i32, i32),
    origin: (i32, i32),
    dragging: bool,
    /// The moves handled during the press (for the log: winit drops a move
    /// whose spot inside the window is the one it saw last).
    pub moves: u32,
}

impl Press {
    /// A press just made on a window at `origin`.
    pub fn on(origin: Rect) -> Self {
        Self {
            anchor: pointer(),
            origin: (origin.x, origin.y),
            dragging: false,
            moves: 0,
        }
    }

    /// Where the window goes for the pointer at `pointer`, once the press is
    /// a drag: the press's origin moved as far as the pointer went. Becomes
    /// a drag when the pointer is past the threshold (React compares CSS,
    /// logical, pixels).
    pub fn follow(&mut self, pointer: (i32, i32), scale: f32) -> Option<(i32, i32)> {
        let (dx, dy) = (pointer.0 - self.anchor.0, pointer.1 - self.anchor.1);
        if !self.dragging {
            let (lx, ly) = (dx as f32 / scale, dy as f32 / scale);
            self.dragging = lx * lx + ly * ly >= DRAG_THRESHOLD_PX * DRAG_THRESHOLD_PX;
        }
        self.dragging
            .then_some((self.origin.0 + dx, self.origin.1 + dy))
    }
}

/// A logical length in physical pixels, rounded as the React pill does.
pub fn phys(logical: f32, scale: f32) -> i32 {
    (logical * scale).round() as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn physical_pixels_round_as_the_react_pill_does() {
        assert_eq!(phys(56.0, 1.0), 56);
        assert_eq!(phys(56.0, 1.25), 70);
        assert_eq!(phys(158.0, 1.5), 237);
    }
}
