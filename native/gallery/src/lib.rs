//! The widget gallery: every control of the kit (`native/ui/kit`) in every
//! state and every theme, drawn by Slint's software renderer on a headless
//! platform with the bundled Inter, so a picture is the same on every
//! machine. `main.rs` writes them as PNG files; `tests/golden.rs` compares
//! them with the committed golden pictures.
//!
//! A cell is one control in one state, alone in a small window over a
//! backdrop. States that need input (hover, pressed, focused, a tooltip)
//! get it as real events: the pointer moves to or presses the control's
//! middle, Tab moves the keyboard focus to it, and the clock moves on until
//! every transition has ended.
//!
//! The crate denies unsafe code (Cargo.toml); only Slint's generated module
//! may use it.

use std::cell::{Cell as StdCell, RefCell};
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Key, Platform, PointerEventButton, WindowAdapter, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, PhysicalSize, PlatformError, Rgb8Pixel};

#[allow(clippy::all, unsafe_code, dead_code, unused_qualifications)]
mod ui {
    slint::include_modules!();
}

pub use ui::{CustomColors, KitProbe, ThemeName};

/// The themes of today's window, and the custom theme with the colors the
/// pictures use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    Midnight,
    Ocean,
    Slate,
    Emerald,
    Violet,
    Daylight,
    Custom,
}

impl Look {
    pub const ALL: [Look; 7] = [
        Look::Midnight,
        Look::Ocean,
        Look::Slate,
        Look::Emerald,
        Look::Violet,
        Look::Daylight,
        Look::Custom,
    ];

    /// The theme's key in the settings (`daylight` is Pewter).
    pub fn name(self) -> &'static str {
        match self {
            Look::Midnight => "midnight",
            Look::Ocean => "ocean",
            Look::Slate => "slate",
            Look::Emerald => "emerald",
            Look::Violet => "violet",
            Look::Daylight => "daylight",
            Look::Custom => "custom",
        }
    }

    pub fn from_name(name: &str) -> Option<Look> {
        Look::ALL.into_iter().find(|l| l.name() == name)
    }

    fn theme(self) -> ThemeName {
        match self {
            Look::Midnight => ThemeName::Midnight,
            Look::Ocean => ThemeName::Ocean,
            Look::Slate => ThemeName::Slate,
            Look::Emerald => ThemeName::Emerald,
            Look::Violet => ThemeName::Violet,
            Look::Daylight => ThemeName::Daylight,
            Look::Custom => ThemeName::Custom,
        }
    }
}

/// The custom theme's five colors in the pictures: a warm one, far from
/// every preset, so a token the custom theme fails to derive shows. The
/// web capture gives today's window the same (`web/capture.mjs`).
pub const CUSTOM: [(&str, &str); 5] = [
    ("background", "#1a1410"),
    ("surface", "#2a2018"),
    ("accent", "#f59e0b"),
    ("text", "#fef3c7"),
    ("textMuted", "#d6b98c"),
];

