//! From start to end: the hello, a thread that hears and answers, and the loop that draws.

use std::{
    env, process,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    thread,
    time::{Duration, Instant},
};

use deckhand_protocol::limits::APP_LINE_BYTES_MAX;

use crate::{
    end,
    flags::{Flags, Fps},
    game::{self, Game, Thing},
    link::{self, Lines, NoLine, Welcome, Writer},
    say, say_at_last,
};

/// What it draws on: the window's surfaces, or in a test its own paper.
pub trait Screen {
    /// The surface it may draw on now, or none: then it draws nothing this time.
    fn acquire(&mut self) -> Option<Size>;
    /// Draws on that surface, waits as long as it is asked to, and gives it away. `seq` counts the pictures from 1.
    fn draw(&mut self, picture: &[Thing], seq: u64, tick: u64, slow: Duration);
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

/// How it gets its screen: where the welcome says, with this key.
pub type Open = fn(&Welcome, [u8; 32]) -> Result<Box<dyn Screen>, String>;

struct Engine {
    flags: Flags,
    writer: Writer,
    game: Mutex<Game>,
    /// Whoever reads or answers holds it. One that hangs has it for good.
    awake: Mutex<()>,
}

/// Runs it to its end. `open`: none where it can't draw. It ends after `at_most` whatever happens, so that no test leaves
/// one behind: one that hangs doesn't even notice that the core is gone.
pub fn run(args: &[String], open: Option<Open>, at_most: Duration) -> ! {
    // (a thread that panics would leave the others running)
    std::panic::set_hook(Box::new(|panic| end(101, format_args!("fake-app: {panic}"))));
    let flags = Flags::read(args).unwrap_or_else(|why| end(2, format_args!("fake-app: {why}")));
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
    let welcome = link::hello(&writer, &mut lines, &token).unwrap_or_else(|why| end(1, format_args!("fake-app: {why}")));
    let Welcome { tab, service, device, fps, scale, .. } = &welcome;
    say(format_args!("hello ok: tab {tab}, service {service}, device {device}, display fps {fps} scale {scale:.2}")); // never the key
    if let Some(code) = flags.due(flags.exit) {
        end(code, format_args!("exiting with {code}"));
    }

    let engine = Arc::new(Engine { flags, writer, game: Mutex::new(Game::new(*fps, *scale)), awake: Mutex::new(()) });
    let hears = engine.clone();
    thread::spawn(move || hears.listen(lines));
    let Some(open) = open.filter(|_| !service.is_empty()) else { stand_still() };
    let mut key = key(&welcome.key).unwrap_or_else(|| end(1, "fake-app: bad key in the hello reply"));
    key[0] ^= if engine.flags.bad_key { 0xFF } else { 0 };
    engine.play(open(&welcome, key).unwrap_or_else(|why| end(1, format_args!("fake-app: frames: {why}"))))
}

/// 32 bytes, as 64 digits.
fn key(digits: &str) -> Option<[u8; 32]> {
    let digit = |digit: &u8| char::from(*digit).to_digit(16).map(|n| n as u8);
    let bytes: Option<Vec<u8>> = digits.as_bytes().chunks(2).map(|two| Some(digit(&two[0])? << 4 | digit(two.get(1)?)?)).collect();
    bytes?.try_into().ok()
}

pub fn lock<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
    of.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Engine {
    fn pace(&self, game: &Game) -> u32 {
        match self.flags.fps {
            Fps::Of(fps) => fps,
            Fps::Display => game.fps,
        }
    }

    fn listen(&self, mut lines: Lines) -> ! {
        loop {
            let line = lines.next(&self.awake);
            // (it may hang by now, though it had read this one already)
            let _awake = lock(&self.awake);
            let line = match line {
                Ok(line) => line,
                Err(NoLine::Closed) => link::closed(),
                Err(NoLine::TooLong) => end(1, format_args!("fake-app: a line of more than {} bytes: exiting", APP_LINE_BYTES_MAX)),
            };
            let heard = {
                let mut game = lock(&self.game);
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

    fn play(&self, mut screen: Box<dyn Screen>) -> ! {
        let (crash_after, hang_after) = (self.flags.due(self.flags.crash_after), self.flags.due(self.flags.hang_after));
        let mut boxes = String::new();
        // pictures; and of the times it wanted to make one, those without a surface to draw on
        let (mut drawn, mut wanted, mut no_slot) = (0, 0, 0);
        let mut told = (Instant::now(), drawn, wanted, no_slot);
        let mut next = Instant::now();
        loop {
            if screen.gone() {
                end(0, "Deckhand is gone: exiting");
            }
            let (tick, visible, pace) = {
                let mut game = lock(&self.game);
                game.tick += 1;
                (game.tick, game.visible, self.pace(&game))
            };
            let frozen = self.flags.freeze_after.is_some_and(|after| drawn >= after);
            if visible && !frozen {
                wanted += 1;
                if let Some(size) = screen.acquire() {
                    let picture = lock(&self.game).picture((size.width as f32 / size.scale) as i64);
                    let now = game::boxes(&picture);
                    if now != boxes {
                        self.writer.line(&now);
                        boxes = now;
                    }
                    drawn += 1;
                    screen.draw(&picture, drawn, tick, self.flags.slow);
                } else {
                    no_slot += 1;
                }
            }
            if crash_after.is_some_and(|after| drawn >= after) {
                say_at_last(format_args!("crashing after {drawn} frames"));
                process::abort();
            }
            if hang_after.is_some_and(|after| drawn >= after) {
                let _awake = lock(&self.awake);
                screen.hang();
                say(format_args!("hanging after {drawn} frames"));
                stand_still();
            }
            if told.0.elapsed() > Duration::from_secs(1) {
                let Stats { sent, dropped, rings, ring, width, height } = screen.stats();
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
}

fn stand_still() -> ! {
    loop {
        thread::park();
    }
}
