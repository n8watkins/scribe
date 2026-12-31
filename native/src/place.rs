//! Where the pill goes, copied from `app/src/PillApp.tsx` as the Slint trial
//! copied it (`spikes/slint-trial/src/place.rs`): a saved position when it is
//! on some monitor, otherwise centered near the bottom of the fallback
//! monitor. All numbers are physical pixels, as in the React code.
//!
//! Asked again at every show and when the monitors change, which the React
//! code never did: its pill stayed off screen with its monitor gone.
#![forbid(unsafe_code)]

pub const BOTTOM_MARGIN_PX: i32 = 90;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

/// `positionOnScreen`: true when the point is inside a monitor (or none are known).
pub fn on_screen(monitors: &[Rect], x: i32, y: i32) -> bool {
    monitors.is_empty()
        || monitors
            .iter()
            .any(|m| x >= m.x && y >= m.y && x < m.x + m.w && y < m.y + m.h)
}

/// Where a pill of `size` shows at the user's own place for its top left
/// corner: right there when its middle is on a monitor, moved just inside the
/// monitor when only an edge would show, nowhere when nothing would.
pub fn own_place(monitors: &[Rect], own: (i32, i32), size: (i32, i32)) -> Option<(i32, i32)> {
    let (x, y) = own;
    if on_screen(monitors, x + size.0 / 2, y + size.1 / 2) {
        return Some((x, y));
    }
    let edge = monitors
        .iter()
        .find(|m| x < m.x + m.w && m.x < x + size.0 && y < m.y + m.h && m.y < y + size.1)?;
    Some((
        x.min(edge.x + edge.w - size.0).max(edge.x),
        y.min(edge.y + edge.h - size.1).max(edge.y),
    ))
}

/// Where a pill of `size` goes: the user's own place ([`own_place`]), else
/// centered horizontally on `fallback`, `BOTTOM_MARGIN_PX` above its bottom
/// edge.
pub fn position(
    monitors: &[Rect],
    own: Option<(i32, i32)>,
    fallback: Rect,
    size: (i32, i32),
) -> (i32, i32) {
    own.and_then(|own| own_place(monitors, own, size))
        .unwrap_or((
            fallback.x + (fallback.w - size.0) / 2,
            fallback.y + fallback.h - size.1 - BOTTOM_MARGIN_PX,
        ))
}

/// Where the mark of all-day listening goes until the user moves it: `gap`
/// left of a pill of `pill` in its own first place, halfway up it.
pub fn beside_pill(monitor: Rect, pill: (i32, i32), gap: i32, size: (i32, i32)) -> (i32, i32) {
    let (x, y) = position(&[], None, monitor, pill);
    ((x - gap - size.0).max(monitor.x), y + (pill.1 - size.1) / 2)
}

/// A window `width` wide that keeps the right edge of `small`: it grows to
/// the left, and stops at the edge of the monitor `small` is on.
pub fn grown_left(monitors: &[Rect], small: Rect, width: i32) -> Rect {
    let x = small.x + small.w - width;
    let (middle, y) = (small.x + small.w / 2, small.y + small.h / 2);
    let monitor = monitors.iter().find(|m| on_screen(&[**m], middle, y));
    Rect {
        x: monitor.map_or(x, |m| x.max(m.x)),
        w: width,
        ..small
    }
}

/// Where the card with listening's question goes, of `size`: `gap` over the
/// mark at `mark`, their middles in line, and under it where there is no room
/// over it. All of it is on the mark's monitor, `gap` from the edges, and as
/// far from the pill, while that is on the screen.
pub fn over_mark(
    monitors: &[Rect],
    mark: Rect,
    pill: Option<Rect>,
    gap: i32,
    size: (i32, i32),
) -> Rect {
    let (w, h) = size;
    let middle = (mark.x + mark.w / 2, mark.y + mark.h / 2);
    let monitor = monitors
        .iter()
        .find(|m| on_screen(&[**m], middle.0, middle.1))
        .or(monitors.first());
    // On a monitor too small for it, its left and its top are there.
    let inside = |at: i32, start: i32, long: i32, size: i32| {
        at.min(start + long - gap - size).max(start + gap)
    };
    let x = middle.0 - w / 2;
    let x = monitor.map_or(x, |m| inside(x, m.x, m.w, w));
    let over = |other: Rect| other.y - gap - h;
    let under = |other: Rect| other.y + other.h + gap;
    let clear = |y: i32, other: Rect| {
        x + w + gap <= other.x
            || other.x + other.w + gap <= x
            || y + h + gap <= other.y
            || other.y + other.h + gap <= y
    };
    let y = [
        Some(over(mark)),
        pill.map(over),
        Some(under(mark)),
        pill.map(under),
    ]
    .into_iter()
    .flatten()
    .filter(|y| monitor.is_none_or(|m| inside(*y, m.y, m.h, h) == *y))
    .find(|y| clear(*y, mark) && pill.is_none_or(|pill| clear(*y, pill)))
    .unwrap_or_else(|| {
        let y = over(mark);
        monitor.map_or(y, |m| inside(y, m.y, m.h, h))
    });
    Rect { x, y, w, h }
}

