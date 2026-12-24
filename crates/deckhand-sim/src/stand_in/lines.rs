//! What a test and the stand-in core say to each other: one line of JSON for each thing, on the program's stdin and stdout.
//!
//! The test says one line (`FromTest`), and reads lines (`ToTest`) until `done`. Nothing happens between two lines, and time
//! goes on only when the test says so. A client's messages go through as texts, just as they are on the wire, so whoever
//! writes a test puts frames around them and takes them off, and nothing else.
//!
//! ```text
//! > {"do":"begin"}
//! < {"is":"done"}
//! > {"do":"open","link":1,"peer":{"kind":"browser","device":"dev_1","key":"k"}}
//! < {"is":"done","due":5000}
//! > {"do":"say","link":1,"text":"{\"type\":\"hello\", … }"}
//! < {"is":"message","link":1,"text":"{\"type\":\"welcome\", … }"}
//! < {"is":"done"}
//! > {"do":"say","link":1,"text":"{\"type\":\"command\",\"id\":\"req_…_1\",\"command\":{\"type\":\"tab.close\",\"tab\":\"tab_1\"}}"}
//! < {"is":"runs","request":"req_…_1","by":{"kind":"user_in_browser","device":"dev_1"},"command":{"type":"tab.close","tab":"tab_1"}}
//! > {"do":"does","views":{"tabs":{}},"then":{"how":"done","reply":{}}}
//! < {"is":"message","link":1,"text":"{\"type\":\"view.delta\", … }"}
//! < {"is":"message","link":1,"text":"{\"type\":\"result\", … }"}
//! < {"is":"done"}
//! ```
//!
//! Links, requests, questions, streams, what is kept and what is told after a restart are the engine's own. What a command does
//! and what the views show is the test's, all of it, but for the commands `confirm.*` and `request.*`, the view `client`, and
//! the questions in `confirmations` that stand before a command. Whatever the test makes up is read by the protocol's own
//! types: one that can't exist is `wrong`, and the sentence names the field.

use std::collections::BTreeMap;

