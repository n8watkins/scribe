//! Where the main window opens and how big it is.
//!
//! The first time in a run it opens as today's does
//! (`app/src-tauri/src/window_size.rs`, copied here because the shell must
//! not depend on the Tauri app): at the size saved in Appearance > Window
//! size, else the largest preset that suits the screen, shrunk to fit the
//! screen's work area, in the middle of it. Today's window is hidden on
//! close and so comes back where it was; this one is destroyed to give its
//! memory back, so it remembers its place and size itself and opens there
//! again, unless that place is on no monitor any more (a monitor unplugged
//! since), when it opens in the middle of the main one.
//!
//! Plain arithmetic with no toolkit in it, in logical pixels for sizes and
//! physical pixels for places on the screen.
#![forbid(unsafe_code)]

use crate::place::Rect;

/// The presets in Appearance > Window size, largest first.
pub const PRESETS: [(f64, f64); 3] = [(1320.0, 880.0), (1120.0, 760.0), COMPACT];
/// The Compact preset.
pub const COMPACT: (f64, f64) = (960.0, 660.0);
/// The smallest window Scribe allows (tauri.conf.json minWidth/minHeight).
pub const MINIMUM: (f64, f64) = (820.0, 540.0);
/// Room left around a window shrunk to fit, so it doesn't touch the taskbar.
const MARGIN: f64 = 24.0;
/// Room a preset leaves around itself on the screen.
const ROOM: (f64, f64) = (40.0, 40.0);

/// The logical size to open at, given the wanted size and the screen's work
/// area (both logical): the wanted size when it fits, else the largest
/// preset no bigger than it that fits, else the work area less a margin,
/// never below the minimum.
pub fn fit_to_work_area(wanted: (f64, f64), work_area: (f64, f64)) -> (f64, f64) {
    let fits = |size: (f64, f64)| size.0 <= work_area.0 && size.1 <= work_area.1;
    if fits(wanted) {
        return wanted;
    }
    if let Some(preset) = PRESETS
        .into_iter()
        .find(|preset| preset.0 <= wanted.0 && preset.1 <= wanted.1 && fits(*preset))
    {
        return preset;
    }
    (
        wanted.0.min(work_area.0 - MARGIN).max(MINIMUM.0),
        wanted.1.min(work_area.1 - MARGIN).max(MINIMUM.1),
    )
}

/// The size to open at when none is saved: the largest preset that fits the
/// screen with a little room, else Compact, which `fit_to_work_area` shrinks
/// further.
pub fn default_for_work_area(work_area: (f64, f64)) -> (f64, f64) {
    PRESETS
        .iter()
        .find(|preset| preset.0 + ROOM.0 <= work_area.0 && preset.1 + ROOM.1 <= work_area.1)
        .copied()
        .unwrap_or(COMPACT)
}

/// The size saved in Appearance > Window size, if any. Sizes saved by
/// versions before presets existed (physical pixels) are ignored, as today.
pub fn saved_size(width: Option<i32>, height: Option<i32>, logical: bool) -> Option<(f64, f64)> {
    match (width, height) {
        (Some(width), Some(height)) if width > 0 && height > 0 && logical => {
            Some((f64::from(width), f64::from(height)))
        }
        _ => None,
    }
}

/// The logical size of a first opening: the saved size or the preset that
/// suits the screen, shrunk to its work area.
pub fn first_size(saved: Option<(f64, f64)>, work_area: (f64, f64)) -> (f64, f64) {
    fit_to_work_area(
        saved.unwrap_or_else(|| default_for_work_area(work_area)),
        work_area,
    )
}

/// A window of `size` (physical) in the middle of `area` (physical).
pub fn centered(size: (i32, i32), area: Rect) -> Rect {
    Rect {
        x: area.x + (area.w - size.0) / 2,
        y: area.y + (area.h - size.1) / 2,
        w: size.0,
        h: size.1,
    }
}

/// How much of the title bar must lie on a monitor's work area for the
/// window to count as reachable there: enough to grab and drag it.
const GRAB: (i32, i32) = (120, 16);

/// Whether a window at `rect` (physical, title bar `bar` pixels tall at its
/// top) can be reached on one of `work_areas`: a strip of its title bar at
/// least [`GRAB`] in size lies on one of them.
pub fn reachable(rect: Rect, bar: i32, work_areas: &[Rect]) -> bool {
    work_areas.iter().any(|area| {
        let left = rect.x.max(area.x);
        let right = (rect.x + rect.w).min(area.x + area.w);
        let top = rect.y.max(area.y);
        let bottom = (rect.y + bar.max(1)).min(area.y + area.h);
        right - left >= GRAB.0.min(rect.w) && bottom - top >= GRAB.1.min(bar.max(1))
    })
}

