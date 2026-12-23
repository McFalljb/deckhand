//! app_screenshot's files: `<data>/apps/shots/<tab>-<n>.png`, the last few of a tab, none older
//! than a day (an agent reads its file right after the reply). And the picture a comment on a box carries.

use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use image::ImageEncoder as _;

/// Screenshots kept per tab.
const KEPT: u64 = 32;
const MAX_AGE: Duration = Duration::from_secs(24 * 60 * 60);
/// The longer side of a comment's picture (COMMENT_CROP_SIDE, src/core/comments.odin).
const CROP_SIDE: u32 = 1024;

pub fn dir(data: &Path) -> PathBuf {
    data.join("apps").join("shots")
}

/// Whether nobody waits for a file any more. A file appears only under its lock, so one that is
/// called off is not there, whenever its writer gets to it.
#[derive(Clone, Default)]
pub struct CalledOff(Arc<Mutex<bool>>);

impl CalledOff {
    fn lock(&self) -> MutexGuard<'_, bool> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn check(&self) -> io::Result<MutexGuard<'_, bool>> {
        let off = self.lock();
        if *off { Err(io::Error::other("nobody waits for it")) } else { Ok(off) }
    }
}

/// A screenshot on its way. Dropped, it is called off and leaves no file; [`Shot::done`] keeps it.
pub struct Shot {
    pub n: u64,
    pub request_id: u64,
    pub deadline: Instant,
    /// None: it stays
    path: Option<PathBuf>,
    pub off: CalledOff,
}

impl Shot {
    pub fn new(dir: &Path, tab_id: u64, n: u64, request_id: u64, deadline: Instant) -> Self {
        Self { n, request_id, deadline, path: Some(file(dir, tab_id, n)), off: CalledOff::default() }
    }

    /// Its file, if one was written, stays.
    pub fn done(mut self) {
        self.path = None;
    }
}

impl Drop for Shot {
    fn drop(&mut self) {
        let mut off = self.off.lock();
        *off = true;
        if let Some(path) = &self.path {
            let _ = std::fs::remove_file(path);
        }
    }
}

fn file(dir: &Path, tab_id: u64, n: u64) -> PathBuf {
    dir.join(format!("{tab_id}-{n}.png"))
}

/// Writes the tab's `n`th screenshot from BGRA rows, whole or not at all, for this user only, unless
/// it is called off. The file and its bytes.
pub fn write(dir: &Path, tab_id: u64, n: u64, mut pixels: Vec<u8>, (width, height): (u32, u32), off: &CalledOff) -> io::Result<(PathBuf, usize)> {
    drop(off.check()?);
    for px in pixels.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
    }
    let mut png = Vec::with_capacity(pixels.len() / 4);
    image::codecs::png::PngEncoder::new(&mut png).write_image(&pixels, width, height, image::ExtendedColorType::Rgba8).map_err(io::Error::other)?;
    drop(off.check()?);
    std::fs::create_dir_all(dir)?;
    let (path, tmp) = (file(dir, tab_id, n), dir.join(format!("{tab_id}-{n}.png.tmp")));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let written = options.open(&tmp).and_then(|mut f| f.write_all(&png)).and_then(|()| {
        let _off = off.check()?;
        std::fs::rename(&tmp, &path)
    });
    if let Err(e) = written {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    if let Some(old) = n.checked_sub(KEPT) {
        let _ = std::fs::remove_file(file(dir, tab_id, old));
    }
    Ok((path, png.len()))
}