fn hex(text: &str) -> slint::Color {
    let v = u32::from_str_radix(text.trim_start_matches('#'), 16).unwrap_or(0);
    slint::Color::from_rgb_u8((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

fn custom_colors() -> CustomColors {
    let get = |key: &str| {
        hex(CUSTOM
            .iter()
            .find(|(k, _)| *k == key)
            .map_or("#000000", |(_, v)| v))
    };
    CustomColors {
        background: get("background"),
        surface: get("surface"),
        accent: get("accent"),
        text: get("text"),
        text_muted: get("textMuted"),
    }
}

/// One control of the kit and the states the gallery draws it in. A state
/// named `hover`, `pressed`, `focused` or `tooltip` is reached by input
/// (above); every other one is a property of the cell (`ui/gallery.slint`).
pub struct Specimen {
    pub control: &'static str,
    pub states: &'static [&'static str],
}

const BUTTON: &[&str] = &["rest", "hover", "pressed", "focused", "disabled"];

/// Every control, in the order of the comparison page.
pub const SPECIMENS: &[Specimen] = &[
    Specimen {
        control: "button-primary",
        states: BUTTON,
    },
    Specimen {
        control: "button-secondary",
        states: BUTTON,
    },
    Specimen {
        control: "button-ghost",
        states: BUTTON,
    },
    Specimen {
        control: "button-danger",
        states: BUTTON,
    },
    Specimen {
        control: "button-stop",
        states: &["rest", "hover", "focused", "disabled"],
    },
    Specimen {
        control: "button-dense",
        states: BUTTON,
    },
    Specimen {
        control: "icon-button",
        states: &["rest", "hover", "focused", "disabled"],
    },
    Specimen {
        control: "icon-button-danger",
        states: &["rest", "hover"],
    },
    Specimen {
        control: "link",
        states: &["rest", "focused"],
    },
    Specimen {
        control: "toggle",
        states: &["off", "on", "focused", "disabled-off", "disabled-on"],
    },
    Specimen {
        control: "text-field",
        states: &["rest", "placeholder", "focused", "disabled"],
    },
    Specimen {
        control: "editor",
        states: &["rest", "focused", "disabled"],
    },
    Specimen {
        control: "drop-down",
        states: &["rest", "hover", "focused", "disabled", "open"],
    },
    Specimen {
        control: "checkbox",
        states: &["rest", "checked", "hover", "focused", "disabled"],
    },
    Specimen {
        control: "radio",
        states: &["rest", "checked", "focused", "disabled"],
    },
    Specimen {
        control: "segmented-dense",
        states: &["rest", "focused", "disabled"],
    },
    Specimen {
        control: "segmented",
        states: &["rest", "focused", "disabled"],
    },
    Specimen {
        control: "slider",
        states: &["rest", "hover", "focused", "disabled"],
    },
    Specimen {
        control: "setting-row",
        states: &["rest"],
    },
    Specimen {
        control: "flow-text",
        states: &["wrapped", "strong"],
    },
    Specimen {
        control: "card",
        states: &["rest"],
    },
    Specimen {
        control: "setting-block",
        states: &["rest", "blocked"],
    },
    Specimen {
        control: "section-heading",
        states: &["rest"],
    },
    Specimen {
        control: "sidebar-item",
        states: &["rest", "hover", "active", "focused"],
    },
    Specimen {
        control: "sidebar-group",
        states: &["rest"],
    },
    Specimen {
        control: "tabs",
        states: &["rest", "hover", "focused"],
    },
    Specimen {
        control: "dialog",
        states: &["rest"],
    },
    Specimen {
        control: "scrollbar",
        states: &["rest", "hover"],
    },
    Specimen {
        control: "search-field",
        states: &["rest", "focused"],
    },
    Specimen {
        control: "settings-search",
        states: &["rest", "focused"],
    },
    Specimen {
        control: "color-field",
        states: &["rest", "focused", "disabled", "error", "open"],
    },
    Specimen {
        control: "date-filter",
        states: &["rest", "filled", "focused", "disabled", "open"],
    },
    Specimen {
        control: "progress",
        states: &["meter", "download"],
    },
    Specimen {
        control: "badge",
        states: &[
            "ready",
            "idle",
            "recording",
            "selected",
            "preserve",
            "pending",
            "error",
        ],
    },
    Specimen {
        control: "status-dot",
        states: &["neutral", "success", "warning"],
    },
    Specimen {
        control: "kbd",
        states: &["rest"],
    },
    Specimen {
        control: "kbd-failed",
        states: &["rest"],
    },
    Specimen {
        control: "inline-error",
        states: &["rest"],
    },
    Specimen {
        control: "disclosure",
        states: &["closed", "open", "focused"],
    },
    Specimen {
        control: "theme-card",
        states: &["rest", "hover", "focused"],
    },
    Specimen {
        control: "theme-card-active",
        states: &["rest"],
    },
];

pub fn specimen(control: &str) -> Option<&'static Specimen> {
    SPECIMENS.iter().find(|s| s.control == control)
}

/// A picture, RGB, row after row.
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub rgb: Vec<u8>,
}

