//! The disk, as far as saving phrases needs it. [`RealDisk`] is the real one;
//! tests use one that fills up.

use std::{
    fs::{self, File, OpenOptions},
    io::{self, Seek, Write},
    path::Path,
};

/// A file being written.
pub trait DiskFile: Write + Seek + Send {
    /// Cuts the file off after `size` bytes.
    fn set_len(&mut self, size: u64) -> io::Result<()>;
    /// Waits until what was written is on the disk itself.
    fn sync(&mut self) -> io::Result<()>;
}

impl DiskFile for File {
    fn set_len(&mut self, size: u64) -> io::Result<()> {
        File::set_len(self, size)
    }

    fn sync(&mut self) -> io::Result<()> {
        self.sync_data()
    }
}

pub trait Disk: Send + Sync {
    /// Makes a new file, and the folder it goes in.
    fn create(&self, path: &Path) -> io::Result<Box<dyn DiskFile>>;
    fn remove(&self, path: &Path) -> io::Result<()>;
    /// Free bytes where the phrases go; `None` when that can't be told.
    fn free(&self) -> Option<u64>;
}

type FreeSpace = Box<dyn Fn() -> Option<u64> + Send + Sync>;

pub struct RealDisk {
    free: FreeSpace,
}

impl RealDisk {
    /// `free` tells the free bytes on the drive. scribe-core already asks
    /// Windows for that, so this crate doesn't do it a second time.
    pub fn new(free: impl Fn() -> Option<u64> + Send + Sync + 'static) -> Self {
        Self {
            free: Box::new(free),
        }
    }
}

impl Disk for RealDisk {
    fn create(&self, path: &Path) -> io::Result<Box<dyn DiskFile>> {
        if let Some(folder) = path.parent() {
            fs::create_dir_all(folder)?;
        }
        let file = OpenOptions::new().write(true).create_new(true).open(path)?;
        Ok(Box::new(file))
    }

    fn remove(&self, path: &Path) -> io::Result<()> {
        fs::remove_file(path)
    }

    fn free(&self) -> Option<u64> {
        (self.free)()
    }
}

/// How much room is left, with the limits of the plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Space {
    Enough,
    /// Under 20 GB: worth a warning.
    Low,
    /// Under 5 GB: a phrase's sound should go once its text is there.
    TextOnly,
    /// Under 1 GB: nothing more is recorded.
    Full,
}

impl Space {
    pub fn of(free: Option<u64>) -> Self {
        const GB: u64 = 1_000_000_000;
        match free {
            Some(free) if free < GB => Space::Full,
            Some(free) if free < 5 * GB => Space::TextOnly,
            Some(free) if free < 20 * GB => Space::Low,
            _ => Space::Enough,
        }
    }
}

/// Whether a small file can be written in `folder` at all. Asked before the
/// microphone is opened again after a phrase could not be saved.
pub(crate) fn can_write(disk: &dyn Disk, folder: &Path) -> bool {
    let path = folder.join(format!("{}.tmp", uuid::Uuid::new_v4()));
    let written = disk.create(&path).and_then(|mut file| {
        file.write_all(&[0; 64 * 1024])?;
        file.sync()
    });
    let removed = disk.remove(&path);
    written.and(removed).is_ok()
}
