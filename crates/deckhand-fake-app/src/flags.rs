//! What it was asked to do badly.

use std::{ops::RangeInclusive, path::PathBuf, time::Duration};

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
    /// Each picture takes so much longer.
    pub slow: Duration,
    /// It never asks for a screen.
    pub no_frames: bool,
    /// It shows the window another key than the tab's.
    pub bad_key: bool,
    /// After so many pictures it draws no more, and still answers.
    pub freeze_after: Option<u64>,
    /// After so many pictures it reads nothing any more, and draws nothing.
    pub hang_after: Option<u64>,
    pub crash_after: Option<u64>,
    /// It ends with this right after the hello.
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
            match flag.as_str() {
                "--fps" => {
                    flags.fps = match value() {
                        "display" => Fps::Display,
                        n => Fps::Of(number(n, 1..=1000).ok_or("--fps N (1-1000) or --fps display")? as u32),
                    }
                }
                "--slow-ms" => flags.slow = Duration::from_millis(number(value(), 0..=60_000).ok_or("--slow-ms N (0-60000)")?),
                "--no-frames" => flags.no_frames = true,
                "--bad-key" => flags.bad_key = true,
                "--freeze-after" => flags.freeze_after = Some(number(value(), PICTURES).ok_or("--freeze-after N: pictures, 1 or more")?),
                "--hang-after" => flags.hang_after = Some(number(value(), PICTURES).ok_or("--hang-after N: pictures, 1 or more")?),
                "--crash-after" => flags.crash_after = Some(number(value(), PICTURES).ok_or("--crash-after N: pictures, 1 or more")?),
                "--exit" => flags.exit = Some(number(value(), 0..=255).ok_or("--exit N (0-255)")? as i32),
                "--once" => flags.once = Some(Some(value()).filter(|file| !file.is_empty()).ok_or("--once FILE")?.into()),
                other => return Err(format!("unknown flag {other}")),
            }
        }
        Ok(flags)
    }

    /// Whether it was asked for one of those that `once` is about.
    pub fn fails(&self) -> bool {
        self.hang_after.is_some() || self.crash_after.is_some() || self.exit.is_some()
    }
}

const PICTURES: RangeInclusive<u64> = 1..=u64::MAX;

fn number(text: &str, within: RangeInclusive<u64>) -> Option<u64> {
    text.parse().ok().filter(|n| within.contains(n))
}