impl Picture {
    pub fn write_png(&self, path: &Path) -> Result<(), String> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        }
        let file = std::fs::File::create(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), self.width, self.height);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
        writer
            .write_image_data(&self.rgb)
            .map_err(|e| e.to_string())
    }

    pub fn read_png(path: &Path) -> Result<Picture, String> {
        let file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut decoder = png::Decoder::new(std::io::BufReader::new(file));
        decoder.set_transformations(png::Transformations::normalize_to_color8());
        let mut reader = decoder.read_info().map_err(|e| e.to_string())?;
        let mut buffer = vec![0; reader.output_buffer_size().ok_or("too large")?];
        let info = reader.next_frame(&mut buffer).map_err(|e| e.to_string())?;
        if info.color_type != png::ColorType::Rgb {
            return Err(format!(
                "{} is {:?}, not RGB",
                path.display(),
                info.color_type
            ));
        }
        buffer.truncate(info.buffer_size());
        Ok(Picture {
            width: info.width,
            height: info.height,
            rgb: buffer,
        })
    }

    /// Pictures side by side, top-aligned, `gap` apart, over `fill`.
    pub fn row(pictures: &[Picture], gap: u32, fill: [u8; 3]) -> Picture {
        let width = pictures.iter().map(|p| p.width).sum::<u32>()
            + gap * pictures.len().saturating_sub(1) as u32;
        let height = pictures.iter().map(|p| p.height).max().unwrap_or(0);
        let mut rgb = fill.repeat((width * height) as usize);
        let mut left = 0;
        for p in pictures {
            for y in 0..p.height {
                let from = (y * p.width * 3) as usize;
                let to = ((y * width + left) * 3) as usize;
                rgb[to..to + (p.width * 3) as usize]
                    .copy_from_slice(&p.rgb[from..from + (p.width * 3) as usize]);
            }
            left += p.width + gap;
        }
        Picture { width, height, rgb }
    }
}

/// The software renderer with no window system, one window per component,
/// and a clock that moves only when the gallery says, so transitions and
/// timers end at the same point on every machine. Slint's platform is per
/// thread.
struct Headless {
    windows: Rc<RefCell<Vec<Rc<MinimalSoftwareWindow>>>>,
    clock: Rc<StdCell<Duration>>,
}

impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, PlatformError> {
        let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
        self.windows.borrow_mut().push(window.clone());
        Ok(window)
    }

    fn duration_since_start(&self) -> Duration {
        self.clock.get()
    }
}

type Windows = Rc<RefCell<Vec<Rc<MinimalSoftwareWindow>>>>;

thread_local! {
    static WINDOWS: RefCell<Option<Windows>> = const { RefCell::new(None) };
    static CLOCK: Rc<StdCell<Duration>> = Rc::default();
}

fn headless() -> Result<Windows, String> {
    WINDOWS.with(|cell| {
        if let Some(windows) = cell.borrow().as_ref() {
            return Ok(windows.clone());
        }
        let windows: Windows = Rc::new(RefCell::new(Vec::new()));
        slint::platform::set_platform(Box::new(Headless {
            windows: windows.clone(),
            clock: CLOCK.with(Rc::clone),
        }))
        .map_err(|e| format!("the headless platform could not be set: {e}"))?;
        *cell.borrow_mut() = Some(windows.clone());
        Ok(windows)
    })
}

/// Moves the clock on and runs what is due.
fn advance(by: Duration) {
    CLOCK.with(|c| c.set(c.get() + by));
    slint::platform::update_timers_and_animations();
}

fn render(window: &MinimalSoftwareWindow, width: u32, height: u32) -> Vec<u8> {
    let mut pixels = vec![Rgb8Pixel::new(0, 0, 0); (width * height) as usize];
    window.request_redraw();
    window.draw_if_needed(|renderer| {
        renderer.render(&mut pixels, width as usize);
    });
    pixels.iter().flat_map(|p| [p.r, p.g, p.b]).collect()
}

/// A font family and where its ascent and descent are, as fractions of the
/// font size (the kit's `Theme.ascent` and `Theme.descent`).
#[derive(Clone, Debug, PartialEq)]
pub struct Font {
    pub family: String,
    pub ascent: f32,
    pub descent: f32,
    /// The family has fixed weights only (`Theme.static-weights`). Read for
    /// the interface font.
    pub static_weights: bool,
}

/// The fonts the cells are drawn in: the interface font and the key caps'.
#[derive(Clone, Debug, PartialEq)]
pub struct Fonts {
    pub ui: Font,
    pub mono: Font,
}

impl Default for Fonts {
    /// The bundled fonts of the golden pictures, the same on every machine.
    fn default() -> Self {
        Fonts {
            // Inter's ascent and descent (`hhea`): 1984 and 494 of 2048.
            ui: Font {
                family: "Inter".into(),
                ascent: 1984.0 / 2048.0,
                descent: 494.0 / 2048.0,
                static_weights: false,
            },
            // DejaVu Sans Mono's (`hhea`): 1901 and 483 of 2048.
            mono: Font {
                family: "DejaVu Sans Mono".into(),
                ascent: 1901.0 / 2048.0,
                descent: 483.0 / 2048.0,
                static_weights: false,
            },
        }
    }
}

thread_local! {
    static FONTS: RefCell<Fonts> = RefCell::new(Fonts::default());
}

