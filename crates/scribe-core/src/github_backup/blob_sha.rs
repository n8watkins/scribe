//! The `sha` git gives a file's content, counted here: it says whether what
//! came from GitHub is whole, and what a file written there will be called.
//!
//! SHA-1 is written out because no crate this one names has it, and naming
//! another changes `native/Cargo.lock` too. It finds damage; it is no
//! protection from somebody who makes two files with one `sha` on purpose.

use std::fmt::Write as _;

const BLOCK: usize = 64;

/// As `git hash-object` gives it, for a repository with SHA-1 (all of
/// GitHub's).
pub fn blob_sha(content: &[u8]) -> String {
    let mut data = format!("blob {}\0", content.len()).into_bytes();
    data.reserve_exact(content.len() + 2 * BLOCK);
    data.extend_from_slice(content);
    sha1(data)
        .iter()
        .fold(String::with_capacity(40), |mut out, word| {
            let _ = write!(out, "{word:08x}");
            out
        })
}

/// Whether `text` can be the `sha` of a commit, a folder or a file: checked
/// before one from outside goes into an address.
pub(super) fn is_sha(text: &str) -> bool {
    text.len() == 40
        && text
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

/// RFC 3174, method 1.
fn sha1(mut data: Vec<u8>) -> [u32; 5] {
    let bits = data.len() as u64 * 8;
    data.push(0x80);
    while data.len() % BLOCK != BLOCK - 8 {
        data.push(0);
    }
    data.extend_from_slice(&bits.to_be_bytes());

    let mut state = [
        0x6745_2301_u32,
        0xefcd_ab89,
        0x98ba_dcfe,
        0x1032_5476,
        0xc3d2_e1f0,
    ];
    for block in data.as_chunks::<BLOCK>().0 {
        let mut words = [0_u32; 80];
        for (word, bytes) in words.iter_mut().zip(block.as_chunks::<4>().0) {
            *word = u32::from_be_bytes(*bytes);
        }
        for at in 16..80 {
            words[at] =
                (words[at - 3] ^ words[at - 8] ^ words[at - 14] ^ words[at - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = state;
        for (at, word) in words.iter().enumerate() {
            let (mixed, constant) = match at {
                0..=19 => ((b & c) | (!b & d), 0x5a82_7999),
                20..=39 => (b ^ c ^ d, 0x6ed9_eba1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8f1b_bcdc),
                _ => (b ^ c ^ d, 0xca62_c1d6),
            };
            let next = a
                .rotate_left(5)
                .wrapping_add(mixed)
                .wrapping_add(e)
                .wrapping_add(constant)
                .wrapping_add(*word);
            (e, d, c, b, a) = (d, c, b.rotate_left(30), a, next);
        }
        for (sum, word) in state.iter_mut().zip([a, b, c, d, e]) {
            *sum = sum.wrapping_add(word);
        }
    }
    state
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What `git hash-object` answered for the same bytes, at every length
    /// around the end of a block too.
    #[test]
    fn it_counts_as_git_does() {
        let a = |count: usize| vec![b'a'; count];
        let long = "é".repeat(3000) + "\n";
        for (content, sha) in [
            (Vec::new(), "e69de29bb2d1d6434b8b29ae775ad8c2e48c5391"),
            (
                b"hello\n".to_vec(),
                "ce013625030ba8dba906f756967f9e9ca394464a",
            ),
            (a(54), "60704cd2c753c0419b5d235cbf244ec4c696cded"),
            (a(55), "d1985ddc2983785702b9a90effd5aff2f7cfdca4"),
            (a(56), "1f973e890f52da1f22fa7e5620a628bc4ee74cb3"),
            (a(63), "487e57f9763ebddbed2027c4452510c0ae0f95ff"),
            (a(64), "71b7a71962774fa5c721e1163f935cb61a0e09e6"),
            (a(119), "1325c3d76ea6a66e75dce490a0b8cb8b12233ee0"),
            (
                long.into_bytes(),
                "d91d4d7188496230dac5eaaccedff7a06a72a1c7",
            ),
        ] {
            assert_eq!(blob_sha(&content), sha, "{} bytes", content.len());
            assert!(is_sha(sha));
        }
        // The SHA-1 standard's own example.
        assert_eq!(
            sha1(b"abc".to_vec()),
            [
                0xa999_3e36,
                0x4706_816a,
                0xba3e_2571,
                0x7850_c26c,
                0x9cd0_d89d
            ]
        );
    }

    #[test]
    fn only_forty_small_hexadecimal_letters_are_a_sha() {
        for no in [
            "",
            "HEAD",
            "../../../user",
            "CE013625030BA8DBA906F756967F9E9CA394464A",
            "ce013625030ba8dba906f756967f9e9ca394464a?",
        ] {
            assert!(!is_sha(no), "{no}");
        }
    }
}
