//! One phrase in one Opus file (Ogg Opus, RFC 7845): written while it is
//! spoken, readable at any moment up to the last half second, and cut to the
//! exact sample when the phrase is over.
//!
//! - Sound goes in as 16 kHz mono in packets of 20 ms. Every
//!   [`PACKETS_PER_PAGE`] packets make a page, and a page is written at once,
//!   so a program that is killed loses what came after the last page.
//! - The length is exact: Opus counts samples, and the last page says where
//!   the sound really ends.
//! - A phrase cut at its quietest moment ends before what was already
//!   written ([`OpusWriter::finish`] with a shorter length). The page the end
//!   falls in is written again in its place and the rest is cut off.
//! - An unfinished file is closed the same way, by [`mend`].
//!
//! The files are ordinary `.opus` files: any player opens them.

use std::{
    fs::{File, OpenOptions},
    io::{self, Read, SeekFrom},
    path::Path,
};

use opus::{Application, Bitrate, Channels, Decoder, Encoder, Signal};
use uuid::Uuid;

use crate::{
    disk::DiskFile,
    ogg::{self, Page},
    time::Time,
    RATE,
};

/// Samples in a packet: 20 ms.
const PACKET: usize = RATE as usize / 50;
/// Half a second of sound in a page.
const PACKETS_PER_PAGE: usize = 25;
/// Ogg Opus counts at 48 kHz, whatever goes in.
const COUNTED: u64 = 48_000 / RATE as u64;
/// Bits a second while someone speaks: about 11 MB an hour.
const BITS_PER_SECOND: i32 = 24_000;
/// The longest packet Opus makes.
const LARGEST_PACKET: usize = 1_275;
/// The two header pages alone take some 170 bytes.
const SHORTEST_WITH_SOUND: usize = 256;
/// The comment that holds the phrase's start, in microseconds since 1970.
const START_COMMENT: &str = "SCRIBE_START=";

fn opus_error(error: opus::Error) -> io::Error {
    io::Error::other(format!("Opus: {error}"))
}

fn damaged(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what.to_string())
}

/// A page of sound in the file: where it is and which packets it holds.
#[derive(Debug, Clone, Copy)]
struct PageAt {
    offset: u64,
    first: usize,
    end: usize,
}

/// Writes one phrase.
pub(crate) struct OpusWriter {
    file: Box<dyn DiskFile>,
    encoder: Encoder,
    serial: u32,
    /// Samples a player must skip at the start: the encoder's own delay.
    skip: u64,
    /// Sound that doesn't fill a packet yet.
    waiting: Vec<f32>,
    /// Every packet of the phrase (at most some 100 KB), to write its last
    /// page again when it ends early.
    packets: Vec<Vec<u8>>,
    pages: Vec<PageAt>,
    /// The file's length up to its last whole page.
    offset: u64,
}

impl OpusWriter {
    pub fn create(mut file: Box<dyn DiskFile>, start: Time, id: Uuid) -> io::Result<Self> {
        // Not the mode for calls, which filters out the low notes of a voice.
        let mut encoder =
            Encoder::new(RATE, Channels::Mono, Application::Audio).map_err(opus_error)?;
        encoder
            .set_bitrate(Bitrate::Bits(BITS_PER_SECOND))
            .and_then(|()| encoder.set_signal(Signal::Voice))
            .map_err(opus_error)?;
        let skip = encoder.get_lookahead().map_err(opus_error)?.max(0) as u64;
        let serial = id.as_fields().0;

        let mut header = b"OpusHead\x01\x01".to_vec();
        header.extend_from_slice(&((skip * COUNTED) as u16).to_le_bytes());
        header.extend_from_slice(&RATE.to_le_bytes());
        header.extend_from_slice(&[0, 0, 0]);
        let mut comments = b"OpusTags".to_vec();
        // Who made it, then a list of one comment.
        let (maker, start) = (opus::version(), format!("{START_COMMENT}{}", start.0));
        comments.extend_from_slice(&(maker.len() as u32).to_le_bytes());
        comments.extend_from_slice(maker.as_bytes());
        comments.extend_from_slice(&1_u32.to_le_bytes());
        comments.extend_from_slice(&(start.len() as u32).to_le_bytes());
        comments.extend_from_slice(start.as_bytes());
        let mut head = page(ogg::FIRST, 0, serial, 0, &[header])?;
        head.extend(page(0, 0, serial, 1, &[comments])?);
        file.write_all(&head)?;
        Ok(Self {
            file,
            encoder,
            serial,
            skip,
            waiting: Vec::with_capacity(PACKET),
            packets: Vec::new(),
            pages: Vec::new(),
            offset: head.len() as u64,
        })
    }

