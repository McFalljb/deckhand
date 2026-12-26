//! Codex packs its old chats with zstd.

use std::{fmt, io};
use zstd::stream::raw::{DParameter, Decoder, Operation};

/// Bytes of text that it makes room for at once.
const CHUNK: usize = 32 * 1024;
/// The largest window a compressed file may ask for: 8 MiB, which covers what `zstd` writes up to level 19.
/// A file that asks for more is refused before the memory is taken.
const WINDOW_LOG: u32 = 23;

/// It isn't zstd, is broken, or needs too much memory.
#[derive(Debug)]
pub struct Damaged(io::Error);
impl fmt::Display for Damaged {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the compressed file is damaged: {}", self.0)
    }
}
impl std::error::Error for Damaged {}

/// Unpacks a file compressed with zstd, piece by piece as it is read. What is broken says so; what only isn't there yet doesn't, so at the
/// end of the file its reader asks for [`Unpacker::has_ended`].
pub struct Unpacker {
    decoder: Decoder<'static>,
    has_ended: bool,
}
impl Unpacker {
    pub fn new() -> Result<Self, Damaged> {
        let mut decoder = Decoder::new().map_err(Damaged)?;
        decoder.set_parameter(DParameter::WindowLogMax(WINDOW_LOG)).map_err(Damaged)?;
        Ok(Self { decoder, has_ended: true })
    }
    /// Adds what the next bytes of the file say to `text`, up to so many bytes more, and gives how many of them it has used: the rest is
    /// to be given again. If there is room left, only more of the file goes on.
    pub fn unpack(&mut self, file: &[u8], text: &mut Vec<u8>, most: usize) -> Result<usize, Damaged> {
        let (mut used, end) = (0, text.len() + most);
        // (without more of the file it can still have some text that had no room before)
        while text.len() < end && (used < file.len() || !self.has_ended) {
            let at = text.len();
            text.resize(end.min(at + CHUNK), 0);
            let step = self.decoder.run_on_buffers(&file[used..], &mut text[at..]);
            text.truncate(at + step.as_ref().map_or(0, |step| step.bytes_written));
            let step = step.map_err(Damaged)?;
            used += step.bytes_read;
            self.has_ended = step.remaining == 0;
            if step.bytes_read == 0 && step.bytes_written == 0 {
                break;
            }
        }
        Ok(used)
    }
    /// Whether all that it was given is whole. Else there is more to come, or the file was cut off.
    pub fn has_ended(&self) -> bool {
        self.has_ended
    }
}
