//! The clipboard's file list (`CF_HDROP`), as bytes: what Explorer puts there
//! when files are copied, and what other apps read on a paste.

/// `sizeof(DROPFILES)`.
const HEADER: u32 = 20;

/// A list of one file: the `DROPFILES` header (where the names start, a drop
/// point nobody uses here, and "the names are UTF-16"), the path, and the two
/// zeros that end the path and the list.
pub fn file_list(path: &[u16]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(HEADER as usize + (path.len() + 2) * 2);
    bytes.extend(HEADER.to_le_bytes());
    bytes.extend([0; 12]);
    bytes.extend(1_u32.to_le_bytes());
    for unit in path.iter().chain(&[0, 0]) {
        bytes.extend(unit.to_le_bytes());
    }
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_is_a_header_and_a_path_that_ends_twice() {
        let path: Vec<u16> = r"C:\é.wav".encode_utf16().collect();
        let bytes = file_list(&path);
        let number = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        assert_eq!([0, 4, 8, 12, 16].map(number), [20, 0, 0, 0, 1]);
        let names: Vec<u16> = bytes[20..]
            .chunks(2)
            .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
            .collect();
        assert_eq!(names[..path.len()], path);
        assert_eq!(names[path.len()..], [0, 0]);
    }
}
