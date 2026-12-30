//! The tray icon's picture: a plain microphone, white on a dark taskbar and
//! dark on a light one, as Windows' own icons beside it. (The app's own
//! icon, on its window, its exe and in the Start menu, stays the blue one.)
//!
//! It is drawn here at the exact size Windows asks for, not scaled from a
//! picture: every straight edge is put on a whole pixel, so the microphone
//! is as sharp at 16 pixels (a screen at 100 percent) as at 64 (400
//! percent). No toolkit and no Windows call, so its tests run everywhere.
#![forbid(unsafe_code)]

/// The smallest and the largest picture drawn: the small icon at 100
/// percent, and at 400 percent.
pub const SIZES: std::ops::RangeInclusive<u32> = 16..=64;

/// What the icon is drawn for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Look {
    /// The picture's width and height, in pixels.
    pub size: u32,
    /// Whether the taskbar is light, so the microphone is dark.
    pub light_taskbar: bool,
}

impl Look {
    /// A look within [`SIZES`]: a size outside them is brought to the
    /// nearest, which Windows then scales.
    pub fn new(size: u32, light_taskbar: bool) -> Self {
        Self {
            size: size.clamp(*SIZES.start(), *SIZES.end()),
            light_taskbar,
        }
    }

    /// The microphone's color.
    fn ink(self) -> [u8; 3] {
        if self.light_taskbar {
            [0x1b, 0x24, 0x30]
        } else {
            [0xff, 0xff, 0xff]
        }
    }
}

/// The picture, as rows of RGBA pixels with straight (not premultiplied)
/// alpha, `size` by `size`.
pub fn draw(look: Look) -> Vec<u8> {
    let microphone = Microphone::at(look.size);
    let [r, g, b] = look.ink();
    let mut rgba = Vec::with_capacity((look.size * look.size * 4) as usize);
    for y in 0..look.size {
        for x in 0..look.size {
            let cover = microphone.cover(x as f32 + 0.5, y as f32 + 0.5);
            rgba.extend([r, g, b, (cover * 255.0).round() as u8]);
        }
    }
    rgba
}

/// The microphone's measures in pixels: the approved drawing's, on a grid of
/// 20 units, with every straight edge moved to the nearest whole pixel.
struct Microphone {
    /// The line down its middle.
    middle: f32,
    /// How thick the stand's lines are.
    line: f32,
    /// The capsule: half its width, its top and its bottom.
    capsule: (f32, f32, f32),
    /// The cup around it: its middle line's radius, its center's height, and
    /// where its arms end.
    cup: (f32, f32, f32),
    /// The foot: half its width, and its top.
    foot: (f32, f32),
}

impl Microphone {
    fn at(size: u32) -> Self {
        let unit = size as f32 / 20.0;
        // Never one pixel: at 100 percent the cup would be a faint gray.
        let line = (1.7 * unit).round().max(2.0);
        // Everything is as wide as the stem is odd or even, so all of it
        // shares one middle line and both edges of each part are whole.
        let odd = line % 2.0;
        let width = |units: f32| ((units * unit - odd) / 2.0).round() * 2.0 + odd;
        let middle = ((size as f32 - odd) / 2.0).floor() + odd / 2.0;
        let top = unit.round();
        let bottom = size as f32 - (0.45 * unit).round();
        let foot_top = bottom - line;
        let cup_outer = width(14.5) / 2.0;
        let cup_bottom = foot_top - (1.2 * unit).round().max(1.0);
        Self {
            middle,
            line,
            capsule: (width(6.8) / 2.0, top, (11.8 * unit).round()),
            cup: (
                cup_outer - line / 2.0,
                cup_bottom - cup_outer,
                (9.0 * unit).round(),
            ),
            foot: (width(8.5) / 2.0, foot_top),
        }
    }

    /// How much of the pixel around this point the microphone covers, from
    /// 0 to 1.
    fn cover(&self, x: f32, y: f32) -> f32 {
        let x = x - self.middle;
        let half = self.line / 2.0;
        let (wide, top, bottom) = self.capsule;
        let capsule = bar(x, y, (-wide, top), (wide, bottom), wide);
        let (radius, center, arms) = self.cup;
        let cup = if y >= center {
            (x.hypot(y - center) - radius).abs() - half
        } else {
            // The arms go straight up from the half circle, to round ends.
            (x.abs() - radius).hypot((arms - y).max(0.0)) - half
        };
        let (reach, foot) = self.foot;
        let stem = bar(x, y, (-half, center + radius), (half, foot + half), 0.0);
        let foot = bar(x, y, (-reach, foot), (reach, foot + self.line), half);
        let away = capsule.min(cup).min(stem).min(foot);
        (0.5 - away).clamp(0.0, 1.0)
    }
}

/// How far a point is outside a rectangle with rounded corners (negative
/// inside it).
fn bar(x: f32, y: f32, (left, top): (f32, f32), (right, bottom): (f32, f32), round: f32) -> f32 {
    let dx = (x - (left + right) / 2.0).abs() - (right - left) / 2.0 + round;
    let dy = (y - (top + bottom) / 2.0).abs() - (bottom - top) / 2.0 + round;
    dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - round
}
