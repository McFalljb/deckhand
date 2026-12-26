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
//! > {"do":"say","link":1,"text":"{\"type\":\"hello\",\"protocol\":{\"speaks\":2,\"accepts\":2},\"client\":{\"kind\":\"browser\",\"key\":\"k\"},\"run\":{\"id\":\"00000000000000a1\",\"received\":0}}"}
//! < {"is":"message","link":1,"text":"{\"type\":\"welcome\",…}"}
//! < {"is":"done"}
//! > {"do":"say","link":1,"text":"{\"type\":\"view.subscribe\",\"views\":[{\"kind\":\"view\",\"view\":\"tabs\"}]}"}
//! < {"is":"message","link":1,"text":"{\"type\":\"view.full\",\"at\":{\"epoch\":\"1\",\"rev\":1},\"views\":{}}"}
//! < {"is":"done"}
//! > {"do":"say","link":1,"text":"{\"type\":\"command\",\"id\":\"req_…_1\",\"command\":{\"type\":\"tab.close\",\"tab\":\"tab_1\"}}"}
//! < {"is":"runs","request":"req_…_1","by":{"kind":"user_in_browser","device":"dev_1"},"command":{"type":"tab.close","tab":"tab_1"}}
//! > {"do":"does","views":{"tabs":{}},"then":{"how":"done","reply":{}}}
//! < {"is":"message","link":1,"text":"{\"type\":\"view.full\",\"at\":{\"epoch\":\"1\",\"rev\":2},\"views\":{\"tabs\":{}}}"}
//! < {"is":"message","link":1,"text":"{\"type\":\"result\",\"id\":\"req_…_1\",…}"}
//! < {"is":"done"}
//! > {"do":"files","files":[{"path":"/home/ada/a.txt","text":"ab","tab":"tab_1"}]}
//! < {"is":"done"}
//! > {"do":"say","link":1,"text":"{\"type\":\"command\",\"id\":\"req_…_2\",\"command\":{\"type\":\"doc.open\",\"target\":{\"kind\":\"tab\",\"tab\":\"tab_1\"}}}"}
//! < {"is":"message","link":1,"text":"{\"type\":\"result\",\"id\":\"req_…_2\",…\"pending\"…}"}
//! < {"is":"message","link":1,"text":"{\"type\":\"finished\",\"id\":\"req_…_2\",…\"rev\":0,…}"}
//! < {"is":"stream","link":1,"channel":1,"bytes":"YWI="}
//! < {"is":"done"}
//! ```
//!
//! A real core that nobody has needed for ten minutes ends. Something needs this one all the time, so that never comes.
//!
//! Links, requests, questions, streams, what is kept and what is told after a restart are the engine's own. What a command does
//! and what the views show is the test's, all of it, but for the commands `confirm.*` and `request.*`, the view `client`, the
//! questions in `confirmations` that stand before a command, and the documents once there are `files`. Whatever the test makes up is read by the protocol's own
//! types: one that can't exist is `wrong`, and the sentence names the field. So is a field that no type knows, also a `null`.
//!
//! An agent that `runs` is one of the core's own: what it reports, what it is to be told and its `wait`s are done by the core, and the
//! test hears of each such command with `did`. (Its notices go by the core's time, too: one that got lost comes again 5 s later.)
//!
//! What is too large for a message comes as a `stream` to every client, whatever it speaks. On a real link only frames carry
//! one: a client that speaks lines of JSON has no channels, and is told of a stream that never comes. One that wants such things
//! speaks frames (`deckhand_protocol::frame`; the first byte that it sends says which).

use std::collections::BTreeMap;

use deckhand_core::engine::stand_in::why;
use deckhand_protocol::{
    caller::Caller,
    command::{Command, CommandName},
    error::Refusal,
    frame::Channel,
    id::{AgentId, AskId, DeviceId, PluginId, RequestId, TabId},
    plugin::PluginCapability,
    policy::Level,
    text::{Line, Secret, Sha256},
};
use serde::{Deserialize, Deserializer, Serialize, de::Error as _};
use serde_json::{Map, Value};

