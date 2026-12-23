//! Pictures of a page: an agent's screenshots (`<data>/apps/shots/<tab>-<n>.png`, beside the app
//! tabs') and the crops comments carry (`<data>/comments/c-<pid>-<n>.png`, the core's to take).

use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

use image::ImageEncoder as _;

use crate::command::Rect;

/// Screenshots kept per tab.
const KEPT: u64 = 32;
const MAX_AGE: Duration = Duration::from_secs(24 * 60 * 60);
/// A crop's longer side, and what it shows around the pick (logical px).
const CROP_SIDE: u32 = 1024;
const CROP_MARGIN: f32 = 24.0;

pub fn shots_dir(data: &Path) -> PathBuf {
    data.join("apps").join("shots")
}

pub fn crops_dir(data: &Path) -> PathBuf {
    data.join("comments")
}

/// `rect` (logical px; None: all) in whole px of a frame, clipped to it. None: outside.
pub fn frame_rect(rect: Option<Rect>, scale: f32, (width, height): (u32, u32)) -> Option<[u32; 4]> {
    let r = rect.unwrap_or(Rect { x: 0.0, y: 0.0, w: width as f32 / scale, h: height as f32 / scale });
    let edge = |v: f32, max: u32| (v * scale).round().clamp(0.0, max as f32) as u32;
    let (x0, y0, x1, y1) = (edge(r.x, width), edge(r.y, height), edge(r.x + r.w, width), edge(r.y + r.h, height));
    (x1 > x0 && y1 > y0).then(|| [x0, y0, x1 - x0, y1 - y0])
}

/// What a pick's crop shows.
pub fn with_margin([x, y, w, h]: [f32; 4]) -> Rect {
    let (x0, y0) = ((x - CROP_MARGIN).max(0.0), (y - CROP_MARGIN).max(0.0));
    Rect { x: x0, y: y0, w: x + w + CROP_MARGIN - x0, h: y + h + CROP_MARGIN - y0 }
}

/// BGRA rows as a PNG file for this user only, whole or not at all. Its bytes.
fn write(path: &Path, mut pixels: Vec<u8>, (width, height): (u32, u32), side_max: u32) -> io::Result<usize> {
    for px in pixels.as_chunks_mut::<4>().0 {
        *px = [px[2], px[1], px[0], 255];
    }
    let mut picture = image::RgbaImage::from_raw(width, height, pixels).ok_or_else(|| io::Error::other("a frame of another size"))?;
    let long = width.max(height);
    if long > side_max {
        let scaled = |v: u32| (u64::from(v) * u64::from(side_max) / u64::from(long)).max(1) as u32;
        picture = image::imageops::thumbnail(&picture, scaled(width), scaled(height));
    }
    let mut png = Vec::new();
    image::codecs::png::PngEncoder::new(&mut png).write_image(&picture, picture.width(), picture.height(), image::ExtendedColorType::Rgba8).map_err(io::Error::other)?;
    let tmp = path.with_extension("png.tmp");
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let written = options.open(&tmp).and_then(|mut f| f.write_all(&png)).and_then(|()| std::fs::rename(&tmp, path));
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    written.map(|()| png.len())
}

/// The tab's `n`th screenshot. The file and its bytes. None: called off, and there is no file.
pub fn write_shot(dir: &Path, tab_id: u64, n: u64, pixels: Vec<u8>, size: (u32, u32), called_off: &AtomicBool) -> io::Result<Option<(PathBuf, usize)>> {
    let file = |n: u64| dir.join(format!("{tab_id}-{n}.png"));
    if called_off.load(Ordering::SeqCst) {
        return Ok(None);
    }
    std::fs::create_dir_all(dir)?;
    let bytes = write(&file(n), pixels, size, u32::MAX)?;
    if called_off.load(Ordering::SeqCst) {
        std::fs::remove_file(file(n))?;
        return Ok(None);
    }
    if let Some(old) = n.checked_sub(KEPT) {
        let _ = std::fs::remove_file(file(old));
    }
    Ok(Some((file(n), bytes)))
}

/// A comment's crop: the core takes only this name, from this folder.
pub fn write_crop(dir: &Path, n: u64, pixels: Vec<u8>, size: (u32, u32)) -> io::Result<PathBuf> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(dir)?;
    let path = dir.join(format!("c-{}-{n}.png", std::process::id()));
    write(&path, pixels, size, CROP_SIDE)?;
    Ok(path)
}

