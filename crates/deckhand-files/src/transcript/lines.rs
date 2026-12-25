use sha2::{Digest, Sha256};
use std::{
    fmt,
    fs::File,
    io::{self, ErrorKind, Read, Seek, SeekFrom},
    os::unix::fs::{FileExt, MetadataExt},
};

const CHUNK: usize = 32 * 1024;

/// The largest window a compressed file may ask for: 8 MiB, which covers what `zstd` writes up to level 19.
/// A file that asks for more is refused before the memory is taken.
#[cfg(feature = "zstd")]
const WINDOW_LOG: u32 = 23;

/// How much of a file is read.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Limits {
    /// Bytes of the file, and not one more. So one that is just as long counts as cut: nobody looked whether it goes on.
    pub read: u64,
    /// Bytes of text, which for a compressed file are far more.
    pub text: u64,
    /// Bytes of a line that are kept.
    pub line: usize,
}

/// One line, without its end. Empty lines are passed over.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Line<'a> {
    /// `is_finished` is false for a last line without an end, which its program may still be writing.
    Whole { start: u64, text: &'a [u8], is_finished: bool },
    /// Longer than [`Limits::line`]: `head` is what fits.
    TooLong { start: u64, head: &'a [u8] },
}

#[derive(Debug)]
pub enum LinesError {
    Io(io::Error),
    /// Not zstd, broken, or in need of too much memory.
    Damaged,
    /// A compressed file that ends too early. Its lines so far were good.
    CutOff,
}

impl fmt::Display for LinesError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "can't read it: {error}"),
            Self::Damaged => f.write_str("the compressed file is damaged"),
            Self::CutOff => f.write_str("the compressed file ends too early"),
        }
    }
}

impl std::error::Error for LinesError {}

/// The file, up to its limit.
struct Source<R> {
    file: R,
    left: u64,
    /// More than the limit was asked for.
    is_over: bool,
    failure: Option<io::Error>,
    read: u64,
}

impl<R: Read> Read for Source<R> {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        if self.left == 0 {
            self.is_over = true;
            return Err(ErrorKind::Other.into());
        }
        let most = into.len().min(usize::try_from(self.left).unwrap_or(usize::MAX));
        let read = loop {
            match self.file.read(&mut into[..most]) {
                Err(error) if error.kind() == ErrorKind::Interrupted => {}
                Err(error) => {
                    self.failure = Some(error);
                    return Err(ErrorKind::Other.into());
                }
                Ok(read) => break read,
            }
        };
        self.left -= read as u64;
        self.read += read as u64;
        Ok(read)
    }
}

enum Input<R> {
    Plain(Source<R>),
    #[cfg(feature = "zstd")]
    Zstd(zstd::stream::read::Decoder<'static, io::BufReader<Source<R>>>),
}

impl<R: Read> Input<R> {
    fn source(&mut self) -> &mut Source<R> {
        match self {
            Self::Plain(source) => source,
            #[cfg(feature = "zstd")]
            Self::Zstd(decoder) => decoder.get_mut().get_mut(),
        }
    }

    /// The next bytes of text. `Ok(None)` if the file is longer than its limit.
    fn read(&mut self, into: &mut [u8]) -> Result<Option<usize>, LinesError> {
        let result = match self {
            Self::Plain(source) => source.read(into),
            #[cfg(feature = "zstd")]
            Self::Zstd(decoder) => decoder.read(into),
        };
        let Err(error) = result else { return Ok(result.ok()) };
        let source = self.source();
        match source.failure.take() {
            Some(failure) => Err(LinesError::Io(failure)),
            None if source.is_over => Ok(None),
            // (its program has made the file and not written it yet)
            None if source.read == 0 => Ok(Some(0)),
            None if error.kind() == ErrorKind::UnexpectedEof => Err(LinesError::CutOff),
            None => Err(LinesError::Damaged),
        }
    }
}

/// The lines of a file, one after the other, in the memory of one chunk and one line.
///
/// To stop, don't ask for the next one. A file whose lines are too long to wait for can be given as a [`Read`]
/// that fails when its user has gone.
pub struct Lines<R> {
    input: Input<R>,
    limits: Limits,
    chunk: Box<[u8]>,
    /// What of the chunk isn't used yet.
    unused: std::ops::Range<usize>,
    line: Vec<u8>,
    is_too_long: bool,
    start: u64,
    /// The place in the text after the last byte that was used.
    at: u64,
    /// The place after the last line that has an end.
    finished: u64,
    text: u64,
    is_over: bool,
    is_done: bool,
}

impl<R: Read> Lines<R> {
    /// The lines of a plain file that is at `start`. From the middle of a line, the first one is the rest of it.
    pub fn plain(file: R, start: u64, limits: Limits) -> Self {
        Self::new(Input::Plain(source(file, limits)), start, limits)
    }