    /// The next sound of the phrase. After an error the file still holds
    /// [`OpusWriter::saved`] samples.
    pub fn push(&mut self, mut samples: &[f32]) -> io::Result<()> {
        while !samples.is_empty() {
            let taken = samples.len().min(PACKET - self.waiting.len());
            self.waiting.extend_from_slice(&samples[..taken]);
            samples = &samples[taken..];
            if self.waiting.len() == PACKET {
                self.encode()?;
            }
        }
        while self.packets.len() - self.paged() >= PACKETS_PER_PAGE {
            let (first, end) = (self.paged(), self.paged() + PACKETS_PER_PAGE);
            let bytes = page(
                0,
                (end * PACKET) as u64 * COUNTED,
                self.serial,
                self.pages.len() as u32 + 2,
                &self.packets[first..end],
            )?;
            self.file.write_all(&bytes)?;
            self.pages.push(PageAt {
                offset: self.offset,
                first,
                end,
            });
            self.offset += bytes.len() as u64;
        }
        Ok(())
    }

    /// Samples of the phrase that are in the file.
    pub fn saved(&self) -> u64 {
        ((self.paged() * PACKET) as u64).saturating_sub(self.skip)
    }

    /// Closes the file after exactly `length` samples, which may be fewer
    /// than it was given. Returns the file's size.
    pub fn finish(&mut self, length: u64) -> io::Result<u64> {
        // Silence at the end pushes the last sound through the encoder.
        while ((self.packets.len() * PACKET) as u64) < self.skip + length {
            self.waiting.resize(PACKET, 0.0);
            self.encode()?;
        }
        let size = close_at(
            &mut *self.file,
            &Layout {
                serial: self.serial,
                skip: self.skip,
                pages: &self.pages,
                packets: &self.packets,
                end: self.offset,
            },
            length,
        )?;
        self.file.sync()?;
        Ok(size)
    }

    fn paged(&self) -> usize {
        self.pages.last().map_or(0, |page| page.end)
    }

    fn encode(&mut self) -> io::Result<()> {
        let packet = self
            .encoder
            .encode_vec_float(&self.waiting, LARGEST_PACKET)
            .map_err(opus_error)?;
        self.packets.push(packet);
        self.waiting.clear();
        Ok(())
    }
}

fn page<P: AsRef<[u8]>>(
    flags: u8,
    position: u64,
    serial: u32,
    number: u32,
    packets: &[P],
) -> io::Result<Vec<u8>> {
    ogg::page(flags, position, serial, number, packets)
        .ok_or_else(|| io::Error::other("too much sound for one page"))
}

/// What is needed to write a file's last page.
struct Layout<'a> {
    serial: u32,
    skip: u64,
    pages: &'a [PageAt],
    packets: &'a [Vec<u8>],
    /// Where the page after the last one goes.
    end: u64,
}

/// Makes `length` samples the end of the file: writes the page that holds
/// the last of them (again, if it was there) as the last page and cuts off
/// what follows. The page never gets longer, so this needs no space when it
/// was there before.
fn close_at(file: &mut dyn DiskFile, layout: &Layout, length: u64) -> io::Result<u64> {
    let samples = layout.skip + length;
    let needed = samples.div_ceil(PACKET as u64) as usize;
    let number = layout
        .pages
        .iter()
        .position(|page| page.end >= needed)
        .unwrap_or(layout.pages.len());
    let (offset, first) = match layout.pages.get(number) {
        Some(page) => (page.offset, page.first),
        None => (layout.end, layout.pages.last().map_or(0, |page| page.end)),
    };
    let packets = layout
        .packets
        .get(first..needed)
        .ok_or_else(|| damaged("the sound is shorter than its length"))?;
    let bytes = page(
        ogg::LAST,
        samples * COUNTED,
        layout.serial,
        number as u32 + 2,
        packets,
    )?;
    file.seek(SeekFrom::Start(offset))?;
    file.write_all(&bytes)?;
    let size = offset + bytes.len() as u64;
    file.set_len(size)?;
    Ok(size)
}

/// A file taken apart.
struct Parsed {
    serial: u32,
    skip: u64,
    start: Option<Time>,
    pages: Vec<PageAt>,
    packets: Vec<Vec<u8>>,
    /// The end of the last whole page.
    end: u64,
    /// Samples of sound.
    length: u64,
    /// Whether the writer finished it.
    finished: bool,
}

