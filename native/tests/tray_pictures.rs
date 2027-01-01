//! The golden pictures of the tray icon (`src/tray_picture.rs`): one sheet
//! for a dark taskbar and one for a light one, each with the icon at every
//! size Windows asks for from 100 to 400 percent, as big as it is on screen
//! and, below, six times larger, against
//! `native/tests/tray-goldens/<sheet>.png`. The `-marks` sheets have one row
//! for each mark of all-day listening, at the sizes of 100 to 200 percent.
//!
//! Refresh with `SCRIBE_TRAY_GOLDENS=1 cargo test --test tray_pictures`,
//! then look at the pictures before committing them. A failure writes the
//! picture to `target/tray-golden-diffs`.

use std::path::{Path, PathBuf};

use scribe_core::ambient::shown::Mark;
use scribe_native::tray_picture::{Look, draw};

/// Floating point may round the edge of a curve one step differently on
/// another processor.
const CHANNEL_TOLERANCE: u8 = 2;
/// The small icon at 100, 125, 150, 175, 200, 250, 300, 350 and 400 percent.
const SIZES: [u32; 9] = [16, 20, 24, 28, 32, 40, 48, 56, 64];
const MARKS: [Mark; 6] = [
    Mark::Listening,
    Mark::Paused,
    Mark::Away,
    Mark::Answer,
    Mark::Problem,
    Mark::Recording,
];
const ZOOM: u32 = 6;
const GAP: u32 = 12;
const SHEETS: [(&str, bool, [u8; 3]); 2] = [
    ("dark-taskbar", false, [0x1c, 0x20, 0x28]),
    ("light-taskbar", true, [0xee, 0xf1, 0xf6]),
];

struct Picture {
    width: u32,
    height: u32,
    rgb: Vec<u8>,
}

impl Picture {
    fn new(width: u32, height: u32, color: [u8; 3]) -> Self {
        Self {
            width,
            height,
            rgb: color.repeat((width * height) as usize),
        }
    }

    /// Lays the icon over the picture, each of its pixels `zoom` wide.
    fn place(&mut self, look: Look, (left, top): (u32, u32), zoom: u32) {
        let rgba = draw(look);
        for y in 0..look.size * zoom {
            for x in 0..look.size * zoom {
                let from = ((y / zoom * look.size + x / zoom) * 4) as usize;
                let to = (((top + y) * self.width + left + x) * 3) as usize;
                let alpha = f32::from(rgba[from + 3]) / 255.0;
                for channel in 0..3 {
                    let over = f32::from(rgba[from + channel]) * alpha;
                    let under = f32::from(self.rgb[to + channel]) * (1.0 - alpha);
                    self.rgb[to + channel] = (over + under).round() as u8;
                }
            }
        }
    }

    fn write(&self, path: &Path) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let file = std::fs::File::create(path).unwrap();
        let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), self.width, self.height);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        encoder
            .write_header()
            .unwrap()
            .write_image_data(&self.rgb)
            .unwrap();
    }

    fn read(path: &Path) -> Result<Picture, String> {
        let file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut decoder = png::Decoder::new(std::io::BufReader::new(file));
        decoder.set_transformations(png::Transformations::normalize_to_color8());
        let mut reader = decoder.read_info().map_err(|e| e.to_string())?;
        let mut buffer = vec![0; reader.output_buffer_size().ok_or("too large")?];
        let info = reader.next_frame(&mut buffer).map_err(|e| e.to_string())?;
        buffer.truncate(info.buffer_size());
        Ok(Picture {
            width: info.width,
            height: info.height,
            rgb: buffer,
        })
    }
}

fn sheet(light_taskbar: bool, taskbar: [u8; 3]) -> Picture {
    let largest = SIZES[SIZES.len() - 1];
    let width = GAP + SIZES.iter().map(|size| size * ZOOM + GAP).sum::<u32>();
    let mut sheet = Picture::new(width, GAP * 3 + largest * (1 + ZOOM), taskbar);
    let mut left = GAP;
    for size in SIZES {
        let look = Look::new(size, light_taskbar, Mark::None);
        sheet.place(look, (left, GAP), 1);
        sheet.place(look, (left, GAP * 2 + largest), ZOOM);
        left += size * ZOOM + GAP;
    }
    sheet
}

