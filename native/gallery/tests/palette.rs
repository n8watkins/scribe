//! The kit's custom theme is derived as today's window derives it
//! (`app/src/lib/customTheme.ts`, `deriveCustomThemeVars`). The expected
//! values below are that function's output for the same five colors, run
//! with Node on 2026-12-07; the translucent tokens (`rgba(...)` there) are
//! the core colors with an alpha and are not repeated here.

use scribe_native_gallery::{Look, palette_hex};

fn check(colors: [&str; 5], expected: &[(&str, &str)]) {
    let got = palette_hex(Look::Custom, Some(colors)).unwrap();
    for (name, value) in expected {
        let actual = got.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str());
        assert_eq!(actual, Some(*value), "{name} for {colors:?}");
    }
}

#[test]
fn a_dark_custom_theme_derives_as_today() {
    check(
        ["#1a1410", "#2a2018", "#f59e0b", "#fef3c7", "#d6b98c"],
        &[
            ("bg", "#1a1410"),
            ("bg-elevated", "#2a2018"),
            ("surface-solid", "#2e241d"),
            ("surface-strong", "#3b322a"),
            ("surface-sunken", "#281f17"),
            ("surface-raised", "#291f18"),
            ("surface-kbd", "#191410"),
            ("accent", "#f59e0b"),
            ("accent-strong", "#f6a823"),
            ("accent-bright", "#f7b13c"),
            ("accent-on", "#f8fafc"),
            ("text", "#fef3c7"),
            ("text-secondary", "#ead6aa"),
            ("text-muted", "#d6b98c"),
            ("text-faint", "#b09873"),
        ],
    );
}

/// A light accent takes dark text (the 0.5 luminance split).
#[test]
fn a_light_custom_theme_derives_as_today() {
    check(
        ["#f0f0f0", "#ffffff", "#fde047", "#111111", "#555555"],
        &[
            ("surface-solid", "#ffffff"),
            ("surface-strong", "#ffffff"),
            ("surface-sunken", "#f5f5f5"),
            ("surface-raised", "#fafafa"),
            ("surface-kbd", "#ebebeb"),
            ("accent-strong", "#fde359"),
            ("accent-bright", "#fde66c"),
            ("accent-on", "#e4e4e4"),
            ("text-secondary", "#333333"),
            ("text-faint", "#747474"),
        ],
    );
}

/// The presets are App.css's values (spot checks of each theme).
#[test]
fn the_presets_are_app_css() {
    let expect = |look: Look, pairs: &[(&str, &str)]| {
        let got = palette_hex(look, None).unwrap();
        for (name, value) in pairs {
            let actual = got.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_str());
            assert_eq!(actual, Some(*value), "{name} in {}", look.name());
        }
    };
    expect(
        Look::Midnight,
        &[
            ("bg", "#070b14"),
            ("accent", "#22d3ee"),
            ("text-faint", "#7e8ea4"),
        ],
    );
    expect(
        Look::Ocean,
        &[
            ("bg", "#04141c"),
            ("accent", "#2dd4bf"),
            ("text-faint", "#67a4c2"),
        ],
    );
    expect(
        Look::Slate,
        &[
            ("bg", "#0b0e14"),
            ("accent", "#818cf8"),
            ("text-faint", "#8695aa"),
        ],
    );
    expect(
        Look::Emerald,
        &[
            ("bg", "#05140d"),
            ("accent", "#10b981"),
            ("text-faint", "#6fa087"),
        ],
    );
    expect(
        Look::Violet,
        &[
            ("bg", "#0c0a1a"),
            ("accent", "#8b5cf6"),
            ("text-faint", "#968bbd"),
        ],
    );
    expect(
        Look::Daylight,
        &[
            ("bg", "#d6dadf"),
            ("accent", "#075985"),
            ("surface-strong", "#9aa3ad"),
        ],
    );
}
