//! `deckhand mcp`: Deckhand's tools for a harness that speaks MCP, which runs this program for as long as its agent lives and
//! talks with it over standard input and output.
//!
//! | To find | Look in |
//! |---|---|
//! | the threads: who reads, writes, asks and does | here |
//! | which request is answered when, and which call runs | [`server`] |
//! | one call, from its arguments to its answer | [`tool`] |
//! | which tools this agent has now | [`offers`] |
//! | a line of JSON-RPC | [`rpc`] |
//!
//! **One thread decides,** and waits for nothing but what the others tell it. One reads, one writes, one asks the core now and
//! then which tools there are, and each call that runs has one with a link of its own. So nothing holds up anything else: not a
//! `wait` of an hour, nor a harness that reads no answers. When the harness has no more to say, all of it ends with the program.

mod offers;
mod rpc;
mod server;
#[cfg(test)]
mod tests;
mod tool;

use std::{
    collections::BTreeMap,
    io::{self, BufRead, BufReader, Read},
    sync::{
        Arc,
        mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender, TrySendError},
    },
    thread,
    time::{Duration, Instant},
};

use deckhand_protocol::catalogue::tools::{Harness, Profile, Tool};

use crate::{
    ask::{HELLO, connect},
    edge, run,
};
use offers::{Offers, Unknown};
use rpc::LINE_MAX;
use server::{Came, Do, LIMITS, Number, Server};
use tool::{Doing, Stop};

/// What this program's first argument is then.
pub const WORD: &str = "mcp";

/// If nobody knows by then which tools there are, the harness is told that: it waits for no server much longer than this.
const KNOWN_BY: Duration = Duration::from_secs(8);
/// After the harness has said its last. All that still runs is ended until then.
const ENDS: Duration = Duration::from_millis(600);
/// The core tells nobody when an agent may do more or less than before. So it is asked: so often, and with each call.
const LOOK_AGAIN: Duration = Duration::from_secs(30);
/// The same as long as there is no core, a little longer each time.
const LOOK_SOON: Duration = Duration::from_millis(100);

/// `typed`: what stands behind the word.
pub fn run(typed: &[String]) -> u8 {
    match profile(typed) {
        Ok(profile) => serve(profile),
        Err(why) => {
            edge::complain(&format!("deckhand: {why} It is run like this: `deckhand {WORD} --profile HARNESS`, with `--no-shell` for an agent whose shell is off or can't reach Deckhand.\n"));
            run::USAGE
        }
    }
}
/// Whoever starts a harness knows both. (Pi has Deckhand's part in itself, and no use for this.)
fn profile(typed: &[String]) -> Result<Profile, String> {
    let known = || Harness::ALL.iter().copied().filter(|harness| *harness != Harness::Pi);
    let (mut harness, mut shell) = (None, true);
    let mut words = typed.iter().map(String::as_str);
    while let Some(word) = words.next() {
        let name = match word {
            "--no-shell" => {
                shell = false;
                continue;
            }
            "--profile" => words.next().unwrap_or_default(),
            _ => word.strip_prefix("--profile=").ok_or("There is something here that it doesn't take.")?,
        };
        let names = || known().map(Harness::name).collect::<Vec<_>>().join(", ");
        harness = Some(known().find(|harness| harness.name() == name).ok_or_else(|| format!("A profile is one of: {}.", names()))?);
    }
    harness.map(|harness| Profile { harness, shell }).ok_or("It doesn't say for which harness.".into())
}

/// A call that runs, as the thread that decides has it.
struct Runs {
    stop: Arc<Stop>,
    taken: Sender<bool>,
}

