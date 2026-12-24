//! The floating pill, on a canvas of its own: the shell's `PillWindow`
//! (`ui/pill.slint`) fed by the shell's own pill state (`crate::pill`'s
//! `PillModel`, which decides what it shows from the engine's events) and
//! waveform (`crate::wave`). On Windows `pill_window.rs` places it on the
//! screen, keeps it a tool window and lets it be dragged; here the page
//! places its canvas over the bottom of the window, and the demo shows or
//! hides that canvas as `pill_window.rs` shows or hides the window. What
//! follows mirrors `pill_window::Controller`'s `refresh`, `write`,
//! `run_bars`, `grow` and `on_click`, without the placement, the drag and
//! the Windows calls.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::Duration;

use scribe_core::events::CoreEvent;
use slint::{ComponentHandle, Model, ModelRc, Timer, TimerMode, VecModel};

use crate::pill::{
    COPIED_RESET, EffectKey, Layout, PillModel, PillSettings, PillView, READY_HIDE_DELAY,
    TEXT_MAX_HEIGHT, Tone, browser_text_height, hex_rgb,
};
use crate::ui::{PillLayout, PillTone, PillWindow};
use crate::wave::{BAR_COUNT, BAR_MIN_SCALE, Wave};

/// One frame of the waveform, as on Windows.
const FRAME: Duration = Duration::from_millis(16);

pub struct Pill {
    ui: PillWindow,
    model: RefCell<PillModel>,
    wave: RefCell<Wave>,
    bars: Rc<VecModel<f32>>,
    frames: Timer,
    ready_timer: Timer,
    confirm_timer: Timer,
    copied_timer: Timer,
    bars_running: Cell<bool>,
    last_key: RefCell<Option<EffectKey>>,
    shown: Cell<bool>,
    sized: Cell<Option<Layout>>,
    height: Cell<f32>,
}

impl Pill {
    pub fn new(settings: PillSettings) -> Result<Rc<Self>, slint::PlatformError> {
        let ui = PillWindow::new()?;
        let bars = Rc::new(VecModel::from(vec![BAR_MIN_SCALE; BAR_COUNT]));
        ui.set_bars(ModelRc::from(bars.clone()));
        let mut model = PillModel::new();
        model.set_settings(settings);
        let pill = Rc::new(Self {
            ui,
            model: RefCell::new(model),
            wave: RefCell::new(Wave::default()),
            bars,
            frames: Timer::default(),
            ready_timer: Timer::default(),
            confirm_timer: Timer::default(),
            copied_timer: Timer::default(),
            bars_running: Cell::new(false),
            last_key: RefCell::new(None),
            shown: Cell::new(false),
            sized: Cell::new(None),
            height: Cell::new(0.0),
        });
        let weak = Rc::downgrade(&pill);
        // A click on the pill stops a dictation that is recording, as on
        // Windows (there is no drag here: a press and release is a click).
        pill.ui.on_release(click(weak.clone()));
        pill.ui.on_activate(click(weak.clone()));
        let copy = weak.clone();
        pill.ui.on_copy(move || {
            if let Some(pill) = copy.upgrade() {
                pill.on_copy();
            }
        });
        pill.ui.on_text_resized(move || {
            let weak = weak.clone();
            Timer::single_shot(Duration::ZERO, move || {
                if let Some(pill) = weak.upgrade() {
                    pill.grow();
                }
            });
        });
        Ok(pill)
    }

    pub fn window(&self) -> &PillWindow {
        &self.ui
    }

    pub fn set_settings(self: &Rc<Self>, settings: PillSettings) {
        self.model.borrow_mut().set_settings(settings);
        self.refresh();
    }

    /// One engine event (`pill_window`'s `on_event`).
    pub fn on_event(self: &Rc<Self>, event: &CoreEvent) {
        if let CoreEvent::AudioLevel(level) = event {
            if self.bars_running.get() {
                self.wave.borrow_mut().push_rms(level.rms);
            }
            return;
        }
        let follow = self.model.borrow_mut().event(event);
        if follow.reset_bars {
            self.wave.borrow_mut().reset();
        }
        if follow.confirm_timer {
            let weak = Rc::downgrade(self);
            let delay = self.model.borrow().confirm_delay();
            self.confirm_timer
                .start(TimerMode::SingleShot, delay, move || {
                    if let Some(pill) = weak.upgrade() {
                        pill.model.borrow_mut().confirmation_expired();
                        pill.refresh();
                    }
                });
        }
        self.refresh();
    }

    /// The confirmation's Copy. A page cannot be trusted with the visitor's
    /// clipboard unasked, so the demo shows "Copied" without writing it.
    fn on_copy(self: &Rc<Self>) {
        self.model.borrow_mut().copied();
        self.refresh();
        let weak = Rc::downgrade(self);
        self.copied_timer
            .start(TimerMode::SingleShot, COPIED_RESET, move || {
                if let Some(pill) = weak.upgrade() {
                    pill.model.borrow_mut().copied_expired();
                    pill.refresh();
                }
            });
    }

    /// Back to nothing showing (the demo's reset).
    pub fn reset(self: &Rc<Self>) {
        self.confirm_timer.stop();
        self.copied_timer.stop();
        self.model.borrow_mut().confirmation_expired();
        self.refresh();
    }

