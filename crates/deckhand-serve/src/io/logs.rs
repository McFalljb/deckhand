//! The core's two logs. `core.log`, in the runtime folder, is what the core says of itself. `commands.log`, in the data folder,
//! has every event in a line of JSON. **Nothing secret is in either, and no text of the user's:** the engine sees to that in
//! what it says, and [`mistakes_say_where`] in what a panic says.
//!
//! **No line is waited for.** The error output can be a pipe or a terminal of somebody who has stopped reading ([`say`]).

use std::{
    fs::File,
    os::{
        fd::{AsFd, BorrowedFd},
        unix::fs::MetadataExt,
    },
    panic::{self, PanicHookInfo},
    path::Path,
    sync::{Mutex, PoisonError},
    time::{Duration, Instant},
};

use deckhand_core::engine::io;
use deckhand_os::{
    log::{Log, Stamp},
    places, poll,
};

/// Of both: a longer one becomes an old one, of which two are kept.
const MOST: u64 = 10 << 20;
const OLD: u32 = 2;
/// The same sentence again is only counted for so long, and so many sentences are remembered for that.
const AGAIN: Duration = Duration::from_secs(3600);
const REMEMBERED: usize = 64;

/// A sentence of the core's, and how often it was said once more since then.
struct Said {
    sentence: String,
    /// It without its numbers.
    words: String,
    at: Instant,
    again: u64,
}

pub struct Logs {
    /// `None`: whoever started this core has its words somewhere else, like systemd's journal, or a terminal.
    core: Option<Log>,
    commands: Log,
    /// The oldest first.
    said: Vec<Said>,
}

impl Logs {
    /// Whoever starts a core gives it `core.log` as its error output. Then this takes the file over.
    pub fn new(data: &Path, run: &Path) -> Self {
        let core = places::run_v2(run).join("core.log");
        let output = std::io::stderr().as_fd().try_clone_to_owned().and_then(|output| File::from(output).metadata());
        let is_ours = output.is_ok_and(|output| core.symlink_metadata().is_ok_and(|log| (log.dev(), log.ino()) == (output.dev(), output.ino())));
        Self { core: is_ours.then(|| Log::with_output(core, MOST, OLD)), commands: Log::new(places::data_v2(data).join("commands.log"), MOST, OLD), said: vec![] }
    }

    fn line(&mut self, sentence: &str) {
        let line = format!("{} Deckhand: {sentence}", Stamp::now());
        if !self.core.as_mut().is_some_and(|log| log.add(line.as_bytes())) {
            say(&line);
        }
    }
    /// Somebody who is refused each second for a week is a line an hour, and not a log full of it. (It can be another process each
    /// time, so what differs only in its numbers is the same.)
    fn note_at(&mut self, now: Instant, sentence: &str) {
        let is_over = |it: &Said| now.saturating_duration_since(it.at) >= AGAIN;
        self.forget(self.said.iter().take_while(|it| is_over(it)).count());
        let words = sentence.replace(|it: char| it.is_ascii_digit(), "");
        if let Some(it) = self.said.iter_mut().find(|it| it.words == words) {
            return it.again += 1;
        }
        self.forget((self.said.len() + 1).saturating_sub(REMEMBERED));
        self.said.push(Said { sentence: sentence.into(), words, at: now, again: 0 });
        self.line(sentence);
    }
    /// The oldest so many, and says how often each was said.
    fn forget(&mut self, count: usize) {
        for it in self.said.drain(..count).filter(|it| it.again > 0).collect::<Vec<_>>() {
            self.line(&format!("{} (said {} times more)", it.sentence, it.again));
        }
    }
}
impl Drop for Logs {
    fn drop(&mut self) {
        self.forget(self.said.len());
    }
}

impl io::Log for Logs {
    fn note(&mut self, line: &str) {
        self.note_at(Instant::now(), &line.replace('\n', " "));
    }
    fn happened(&mut self, line: &[u8]) {
        // (nothing waits for it, and what comes later is more useful than a second try)
        let _ = self.commands.add(line);
    }
}

/// For the whole program, once, before anything can go wrong: a panic says in the log where it was, and what it says itself
/// only if that is in the program's text. Anything else was made from what the program had in its hands.
pub fn mistakes_say_where() {
    panic::set_hook(Box::new(|info| {
        say(&mistake(info));
    }));
}
fn mistake(info: &PanicHookInfo<'_>) -> String {
    let place = info.location().map(ToString::to_string).unwrap_or_default();
    let words = info.payload().downcast_ref::<&'static str>().map_or(String::new(), |words| format!(": {}", words.replace('\n', " ")));
    format!("{} Deckhand: a mistake at {place}{words}", Stamp::now())
}

