//! What a key types on the user's keyboard layouts, for a shortcut Scribe
//! would pick by itself. AltGr is Ctrl+Alt to Windows, so a Ctrl+Alt shortcut
//! takes away the character AltGr types with that key.

use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyboardLayoutList, MapVirtualKeyExW, ToUnicodeEx, HKL, MAPVK_VK_TO_VSC, VIRTUAL_KEY,
    VK_CONTROL, VK_LCONTROL, VK_LSHIFT, VK_MENU, VK_RMENU, VK_SHIFT,
};

/// Leaves the keyboard's state alone, so that an accent the user just typed
/// still joins its letter (Windows 10 1607 and later).
const KEEP_KEYBOARD_STATE: u32 = 1 << 2;

/// Whether the key with the number `key` (a virtual key; a letter's is its
/// capital) types something with Ctrl and Alt held, and Shift too when `shift`,
/// on any keyboard layout the user has.
pub fn types_a_character(key: u8, shift: bool) -> bool {
    layouts()
        .into_iter()
        .any(|layout| types_on(layout, key, shift))
}

fn layouts() -> Vec<HKL> {
    // SAFETY: asks how many there are, then fills a list of that length.
    unsafe {
        let count = usize::try_from(GetKeyboardLayoutList(None)).unwrap_or_default();
        let mut layouts = vec![HKL::default(); count];
        let filled = GetKeyboardLayoutList(Some(&mut layouts));
        layouts.truncate(usize::try_from(filled).unwrap_or_default());
        layouts
    }
}

fn types_on(layout: HKL, key: u8, shift: bool) -> bool {
    let key = u32::from(key);
    let mut held = [0_u8; 256];
    // As Windows tells AltGr: the left Ctrl and the right Alt.
    let altgr = [VK_CONTROL, VK_LCONTROL, VK_MENU, VK_RMENU];
    let shift_keys: &[VIRTUAL_KEY] = if shift { &[VK_SHIFT, VK_LSHIFT] } else { &[] };
    for modifier in altgr.iter().chain(shift_keys) {
        held[usize::from(modifier.0)] = 0x80;
    }
    let mut typed = [0_u16; 8];
    // SAFETY: only asks; the buffers live through the call.
    let count = unsafe {
        let scan = MapVirtualKeyExW(key, MAPVK_VK_TO_VSC, layout);
        ToUnicodeEx(key, scan, &held, &mut typed, KEEP_KEYBOARD_STATE, layout)
    };
    match usize::try_from(count) {
        // Ctrl alone gives control characters, which nobody types so. Delete
        // is one too, which Ctrl gives with Backspace.
        Ok(count) => typed
            .iter()
            .take(count)
            .any(|unit| *unit >= 0x20 && *unit != 0x7F),
        // An accent that waits for its letter.
        Err(_) => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::core::{w, PCWSTR};
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        LoadKeyboardLayoutW, UnloadKeyboardLayout, KLF_NOTELLSHELL, VK_BACK,
    };

    /// Which of A, Q, L and Backspace (written "<") type something with AltGr
    /// on the layout `id`.
    fn typed_on(id: PCWSTR) -> String {
        let before = layouts();
        // SAFETY: loads a layout Windows comes with, and unloads it when it
        // was not there.
        unsafe {
            let layout = LoadKeyboardLayoutW(id, KLF_NOTELLSHELL).expect("the layout");
            let mut typed = String::from("AQL<");
            typed.retain(|key| {
                let key = if key == '<' {
                    VK_BACK.0 as u8
                } else {
                    key as u8
                };
                types_on(layout, key, false)
            });
            if !before.contains(&layout) {
                let _ = UnloadKeyboardLayout(layout);
            }
            typed
        }
    }

    /// It loads keyboard layouts, so on GitHub's machines only.
    #[test]
    fn altgr_types_with_these_keys_on_some_layouts() {
        if std::env::var("GITHUB_ACTIONS").as_deref() != Ok("true") {
            return;
        }
        for (layout, id, typed) in [
            ("US", w!("00000409"), ""),
            ("UK", w!("00000809"), "A"),
            ("German, @ on Q", w!("00000407"), "Q"),
            ("French", w!("0000040C"), ""),
            (
                "Polish (Programmers), letters on A and L",
                w!("00000415"),
                "AL",
            ),
            ("US-International", w!("00020409"), "AQL"),
        ] {
            assert_eq!(typed_on(id), typed, "{layout}");
        }
    }
}
