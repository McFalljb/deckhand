//! A picture that the core has put into a file (`browser.screenshot`, `app.screenshot`). Its path came over a link, so what lies
//! there is looked at first: a plain file of this user's, in a folder that only they can put one into, and a PNG.

use std::{io::Read, path::Path};

use deckhand_os::places;
use deckhand_protocol::image::ImageKind;

/// No picture of a tab is larger.
pub const BYTES_MAX: u64 = 8 << 20;

/// An error is a sentence without its end.
pub fn read(path: &str) -> Result<Vec<u8>, String> {
    let mut bytes = vec![];
    places::open_own(Path::new(path))?.take(BYTES_MAX + 1).read_to_end(&mut bytes).map_err(|why| format!("{path}: {why}"))?;
    if bytes.len() as u64 > BYTES_MAX {
        return Err(format!("{path} has more than {BYTES_MAX} bytes"));
    }
    if ImageKind::of(&bytes) == Some(ImageKind::Png) { Ok(bytes) } else { Err(format!("{path} isn't a PNG")) }
}
