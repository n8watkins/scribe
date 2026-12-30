//! The container of an Opus file: Ogg pages (RFC 3533), as far as one mono
//! Opus stream needs them.
//!
//! Written here instead of taken from a library because a phrase's file is
//! written a page at a time, has to be readable up to its last whole page
//! after a crash, and has to be cut at an earlier page (`opus_file.rs`).
//! Packets never go on from one page to the next, which keeps all three
//! simple.

/// The stream's first page, and its last.
pub(crate) const FIRST: u8 = 2;
pub(crate) const LAST: u8 = 4;
const CONTINUED: u8 = 1;
const HEADER: usize = 27;

/// One page read from a file.
pub(crate) struct Page {
    pub flags: u8,
    /// For Opus: samples at 48 kHz up to the end of this page.
    pub position: u64,
    pub serial: u32,
    pub packets: Vec<Vec<u8>>,
    /// Bytes the page takes in the file.
    pub length: usize,
}

/// The bytes of a page holding `packets`; `None` when they don't fit in one.
pub(crate) fn page<P: AsRef<[u8]>>(
    flags: u8,
    position: u64,
    serial: u32,
    number: u32,
    packets: &[P],
) -> Option<Vec<u8>> {
    let mut sizes = Vec::new();
    for packet in packets {
        let length = packet.as_ref().len();
        sizes.resize(sizes.len() + length / 255, 255);
        sizes.push((length % 255) as u8);
    }
    let mut bytes = Vec::with_capacity(HEADER + sizes.len() + 255 * sizes.len());
    bytes.extend_from_slice(b"OggS\0");
    bytes.push(flags);
    bytes.extend_from_slice(&position.to_le_bytes());
    bytes.extend_from_slice(&serial.to_le_bytes());
    bytes.extend_from_slice(&number.to_le_bytes());
    bytes.extend_from_slice(&[0; 4]);
    bytes.push(u8::try_from(sizes.len()).ok()?);
    bytes.extend_from_slice(&sizes);
    for packet in packets {
        bytes.extend_from_slice(packet.as_ref());
    }
    let sum = checksum(&bytes);
    bytes[22..26].copy_from_slice(&sum.to_le_bytes());
    Some(bytes)
}

/// The whole and undamaged page `bytes` begin with.
pub(crate) fn read_page(bytes: &[u8]) -> Option<Page> {
    let header = bytes.get(..HEADER)?;
    if &header[..5] != b"OggS\0" || header[5] & CONTINUED != 0 {
        return None;
    }
    let sizes = bytes.get(HEADER..HEADER + usize::from(header[26]))?;
    let body: usize = sizes.iter().map(|size| usize::from(*size)).sum();
    let length = HEADER + sizes.len() + body;
    let mut whole = bytes.get(..length)?.to_vec();
    whole[22..26].fill(0);
    if checksum(&whole).to_le_bytes() != header[22..26] {
        return None;
    }
    let mut packets = Vec::new();
    let mut packet = Vec::new();
    let mut at = HEADER + sizes.len();
    for size in sizes {
        packet.extend_from_slice(&bytes[at..at + usize::from(*size)]);
        at += usize::from(*size);
        if *size < 255 {
            packets.push(std::mem::take(&mut packet));
        }
    }
    Some(Page {
        flags: header[5],
        position: u64::from_le_bytes(header[6..14].try_into().ok()?),
        serial: u32::from_le_bytes(header[14..18].try_into().ok()?),
        packets,
        length,
    })
}

/// Ogg's own CRC-32: not the usual one, since its bits are not turned round.
fn checksum(bytes: &[u8]) -> u32 {
    const TABLE: [u32; 256] = {
        let mut table = [0; 256];
        let mut i = 0;
        while i < 256 {
            let mut sum = (i as u32) << 24;
            let mut bit = 0;
            while bit < 8 {
                sum = (sum << 1)
                    ^ if sum & 0x8000_0000 != 0 {
                        0x04c1_1db7
                    } else {
                        0
                    };
                bit += 1;
            }
            table[i] = sum;
            i += 1;
        }
        table
    };
    bytes.iter().fold(0, |sum, byte| {
        (sum << 8) ^ TABLE[usize::from((sum >> 24) as u8 ^ byte)]
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_comes_back_as_it_went_in() {
        // Lengths around the 255-byte pieces a packet is counted in.
        let packets: Vec<Vec<u8>> = [0_usize, 1, 254, 255, 256, 510, 1275]
            .iter()
            .map(|length| (0..*length).map(|i| i as u8).collect())
            .collect();
        let mut bytes = page(LAST, 1 << 40, 7, 3, &packets).unwrap();
        let length = bytes.len();
        bytes.extend_from_slice(b"something else");
        let read = read_page(&bytes).unwrap();
        assert_eq!(read.packets, packets);
        assert_eq!(
            (read.flags, read.position, read.serial, read.length),
            (LAST, 1 << 40, 7, length)
        );
    }

    #[test]
    fn a_damaged_or_cut_page_is_no_page() {
        let bytes = page(0, 960, 7, 3, &[vec![1_u8; 100]]).unwrap();
        for at in 0..bytes.len() {
            assert!(read_page(&bytes[..at]).is_none(), "cut at {at}");
            let mut damaged = bytes.clone();
            damaged[at] ^= 0x10;
            assert!(read_page(&damaged).is_none(), "damaged at {at}");
        }
    }

    #[test]
    fn too_much_for_one_page_is_refused() {
        assert!(page(0, 0, 0, 0, &vec![vec![0_u8; 10]; 255]).is_some());
        assert!(page(0, 0, 0, 0, &vec![vec![0_u8; 10]; 256]).is_none());
    }
}