/// Removes screenshots nobody will read any more, and the crops of processes that are gone.
pub fn prune(data: &Path, now: SystemTime) {
    let old = |entry: &std::fs::DirEntry| entry.metadata().and_then(|m| m.modified()).is_ok_and(|t| now.duration_since(t).is_ok_and(|age| age > MAX_AGE));
    let files = |dir: PathBuf| std::fs::read_dir(dir).into_iter().flatten().flatten().filter_map(|e| Some((e.file_name().into_string().ok()?, e)));
    for (name, entry) in files(shots_dir(data)) {
        if old(&entry) && (name.ends_with(".png") || name.ends_with(".png.tmp")) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    for (name, entry) in files(crops_dir(data)) {
        let pid = name.strip_prefix("c-").and_then(|n| n.split_once('-')).filter(|(_, n)| n.ends_with(".png") || n.ends_with(".png.tmp")).and_then(|(pid, _)| pid.parse::<i32>().ok());
        // (where nothing tells whether a process is there: another one's that is as old as such a screenshot)
        let gone = |pid: i32| if cfg!(unix) { !alive(pid) } else { pid.unsigned_abs() != std::process::id() && old(&entry) };
        if pid.is_some_and(|pid| pid > 0 && gone(pid)) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

#[cfg(unix)]
fn alive(pid: i32) -> bool {
    // SAFETY: signal 0 only asks
    unsafe { libc::kill(pid, 0) == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM) }
}

#[cfg(not(unix))]
fn alive(_: i32) -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rects_are_whole_px_inside_the_frame() {
        let rect = |x, y, w, h| frame_rect(Some(Rect { x, y, w, h }), 2.0, (200, 100));
        assert_eq!(frame_rect(None, 2.0, (201, 100)), Some([0, 0, 201, 100]));
        assert_eq!(rect(1.2, 0.0, 10.0, 5.0), Some([2, 0, 20, 10]));
        assert_eq!(rect(-5.0, 40.0, 1000.0, 1000.0), Some([0, 80, 200, 20]));
        for outside in [rect(100.0, 0.0, 5.0, 5.0), rect(0.0, -9.0, 5.0, 5.0), rect(f32::NAN, 0.0, 5.0, 5.0)] {
            assert_eq!(outside, None);
        }
        assert_eq!(with_margin([10.0, 100.0, 5.0, 5.0]), Rect { x: 0.0, y: 76.0, w: 39.0, h: 53.0 });
    }

    #[test]
    fn files_hold_the_pixels_and_do_not_pile_up() {
        let data = tempfile::tempdir().unwrap();
        let shots = shots_dir(data.path());
        let on = AtomicBool::new(false);
        for n in 1..=KEPT + 2 {
            write_shot(&shots, 7, n, vec![1, 2, 3, 0, 4, 5, 6, 255], (2, 1), &on).unwrap();
        }
        let (path, bytes) = write_shot(&shots, 7, KEPT + 3, vec![1, 2, 3, 0, 4, 5, 6, 255], (2, 1), &on).unwrap().unwrap();
        assert_eq!(bytes as u64, path.metadata().unwrap().len());
        assert_eq!(image::open(&path).unwrap().to_rgba8().into_raw(), [3, 2, 1, 255, 6, 5, 4, 255]);
        let count = |dir: &Path| std::fs::read_dir(dir).unwrap().count() as u64;
        assert_eq!(count(&shots), KEPT);

        let crops = crops_dir(data.path());
        let crop = write_crop(&crops, 1, vec![9; 3000 * 30 * 4], (3000, 30)).unwrap();
        assert_eq!(image::image_dimensions(&crop).unwrap(), (1024, 10));
        std::fs::write(crops.join("c-999999999-1.png"), "").unwrap();
        prune(data.path(), SystemTime::now() + MAX_AGE + Duration::from_secs(60));
        assert_eq!((count(&shots), count(&crops)), (0, 1), "this process's crop stays");
        assert!(write_shot(&crop, 1, 1, vec![0; 4], (1, 1), &on).is_err());
        assert!(write_shot(&shots, 8, 1, vec![0; 4], (1, 1), &AtomicBool::new(true)).unwrap().is_none() && !shots.join("8-1.png").exists());
    }
}