/// Draws every later cell on this thread in `fonts` instead of the bundled
/// ones: the Windows comparison draws the kit in the fonts Windows has
/// (Segoe UI Variable and Consolas), with the ascent and descent today's
/// window measures for them.
pub fn use_fonts(fonts: Fonts) {
    FONTS.with(|f| *f.borrow_mut() = fonts);
}

/// What Slint draws for a font family on this machine.
pub struct FontProbe {
    /// The width of the probe text at 40 px, in pixels, at weights 400, 700
    /// and 800 (the kit's range). Equal widths mean the weight is not drawn.
    pub widths: [f32; 3],
    /// Whether the family is drawn differently from a family that does not
    /// exist, which is drawn in Slint's fallback font. False means Slint did
    /// not find the family, or found it and it is the fallback font itself.
    pub differs_from_fallback: bool,
}

fn probe_picture(family: &str, weight: i32) -> Result<(Vec<u8>, f32), String> {
    let windows = headless()?;
    let ui = ui::FontProbe::new().map_err(|e| e.to_string())?;
    let window = windows
        .borrow_mut()
        .pop()
        .ok_or("the probe has no window")?;
    ui.set_family(family.into());
    ui.set_weight(weight);
    window.dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: 1.0 });
    window.set_size(PhysicalSize::new(640, 64));
    ui.show().map_err(|e| e.to_string())?;
    let rgb = render(&window, 640, 64);
    let width = ui.get_text_width();
    ui.hide().map_err(|e| e.to_string())?;
    Ok((rgb, width))
}

/// Asks Slint for `family` and says what came back (see [`FontProbe`]).
pub fn probe_font(family: &str) -> Result<FontProbe, String> {
    let (fallback, _) = probe_picture("No Such Font Family 5d1c", 400)?;
    let (regular, w400) = probe_picture(family, 400)?;
    let (_, w700) = probe_picture(family, 700)?;
    let (_, w800) = probe_picture(family, 800)?;
    Ok(FontProbe {
        widths: [w400, w700, w800],
        differs_from_fallback: regular != fallback,
    })
}

/// Draws one cell: `control` in `state`, in `look`, at a display `scale`,
/// over `backdrop` (the theme's card base when `None`).
pub fn render_cell(
    control: &str,
    state: &str,
    look: Look,
    scale: f32,
    backdrop: Option<[u8; 3]>,
) -> Result<Picture, String> {
    let windows = headless()?;
    let ui = ui::Cell::new().map_err(|e| e.to_string())?;
    let window = windows.borrow_mut().pop().ok_or("the cell has no window")?;
    let theme = ui.global::<ui::Theme>();
    theme.set_name(look.theme());
    theme.set_custom(custom_colors());
    let fonts = FONTS.with(|f| f.borrow().clone());
    theme.set_font_family(fonts.ui.family.as_str().into());
    theme.set_ascent(fonts.ui.ascent);
    theme.set_descent(fonts.ui.descent);
    theme.set_static_weights(fonts.ui.static_weights);
    theme.set_mono_family(fonts.mono.family.as_str().into());
    theme.set_mono_ascent(fonts.mono.ascent);
    theme.set_mono_descent(fonts.mono.descent);
    ui.set_control(control.into());
    ui.set_state(state.into());
    // What the cell is drawn over is what a disabled control fades toward.
    let under = match backdrop {
        Some([r, g, b]) => {
            let color = slint::Color::from_rgb_u8(r, g, b);
            ui.set_backdrop(color);
            ui.set_backdrop_set(true);
            color
        }
        None => theme.get_p().bg_elevated,
    };
    theme.set_under(under);
    // Borders are whole device pixels, as Chromium draws them.
    theme.set_device_scale(scale);
    window.dispatch_event(WindowEvent::ScaleFactorChanged {
        scale_factor: scale,
    });
    window.set_size(PhysicalSize::new(16, 16));
    ui.show().map_err(|e| e.to_string())?;
    render(&window, 16, 16);
    let width = (ui.get_content_width() * scale).ceil() as u32;
    let height = (ui.get_content_height() * scale).ceil() as u32;
    window.set_size(PhysicalSize::new(width, height));
    render(&window, width, height);
    ui.set_opened(true);
    advance(Duration::from_millis(16));
    let poke = LogicalPosition::new(ui.get_poke_x(), ui.get_poke_y());
    match state {
        "hover" | "danger-hover" | "tooltip" | "checked-hover" | "on-hover" => {
            window.dispatch_event(WindowEvent::PointerMoved { position: poke });
        }
        "pressed" => {
            window.dispatch_event(WindowEvent::PointerMoved { position: poke });
            window.dispatch_event(WindowEvent::PointerPressed {
                position: poke,
                button: PointerEventButton::Left,
            });
        }
        s if s.starts_with("focused") => {
            window.dispatch_event(WindowEvent::KeyPressed {
                text: Key::Tab.into(),
            });
            window.dispatch_event(WindowEvent::KeyReleased {
                text: Key::Tab.into(),
            });
        }
        _ => {}
    }
    advance(Duration::from_secs(2));
    let rgb = render(&window, width, height);
    ui.hide().map_err(|e| e.to_string())?;
    Ok(Picture { width, height, rgb })
}

