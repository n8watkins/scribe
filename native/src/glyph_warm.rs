//! The round-trip memory proof's warm-up (`scripts/round_trips.ps1`, the
//! `glyphs warm` request).
//!
//! Slint's software renderer keeps the glyphs it drew in a cache on the UI
//! thread (`i-slint-renderer-software` 1.19.1, `fonts/vectorfont.rs`,
//! `GLYPH_CACHE`): a `clru` LRU cache that holds at most 1 MiB of glyph
//! pixels, its entries in one `Vec` of 104-byte nodes that doubles when the
//! cache first holds more entries than it has room for, and never shrinks.
//! Opening every page holds about 2048 glyphs at once, so that `Vec` sits at
//! 2048 nodes (212,992 bytes) and now and then, at a trip no one can
//! predict, one more glyph doubles it to 4096 (another 212,992 bytes, the
//! step that failed the proof on main).
//!
//! Drawing about 4000 small glyphs once, before the trips, takes that `Vec`
//! to its working size first: 8192 nodes (851,968 bytes) with the pages'
//! glyphs beside them. The trips' own glyphs then only replace the small
//! ones (the cache's weight is pixels, and these weigh a few dozen bytes
//! each), so the count stays far below 8192 and the judged window measures
//! only what the trips themselves keep.
#![forbid(unsafe_code)]

use slint::ComponentHandle;

use crate::ui::GlyphWarmWindow;

/// The characters drawn: printable Latin, Latin-1 and Latin Extended-A and
/// B, Greek and Cyrillic (about 660 glyphs), a space every 40 so the lines
/// wrap.
fn glyphs() -> String {
    let ranges = [
        (0x21u32, 0x7E),
        (0xA1, 0x24F),
        (0x391, 0x3C9),
        (0x410, 0x44F),
    ];
    let mut text = String::new();
    let mut n = 0;
    for (from, to) in ranges {
        for c in (from..=to).filter_map(char::from_u32) {
            if c.is_control() || c == '\u{AD}' {
                continue;
            }
            text.push(c);
            n += 1;
            if n % 40 == 0 {
                text.push(' ');
            }
        }
    }
    text
}

/// Shows the warm-up window, draws it once (a snapshot through the same
/// renderer) and closes it. Gives what to answer the proof.
pub fn warm() -> String {
    let window = match GlyphWarmWindow::new() {
        Ok(window) => window,
        Err(error) => return format!("failed: {error}"),
    };
    window.set_glyphs(glyphs().into());
    if let Err(error) = window.show() {
        return format!("failed: {error}");
    }
    let drawn = window.window().take_snapshot();
    let _ = window.hide();
    match drawn {
        Ok(shot) => format!("warmed {}x{}", shot.width(), shot.height()),
        Err(error) => format!("failed: {error}"),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn about_660_different_glyphs() {
        let text = super::glyphs();
        let distinct: std::collections::BTreeSet<char> =
            text.chars().filter(|c| *c != ' ').collect();
        assert!((600..700).contains(&distinct.len()), "{}", distinct.len());
    }
}