fn marks_sheet(light_taskbar: bool, taskbar: [u8; 3]) -> Picture {
    let sizes = &SIZES[..5];
    let largest = sizes[sizes.len() - 1];
    let row = largest * ZOOM + GAP;
    let width = GAP
        + sizes
            .iter()
            .map(|size| size * (ZOOM + 1) + GAP * 2)
            .sum::<u32>();
    let mut sheet = Picture::new(width, GAP + row * MARKS.len() as u32, taskbar);
    for (mark, top) in MARKS.into_iter().zip((GAP..).step_by(row as usize)) {
        let mut left = GAP;
        for &size in sizes {
            let look = Look::new(size, light_taskbar, mark);
            sheet.place(look, (left, top), 1);
            sheet.place(look, (left + size + GAP, top), ZOOM);
            left += size * (ZOOM + 1) + GAP * 2;
        }
    }
    sheet
}

fn goldens() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/tray-goldens")
}

fn diffs() -> PathBuf {
    std::env::var_os("SCRIBE_GOLDEN_DIFFS")
        .map(PathBuf::from)
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("target/tray-golden-diffs"))
}

fn check(name: &str, actual: &Picture) -> Option<String> {
    let path = goldens().join(format!("{name}.png"));
    if std::env::var("SCRIBE_TRAY_GOLDENS").is_ok_and(|u| u == "1") {
        actual.write(&path);
        return None;
    }
    let problem = match Picture::read(&path) {
        Err(error) => error,
        Ok(golden) if (golden.width, golden.height) != (actual.width, actual.height) => {
            "the size changed".into()
        }
        Ok(golden) => {
            let different = golden
                .rgb
                .iter()
                .zip(&actual.rgb)
                .filter(|(golden, actual)| golden.abs_diff(**actual) > CHANNEL_TOLERANCE)
                .count();
            if different == 0 {
                return None;
            }
            format!("{different} channels differ")
        }
    };
    actual.write(&diffs().join(format!("{name}-actual.png")));
    Some(format!("{name}: {problem}"))
}

#[test]
fn the_icon_matches_its_golden_pictures() {
    let failures: Vec<String> = SHEETS
        .iter()
        .flat_map(|(name, light, taskbar)| {
            [
                check(name, &sheet(*light, *taskbar)),
                check(&format!("{name}-marks"), &marks_sheet(*light, *taskbar)),
            ]
        })
        .flatten()
        .collect();
    assert!(
        failures.is_empty(),
        "{}\nThe pictures are in {}; if the change is meant, refresh with SCRIBE_TRAY_GOLDENS=1",
        failures.join("\n"),
        diffs().display()
    );
}

/// How much of the pixel the microphone covers, 0 to 255.
fn alpha(picture: &[u8], look: Look, x: u32, y: u32) -> u8 {
    picture[((y * look.size + x) * 4 + 3) as usize]
}

/// Every size, not only the ones Windows asks for today: across the middle
/// of the capsule and of the foot, a pixel is all microphone or all taskbar.
/// One in between is what makes a small icon look out of focus.
#[test]
fn the_straight_edges_are_on_whole_pixels_at_every_size() {
    for size in scribe_native::tray_picture::SIZES {
        let look = Look::new(size, false, Mark::None);
        let picture = draw(look);
        let row = |y: u32| -> Vec<u8> { (0..size).map(|x| alpha(&picture, look, x, y)).collect() };
        // A little above the arms of the cup, only the capsule is there.
        let capsule = row(size * 6 / 20);
        assert!(
            capsule.iter().all(|a| matches!(a, 0 | 255)),
            "the capsule's sides at {size}: {capsule:?}"
        );
        assert!(capsule.contains(&255), "no capsule at {size}");
        // Down the stem: the foot's top and bottom.
        let covered =
            |x: u32| -> Vec<u8> { (0..size).map(|y| alpha(&picture, look, x, y)).collect() };
        let first = capsule.iter().position(|a| *a == 255).unwrap() as u32;
        let last = capsule.iter().rposition(|a| *a == 255).unwrap() as u32;
        let middle = (first + last) / 2;
        let foot: Vec<u8> = covered(middle).split_off(size as usize * 16 / 20);
        assert!(
            foot.iter().all(|a| matches!(a, 0 | 255)),
            "the foot at {size}: {foot:?}"
        );
    }
}