fn serve(profile: Profile) -> u8 {
    // (whoever has something to say waits until it is heard, so nothing piles up in between)
    let (tells, came) = mpsc::sync_channel(0);
    let (writes, lines) = mpsc::channel();
    let (look, looks) = mpsc::sync_channel(1);
    thread::spawn({
        let tells = tells.clone();
        move || reads(io::stdin().lock(), &tells)
    });
    thread::spawn({
        let tells = tells.clone();
        move || writes_each(&lines, &tells)
    });
    thread::spawn({
        let tells = tells.clone();
        move || looks_again(profile, &tells, &looks)
    });
    let mut server = Server::new(profile, LIMITS);
    let mut runs = BTreeMap::new();
    let known_by = Instant::now() + KNOWN_BY;
    let mut ends_by = None;
    while !server.is_done() && !server.is_deaf() {
        let until = ends_by.or(server.is_unsure().then_some(known_by));
        let came = match until.map_or_else(|| came.recv().map_err(RecvTimeoutError::from), |until| came.recv_timeout(until.saturating_duration_since(Instant::now()))) {
            Ok(came) => came,
            Err(RecvTimeoutError::Timeout) if ends_by.is_none() => Came::Late,
            Err(_) => break,
        };
        if matches!(came, Came::End) {
            ends_by = Some(Instant::now() + ENDS);
        }
        for what in server.takes(came) {
            match what {
                Do::Write(line) => drop(writes.send(line)),
                Do::Begin(call, tool, arguments) => drop(runs.insert(call, begins(call, tool, arguments, profile, tells.clone()))),
                Do::Stop(call) => runs[&call].stop.stop(),
                Do::Taken(call, is_taken) => drop(runs.remove(&call).expect("it runs").taken.send(is_taken)),
                // (if it is to look already, that is enough)
                Do::Look => match look.try_send(()) {
                    Ok(()) | Err(TrySendError::Full(())) => {}
                    Err(TrySendError::Disconnected(())) => unreachable!("it looks as long as somebody listens"),
                },
            }
        }
    }
    // (the links close with this program, and what a call only waited for ends with its link)
    if server.is_deaf() { run::FAILED } else { run::DONE }
}

fn begins(call: Number, tool: Tool, arguments: deckhand_protocol::json::Typed, profile: Profile, tells: SyncSender<Came>) -> Runs {
    let (stop, (taken, is_taken)) = (Arc::new(Stop::default()), mpsc::channel());
    let runs = Runs { stop: stop.clone(), taken };
    thread::spawn(move || {
        let mut doing = Doing::default();
        let done = doing.does(tool, &arguments, profile, &stop, |looked| drop(tells.send(Came::Looked(looked))));
        // (an error: nobody listens any more, and the program ends)
        if tells.send(Came::Did(call, done)).is_ok()
            && let Ok(is_taken) = is_taken.recv()
        {
            if is_taken {
                doing.was_read();
            }
            let _ = tells.send(Came::Gone(call));
        }
    });
    runs
}

/// Each line of the input that isn't empty. What stands behind the last line end is none.
fn reads(from: impl Read, tells: &SyncSender<Came>) {
    let mut from = BufReader::new(from);
    let mut line = vec![];
    let mut is_too_long = false;
    loop {
        line.clear();
        let read = (&mut from).take(LINE_MAX as u64 + 1).read_until(b'\n', &mut line);
        let has_end = line.pop_if(|last| *last == b'\n').is_some();
        let came = match (read, has_end) {
            (Err(_) | Ok(0), _) => Came::End,
            (Ok(_), false) if line.len() <= LINE_MAX => Came::End,
            // (its rest is still to come)
            (Ok(_), false) => {
                is_too_long = true;
                continue;
            }
            (Ok(_), true) if std::mem::take(&mut is_too_long) => Came::TooLong,
            (Ok(_), true) if line.trim_ascii().is_empty() => continue,
            (Ok(_), true) => Came::Line(line.trim_ascii().to_vec()),
        };
        let is_end = matches!(came, Came::End);
        if tells.send(came).is_err() || is_end {
            return;
        }
    }
}
fn writes_each(lines: &Receiver<String>, tells: &SyncSender<Came>) {
    for line in lines {
        let came = if edge::print(&line).is_ok() { Came::Wrote } else { Came::Deaf };
        if tells.send(came).is_err() {
            return;
        }
    }
}
fn looks_again(profile: Profile, tells: &SyncSender<Came>, now: &Receiver<()>) {
    let mut pause = LOOK_SOON;
    loop {
        let looked = connect(Instant::now() + HELLO).map(|core| Offers::of(profile, core.welcome())).map_err(|why| Unknown::of(&why));
        pause = if matches!(&looked, Err(why) if !why.is_final) { (pause * 2).min(LOOK_AGAIN) } else { LOOK_AGAIN };
        if tells.send(Came::Looked(looked)).is_err() || matches!(now.recv_timeout(pause), Err(RecvTimeoutError::Disconnected)) {
            return;
        }
    }
}