/// A comment's picture, from BGRA rows. The core takes only this name, from this folder, and has the file
/// from then on. (`a`: the crops of web pages are numbered by themselves, in the same process.)
pub fn write_crop(data: &Path, n: u64, mut pixels: Vec<u8>, (width, height): (u32, u32)) -> io::Result<PathBuf> {
    for px in pixels.as_chunks_mut::<4>().0 {
        *px = [px[2], px[1], px[0], 255];
    }
    let mut picture = image::RgbaImage::from_raw(width, height, pixels).ok_or_else(|| io::Error::other("a frame of another size"))?;
    let long = width.max(height);
    if long > CROP_SIDE {
        let scaled = |v: u32| (u64::from(v) * u64::from(CROP_SIDE) / u64::from(long)).max(1) as u32;
        picture = image::imageops::thumbnail(&picture, scaled(width), scaled(height));
    }
    let dir = data.join("comments");
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(&dir)?;
    let path = dir.join(format!("c-{}-a{n}.png", std::process::id()));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut png = io::Cursor::new(Vec::new());
    picture.write_to(&mut png, image::ImageFormat::Png).map_err(io::Error::other)?;
    let written = options.open(&path).and_then(|mut f| f.write_all(png.get_ref()));
    if let Err(e) = written {
        let _ = std::fs::remove_file(&path);
        return Err(e);
    }
    Ok(path)
}

/// Removes the screenshots nobody will read any more.
pub fn prune(dir: &Path, now: SystemTime) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let ours = name.to_str().is_some_and(|n| n.ends_with(".png") || n.ends_with(".png.tmp"));
        let old = entry.metadata().and_then(|m| m.modified()).is_ok_and(|t| now.duration_since(t).is_ok_and(|age| age > MAX_AGE));
        if ours && old {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_hold_the_pixels_and_do_not_pile_up() {
        let data = tempfile::tempdir().unwrap();
        let dir = dir(data.path());
        for n in 1..=KEPT + 3 {
            write(&dir, 7, n, vec![1, 2, 3, 255, 4, 5, 6, 255], (2, 1), &CalledOff::default()).unwrap();
        }
        let (path, bytes) = write(&dir, 8, 1, vec![1, 2, 3, 255, 4, 5, 6, 255], (2, 1), &CalledOff::default()).unwrap();
        assert_eq!(bytes as u64, path.metadata().unwrap().len());
        assert_eq!(image::open(&path).unwrap().to_rgba8().into_raw(), [3, 2, 1, 255, 6, 5, 4, 255]);
        let count = || std::fs::read_dir(&dir).unwrap().count() as u64;
        assert_eq!(count(), KEPT + 1);
        std::fs::write(dir.join("notes.txt"), "").unwrap();
        prune(&dir, SystemTime::now());
        assert_eq!(count(), KEPT + 2);
        prune(&dir, SystemTime::now() + MAX_AGE + Duration::from_secs(60));
        assert_eq!(count(), 1, "only what is not ours");
        assert!(write(&dir.join("notes.txt"), 1, 1, vec![0; 4], (1, 1), &CalledOff::default()).is_err());
    }

    // Called off before, while or after it is written: no file. Done: it stays.
    #[test]
    fn a_screenshot_nobody_waits_for_leaves_no_file() {
        let data = tempfile::tempdir().unwrap();
        let dir = dir(data.path());
        let shot = |n| Shot::new(&dir, 7, n, 1, Instant::now());
        let save = |n, off: &CalledOff| write(&dir, 7, n, vec![9; 256 * 256 * 4], (256, 256), off);
        let files = || std::fs::read_dir(&dir).map_or(0, |d| d.count());
        let before = shot(1);
        let off = before.off.clone();
        drop(before);
        assert!(save(1, &off).is_err());
        let after = shot(2);
        save(2, &after.off).unwrap();
        assert_eq!(files(), 1);
        drop(after);
        assert_eq!(files(), 0);
        for n in 3..60 {
            let shot = shot(n);
            let off = shot.off.clone();
            std::thread::scope(|s| {
                s.spawn(|| save(n, &off));
                std::thread::sleep(Duration::from_micros(n * 40));
                drop(shot);
            });
            assert_eq!(files(), 0, "{n}");
        }
        let kept = shot(90);
        save(90, &kept.off).unwrap();
        kept.done();
        assert!(file(&dir, 7, 90).exists());
    }
}