    /// The lines of a file compressed with zstd.
    #[cfg(feature = "zstd")]
    pub fn zstd(file: R, limits: Limits) -> Result<Self, LinesError> {
        let mut decoder = zstd::stream::read::Decoder::new(source(file, limits)).map_err(LinesError::Io)?;
        decoder.window_log_max(WINDOW_LOG).map_err(LinesError::Io)?;
        Ok(Self::new(Input::Zstd(decoder), 0, limits))
    }

    fn new(input: Input<R>, start: u64, limits: Limits) -> Self {
        let chunk = vec![0; CHUNK].into();
        Self { input, limits, chunk, unused: 0..0, line: Vec::new(), is_too_long: false, start, at: start, finished: start, text: 0, is_over: false, is_done: false }
    }

    /// The next line, or `None` after the last one. A line that the limits cut isn't given.
    #[expect(clippy::should_implement_trait, reason = "a line is only there until the next one")]
    pub fn next(&mut self) -> Result<Option<Line<'_>>, LinesError> {
        Ok(self.advance()?.map(|is_finished| self.found(is_finished)))
    }

    /// Reads up to the end of the next line that has a text, and says whether it has an end.
    fn advance(&mut self) -> Result<Option<bool>, LinesError> {
        self.line.clear();
        self.is_too_long = false;
        self.start = self.at;
        while !self.is_done {
            if self.unused.is_empty() && !self.fill().inspect_err(|_| self.is_done = true)? {
                self.is_done = true;
                return Ok((!self.is_over && self.has_text()).then_some(false));
            }
            let unused = &self.chunk[self.unused.clone()];
            let end = unused.iter().position(|byte| *byte == b'\n');
            let used = end.unwrap_or(unused.len());
            let fits = used.min(self.limits.line - self.line.len());
            self.line.extend_from_slice(&unused[..fits]);
            // (a return before the end isn't part of the line)
            self.is_too_long |= unused[fits..used].iter().any(|byte| *byte != b'\r');
            let used = used + usize::from(end.is_some());
            self.unused.start += used;
            self.at += used as u64;
            if end.is_some() {
                self.finished = self.at;
                if self.has_text() {
                    return Ok(Some(true));
                }
                self.line.clear();
                self.start = self.at;
            }
        }
        Ok(None)
    }

    fn has_text(&self) -> bool {
        self.is_too_long || self.line.iter().any(|byte| *byte != b'\r')
    }

    fn found(&self, is_finished: bool) -> Line<'_> {
        if self.is_too_long {
            return Line::TooLong { start: self.start, head: &self.line };
        }
        let end = self.line.iter().rposition(|byte| *byte != b'\r').map_or(0, |last| last + 1);
        Line::Whole { start: self.start, text: &self.line[..end], is_finished }
    }

    /// Reads the next chunk. False at the end, or at a limit.
    fn fill(&mut self) -> Result<bool, LinesError> {
        let left = self.limits.text - self.text;
        let most = usize::try_from(left).unwrap_or(CHUNK).clamp(1, CHUNK);
        let Some(read) = self.input.read(&mut self.chunk[..most])? else {
            self.is_over = true;
            return Ok(false);
        };
        if left == 0 && read > 0 {
            self.is_over = true;
            return Ok(false);
        }
        self.text += read as u64;
        self.unused = 0..read;
        assert!(self.text <= self.limits.text && self.bytes_read() <= self.limits.read);
        Ok(read > 0)
    }

    /// Whether a limit ended it before the file did.
    pub fn is_cut(&self) -> bool {
        self.is_over
    }

    /// Bytes read of the file.
    pub fn bytes_read(&mut self) -> u64 {
        self.input.source().read
    }
}

/// Where to go on with a plain file that its program adds to: after the last line that had an end. One that a limit
/// cut, or that wasn't finished yet, is read again from its start.
///
/// Keep all of it. The offset alone fits any file that is long enough.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Place {
    /// Bytes from the start of the file.
    pub at: u64,
    /// Its inode.
    pub file: u64,
    /// The SHA-256 of what stood before `at`: the first 4 KiB of the file, then the last 4 KiB. What was changed
    /// between them, and nowhere else, isn't noticed.
    pub before: [u8; 32],
}

