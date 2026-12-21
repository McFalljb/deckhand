//! app_screenshot's files: `<data>/apps/shots/<tab>-<n>.png`, the last few of a tab, none older
//! than a day (an agent reads its file right after the reply).

use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use image::ImageEncoder as _;

/// Screenshots kept per tab.
const KEPT: u64 = 32;
const MAX_AGE: Duration = Duration::from_secs(24 * 60 * 60);

pub fn dir(data: &Path) -> PathBuf {
    data.join("apps").join("shots")
}

/// Writes the tab's `n`th screenshot from BGRA rows, whole or not at all, for this user only.
/// The file and its bytes.
pub fn write(dir: &Path, tab_id: u64, n: u64, mut pixels: Vec<u8>, width: u32, height: u32) -> io::Result<(PathBuf, usize)> {
    for px in pixels.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
    }
    let mut png = Vec::with_capacity(pixels.len() / 4);
    image::codecs::png::PngEncoder::new(&mut png).write_image(&pixels, width, height, image::ExtendedColorType::Rgba8).map_err(io::Error::other)?;
    std::fs::create_dir_all(dir)?;
    let file = |n: u64| dir.join(format!("{tab_id}-{n}.png"));
    let (path, tmp) = (file(n), dir.join(format!("{tab_id}-{n}.png.tmp")));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let written = options.open(&tmp).and_then(|mut f| f.write_all(&png)).and_then(|()| std::fs::rename(&tmp, &path));
    if let Err(e) = written {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    if let Some(old) = n.checked_sub(KEPT) {
        let _ = std::fs::remove_file(file(old));
    }
    Ok((path, png.len()))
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
            write(&dir, 7, n, vec![1, 2, 3, 255, 4, 5, 6, 255], 2, 1).unwrap();
        }
        let (path, bytes) = write(&dir, 8, 1, vec![1, 2, 3, 255, 4, 5, 6, 255], 2, 1).unwrap();
        assert_eq!(bytes as u64, path.metadata().unwrap().len());
        assert_eq!(image::open(&path).unwrap().to_rgba8().into_raw(), [3, 2, 1, 255, 6, 5, 4, 255]);
        let count = || std::fs::read_dir(&dir).unwrap().count() as u64;
        assert_eq!(count(), KEPT + 1);
        std::fs::write(dir.join("notes.txt"), "").unwrap();
        prune(&dir, SystemTime::now());
        assert_eq!(count(), KEPT + 2);
        prune(&dir, SystemTime::now() + MAX_AGE + Duration::from_secs(60));
        assert_eq!(count(), 1, "only what is not ours");
        assert!(write(&dir.join("notes.txt"), 1, 1, vec![0; 4], 1, 1).is_err());
    }
}