/// Keeps the bottom edge where it was when the height changes (grows upward).
pub fn anchored_y(y: i32, old_h: i32, new_h: i32) -> i32 {
    y + (old_h - new_h)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PRIMARY: Rect = Rect {
        x: 0,
        y: 0,
        w: 2560,
        h: 1440,
    };
    const SECOND: Rect = Rect {
        x: 2560,
        y: -200,
        w: 1920,
        h: 1080,
    };

    #[test]
    fn saved_position_on_the_second_monitor_is_kept() {
        let p = position(&[PRIMARY, SECOND], Some((3000, 500)), PRIMARY, (237, 84));
        assert_eq!(p, (3000, 500));
    }

    #[test]
    fn windows_minimize_sentinel_falls_back_to_the_bottom_center() {
        let p = position(
            &[PRIMARY, SECOND],
            Some((-32000, -32000)),
            PRIMARY,
            (237, 84),
        );
        assert_eq!(p, ((2560 - 237) / 2, 1440 - 84 - 90));
    }

    #[test]
    fn unplugged_monitor_falls_back() {
        let p = position(&[PRIMARY], Some((3000, 500)), PRIMARY, (100, 50));
        assert_eq!(p, (1230, 1300));
    }

    #[test]
    fn a_pill_partly_off_the_screen_stays_until_its_middle_is_off_too() {
        let place = |own| position(&[PRIMARY], Some(own), PRIMARY, (200, 80));
        assert_eq!(place((2450, 700)), (2450, 700));
        assert_eq!(place((2500, 700)), (2360, 700));
        assert_eq!(place((100, 1410)), (100, 1360));
        // Grown upward past the top: its bottom edge is still on.
        assert_eq!(place((100, -60)), (100, 0));
        // Dragged past the left edge, and past the corner.
        assert_eq!(place((-90, 700)), (-90, 700));
        assert_eq!(place((-150, 700)), (0, 700));
        assert_eq!(place((-150, -60)), (0, 0));
        // Nothing of it shows.
        assert_eq!(place((-200, 700)), (1180, 1270));
    }

    #[test]
    fn the_mark_starts_beside_the_pill() {
        // The pill is at 1201,1294; the mark 8 px left of it, halfway up.
        let at = beside_pill(PRIMARY, (158, 56), 8, (32, 32));
        assert_eq!(at, (1201 - 8 - 32, 1294 + 12));
        let narrow = Rect { w: 200, ..PRIMARY };
        assert_eq!(beside_pill(narrow, (320, 80), 8, (32, 32)).0, 0);
    }

    #[test]
    fn words_grow_to_the_left_and_never_past_the_monitor() {
        let small = |x| Rect {
            x,
            y: 700,
            w: 32,
            h: 32,
        };
        let wide = |x| grown_left(&[PRIMARY, SECOND], small(x), 130);
        assert_eq!((wide(1000).x, wide(1000).w), (902, 130));
        assert_eq!(wide(1000).y, 700);
        assert_eq!(wide(20).x, 0);
        // On the second monitor it stops at that one's edge.
        assert_eq!(wide(2570).x, 2560);
    }

    /// The small mark with its corner at `x`, `y`.
    fn mark(x: i32, y: i32) -> Rect {
        Rect { x, y, w: 32, h: 32 }
    }

    #[test]
    fn the_card_stands_over_the_mark_and_on_the_screen_at_every_edge() {
        let card = |x, y| over_mark(&[PRIMARY, SECOND], mark(x, y), None, 8, (340, 130));
        let at = |x, y| (card(x, y).x, card(x, y).y);
        assert_eq!(at(1000, 700), (1016 - 170, 700 - 8 - 130));
        // The corners: under the mark at the top, over it at the bottom.
        assert_eq!(at(0, 0), (8, 40));
        assert_eq!(at(2528, 0), (2560 - 8 - 340, 40));
        assert_eq!(at(0, 1408), (8, 1408 - 138));
        assert_eq!(at(2528, 1408), (2212, 1270));
        // Room over it, to the pixel.
        assert_eq!(at(1000, 146).1, 8);
        assert_eq!(at(1000, 145).1, 145 + 40);
        // On the second monitor, whose top is higher.
        assert_eq!(at(2560, 100), (2568, -38));
        assert_eq!(at(4448, -200), (4480 - 348, -160));
        assert_eq!((card(0, 0).w, card(0, 0).h), (340, 130));
    }

    #[test]
    fn the_card_keeps_clear_of_the_pill() {
        // Both in their first places: the pill reaches higher than the mark.
        let pill = Rect {
            x: 1120,
            y: 1270,
            w: 320,
            h: 80,
        };
        let (x, y) = beside_pill(PRIMARY, (320, 80), 8, (32, 32));
        let card = |mark, pill| over_mark(&[PRIMARY], mark, Some(pill), 8, (340, 130));
        assert_eq!(card(mark(x, y), pill).y, 1270 - 138);
        // The mark far from it.
        assert_eq!(card(mark(300, 700), pill).y, 700 - 138);
        // Both at the top.
        let high = Rect { y: 10, ..pill };
        assert_eq!(card(mark(1080, 20), high).y, 98);
        // The pill where the card would be, with room over both.
        let over = Rect { y: 600, ..pill };
        assert_eq!(card(mark(1200, 700), over).y, 600 - 138);
        // And with none: under the mark.
        let over = Rect { y: 50, ..pill };
        assert_eq!(card(mark(1200, 150), over).y, 190);
    }

    /// A monitor it has no room on, and none that is known.
    #[test]
    fn the_card_shows_its_top_left_when_nothing_else_works() {
        let tiny = Rect {
            x: 100,
            y: 100,
            w: 300,
            h: 120,
        };
        let card = over_mark(&[tiny], mark(200, 150), None, 8, (340, 130));
        assert_eq!((card.x, card.y), (108, 108));
        let card = over_mark(&[], mark(200, 150), None, 8, (340, 130));
        assert_eq!((card.x, card.y), (46, 12));
    }

    #[test]
    fn growing_keeps_the_bottom_edge() {
        assert_eq!(anchored_y(1000, 120, 225), 895);
        assert_eq!(anchored_y(895, 225, 120), 1000);
    }
}