impl Place {
    /// `None` if the file is shorter.
    fn of(file: &File, at: u64) -> io::Result<Option<Self>> {
        const MOST: u64 = 4096;
        let mut part = vec![0; at.min(MOST) as usize];
        let mut hash = Sha256::new();
        for from in [0, at - part.len() as u64] {
            match file.read_exact_at(&mut part, from) {
                Err(error) if error.kind() == ErrorKind::UnexpectedEof => return Ok(None),
                result => result?,
            }
            hash.update(&part);
        }
        Ok(Some(Self { at, file: file.metadata()?.ino(), before: hash.finalize().into() }))
    }
}

impl<'a> Lines<&'a File> {
    /// The lines after `place`. `None` if the file isn't the one that was read up to there: it was replaced, cut or
    /// written again, so what was read of it counts no more, and all of it is to be read with [`Lines::plain`].
    pub fn go_on(mut file: &'a File, place: &Place, limits: Limits) -> io::Result<Option<Self>> {
        if Place::of(file, place.at)? != Some(*place) {
            return Ok(None);
        }
        file.seek(SeekFrom::Start(place.at))?;
        Ok(Some(Self::plain(file, place.at, limits)))
    }

    /// Where to go on later. `None` if no line had an end yet, or the file was cut meanwhile: start again then.
    pub fn place(&self) -> io::Result<Option<Place>> {
        match &self.input {
            Input::Plain(source) if self.finished > 0 => Place::of(source.file, self.finished),
            _ => Ok(None),
        }
    }
}

fn source<R>(file: R, limits: Limits) -> Source<R> {
    Source { file, left: limits.read, is_over: false, failure: None, read: 0 }
}

/// Unpacks a file compressed with zstd, piece by piece as it is read. What is broken says so; what only isn't there yet doesn't, so at the
/// end of the file its reader asks for [`Unpacker::has_ended`].
#[cfg(feature = "zstd")]
pub struct Unpacker {
    decoder: zstd::stream::raw::Decoder<'static>,
    has_ended: bool,
}
#[cfg(feature = "zstd")]
impl Unpacker {
    pub fn new() -> Result<Self, LinesError> {
        use zstd::stream::raw::{DParameter, Decoder};
        let mut decoder = Decoder::new().map_err(LinesError::Io)?;
        decoder.set_parameter(DParameter::WindowLogMax(WINDOW_LOG)).map_err(LinesError::Io)?;
        Ok(Self { decoder, has_ended: true })
    }
    /// Adds what the next bytes of the file say to `text`, up to so many bytes more, and gives how many of them it has used: the rest is
    /// to be given again. If there is room left, only more of the file goes on.
    pub fn unpack(&mut self, file: &[u8], text: &mut Vec<u8>, most: usize) -> Result<usize, LinesError> {
        use zstd::stream::raw::Operation;
        let (mut used, end) = (0, text.len() + most);
        // (without more of the file it can still have some text that had no room before)
        while text.len() < end && (used < file.len() || !self.has_ended) {
            let at = text.len();
            text.resize(end.min(at + CHUNK), 0);
            let step = self.decoder.run_on_buffers(&file[used..], &mut text[at..]);
            text.truncate(at + step.as_ref().map_or(0, |step| step.bytes_written));
            let step = step.map_err(|_| LinesError::Damaged)?;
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

/// At most `most` bytes of the text of a file compressed with zstd, from this one on. What stands before is unpacked again.
#[cfg(feature = "zstd")]
pub fn unpacked(file: &[u8], from: u64, most: usize) -> Result<Vec<u8>, LinesError> {
    let (mut unpacker, mut at, mut before) = (Unpacker::new()?, 0, from);
    let mut text = vec![];
    while before > 0 {
        text.clear();
        at += unpacker.unpack(&file[at..], &mut text, before.min(CHUNK as u64) as usize)?;
        if text.is_empty() {
            break;
        }
        before -= text.len() as u64;
    }
    text.clear();
    unpacker.unpack(&file[at..], &mut text, most)?;
    if text.len() < most && !unpacker.has_ended() { Err(LinesError::CutOff) } else { Ok(text) }
}
