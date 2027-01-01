//! The tray icon's picture: a plain microphone, white on a dark taskbar and
//! dark on a light one, as Windows' own icons beside it. (The app's own
//! icon, on its window, its exe and in the Start menu, stays the blue one.)
//!
//! It is drawn here at the exact size Windows asks for, not scaled from a
//! picture: every straight edge is put on a whole pixel, so the microphone
//! is as sharp at 16 pixels (a screen at 100 percent) as at 64 (400
//! percent). No toolkit and no Windows call, so its tests run everywhere.
//!
//! Once all-day listening is set up, a small mark at the bottom right says
//! what it is doing. Its shape says as much as its color, and the microphone
//! makes room for it.
#![forbid(unsafe_code)]

use scribe_core::ambient::shown::Mark;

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
    pub mark: Mark,
}

impl Look {
    /// A look within [`SIZES`]: a size outside them is brought to the
    /// nearest, which Windows then scales.
    pub fn new(size: u32, light_taskbar: bool, mark: Mark) -> Self {
        Self {
            size: size.clamp(*SIZES.start(), *SIZES.end()),
            light_taskbar,
            mark,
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

    fn mark_ink(self) -> [u8; 3] {
        match (self.mark, self.light_taskbar) {
            (Mark::None, _) => self.ink(),
            (Mark::Listening, false) => [0x22, 0xd3, 0xee],
            (Mark::Listening, true) => [0x08, 0x91, 0xb2],
            (Mark::Paused, false) => [0xcb, 0xd5, 0xe1],
            (Mark::Paused, true) => [0x33, 0x41, 0x55],
            (Mark::Away, false) => [0x94, 0xa3, 0xb8],
            (Mark::Away, true) => [0x47, 0x55, 0x69],
            (Mark::Answer | Mark::Problem, false) => [0xfc, 0xd3, 0x4d],
            (Mark::Answer | Mark::Problem, true) => [0xb4, 0x53, 0x09],
            (Mark::Recording, false) => [0xef, 0x44, 0x44],
            (Mark::Recording, true) => [0xdc, 0x26, 0x26],
        }
    }
}

/// The picture, as rows of RGBA pixels with straight (not premultiplied)
/// alpha, `size` by `size`.
pub fn draw(look: Look) -> Vec<u8> {
    let microphone = Microphone::at(look.size);
    let badge = Badge::at(look);
    let (ink, mark_ink) = (look.ink(), look.mark_ink());
    let mut rgba = Vec::with_capacity((look.size * look.size * 4) as usize);
    for y in 0..look.size {
        for x in 0..look.size {
            let (x, y) = (x as f32 + 0.5, y as f32 + 0.5);
            // The two never share a pixel: the gap between them is wider.
            let (mark, room) = badge.cover(x, y);
            let microphone = if badge.is_beside(&microphone, x) {
                0.0
            } else {
                microphone.cover(x, y) * (1.0 - room)
            };
            let ([r, g, b], cover) = if mark > 0.0 {
                (mark_ink, mark)
            } else {
                (ink, microphone)
            };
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

/// The mark at the bottom right, in whole pixels like the microphone.
struct Badge {
    mark: Mark,
    unit: f32,
    /// The picture's right and bottom edge, which every mark touches.
    edge: f32,
    /// How far the microphone stays away.
    gap: f32,
}

impl Badge {
    fn at(look: Look) -> Self {
        let unit = look.size as f32 / 20.0;
        Self {
            mark: look.mark,
            unit,
            edge: look.size as f32,
            gap: (1.4 * unit).round().max(1.0),
        }
    }

    /// Whether this column is right of the capsule, where a mark leaves only
    /// the tip of the cup's arm: a crumb that says nothing.
    fn is_beside(&self, microphone: &Microphone, x: f32) -> bool {
        let far = microphone.capsule.0 + microphone.line / 2.0;
        !matches!(self.mark, Mark::None | Mark::Problem) && x > microphone.middle + far
    }

    /// How much of the pixel around this point the mark covers, and how much
    /// of it is kept free of the microphone.
    fn cover(&self, x: f32, y: f32) -> (f32, f32) {
        let whole = |units: f32, least: f32| (units * self.unit).round().max(least);
        let (right, bottom) = (self.edge, self.edge);
        // The mark's own shape, and the plain one around it that the
        // microphone keeps away from.
        let (shape, around) = match self.mark {
            Mark::None => return (0.0, 0.0),
            Mark::Listening | Mark::Away | Mark::Recording => {
                // A recorded call's is the larger dot, for whoever can't tell
                // red from blue.
                let radius = match self.mark {
                    Mark::Recording => whole(12.0, 10.0),
                    _ => whole(10.0, 8.0),
                } / 2.0;
                let disc = (x - (right - radius)).hypot(y - (bottom - radius)) - radius;
                let hole = disc + whole(2.2, 2.0);
                match self.mark {
                    Mark::Away => (disc.max(-hole), disc),
                    _ => (disc, disc),
                }
            }
            Mark::Paused => {
                let (thick, apart) = (whole(3.2, 3.0), whole(2.0, 2.0));
                let top = bottom - whole(10.0, 8.0);
                let first = right - 2.0 * thick - apart;
                let one = |left: f32| bar(x, y, (left, top), (left + thick, bottom), 0.0);
                (
                    one(first).min(one(first + thick + apart)),
                    bar(x, y, (first, top), (right, bottom), 0.0),
                )
            }
            Mark::Problem => {
                let thick = whole(3.0, 3.0);
                let (left, top) = (right - thick - whole(1.0, 1.0), bottom - whole(12.0, 10.0));
                let right = left + thick;
                let point = bottom - thick;
                let line = bar(x, y, (left, top), (right, point - whole(1.5, 1.0)), 0.0);
                let point = bar(x, y, (left, point), (right, bottom), 0.0);
                (
                    line.min(point),
                    bar(x, y, (left, top), (right, bottom), 0.0),
                )
            }
            Mark::Answer => {
                let thick = whole(2.4, 2.0);
                let width = 2.0 * whole(2.6, 2.0) + thick;
                let (left, top) = (right - width, bottom - whole(12.4, 10.0));
                let half = thick / 2.0;
                let (radius, middle) = ((width - thick) / 2.0, left + width / 2.0);
                let center = top + width / 2.0;
                // Three quarters of a ring, from the left over the top to the
                // bottom, then straight down.
                let ring = if x < middle && y > center {
                    let from = (x - (middle - radius)).hypot(y - center);
                    from.min((x - middle).hypot(y - (center + radius)))
                } else {
                    ((x - middle).hypot(y - center) - radius).abs()
                } - half;
                let point = bottom - thick;
                let stem = bar(
                    x,
                    y,
                    (middle - half, center + radius),
                    (middle + half, point - whole(1.4, 1.0)),
                    0.0,
                );
                let point = bar(x, y, (middle - half, point), (middle + half, bottom), 0.0);
                (
                    ring.min(stem).min(point),
                    bar(x, y, (left, top), (right, bottom), width / 2.0),
                )
            }
        };
        let cover = |away: f32| (0.5 - away).clamp(0.0, 1.0);
        (cover(shape), cover(around - self.gap))
    }
}

/// How far a point is outside a rectangle with rounded corners (negative
/// inside it).
fn bar(x: f32, y: f32, (left, top): (f32, f32), (right, bottom): (f32, f32), round: f32) -> f32 {
    let dx = (x - (left + right) / 2.0).abs() - (right - left) / 2.0 + round;
    let dy = (y - (top + bottom) / 2.0).abs() - (bottom - top) / 2.0 + round;
    dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - round
}