/// A line on the error output, if that doesn't have to wait. What can't be written is counted, and the next line that can be
/// says how many are missing.
pub fn say(line: &str) {
    static OUTPUT: Mutex<Output> = Mutex::new(Output { missing: 0, is_broken_off: false });
    // (nothing in there waits, so nobody waits for this either)
    OUTPUT.lock().unwrap_or_else(PoisonError::into_inner).say(std::io::stderr().as_fd(), line);
}

/// The output isn't this process's alone, so whether it blocks can't be changed. It is asked instead whether it has room, and
/// that is a promise for so many bytes at once. For a pipe: `PIPE_BUF`, which is 512 or more. A terminal of Linux has its room in
/// pieces of 256 bytes and promises only one, and the end of a line is a piece of its own there. One of macOS says so as long as
/// no more than 256 bytes wait in it, and takes 768 then, or 200 if it is a slow one (measured on macOS 27).
fn at_once(to: BorrowedFd<'_>) -> usize {
    match rustix::termios::tcgetattr(to) {
        Ok(slow) if cfg!(target_os = "macos") && slow.output_speed() < 9600 => 200,
        Ok(_) if cfg!(target_os = "macos") => 768,
        _ => 256,
    }
}

struct Output {
    missing: u64,
    /// What was written last is a line without its end.
    is_broken_off: bool,
}
impl Output {
    fn say(&mut self, to: BorrowedFd<'_>, line: &str) {
        if self.missing > 0 && self.line(to, &format!("{} Deckhand: {} lines are missing here, for nobody read them", Stamp::now(), self.missing)) {
            self.missing = 0;
        }
        if self.missing > 0 || !self.line(to, line) {
            self.missing += 1;
        }
    }
    /// Whether it is all there. Its end can be missing: then the next one sees to it.
    fn line(&mut self, to: BorrowedFd<'_>, line: &str) -> bool {
        if self.is_broken_off && !self.piece(to, b"\n") {
            return false;
        }
        let is_there = line.as_bytes().chunks(at_once(to)).all(|piece| self.piece(to, piece));
        if is_there {
            self.piece(to, b"\n");
        }
        is_there
    }
    fn piece(&mut self, to: BorrowedFd<'_>, piece: &[u8]) -> bool {
        let want = [poll::Want { name: (), fd: to, read: false, write: true }];
        let has_room = poll::wait(&want, Some(Duration::ZERO)).is_ok_and(|ready| !ready.is_empty());
        let count = if has_room { rustix::io::write(to, piece).unwrap_or(0) } else { 0 };
        if count > 0 {
            self.is_broken_off = piece[count - 1] != b'\n';
        }
        count == piece.len()
    }
}

#[cfg(test)]
mod tests {
    use std::io::{ErrorKind, Read};

    use deckhand_core::engine::io::Log as _;
    use deckhand_os::{fd, pty, sock};

    use super::*;

    /// Whatever can be somebody's error output: our end, and theirs.
    fn outputs() -> Vec<(&'static str, std::os::fd::OwnedFd, File)> {
        let size = pty::Size { columns: 80, rows: 24, width: 0, height: 0 };
        let ((read, write), (ours, theirs)) = (fd::pipe().unwrap(), sock::pair().unwrap());
        let [terminal, stopped, slow] = [(); 3].map(|()| pty::open(size).unwrap());
        let mut about = rustix::termios::tcgetattr(&slow.theirs).unwrap();
        about.set_speed(300).unwrap();
        rustix::termios::tcsetattr(&slow.theirs, rustix::termios::OptionalActions::Now, &about).unwrap();
        rustix::termios::tcflow(&stopped.theirs, rustix::termios::Action::OOff).unwrap();
        let all = [
            ("a pipe", write, read),
            ("a socket", ours, theirs),
            ("a slow terminal", slow.theirs, slow.ours),
            ("a terminal", terminal.theirs, terminal.ours),
            ("a terminal that was stopped", stopped.theirs, stopped.ours),
        ];
        // (whoever started this core gave it one that waits)
        all.into_iter()
            .inspect(|(_, ours, theirs)| [(ours, false), (theirs, true)].iter().for_each(|(end, not)| rustix::io::ioctl_fionbio(end, *not).unwrap()))
            .map(|(name, ours, theirs)| (name, ours, theirs.into()))
            .collect()
    }
    fn all_of(theirs: &mut File) -> String {
        let (mut text, mut into) = (vec![], [0; 4096]);
        loop {
            match theirs.read(&mut into) {
                Ok(count) => text.extend_from_slice(&into[..count]),
                Err(e) if e.kind() == ErrorKind::WouldBlock => return String::from_utf8(text).unwrap().replace('\r', ""),
                Err(e) => panic!("{e}"),
            }
        }
    }