/// Where a window opens again: where it was when it can still be reached,
/// else in the middle of `primary` (the main monitor's work area), shrunk to
/// fit it.
pub fn reopen_at(remembered: Rect, bar: i32, work_areas: &[Rect], primary: Rect) -> Rect {
    if reachable(remembered, bar, work_areas) {
        return remembered;
    }
    let size = (remembered.w.min(primary.w), remembered.h.min(primary.h));
    centered(size, primary)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_a_size_that_fits() {
        assert_eq!(
            fit_to_work_area((1120.0, 760.0), (1536.0, 826.0)),
            (1120.0, 760.0)
        );
    }

    #[test]
    fn drops_to_compact_on_a_short_screen() {
        assert_eq!(fit_to_work_area((1120.0, 760.0), (1280.0, 672.0)), COMPACT);
        assert_eq!(fit_to_work_area((1120.0, 760.0), (1366.0, 728.0)), COMPACT);
    }

    #[test]
    fn shrinks_to_the_work_area_when_compact_does_not_fit() {
        assert_eq!(
            fit_to_work_area((1120.0, 760.0), (1000.0, 600.0)),
            (976.0, 576.0)
        );
        assert_eq!(fit_to_work_area((1120.0, 760.0), (700.0, 500.0)), MINIMUM);
    }

    #[test]
    fn a_big_screen_gets_large_and_a_laptop_gets_less() {
        assert_eq!(default_for_work_area((2560.0, 1392.0)), (1320.0, 880.0));
        assert_eq!(default_for_work_area((1920.0, 1032.0)), (1320.0, 880.0));
        assert_eq!(default_for_work_area((1536.0, 826.0)), (1120.0, 760.0));
        assert_eq!(default_for_work_area((1366.0, 728.0)), COMPACT);
        assert_eq!(default_for_work_area((900.0, 600.0)), COMPACT);
    }

    #[test]
    fn a_saved_size_counts_only_in_logical_pixels() {
        assert_eq!(
            saved_size(Some(1000), Some(700), true),
            Some((1000.0, 700.0))
        );
        assert_eq!(saved_size(Some(1000), Some(700), false), None);
        assert_eq!(saved_size(Some(0), Some(700), true), None);
        assert_eq!(saved_size(None, Some(700), true), None);
        assert_eq!(
            first_size(Some((1000.0, 700.0)), (1920.0, 1040.0)),
            (1000.0, 700.0)
        );
        assert_eq!(first_size(None, (1920.0, 1040.0)), (1320.0, 880.0));
        assert_eq!(first_size(Some((1320.0, 880.0)), (1280.0, 672.0)), COMPACT);
    }

    #[test]
    fn a_window_is_centered_in_the_work_area() {
        let area = Rect {
            x: 0,
            y: 0,
            w: 1920,
            h: 1040,
        };
        assert_eq!(
            centered((1120, 760), area),
            Rect {
                x: 400,
                y: 140,
                w: 1120,
                h: 760
            }
        );
        let right = Rect {
            x: 1920,
            y: 0,
            w: 2560,
            h: 1400,
        };
        assert_eq!(centered((1000, 800), right).x, 1920 + 780);
    }

    #[test]
    fn a_window_on_a_monitor_that_is_gone_comes_back_to_the_main_one() {
        let primary = Rect {
            x: 0,
            y: 0,
            w: 1920,
            h: 1040,
        };
        let second = Rect {
            x: 1920,
            y: 0,
            w: 1920,
            h: 1040,
        };
        let there = Rect {
            x: 2200,
            y: 100,
            w: 1120,
            h: 760,
        };
        // Both monitors: it stays where it was.
        assert_eq!(reopen_at(there, 32, &[primary, second], primary), there);
        // The second one unplugged: the middle of the main one.
        assert_eq!(
            reopen_at(there, 32, &[primary], primary),
            Rect {
                x: 400,
                y: 140,
                w: 1120,
                h: 760
            }
        );
        // Mostly off the screen, but its title bar can still be grabbed.
        let edge = Rect {
            x: 1700,
            y: 900,
            w: 1120,
            h: 760,
        };
        assert_eq!(reopen_at(edge, 32, &[primary], primary), edge);
        // Its title bar above the top of the screen: it cannot be grabbed.
        let above = Rect {
            x: 100,
            y: -40,
            w: 1120,
            h: 760,
        };
        assert!(!reachable(above, 32, &[primary]));
        // Only a sliver of its title bar on screen.
        let sliver = Rect {
            x: 1900,
            y: 100,
            w: 1120,
            h: 760,
        };
        assert!(!reachable(sliver, 32, &[primary]));
        // Larger than the main monitor: shrunk to it.
        let big = Rect {
            x: 5000,
            y: 0,
            w: 2400,
            h: 1300,
        };
        assert_eq!(reopen_at(big, 32, &[primary], primary), primary);
    }
}