/// The picture is the same left and right of its middle, and fills its
/// square: a gap would make it smaller than the icons beside it.
#[test]
fn the_icon_is_even_and_fills_its_square() {
    for size in scribe_native::tray_picture::SIZES {
        let look = Look::new(size, true, Mark::None);
        let picture = draw(look);
        let columns: Vec<u32> = (0..size)
            .filter(|x| (0..size).any(|y| alpha(&picture, look, *x, y) > 0))
            .collect();
        let rows = (0..size)
            .filter(|y| (0..size).any(|x| alpha(&picture, look, x, *y) > 0))
            .count() as u32;
        let (left, right) = (columns[0], columns[columns.len() - 1]);
        for y in 0..size {
            for x in left..=right {
                assert_eq!(
                    alpha(&picture, look, x, y),
                    alpha(&picture, look, left + right - x, y),
                    "at {size}: {x},{y}"
                );
            }
        }
        assert!(rows * 10 >= size * 8, "{rows} of {size} rows");
    }
}

#[test]
fn a_size_windows_never_asks_for_is_brought_to_the_nearest_drawn_one() {
    assert_eq!(Look::new(0, false, Mark::None).size, 16);
    assert_eq!(Look::new(256, false, Mark::None).size, 64);
    assert_eq!(draw(Look::new(256, false, Mark::None)).len(), 64 * 64 * 4);
}

fn pixels(picture: &[u8]) -> impl Iterator<Item = &[u8; 4]> {
    picture.as_chunks::<4>().0.iter()
}

/// Every mark is there at every size, in its own color, touches the corner
/// and leaves most of the microphone; and no two are alike without color.
#[test]
fn every_mark_has_a_shape_of_its_own_at_every_size() {
    for light in [false, true] {
        for size in scribe_native::tray_picture::SIZES {
            let plain = draw(Look::new(size, light, Mark::None));
            let mut shapes = Vec::new();
            for mark in MARKS {
                let picture = draw(Look::new(size, light, mark));
                let ink = &plain[..3];
                let is_mark = |pixel: &[u8; 4]| pixel[3] > 0 && &pixel[..3] != ink;
                let covered = pixels(&picture).filter(|p| is_mark(p)).count() as u32;
                assert!(covered * 16 >= size * size, "{mark:?} at {size}: {covered}");
                let left = |picture: &[u8]| -> u32 {
                    let plain = pixels(picture).filter(|p| &p[..3] == ink);
                    plain.map(|p| u32::from(p[3])).sum()
                };
                let share = left(&picture) as f32 / left(&plain) as f32;
                assert!(share > 0.45, "{mark:?} at {size} leaves {share}");
                let last_row = (size * (size - 1) * 4) as usize;
                assert!(pixels(&picture[last_row..]).any(is_mark));
                let shape: Vec<u8> = pixels(&picture)
                    .map(|p| if is_mark(p) { p[3] } else { 0 })
                    .collect();
                shapes.push((mark, shape));
            }
            for (at, (mark, shape)) in shapes.iter().enumerate() {
                for (other, their) in &shapes[at + 1..] {
                    let pairs = shape.iter().zip(their);
                    let different = pairs.filter(|(a, b)| a.abs_diff(**b) > 127).count() as u32;
                    assert!(
                        different * 40 >= size * size,
                        "{mark:?} and {other:?} at {size}: {different}"
                    );
                }
            }
        }
    }
}