    /// Nobody reads, for as long as it takes. Then somebody does: every line that is there is whole, and those that aren't were
    /// counted.
    #[test]
    fn a_line_never_waits_and_none_is_missing_unsaid() {
        for long in [1, 90, 255, 256, 257, 700] {
            for (name, ours, mut theirs) in outputs() {
                // SAFETY: a system call without conditions. A line that waits ends this test.
                unsafe { libc::alarm(30) };
                let mut output = Output { missing: 0, is_broken_off: false };
                let line = |n: usize| format!("{n}:{}", "x".repeat(long));
                // (until it is full, and then a while longer)
                let mut all = 0;
                while output.missing < 1000 {
                    output.say(ours.as_fd(), &line(all));
                    all += 1;
                }
                if name.contains("stopped") {
                    rustix::termios::tcflow(&ours, rustix::termios::Action::OOn).unwrap();
                }
                let mut text = all_of(&mut theirs);
                output.say(ours.as_fd(), &line(all));
                text += &all_of(&mut theirs);
                let mut next = 0;
                for text in text.lines() {
                    if let Some(count) = text.strip_suffix(" lines are missing here, for nobody read them") {
                        next += count.rsplit(' ').next().unwrap().parse::<usize>().unwrap();
                    } else if *text == line(next) {
                        next += 1;
                    } else {
                        // (it is among those that are missing)
                        let n = text.split(':').next().unwrap();
                        assert!((next..next + 2).any(|next| line(next).starts_with(text)) && !n.is_empty(), "{name}, {long}: {text:?} after {next}");
                    }
                }
                assert_eq!(next + output.missing as usize, all + 1, "{name}, {long}");
                // (a slow one of macOS has no room for a line behind the one that says how many are missing)
                assert!(output.missing == 0 || cfg!(target_os = "macos") && name == "a slow terminal", "{name}, {long}: somebody reads again, and it is still cut off");
            }
        }
    }

    #[test]
    fn the_same_sentence_is_a_line_an_hour() {
        let folder = tempfile::tempdir().unwrap();
        let log = |name: &str| Log::new(folder.path().join(name), MOST, OLD);
        let mut logs = Logs { core: Some(log("core.log")), commands: log("commands.log"), said: vec![] };
        let begin = Instant::now();
        // Three hours and a second, with something else now and then.
        for second in 0..=3 * 3600 {
            logs.note_at(begin + Duration::from_secs(second), "nobody is let in");
            if second % 3000 == 0 {
                logs.note_at(begin + Duration::from_secs(second), &format!("something else{}", ".".repeat(second as usize / 3000)));
            }
        }
        // It is a process of its own each time, and other than that the same.
        for pid in 0..100 {
            logs.note_at(begin + Duration::from_secs(3 * 3600 + pid), &format!("the link to process {} ended: too large", 900 + pid));
        }
        logs.note("the last\nof it");
        let text = |folder: &Path| std::fs::read_to_string(folder.join("core.log")).unwrap();
        let count = |what: &str| text(folder.path()).lines().filter(|line| line.contains(what)).count();
        assert_eq!((count("nobody is let in (said 3599 times more)"), count("nobody is let in"), count("something else")), (3, 3 + 4, 4));
        assert_eq!((count("the link to process"), count("the last of it")), (1, 1));
        // However many different ones there are, and what was counted by the end is said.
        for n in 0..10 * REMEMBERED {
            (0..2).for_each(|_| logs.note(&format!("of many: {}.", "x".repeat(n))));
            assert!(logs.said.len() <= REMEMBERED);
        }
        drop(logs);
        assert_eq!((count("of many"), count("said 1 times more")), (20 * REMEMBERED, 10 * REMEMBERED));
    }
}