fn parse(bytes: &[u8]) -> io::Result<Parsed> {
    let mut at = 0;
    let mut next = |first: bool| -> Option<(usize, Page)> {
        let page = ogg::read_page(&bytes[at..])?;
        let starts = page.flags & ogg::FIRST != 0;
        let offset = at;
        at += page.length;
        (starts == first).then_some((offset, page))
    };
    let (_, head) = next(true).ok_or_else(|| damaged("not an Opus file"))?;
    let header = head.packets.first().map_or(&[][..], Vec::as_slice);
    if header.len() < 19 || !header.starts_with(b"OpusHead") || header[9] != 1 {
        return Err(damaged("not a mono Opus file"));
    }
    let skip = u64::from(u16::from_le_bytes([header[10], header[11]])) / COUNTED;
    let (_, tags) = next(false).ok_or_else(|| damaged("the file ends in its header"))?;
    let start = tags.packets.first().and_then(|tags| start_in(tags));

    let mut parsed = Parsed {
        serial: head.serial,
        skip,
        start,
        pages: Vec::new(),
        packets: Vec::new(),
        end: (head.length + tags.length) as u64,
        length: 0,
        finished: false,
    };
    // Up to the first page that is damaged or cut off, or another stream's.
    while let Some((offset, page)) = next(false).filter(|(_, page)| page.serial == head.serial) {
        let first = parsed.packets.len();
        parsed.finished = page.flags & ogg::LAST != 0;
        parsed.length = (page.position / COUNTED).saturating_sub(skip);
        parsed.end = (offset + page.length) as u64;
        parsed.packets.extend(page.packets);
        parsed.pages.push(PageAt {
            offset: offset as u64,
            first,
            end: parsed.packets.len(),
        });
        if parsed.finished {
            break;
        }
    }
    Ok(parsed)
}

/// The phrase's start in the comment header.
fn start_in(tags: &[u8]) -> Option<Time> {
    let mut rest = tags.strip_prefix(b"OpusTags")?;
    let number = |rest: &mut &[u8]| -> Option<usize> {
        let (number, after) = rest.split_first_chunk::<4>()?;
        *rest = after;
        Some(u32::from_le_bytes(*number) as usize)
    };
    let vendor = number(&mut rest)?;
    rest = rest.get(vendor..)?;
    for _ in 0..number(&mut rest)? {
        let length = number(&mut rest)?;
        let comment = rest.get(..length)?;
        rest = &rest[length..];
        if let Some(start) = comment.strip_prefix(START_COMMENT.as_bytes()) {
            return std::str::from_utf8(start).ok()?.parse().ok().map(Time);
        }
    }
    None
}

/// What the sound is for, which decides its rate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum For {
    /// The speech engine: 16 kHz.
    Text,
    /// A person's ears: 48 kHz, which every sound card plays.
    Playing,
}

impl For {
    pub fn rate(self) -> u32 {
        match self {
            For::Text => RATE,
            For::Playing => 48_000,
        }
    }
}

/// The sound of a saved phrase.
#[derive(Debug, Clone, PartialEq)]
pub struct Sound {
    /// Mono.
    pub samples: Vec<f32>,
    pub rate: u32,
    /// When the phrase began; `None` in a file Scribe didn't write.
    pub start: Option<Time>,
    /// Whether the phrase was finished. An unfinished file is readable too,
    /// up to its last whole page.
    pub finished: bool,
}

/// Reads a phrase's sound, also from a file that is still being written or
/// that a crash left unfinished.
pub fn read_phrase(path: &Path, purpose: For) -> io::Result<Sound> {
    let parsed = parse(&std::fs::read(path)?)?;
    let rate = purpose.rate();
    let mut decoder = Decoder::new(rate, Channels::Mono).map_err(opus_error)?;
    let scale = (rate / RATE) as usize;
    let length = (parsed.skip + parsed.length) as usize * scale;
    let mut samples = Vec::with_capacity(length + PACKET * scale);
    // The longest packet Opus allows: 120 ms.
    let mut packet_samples = vec![0.0_f32; rate as usize * 120 / 1000];
    for packet in &parsed.packets {
        let decoded = decoder
            .decode_float(packet, &mut packet_samples, false)
            .map_err(opus_error)?;
        samples.extend_from_slice(&packet_samples[..decoded]);
    }
    samples.truncate(length);
    samples.drain(..(parsed.skip as usize * scale).min(samples.len()));
    Ok(Sound {
        samples,
        rate,
        start: parsed.start,
        finished: parsed.finished,
    })
}