    /// Brings the pill in line with its state.
    pub fn refresh(self: &Rc<Self>) {
        let key = self.model.borrow().effect_key();
        let effect_ran = self.last_key.borrow().as_ref() != Some(&key);
        if effect_ran {
            self.model.borrow_mut().effect_changed();
            *self.last_key.borrow_mut() = Some(key);
        }
        let view = self.model.borrow_mut().view();
        self.write(&view);
        self.run_bars(view.bars);
        if !view.visible {
            self.ready_timer.stop();
            self.sized.set(None);
            self.show(false);
            return;
        }
        if self.sized.get() != Some(view.layout) {
            self.sized.set(Some(view.layout));
            self.height.set(view.layout.size().1);
        }
        self.show(true);
        if effect_ran || !view.ready_timer {
            self.ready_timer.stop();
        }
        if effect_ran && view.ready_timer {
            let weak = Rc::downgrade(self);
            self.ready_timer
                .start(TimerMode::SingleShot, READY_HIDE_DELAY, move || {
                    if let Some(pill) = weak.upgrade() {
                        pill.model.borrow_mut().ready_expired();
                        pill.refresh();
                    }
                });
        }
        if view.layout == Layout::Text {
            // After this frame's layout, as `pill_window`'s `refresh` does
            // (and React, which waits for a frame).
            let weak = Rc::downgrade(self);
            Timer::single_shot(Duration::ZERO, move || {
                if let Some(pill) = weak.upgrade() {
                    pill.grow();
                }
            });
        }
    }

    /// The text layout's height for its text, between its least and its
    /// most; None when the pill shows no text box.
    fn desired(&self) -> Option<f32> {
        let view = self.model.borrow_mut().view();
        let has_text = view.confirming || view.recording;
        if self.sized.get() != Some(Layout::Text) || !self.shown.get() || !has_text {
            return None;
        }
        let chrome = if view.confirming {
            8.0 + 2.0 + 20.0 + (11.0 * 1.3 + 8.0) + 6.0
        } else {
            8.0 + 2.0 + 20.0 + 28.0 + 6.0
        };
        let slint_height = if view.confirming {
            self.ui.get_confirm_natural()
        } else {
            self.ui.get_live_natural()
        };
        let natural = browser_text_height(slint_height);
        Some((chrome + natural).clamp(Layout::Text.size().1, TEXT_MAX_HEIGHT))
    }

    /// The text layout grows with its text, up to its most.
    fn grow(&self) {
        if let Some(desired) = self.desired()
            && (desired - self.height.get()).abs() >= 2.0
        {
            self.height.set(desired);
            self.show(true);
        }
        // For the page and its tests: whether the pill's box holds its text
        // (`data-pill-fits`, "none" when it shows no text box).
        let fits = match self.desired() {
            None => "none",
            Some(desired) if (desired - self.height.get()).abs() < 2.0 => "true",
            Some(_) => "false",
        };
        crate::sample::page_state("pillFits", fits);
    }

    /// The pill's size, and whether its canvas shows.
    fn show(&self, on: bool) {
        self.shown.set(on);
        let layout = self.sized.get().unwrap_or(Layout::Bar);
        let width = layout.size().0;
        let height = self.height.get().max(layout.size().1);
        if on {
            self.ui
                .window()
                .set_size(slint::LogicalSize::new(width, height));
        }
        crate::sample::page_pill(on, width, height);
    }

    fn write(&self, view: &PillView) {
        let ui = &self.ui;
        ui.set_layout(match view.layout {
            Layout::Dot => PillLayout::Dot,
            Layout::Bar | Layout::Wide => PillLayout::Bar,
            Layout::Text => PillLayout::Text,
        });
        ui.set_tone(match view.tone {
            Tone::Idle => PillTone::Idle,
            Tone::Recording => PillTone::Recording,
            Tone::Pending => PillTone::Pending,
            Tone::Ready => PillTone::Ready,
            Tone::Error => PillTone::Error,
        });
        ui.set_confirming(view.confirming);
        ui.set_copied(view.copied);
        ui.set_recording(view.recording);
        ui.set_dot_mode(view.dot_mode);
        ui.set_with_text(view.with_text);
        ui.set_note_tone(view.note_tone);
        ui.set_voice_tone(view.voice_tone);
        ui.set_label(view.label.as_str().into());
        ui.set_live_text(view.live_text.as_str().into());
        ui.set_confirm_text(view.confirm_text.as_str().into());
        ui.set_confirm_label(view.confirm_label.as_str().into());
        ui.set_undelivered(view.undelivered);
        ui.set_hint(view.hint.as_str().into());
        ui.set_bar_color(color(&view.color_normal, (0xfb, 0xbf, 0x24)));
        ui.set_bar_note_color(color(&view.color_note, (0x38, 0xbd, 0xf8)));
        ui.set_bg(color(&view.color_background, (0x0f, 0x1e, 0x38)));
        ui.set_animate(view.visible);
    }

    /// The waveform runs while it shows: a fresh history each time.
    fn run_bars(self: &Rc<Self>, on: bool) {
        if on == self.bars_running.get() {
            return;
        }
        self.bars_running.set(on);
        if !on {
            self.frames.stop();
            return;
        }
        self.wave.borrow_mut().reset();
        let weak = Rc::downgrade(self);
        self.frames.start(TimerMode::Repeated, FRAME, move || {
            let Some(pill) = weak.upgrade() else { return };
            let scales = pill.wave.borrow_mut().tick();
            for (i, scale) in scales.iter().enumerate() {
                if pill
                    .bars
                    .row_data(i)
                    .is_none_or(|old| (old - scale).abs() > 0.0005)
                {
                    pill.bars.set_row_data(i, *scale);
                }
            }
        });
    }
}

fn click(weak: Weak<Pill>) -> impl Fn() + 'static {
    move || {
        let Some(pill) = weak.upgrade() else { return };
        if pill.model.borrow_mut().view().recording {
            crate::sample::with(crate::sample::Demo::stop);
        }
    }
}

fn color(hex: &str, default: (u8, u8, u8)) -> slint::Color {
    let (r, g, b) = hex_rgb(hex).unwrap_or(default);
    slint::Color::from_rgb_u8(r, g, b)
}