/// What a test says.
#[derive(Debug, Clone, Deserialize)]
#[serde(remote = "Self", rename_all = "snake_case", deny_unknown_fields)]
pub enum FromTest {
    /// A new core, with nothing in its store, in place of the one before. Its time is 0, it has no links and shows no views.
    /// `version`: its own, as the welcome says it. `large_view`: a view whose message has more bytes comes as `view.large`,
    /// with its stream; 16 MiB if left out, and never more.
    Begin { version: Option<Line>, large_view: Option<u64> },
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
    /// The core has these files, in `/home/ada`, and each is shown by a tab. Everybody may read and write them. From now on the
    /// documents are its own: `doc.open`, `doc.edit`, `doc.undo`, `doc.redo`, `doc.close`, what is told of them, and the view `docs`.
    Files { files: Vec<File> },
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
    /// A domain says something by itself: `doc.*`, `terminal.*`, `news`, `plugin.bundles` or `toast`. The messages that the
    /// engine makes (`welcome`, `result`, `finished`, `view.*`, `event`, `call`, `pong` …) are `wrong`. What it names comes with
    /// nothing: not the code of a plugin's panel, nor the bytes of a terminal.
    Send { link: u64, message: Value },
    /// A domain says that this happened: a `Happened`, as in an `event`. Whoever listens for it hears it, by the engine's rules, and
    /// a plugin hears what is its own. The event `command` is the engine's, and `wrong`.
    Happens { what: Value },
    /// The program of this agent runs, from now on and once for each store: see above.
    Runs { agent: AgentId },
    /// Something happened that this agent is to be told: a `NewsItem`.
    Tell { agent: AgentId, news: Value, quiet: Option<bool> },
    /// The core asks this integration something: a `CallWhat`. `answered` says under the same number what came of it.
    Asks { link: u64, n: u32, what: Value },
    /// A domain ends the link, with `why` in its last message: web access was turned off, say, or this browser was unpaired.
    /// `why`: a `Refusal`.
    EndLink { link: u64, why: Value },
    /// The core is killed, and starts anew. All its links are lost, without a last message. The views stay as they were said.
    /// `keeps_store`: it finds all that it had stored. Otherwise its store is a new one, and it counts its runs by the clock
    /// alone. That shows the milliseconds of `time` here, so the epoch of its views can be the same as before, or lower: a
    /// client has to get along with that (`deckhand_protocol::message`, 9). `version`: another one, after an update; if left
    /// out, it is as before.
    Restart { keeps_store: bool, version: Option<Line> },
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct File {
    pub path: String,
    pub text: String,
    pub tab: TabId,
}

/// Views by their name, each whole, as in `view.full`. `null`: that one isn't there any more. Those that aren't named stay.
/// In `confirmations` stand the questions of agents, terminals and plugins, beside those that the engine asks itself; so use
/// ids that it won't come to, like `ask_1000`.
pub type Shows = Map<String, Value>;

/// Who is at the other end, as the edge has proved it. `token`: the one that Deckhand gave them, and that their hello has to
/// say. They have it from now on. Whoever opens a link with the wrong one says another in the hello.
#[derive(Debug, Clone, Deserialize)]
#[serde(remote = "Self", rename_all = "snake_case", deny_unknown_fields)]
pub enum Peer {
    /// A browser whose cookie was good. `key`: the one that it was paired with, and that its hello has to say. Without it this
    /// browser isn't paired.
    Browser { device: DeviceId, key: Option<Secret> },
    /// Deckhand's window on the core's own machine. The token in its hello is `window`.
    Window {},
    /// The agent of a tab: its command line, or Deckhand's part inside it. `level`: it may what such an agent may on this
    /// level, on all its links and from now on.
    Agent { agent: AgentId, level: Level, token: Secret },
    /// The user's own script, or the command line in a tab of theirs.
    Script { token: Secret },
    /// A plugin's worker. `package`: the hash of its version, which its hello has to say too. `may`: what the user agreed to.
    Plugin { plugin: PluginId, package: Sha256, may: Vec<PluginCapability>, token: Secret },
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
#[serde(remote = "Self", rename_all = "snake_case", deny_unknown_fields)]
pub enum Then {
    /// It is done. `large`: what is too large for the reply and follows it as a stream, each by its place in the reply
    /// (`/text`, `/images/0`), in Base64. What the reply says of it there is put in by the engine: a reply that says of a
    /// stream by itself is `wrong`, for none would come.
    Done {
        reply: Value,
        #[serde(default)]
        large: BTreeMap<String, String>,
    },
    /// `refusal`: a `Refusal`, with its `code` and its `message`.
    Refused { refusal: Value },
    /// It takes a while: `finish` ends it. `did`: something of it is done already, so if the core is killed now, the next one
    /// says `unknown`. Otherwise, and if it moved no view, it says `not_run`.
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
    /// The core has closed this link. What it had to say on it came before. What a test still does with it does nothing, for
    /// that can cross on the way.
    Ended { link: u64 },
    /// This command is done now, and the engine waits: the next line has to be `does`. Whether it may be done, and whether the
    /// user agreed, is decided by then.
    Runs { request: RequestId, by: Caller, command: Box<Command> },
    /// An agent that `runs` did this, and the core didn't refuse it.
    Did { request: RequestId, command: Box<Command> },
    /// What came of `asks`. Without a `refusal` it was done.
    Answered { n: u32, refusal: Option<Refusal> },
    /// The last line can't be: it isn't one of these, or what it made up doesn't exist. Nothing of it was done. A command that
    /// `runs` was about is refused as `internal`. `done` follows.
    Wrong { why: String },
    /// That was all. `due`: when the next thing is, as in `time`, if there is one.
    Done {
        #[serde(skip_serializing_if = "Option::is_none")]
        due: Option<u64>,
    },
}

/// `{"do": "x", …}` as serde reads `{"x": {…}}`. The way that it reads the first by itself is through a copy of its own, and
/// from that the protocol's types can't be read.
macro_rules! by_word {
    ($( $t:ident $word:literal; )*) => { $(
        impl<'de> Deserialize<'de> for $t {
            fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
                let mut fields = Map::deserialize(from)?;
                let Some(Value::String(which)) = fields.remove($word) else { return Err(D::Error::missing_field($word)) };
                let it = serde_json::json!({ which: fields }).to_string();
                Self::deserialize(&mut serde_json::Deserializer::from_str(&it)).map_err(|error| D::Error::custom(why(&error)))
            }
        }
    )* };
}
by_word! {
    FromTest "do";
    Peer "kind";
    Then "how";
}
