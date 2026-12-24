//! From start to end: the hello, a thread that hears and answers, and the loop that draws.

use std::{
    env, fs, io,
    path::Path,
    process,
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use deckhand_protocol::{caller::Caller, message::AppDoor};

use crate::{
    end,
    flags::{Flags, Fps},
    game::{self, Game, Thing},
    link::{self, Lines, NoLine, Writer},
    say,
};

/// What it draws on: the window's surfaces, or in a test its own paper.
pub trait Screen {
    /// The surface it may draw on now, or none: then it draws nothing this time.
    fn acquire(&mut self) -> Option<Size>;
    /// Draws on that surface, and gives it away. `seq` counts the pictures from 1.
    fn draw(&mut self, picture: &[Thing], seq: u64, tick: u64);
    fn stats(&self) -> Stats;
    /// Whether the window has gone.
    fn gone(&self) -> bool;
    /// From now on it takes nothing in any more that the window sends.
    fn hang(&mut self);
}

/// Of a surface, in px of the screen, of which `scale` are one logical px.
#[derive(Debug, Clone, Copy)]
pub struct Size {
    pub width: u32,
    pub height: u32,
    pub scale: f32,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct Stats {
    /// Pictures that the window was told of, and those that it couldn't be told of.
    pub sent: u64,
    pub dropped: u64,
    /// How many times it got surfaces, and which ones it has.
    pub rings: u64,
    pub ring: u32,
    pub width: u32,
    pub height: u32,
}

/// How it gets its screen: by the welcome's door, for the tab of this number, with this key.
pub type Open = fn(&AppDoor, u64, [u8; 32]) -> Result<Box<dyn Screen>, String>;

struct Engine {
    flags: Flags,
    writer: Writer,
    game: Mutex<Game>,
    hung: AtomicBool,
}

/// Runs it to its end. `open`: none where it can't draw. It ends after `at_most` whatever happens, so that no test leaves
/// one behind: one that hangs doesn't even notice that the core is gone.
pub fn run(args: &[String], open: Option<Open>, at_most: Duration) -> ! {
    // (a thread that panics would leave the others running)
    std::panic::set_hook(Box::new(|panic| end(101, format_args!("fake-app: {panic}"))));
    let mut flags = Flags::read(args).unwrap_or_else(|why| end(2, format_args!("fake-app: {why}")));
    let open = open.filter(|_| !flags.no_frames);
    if open.is_none() && !flags.no_frames {
        end(2, "fake-app: it draws on surfaces of macOS, and this one can't: start it with --no-frames");
    }
    let (Ok(socket), Ok(token)) = (env::var("DECKHAND_SOCKET"), env::var("DECKHAND_TOKEN")) else {
        end(2, "fake-app: needs DECKHAND_SOCKET and DECKHAND_TOKEN (run it from a Deckhand app tab)");
    };
    thread::spawn(move || {
        thread::sleep(at_most);
        end(1, "fake-app: it has run for as long as it may: exiting")
    });
    // SAFETY: both only ask, about this process.
    let (group, session) = unsafe { (libc::getpgrp(), libc::getsid(0)) };
    say(format_args!("fake-app {}: pgid {group} sid {session}", process::id()));

    let (writer, mut lines) = link::connect(&socket).unwrap_or_else(|why| end(1, format_args!("fake-app: cannot connect to {socket}: {why}")));
    let welcome = link::hello(&writer, &mut lines, token).unwrap_or_else(|why| end(1, format_args!("fake-app: {why}")));
    let Caller::App { tab } = welcome.caller else { end(1, "fake-app: the core takes it for somebody else than the program of a tab") };
    let (tab, door) = (tab.local.get(), welcome.door);
    match &door {
        Some(AppDoor { service, device, fps, scale, .. }) => say(format_args!("hello ok: tab {tab}, service {service}, device {device}, display fps {fps} scale {scale:.2}")), // never the key
        None => say(format_args!("hello ok: tab {tab}, no door: it can't draw")),
    }
    if let Some(file) = flags.once.take().filter(|_| flags.fails()) {
        let first = claim(&file).unwrap_or_else(|why| end(1, format_args!("fake-app: --once: {} can't be made: {why}", file.display())));
        if !first {
            (flags.exit, flags.crash_after, flags.hang_after) = (None, None, None);
        }
    }
    if let Some(code) = flags.exit {
        end(code, format_args!("exiting with {code}"));
    }

    let game = door.as_ref().map_or(Game::new(60, 1.0), |door| Game::new(door.fps.max(1), door.scale));
    let engine = Arc::new(Engine { flags, writer, game: Mutex::new(game), hung: AtomicBool::new(false) });
    let hears = engine.clone();
    thread::spawn(move || hears.listen(lines));
    let screen = open.zip(door).map(|(open, door)| {
        let mut key = key(door.key.reveal()).unwrap_or_else(|| end(1, "fake-app: bad key in the hello reply"));
        key[0] ^= if engine.flags.bad_key { 0xFF } else { 0 };
        open(&door, tab, key).unwrap_or_else(|why| end(1, format_args!("fake-app: frames: {why}")))
    });
    engine.play(screen)
}

/// Whether this one is the first: of any number that try at once, one is.
fn claim(file: &Path) -> io::Result<bool> {
    match fs::File::create_new(file) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Ok(false),
        Err(error) => Err(error),
    }
}

/// 32 bytes, as 64 digits.
fn key(digits: &str) -> Option<[u8; 32]> {
    let digit = |digit: &u8| char::from(*digit).to_digit(16).map(|n| n as u8);
    let bytes: Option<Vec<u8>> = digits.as_bytes().chunks(2).map(|two| Some(digit(&two[0])? << 4 | digit(two.get(1)?)?)).collect();
    bytes?.try_into().ok()
}

impl Engine {
    fn game(&self) -> MutexGuard<'_, Game> {
        self.game.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn pace(&self, game: &Game) -> u32 {
        match self.flags.fps {
            Fps::Of(fps) => fps,
            Fps::Display => game.fps,
        }
    }

    fn listen(&self, mut lines: Lines) -> ! {
        loop {
            let line = lines.next();
            // (also when this one was waited for already, and when it is the end)
            if self.hung.load(Ordering::SeqCst) {
                stand_still();
            }
            let line = match line {
                Ok(line) => line,
                Err(NoLine::Closed) => link::closed(),
                Err(NoLine::TooLong) => end(1, format_args!("fake-app: a line of more than {} bytes: exiting", link::LINE_BYTES_MAX)),
            };
            let heard = {
                let mut game = self.game();
                let pace = self.pace(&game);
                game.hear(&line, pace)
            };
            heard.say.iter().for_each(say);
            heard.answer.iter().for_each(|answer| self.writer.line(answer));
            if heard.quit {
                end(0, "quit requested");
            }
        }
    }

    fn play(&self, mut screen: Option<Box<dyn Screen>>) -> ! {
        let mut boxes = String::new();
        // pictures; and of the times it wanted to make one, those without a surface to draw on
        let (mut drawn, mut wanted, mut no_slot) = (0, 0, 0);
        let mut told = (Instant::now(), drawn, wanted, no_slot);
        let mut next = Instant::now();
        loop {
            if screen.as_ref().is_some_and(|screen| screen.gone()) {
                end(0, "Deckhand is gone: exiting");
            }
            let (tick, visible, pace) = {
                let mut game = self.game();
                game.tick += 1;
                (game.tick, game.visible, self.pace(&game))
            };
            let frozen = self.flags.freeze_after.is_some_and(|after| drawn >= after);
            if let Some(screen) = screen.as_mut().filter(|_| visible && !frozen) {
                wanted += 1;
                if let Some(size) = screen.acquire() {
                    let picture = self.game().picture((size.width as f32 / size.scale) as i64);
                    let now = game::boxes(&picture);
                    if now != boxes {
                        self.writer.line(&now);
                        boxes = now;
                    }
                    thread::sleep(self.flags.slow);
                    drawn += 1;
                    screen.draw(&picture, drawn, tick);
                } else {
                    no_slot += 1;
                }
            }
            self.fail(drawn, screen.as_mut());
            if told.0.elapsed() > Duration::from_secs(1) {
                let Stats { sent, dropped, rings, ring, width, height } = screen.as_ref().map(|screen| screen.stats()).unwrap_or_default();
                let (last, without, of) = (drawn - told.1, no_slot - told.3, wanted - told.2);
                say(format_args!(
                    "stats: tick {tick}, frames sent {sent}, dropped {dropped}, rings {rings}, gen {ring}, {width}x{height}; pace {pace} fps, last second: {last} frames, no slot {without} of {of}"
                ));
                self.writer.line(&game::log(tick, sent));
                told = (Instant::now(), drawn, wanted, no_slot);
            }
            next += Duration::from_secs(1) / pace;
            match next.checked_duration_since(Instant::now()) {
                Some(left) => thread::sleep(left),
                None => next = Instant::now(),
            }
        }
    }

    /// Crashes or hangs, once so many pictures are drawn.
    fn fail(&self, drawn: u64, screen: Option<&mut Box<dyn Screen>>) {
        if self.flags.crash_after.is_some_and(|after| drawn >= after) {
            say(format_args!("crashing after {drawn} frames"));
            process::abort();
        }
        if self.flags.hang_after.is_some_and(|after| drawn >= after) {
            self.hung.store(true, Ordering::SeqCst);
            screen.expect("it has drawn").hang();
            say(format_args!("hanging after {drawn} frames"));
            stand_still();
        }
    }
}

fn stand_still() -> ! {
    loop {
        thread::park();
    }
}