/// The kit's behavior tests' window (`KitProbe` in `ui/gallery.slint`),
/// showing in Midnight in the bundled fonts on the headless platform, and
/// the window to send it keys.
pub fn kit_probe() -> Result<(KitProbe, Rc<MinimalSoftwareWindow>), String> {
    let windows = headless()?;
    let ui = KitProbe::new().map_err(|e| e.to_string())?;
    let window = windows
        .borrow_mut()
        .pop()
        .ok_or("the probe has no window")?;
    let theme = ui.global::<ui::Theme>();
    theme.set_name(ThemeName::Midnight);
    let fonts = Fonts::default();
    theme.set_font_family(fonts.ui.family.as_str().into());
    theme.set_ascent(fonts.ui.ascent);
    theme.set_descent(fonts.ui.descent);
    theme.set_mono_family(fonts.mono.family.as_str().into());
    theme.set_mono_ascent(fonts.mono.ascent);
    theme.set_mono_descent(fonts.mono.descent);
    theme.set_device_scale(1.0);
    window.dispatch_event(WindowEvent::ScaleFactorChanged { scale_factor: 1.0 });
    window.set_size(PhysicalSize::new(640, 400));
    ui.show().map_err(|e| e.to_string())?;
    render(&window, 640, 400);
    Ok((ui, window))
}

/// Runs what is due on the probe's thread (timers, `changed` handlers) and
/// draws the probe's window, as the event loop would after a change.
pub fn settle(window: &MinimalSoftwareWindow) {
    advance(Duration::from_millis(16));
    render(window, 640, 400);
}

/// The opaque tokens of a theme as `#rrggbb`, by their CSS names; for the
/// custom theme, derived from `custom` (background, surface, accent, text,
/// muted text) by the kit's `Presets.custom`.
pub fn palette_hex(
    look: Look,
    custom: Option<[&str; 5]>,
) -> Result<Vec<(&'static str, String)>, String> {
    headless()?;
    let ui = ui::Cell::new().map_err(|e| e.to_string())?;
    let theme = ui.global::<ui::Theme>();
    theme.set_name(look.theme());
    if let Some([background, surface, accent, text, muted]) = custom {
        theme.set_custom(CustomColors {
            background: hex(background),
            surface: hex(surface),
            accent: hex(accent),
            text: hex(text),
            text_muted: hex(muted),
        });
    }
    let p = theme.get_p();
    let h = |c: slint::Color| format!("#{:02x}{:02x}{:02x}", c.red(), c.green(), c.blue());
    Ok(vec![
        ("bg", h(p.bg)),
        ("bg-elevated", h(p.bg_elevated)),
        ("surface-solid", h(p.surface_solid)),
        ("surface-strong", h(p.surface_strong)),
        ("surface-sunken", h(p.surface_sunken)),
        ("surface-raised", h(p.surface_raised)),
        ("surface-kbd", h(p.surface_kbd)),
        ("accent", h(p.accent)),
        ("accent-strong", h(p.accent_strong)),
        ("accent-bright", h(p.accent_bright)),
        ("accent-on", h(p.accent_on)),
        ("text", h(p.text)),
        ("text-secondary", h(p.text_secondary)),
        ("text-muted", h(p.text_muted)),
        ("text-faint", h(p.text_faint)),
    ])
}

/// Every state of a control side by side, 8 px apart (at `scale`).
pub fn render_sheet(control: &str, look: Look, scale: f32) -> Result<Picture, String> {
    let spec = specimen(control).ok_or_else(|| format!("no control named {control}"))?;
    let cells = spec
        .states
        .iter()
        .map(|state| render_cell(control, state, look, scale, None))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Picture::row(&cells, (8.0 * scale) as u32, [128, 128, 128]))
}