/// An unfinished file made whole.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Mended {
    pub start: Time,
    /// Samples of sound in it.
    pub length: u64,
    pub size: u64,
}

/// Which stretch of time a file holds.
pub(crate) struct Extent {
    pub start: Time,
    /// Samples of sound in it.
    pub length: u64,
    pub finished: bool,
}

pub(crate) fn extent(path: &Path) -> io::Result<Extent> {
    let parsed = parse(&std::fs::read(path)?)?;
    Ok(Extent {
        start: parsed.start.ok_or_else(|| damaged("no start time"))?,
        length: parsed.length,
        finished: parsed.finished,
    })
}

/// Whether a whole page of the stream is anywhere in `bytes`.
fn goes_on(bytes: &[u8], serial: u32) -> bool {
    bytes
        .windows(5)
        .enumerate()
        .filter(|(_, mark)| mark == b"OggS\0")
        .any(|(at, _)| ogg::read_page(&bytes[at..]).is_some_and(|page| page.serial == serial))
}

/// Finishes a file a crash left, after at most `longest` samples; one that
/// was finished stays as it is. `None` when there is no sound in it, so the
/// caller may remove it; a damaged one that may still hold sound is an error.
pub(crate) fn mend(path: &Path, longest: u64) -> io::Result<Option<Mended>> {
    let mut file: File = OpenOptions::new().read(true).write(true).open(path)?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    let parsed = match parse(&bytes) {
        Ok(parsed) => parsed,
        // Killed before the header was whole. A longer file that can't be
        // read is damaged, and stays: it may hold sound.
        Err(_) if bytes.len() < SHORTEST_WITH_SOUND => return Ok(None),
        Err(error) => return Err(error),
    };
    let length = parsed.length.min(longest);
    if parsed.length == 0 && goes_on(&bytes[parsed.end as usize..], parsed.serial) {
        return Err(damaged("its first sound can't be read, but more follows"));
    }
    if length == 0 {
        return Ok(None);
    }
    let start = parsed.start.ok_or_else(|| damaged("no start time"))?;
    let whole = parsed.finished && parsed.end == bytes.len() as u64;
    let size = if whole && length == parsed.length {
        parsed.end
    } else {
        let layout = Layout {
            serial: parsed.serial,
            skip: parsed.skip,
            pages: &parsed.pages,
            packets: &parsed.packets,
            end: parsed.end,
        };
        let size = close_at(&mut file, &layout, length)?;
        file.sync()?;
        size
    };
    Ok(Some(Mended {
        start,
        length,
        size,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    const START: Time = Time(1_798_495_140_123_456);

    /// Something with a shape, so that a shifted sample would show.
    fn sound(samples: usize) -> Vec<f32> {
        (0..samples)
            .map(|i| {
                let t = i as f32 / RATE as f32;
                let voice = (t * 180.0 * std::f32::consts::TAU).sin();
                voice * 0.3 * (1.0 + (t * 3.0).sin()) * 0.5
            })
            .collect()
    }

    fn writer(folder: &tempfile::TempDir) -> (PathBuf, OpusWriter) {
        let path = folder.path().join(format!("{}.opus", Uuid::new_v4()));
        let file = File::create_new(&path).unwrap();
        let writer = OpusWriter::create(Box::new(file), START, Uuid::new_v4()).unwrap();
        (path, writer)
    }

    fn likeness(a: &[f32], b: &[f32]) -> f32 {
        let length = a.len().min(b.len());
        let (a, b) = (&a[..length], &b[..length]);
        let sum = |x: &[f32], y: &[f32]| -> f32 { x.iter().zip(y).map(|(x, y)| x * y).sum() };
        sum(a, b) / (sum(a, a) * sum(b, b)).sqrt()
    }

    #[test]
    fn a_file_has_exactly_the_samples_that_went_in() {
        let folder = tempfile::tempdir().unwrap();
        for length in [1, 319, 320, 321, 7_999, 8_000, 8_001, 16_000, 400_000] {
            let (path, mut writer) = writer(&folder);
            let sound = sound(length);
            for piece in sound.chunks(777) {
                writer.push(piece).unwrap();
            }
            let size = writer.finish(length as u64).unwrap();
            assert_eq!(size, std::fs::metadata(&path).unwrap().len());
            let read = read_phrase(&path, For::Text).unwrap();
            assert_eq!(read.samples.len(), length);
            assert_eq!((read.start, read.finished), (Some(START), true));
            let playing = read_phrase(&path, For::Playing).unwrap();
            assert_eq!((playing.rate, playing.samples.len()), (48_000, 3 * length));
            if length >= 8_000 {
                let alike = likeness(&read.samples, &sound);
                assert!(alike > 0.999, "{length}: {alike}");
                // One sample to the side is less alike: nothing is shifted.
                assert!(alike > likeness(&read.samples[1..], &sound));
                assert!(alike > likeness(&read.samples, &sound[1..]));
            }
        }
    }

    #[test]
    fn a_phrase_can_end_anywhere_before_what_was_written() {
        let folder = tempfile::tempdir().unwrap();
        let sound = sound(100_000);
        for length in [1, 200, 7_895, 7_896, 7_897, 50_000, 95_800, 99_999] {
            let (path, mut writer) = writer(&folder);
            writer.push(&sound).unwrap();
            let size = writer.finish(length).unwrap();
            assert_eq!(size, std::fs::metadata(&path).unwrap().len());
            let read = read_phrase(&path, For::Text).unwrap();
            assert_eq!(read.samples.len() as u64, length);
            if length > 7_000 {
                assert!(likeness(&read.samples, &sound) > 0.999);
            }
        }
    }

    #[test]
    fn an_unfinished_file_is_readable_and_can_be_finished() {
        let folder = tempfile::tempdir().unwrap();
        let sound = sound(100_000);
        let (path, mut writer) = writer(&folder);
        writer.push(&sound).unwrap();
        let saved = writer.saved();
        // At most the last page, and what the encoder still holds.
        assert!(saved <= 100_000 && saved > 100_000 - 8_400, "{saved}");
        let read = read_phrase(&path, For::Text).unwrap();
        assert_eq!((read.samples.len() as u64, read.finished), (saved, false));
        drop(writer);

        // The last page only half there, as after a power cut.
        let bytes = std::fs::read(&path).unwrap();
        for cut in [0, 10, 700] {
            let cut_off = &bytes[..bytes.len() - cut];
            std::fs::write(&path, cut_off).unwrap();
            let mended = mend(&path, u64::MAX).unwrap().unwrap();
            assert_eq!(mended.start, START);
            assert_eq!(mended.size, std::fs::metadata(&path).unwrap().len());
            assert_eq!(mended.length, if cut == 0 { saved } else { saved - 8_000 });
            let read = read_phrase(&path, For::Text).unwrap();
            assert_eq!(read.samples.len() as u64, mended.length);
            assert!(read.finished && likeness(&read.samples, &sound) > 0.999);
            // Once more changes nothing.
            let before = std::fs::read(&path).unwrap();
            assert_eq!(mend(&path, u64::MAX).unwrap(), Some(mended));
            assert_eq!(std::fs::read(&path).unwrap(), before);
        }
    }

    #[test]
    fn a_file_without_sound_has_nothing_to_mend() {
        let folder = tempfile::tempdir().unwrap();
        let (path, _writer) = writer(&folder);
        assert_eq!(mend(&path, u64::MAX).unwrap(), None);
        let head = std::fs::read(&path).unwrap();
        for length in 0..head.len() {
            std::fs::write(&path, &head[..length]).unwrap();
            assert_eq!(mend(&path, u64::MAX).unwrap(), None);
        }
    }

    /// Another program's view of our files.
    #[test]
    fn the_file_is_an_ordinary_ogg_opus_file() {
        let folder = tempfile::tempdir().unwrap();
        let (path, mut writer) = writer(&folder);
        writer.push(&sound(30_000)).unwrap();
        writer.finish(30_000).unwrap();
        let mut reader = ::ogg::PacketReader::new(File::open(&path).unwrap());
        let head = reader.read_packet_expected().unwrap();
        assert!(head.first_in_stream() && head.data.starts_with(b"OpusHead\x01\x01"));
        let skip = u16::from_le_bytes([head.data[10], head.data[11]]);
        let tags = reader.read_packet_expected().unwrap();
        assert!(tags.last_in_page() && tags.data.starts_with(b"OpusTags"));
        let (mut samples, mut last) = (0, 0);
        while let Some(packet) = reader.read_packet().unwrap() {
            samples += opus::packet::get_nb_samples(&packet.data, 48_000).unwrap() as u64;
            if packet.last_in_page() && !packet.last_in_stream() {
                assert_eq!(packet.absgp_page(), samples);
            }
            last = packet.absgp_page();
        }
        assert_eq!(last, u64::from(skip) + 3 * 30_000);
        assert!(samples >= last && samples - last < 960);
    }
}
