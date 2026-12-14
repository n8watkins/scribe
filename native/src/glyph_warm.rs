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
//! The cache's lookup is a hash table of the nodes' indices too
//! (`hashbrown`, 9 bytes a bucket), which steps the same way: a new table of
//! twice the buckets once it is 7/8 full.
//!
//! Drawing about 3900 small glyphs once (about 650 characters at six sizes),
//! before the trips, takes both to their working size first: the `Vec` to
//! 8192 nodes (851,968 bytes) and the hash table to 8192 buckets (73,744
//! bytes). Run 49181116645 shows both made during this request and kept
//! through all 40 trips. With the pages' glyphs beside the small ones the
//! cache holds about 6000 entries after the warm-up; the trips' glyphs
//! then mostly replace small ones. The first thing to step again is the
//! hash table, at 7168 entries (7/8 of 8192, about 1200 above that): a
//! new table of 147,472 bytes. The `Vec` steps at 8192. Within the cache's
//! 1 MiB that many entries need small glyphs on average (under 128 bytes
//! for 8192), and the pages' own peak is about 2048. The judged window then
//! measures only what the trips themselves keep.
//!
//! The cache and its doubling are Slint's and bounded (not a leak): in the
//! app the same 0.2 MB step happens once, whenever enough text has been
//! drawn.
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