use deckhand_protocol::{
    caller::Caller,
    command::{Command, CommandName},
    error::Refusal,
    frame::Channel,
    id::{AskId, DeviceId, RequestId},
    text::{Line, Secret},
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// What a test says.
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case", deny_unknown_fields)]
pub enum FromTest {
    /// A new core, with nothing in its store, in place of the one before. Its time is 0, it has no links and shows no views.
    /// `version`: its own, as the welcome says it.
    Begin { version: Option<Line> },
    /// A link opens. Its number is higher than that of every link before it, since `begin`.
    Open { link: u64, peer: Peer },
    /// This came over the link: one message, the hello first. It needn't be one that can be read.
    Say { link: u64, text: String },
    /// The link is gone, and with it what is on its way to it. `by_them`: their program hung up or ended, instead of losing it.
    Close {
        link: u64,
        #[serde(default)]
        by_them: bool,
    },
    /// Whether its client reads from now on. While it doesn't, all that it is sent waits, up to the engine's limits.
    Read { link: u64, on: bool },
    /// It is so many milliseconds after `begin` now, and never earlier than before. What is due by then is done, each thing at
    /// its time.
    Time { now: u64 },
    /// What there is to see from now on, whatever the command: `Shows`.
    Show { views: Shows },
    /// From now on the user is asked before such a command is done. `words`: what would be lost. They stand at the end of the
    /// question. `null`: it is done without a question again.
    AskFirst { command: CommandName, words: Option<String> },
    /// What the command does that `runs` has told of.
    Does(Does),
    /// This request was told `later`, and goes on with that now. One that nobody waits for any more is `wrong`.
    Finish { request: RequestId, does: Does },
    /// The user answers this question, at the window of the core's own machine.
    Decide { ask: AskId, yes: bool },
    /// A domain says something by itself, like `doc.patch`, `terminal.attached` or `toast`. The messages that the engine makes
    /// (`welcome`, `result`, `finished`, `view.*`, `pong` …) are `wrong`.
    Send { link: u64, message: Value },
    /// A domain ends the link, with `why` in its last message: web access was turned off, say, or this browser was unpaired.
    EndLink { link: u64, why: Refusal },
    /// The core is killed, and starts anew. All its links are lost, without a last message. The views stay as they were said.
    /// `keeps_store`: it finds all that it had stored. Otherwise its store is a new one. `version`: another one, after an update.
    Restart { keeps_store: bool, version: Option<Line> },
}

/// Views by their name, each whole, as in `view.full`. `null`: that one isn't there any more. Those that aren't named stay.
/// In `confirmations` stand the questions of agents, terminals and plugins, beside those that the engine asks itself; so use
/// ids that it won't come to, like `ask_1000`.
pub type Shows = Map<String, Value>;

/// Who is at the other end, as the edge has proved it. (The command line, agents and plugins come with a token of their own,
/// and aren't here yet.)
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Peer {
    /// A browser whose cookie was good. `key`: the one that it was paired with, and that its hello has to say. Without it this
    /// browser isn't paired.
    Browser { device: DeviceId, key: Option<Secret> },
    /// Deckhand's window on the core's own machine. The token in its hello is `window`.
    Window {},
}

/// What a command does, or the rest of one.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Does {
    /// What it changes, for everybody who sees it. If the command is refused, none of it counts.
    #[serde(default)]
    pub views: Shows,
    pub then: Then,
}
#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "how", rename_all = "snake_case", deny_unknown_fields)]
pub enum Then {
    /// It is done. `large`: what is too large for the reply and follows it as a stream, each by its place in the reply
    /// (`/text`, `/images/0`), in Base64. What the reply says of it there is put in by the engine.
    Done {
        reply: Value,
        #[serde(default)]
        large: BTreeMap<String, String>,
    },
    Refused {
        refusal: Refusal,
    },
    /// It takes a while: `finish` ends it. `did`: something of it is done already, so if the core is killed now, the next one
    /// says `unknown`. Otherwise it says `not_run`.
    Later {
        #[serde(default)]
        did: bool,
    },
}

/// What the program says.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "is", rename_all = "snake_case")]
pub enum ToTest {
    /// One message for this link. All that is for one link stands here in the order in which it arrives.
    Message { link: u64, text: String },
    /// A whole stream for this link, in Base64: the test cuts it into frames of `CHUNK_BYTES_MAX` and closes the channel. The
    /// message that tells of it came before.
    Stream { link: u64, channel: Channel, bytes: String },
    /// The core has closed this link. What it had to say on it came before.
    Ended { link: u64 },
    /// This command is done now, and the engine waits: the next line has to be `does`. Whether it may be done, and whether the
    /// user agreed, is decided by then.
    Runs { request: RequestId, by: Caller, command: Box<Command> },
    /// The last line can't be: it isn't one of these, or what it made up doesn't exist. Nothing of it was done. A command that
    /// `runs` was about is refused as `internal`. `done` follows.
    Wrong { why: String },
    /// That was all. `due`: when the next thing is, as in `time`, if there is one.
    Done {
        #[serde(skip_serializing_if = "Option::is_none")]
        due: Option<u64>,
    },
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What stands at the head of this file is what the types read and write.
    #[test]
    fn the_example_is_one() {
        let example = include_str!("lines.rs").lines().filter_map(|line| line.strip_prefix("//! ")).filter(|line| line.starts_with(['<', '>']));
        let (mut said, mut told) = (0, 0);
        for line in example {
            let (who, json) = line.split_at(2);
            let json = json.replace("req_…_1", "req_0000000000000001_0000000000000001_1");
            if who == "> " {
                serde_json::from_str::<FromTest>(&json).unwrap_or_else(|why| panic!("{why}: {json}"));
                said += 1;
            } else {
                serde_json::from_str::<Value>(&json).unwrap_or_else(|why| panic!("{why}: {json}"));
                told += 1;
            }
        }
        assert_eq!((said, told), (5, 8));
    }
}
