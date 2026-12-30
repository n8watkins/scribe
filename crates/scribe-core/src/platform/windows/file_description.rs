//! The name a program gives itself: "File description" in the properties of
//! its file, which Task Manager shows too.

use std::{ffi::c_void, os::windows::ffi::OsStrExt, path::Path};

use windows::core::{w, PCWSTR};
use windows::Win32::Storage::FileSystem::{
    GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
};

/// `None` when the file has none, or can't be read.
pub fn file_description(program: &Path) -> Option<String> {
    let path: Vec<u16> = program.as_os_str().encode_wide().chain([0]).collect();
    let path = PCWSTR(path.as_ptr());
    let size = unsafe { GetFileVersionInfoSizeW(path, None) };
    if size == 0 {
        return None;
    }
    let mut info = vec![0u8; size as usize];
    unsafe { GetFileVersionInfoW(path, 0, size, info.as_mut_ptr().cast()) }.ok()?;

    // The languages it has texts in, as pairs of language and code page; the
    // first is its own.
    let languages = value(&info, w!("\\VarFileInfo\\Translation"))?;
    if languages.1 < 4 {
        return None;
    }
    let [language, code_page] = unsafe { languages.0.cast::<[u16; 2]>().read_unaligned() };
    let key = format!("\\StringFileInfo\\{language:04x}{code_page:04x}\\FileDescription\0");
    let key: Vec<u16> = key.encode_utf16().collect();
    // Of a text the length is in characters.
    let (text, length) = value(&info, PCWSTR(key.as_ptr()))?;
    let end = unsafe { info.as_ptr().add(info.len()) } as usize;
    let length = (length as usize).min(end.saturating_sub(text as usize) / 2);
    let text: Vec<u16> = (0..length)
        .map(|at| unsafe { text.cast::<u16>().add(at).read_unaligned() })
        .take_while(|unit| *unit != 0)
        .collect();
    Some(String::from_utf16_lossy(&text))
}

/// Where `key` is in the version `info`, and how long it says it is.
fn value(info: &[u8], key: PCWSTR) -> Option<(*const c_void, u32)> {
    let mut found: *mut c_void = std::ptr::null_mut();
    let mut length = 0u32;
    let ok = unsafe { VerQueryValueW(info.as_ptr().cast(), key, &mut found, &mut length) };
    (ok.as_bool() && !found.is_null() && length > 0).then_some((found.cast_const(), length))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_of_windows_says_its_name() {
        let windows = std::env::var_os("SystemRoot").unwrap();
        let name = file_description(&Path::new(&windows).join("explorer.exe")).unwrap();
        assert!(name.contains("Explorer"), "{name}");
        assert_eq!(file_description(Path::new("C:\\nothing\\here.exe")), None);
        let text = Path::new(&windows).join("win.ini");
        assert_eq!(file_description(&text), None);
    }
}
