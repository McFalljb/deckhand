//! What it was asked to do badly.

use std::{
    fs, io,
    path::{Path, PathBuf},
    time::Duration,
};

use crate::end;

/// Pictures a second.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fps {
    Of(u32),
    /// As many as the screen shows that the tab is on.
    Display,
}

#[derive(Debug)]
pub struct Flags {
    pub fps: Fps,
    /// Between drawing a picture and giving it to the GPU it waits so long.
    pub slow: Duration,
    /// It asks for no screen, so it has nothing to draw and no time that goes by: it only answers.
    pub no_frames: bool,
    /// It shows the window another key than the tab's.
    pub bad_key: bool,
    /// After so many pictures it draws no more, and still answers.
    pub freeze_after: Option<u64>,
    /// After so many pictures it reads nothing any more, and draws nothing.
    pub hang_after: Option<u64>,
    pub crash_after: Option<u64>,
    /// It ends with this right after the hello. (The system keeps the lowest 8 bits.)
    pub exit: Option<i32>,
    /// It hangs, crashes or exits only if this file isn't there yet, and makes it.
    pub once: Option<PathBuf>,
}

impl Flags {
    pub fn read(args: &[String]) -> Result<Self, String> {
        let mut flags = Self { fps: Fps::Of(60), slow: Duration::ZERO, no_frames: false, bad_key: false, freeze_after: None, hang_after: None, crash_after: None, exit: None, once: None };
        let mut args = args.iter();
        while let Some(flag) = args.next() {
            let mut value = || args.next().map(String::as_str).unwrap_or_default();
            let number = |text: &str| text.parse::<i64>().map_err(|_| format!("{flag} N: a number, and 0 for none"));
            // (0 switches a fault off)
            let after = |text: &str| number(text).map(|n| u64::try_from(n).ok().filter(|n| *n > 0));
            match flag.as_str() {
                "--fps" => {
                    flags.fps = match value() {
                        "display" => Fps::Display,
                        n => Fps::Of(n.parse().ok().filter(|n| (1..=1000).contains(n)).ok_or("--fps N (1-1000) or --fps display")?),
                    }
                }
                "--slow-ms" => flags.slow = Duration::from_millis(after(value())?.unwrap_or_default()),
                "--no-frames" => flags.no_frames = true,
                "--bad-key" => flags.bad_key = true,
                "--freeze-after" => flags.freeze_after = after(value())?,
                "--hang-after" => flags.hang_after = after(value())?,
                "--crash-after" => flags.crash_after = after(value())?,
                "--exit" => flags.exit = Some(number(value())? as i32).filter(|code| *code != 0),
                "--once" => flags.once = Some(Some(value()).filter(|file| !file.is_empty()).ok_or("--once FILE")?.into()),
                other => return Err(format!("unknown flag {other}")),
            }
        }
        Ok(flags)
    }

    /// One of the faults that `once` is about, if it is asked for and to happen this time. Ask when it could begin: the first
    /// to ask has it.
    pub fn due<T>(&self, fault: Option<T>) -> Option<T> {
        let is_first = |file: &PathBuf| claim(file).unwrap_or_else(|why| end(1, format_args!("fake-app: --once: {} can't be made: {why}", file.display())));
        fault.filter(|_| self.once.as_ref().is_none_or(is_first))
    }
}

/// Whether this one is the first: of any number that try at once, one is.
fn claim(file: &Path) -> io::Result<bool> {
    match fs::File::create_new(file) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Ok(false),
        Err(error) => Err(error),
    }
}
