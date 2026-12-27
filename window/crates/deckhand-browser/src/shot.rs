//! Pictures of a page: an agent's screenshots (`<data>/apps/shots/<tab>-<n>.png`, beside the app tabs'), and those that
//! comments carry.

use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

use base64::{Engine as _, engine::general_purpose::STANDARD as BASE64};
use deckhand_protocol::id::TabId;
use image::ImageEncoder as _;

/// x, y, width, height (logical px)
pub type Rect = [f32; 4];

/// Screenshots kept per tab.
const KEPT: u64 = 32;
const MAX_AGE: Duration = Duration::from_secs(24 * 60 * 60);
/// A crop's longer side, and what it shows around the pick (logical px).
const CROP_SIDE: u32 = 1024;
const CROP_MARGIN: f32 = 24.0;

pub fn shots_dir(data: &Path) -> PathBuf {
    data.join("apps").join("shots")
}

/// `rect` (logical px; None: all) in whole px of a frame, clipped to it. None: outside.
pub fn frame_rect(rect: Option<Rect>, scale: f32, (width, height): (u32, u32)) -> Option<[u32; 4]> {
    let [x, y, w, h] = rect.unwrap_or([0.0, 0.0, width as f32 / scale, height as f32 / scale]);
    let edge = |v: f32, max: u32| (v * scale).round().clamp(0.0, max as f32) as u32;
    let (x0, y0, x1, y1) = (edge(x, width), edge(y, height), edge(x + w, width), edge(y + h, height));
    (x1 > x0 && y1 > y0).then(|| [x0, y0, x1 - x0, y1 - y0])
}

/// What a pick's crop shows.
pub fn with_margin([x, y, w, h]: Rect) -> Rect {
    let (x0, y0) = ((x - CROP_MARGIN).max(0.0), (y - CROP_MARGIN).max(0.0));
    [x0, y0, x + w + CROP_MARGIN - x0, y + h + CROP_MARGIN - y0]
}

/// BGRA rows as a PNG, no side longer than `side_max`.
fn png(mut pixels: Vec<u8>, (width, height): (u32, u32), side_max: u32) -> io::Result<Vec<u8>> {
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
    Ok(png)
}

/// The PNG as a file for this user only, whole or not at all.
fn write(path: &Path, png: &[u8]) -> io::Result<()> {
    let tmp = path.with_extension("png.tmp");
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let written = options.open(&tmp).and_then(|mut f| f.write_all(png)).and_then(|()| std::fs::rename(&tmp, path));
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    written
}

/// The tab's `n`th screenshot. The file and its bytes. None: called off, and there is no file.
pub fn write_shot(dir: &Path, tab: TabId, n: u64, pixels: Vec<u8>, size: (u32, u32), called_off: &AtomicBool) -> io::Result<Option<(PathBuf, usize)>> {
    let file = |n: u64| dir.join(format!("{tab}-{n}.png"));
    if called_off.load(Ordering::SeqCst) {
        return Ok(None);
    }
    std::fs::create_dir_all(dir)?;
    let png = png(pixels, size, u32::MAX)?;
    write(&file(n), &png)?;
    if called_off.load(Ordering::SeqCst) {
        std::fs::remove_file(file(n))?;
        return Ok(None);
    }
    if let Some(old) = n.checked_sub(KEPT) {
        let _ = std::fs::remove_file(file(old));
    }
    Ok(Some((file(n), png.len())))
}

/// A comment's picture: a PNG, in base64.
pub fn crop(pixels: Vec<u8>, size: (u32, u32)) -> io::Result<String> {
    png(pixels, size, CROP_SIDE).map(|png| BASE64.encode(png))
}

/// Removes screenshots nobody will read any more.
pub fn prune(data: &Path, now: SystemTime) {
    let old = |entry: &std::fs::DirEntry| entry.metadata().and_then(|m| m.modified()).is_ok_and(|t| now.duration_since(t).is_ok_and(|age| age > MAX_AGE));
    for entry in std::fs::read_dir(shots_dir(data)).into_iter().flatten().flatten() {
        let ours = entry.file_name().to_str().is_some_and(|name| name.ends_with(".png") || name.ends_with(".png.tmp"));
        if ours && old(&entry) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rects_are_whole_px_inside_the_frame() {
        let rect = |x, y, w, h| frame_rect(Some([x, y, w, h]), 2.0, (200, 100));
        assert_eq!(frame_rect(None, 2.0, (201, 100)), Some([0, 0, 201, 100]));
        assert_eq!(rect(1.2, 0.0, 10.0, 5.0), Some([2, 0, 20, 10]));
        assert_eq!(rect(-5.0, 40.0, 1000.0, 1000.0), Some([0, 80, 200, 20]));
        for outside in [rect(100.0, 0.0, 5.0, 5.0), rect(0.0, -9.0, 5.0, 5.0), rect(f32::NAN, 0.0, 5.0, 5.0)] {
            assert_eq!(outside, None);
        }
        assert_eq!(with_margin([10.0, 100.0, 5.0, 5.0]), [0.0, 76.0, 39.0, 53.0]);
    }

    #[test]
    fn files_hold_the_pixels_and_do_not_pile_up() {
        let data = tempfile::tempdir().unwrap();
        let shots = shots_dir(data.path());
        let on = AtomicBool::new(false);
        for n in 1..=KEPT + 2 {
            write_shot(&shots, TabId::here(7), n, vec![1, 2, 3, 0, 4, 5, 6, 255], (2, 1), &on).unwrap();
        }
        let (path, bytes) = write_shot(&shots, TabId::here(7), KEPT + 3, vec![1, 2, 3, 0, 4, 5, 6, 255], (2, 1), &on).unwrap().unwrap();
        assert_eq!(bytes as u64, path.metadata().unwrap().len());
        assert_eq!(image::open(&path).unwrap().to_rgba8().into_raw(), [3, 2, 1, 255, 6, 5, 4, 255]);
        let count = |dir: &Path| std::fs::read_dir(dir).unwrap().count() as u64;
        assert_eq!(count(&shots), KEPT);

        let picture = BASE64.decode(crop(vec![9; 3000 * 30 * 4], (3000, 30)).unwrap()).unwrap();
        assert_eq!(image::load_from_memory(&picture).unwrap().to_rgba8().dimensions(), (1024, 10));
        prune(data.path(), SystemTime::now() + MAX_AGE + Duration::from_secs(60));
        assert_eq!(count(&shots), 0);
        let (tab, file) = (TabId::here(8), data.path().join("a-file"));
        std::fs::write(&file, "").unwrap();
        assert!(write_shot(&file, tab, 1, vec![0; 4], (1, 1), &on).is_err());
        assert!(write_shot(&shots, tab, 1, vec![0; 4], (1, 1), &AtomicBool::new(true)).unwrap().is_none() && count(&shots) == 0);
    }
}
