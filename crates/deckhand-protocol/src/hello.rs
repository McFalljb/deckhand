//! The first message of a link, for every kind of client, and its answer. Until it is accepted a link has no
//! caller, and nothing can be asked.
//!
//! What a client says of itself decides which proof is looked at, never what it may do: a window proves its
//! token and its signature, a browser its cookie and key, a machine the key its connection was made with.
//! A kind that isn't here is refused, a sandbox's included.
//!
//! What the two sides promise each other from here on stands at the head of `message`. The program of an app tab isn't such
//! a client: it says hello in its own protocol, and is answered in that (`bridge`).

use serde_json::Value;

use crate::{
    agent::Integration,
    bridge::{self, AppHello},
    caller::Caller,
    command::CommandName,
    error::{ErrorCode, Refusal},
    id::{ClientId, HasIds, MachineId, SeeId, StoreEpoch},
    json::{self, BadJson},
    limits::{HELLO_BYTES_MAX, HELLO_JSON},
    macros::{args, union, wire},
    number::{Count, Serial},
    text::{Line, Secret, Sha256},
    version::{OrNew, PROTOCOL, Protocol, Skew},
    view::ViewRev,
};

args! {
    /// `version`: of the client's own program; a development build has none. `run`: from everybody who sends commands, on
    /// the first link and on each later one. A link without it can send none.
    pub struct Hello { protocol: Protocol, client: Client ; version: Line, run: ClientRun }

    /// Deckhand's window on this machine.
    pub struct WindowHello { token: Secret }
    /// A paired browser. Its cookie was seen before the link was made; this is the other half.
    pub struct BrowserHello { key: Secret }
    /// The Deckhand of another machine, through the edge, which has checked its key.
    pub struct MachineHello { machine: MachineId, name: Line }
    /// The CLI and scripts, for whoever the token was made for: an agent, a job, or the user's own scripts.
    pub struct ProgramHello { token: Secret }
    /// Deckhand's part inside an agent.
    pub struct IntegrationHello { token: Secret, integration: Integration }
    /// A plugin's worker, over a link of its own. `package`: the hash of what the user approved. The core gave it both, through
    /// its host (`plugin::HostSettings`).
    pub struct PluginHello { token: Secret, package: Sha256 }

    /// Which run of the client this link is of. `received`: the serial up to which it has every answer, 0 at first.
    #[derive(Copy)]
    pub struct ClientRun { id: ClientId, received: Count }
}

union! {
    "type"
    /// The first message, as it is sent.
    pub enum FirstWords {
        Hello(Hello) = "hello",
    }
    "kind"
    pub enum Client {
        Window(WindowHello) = "window",
        Browser(BrowserHello) = "browser",
        Machine(MachineHello) = "machine",
        Program(ProgramHello) = "program",
        Integration(IntegrationHello) = "integration",
        Plugin(PluginHello) = "plugin",
    }
}

wire! {
    /// The core knows who this is. `store_epoch`: what every request id of this link begins with. `commands`: those that
    /// this caller can do something with, as of now. `again`: the core knows this run, and has answers for it. Without it,
    /// it has none, and the next answer has the serial 1.
    pub struct Welcome { protocol: u16, core: CoreInfo, store_epoch: StoreEpoch, caller: Caller, commands: Vec<OrNew<CommandName>> ; again: Again }
    /// The answers that come again, right after the welcome: those with a serial above `after`, up to `up_to`. (The same
    /// number twice: none.) The client takes `after` as its own, whatever it is. If it is more than the `received` of its
    /// hello, the ones between are gone: it asks what became of those requests. If it is less, the core counts anew, and all
    /// that comes now is new. What comes again names its streams, and they don't come a second time. Every answer after `up_to`
    /// is a new one, and brings them. (All of it: `message`, 4.)
    #[derive(Copy)]
    pub struct Again { after: Count, up_to: Count }
    /// `epoch`: of this run, as in every `ViewRev`. `managed`: installed by Deckhand, so it can be updated.
    pub struct CoreInfo { machine: MachineId, name: Line, epoch: Serial, os: Line, arch: Line, managed: bool ; version: Line, runs_without_login: bool }
    /// Why the core ends this link: the last message on it, instead of a welcome or at any time later.
    pub struct Refused { protocol: Protocol, refusal: Refusal }
}
impl Welcome {
    /// Whether this core has the command, and this client can do something with it: ask before you offer one.
    pub fn has(&self, command: CommandName) -> bool {
        self.commands.contains(&OrNew::Known(command))
    }
}

/// How the first message is read.
#[derive(Debug, Clone, PartialEq)]
pub enum FirstMessage {
    /// Whoever it is speaks a protocol both know.
    Hello { protocol: u16, hello: Box<Hello> },
    /// The program of an app tab, or why it can't be one. Its answer has this id, and is of its own protocol.
    App { id: String, hello: Result<AppHello, Refusal> },
    /// The answer to give before the link is closed.
    Refuse(Refused),
}

/// Reads a link's first message. Versions are compared before anything else is looked at: its type and its protocol's
/// two numbers are all that stays the same in every version of it, so that two can always tell each other apart.
pub fn read_hello(bytes: &[u8]) -> FirstMessage {
    let refuse = |code, message: &str| FirstMessage::Refuse(Refused { protocol: PROTOCOL, refusal: Refusal::new(code, message) });
    if bytes.len() > HELLO_BYTES_MAX as usize {
        return refuse(ErrorCode::TooLarge, "The first message is too large.");
    }
    if let Err(BadJson(why)) = json::check(bytes, HELLO_JSON) {
        return refuse(ErrorCode::HelloFirst, &format!("The first message has to be hello: {why}."));
    }
    let [kind, speaks, accepts] = json::words(bytes, [&["type"], &["protocol", "speaks"], &["protocol", "accepts"]]);
    if kind != "hello" {
        return refuse(ErrorCode::HelloFirst, "The first message has to be hello.");
    }
    if let Some((id, hello)) = bridge::hello(bytes) {
        return FirstMessage::App { id, hello };
    }
    // (what is wrong with it, but nothing of what was in it: there is a token in it)
    let unknown = || refuse(ErrorCode::BadMessage, "The hello isn't one that Deckhand knows: its version, its kind of client or one of its fields.");
    let version = |number: Value| number.as_u64().map(|number| number.try_into().unwrap_or(u16::MAX));
    let (Some(speaks), Some(accepts)) = (version(speaks), version(accepts)) else { return unknown() };
    let protocol = match PROTOCOL.agree(Protocol { speaks, accepts }) {
        Ok(protocol) => protocol,
        Err(Skew::TheyAreOlder) => return refuse(ErrorCode::ClientOutdated, "This client is older than Deckhand."),
        Err(Skew::TheyAreNewer) => return refuse(ErrorCode::CoreOutdated, "This client is newer than Deckhand."),
    };
    match json::parse(bytes) {
        Ok(FirstWords::Hello(hello)) => FirstMessage::Hello { protocol, hello: Box::new(hello) },
        Err(_) => unknown(),
    }
}

/// The hello as it is sent.
pub fn write_hello(hello: &Hello) -> Vec<u8> {
    serde_json::to_vec(&FirstWords::Hello(hello.clone())).expect("a hello is JSON")
}

/// Whether a link that was taken up again can go on, or has to begin with everything anew.
pub fn same_run(before: ViewRev, now: &CoreInfo) -> bool {
    before.epoch == now.epoch
}

impl HasIds for FirstMessage {
    fn each_id(&mut self, see: SeeId<'_>) {
        if let Self::Hello { hello, .. } = self {
            hello.each_id(see);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample::{Sample, Source};
    use proptest::prelude::*;
    use serde_json::json;

    fn first(value: Value) -> FirstMessage {
        read_hello(&serde_json::to_vec(&value).unwrap())
    }
    fn refusal(value: Value) -> ErrorCode {
        match first(value) {
            FirstMessage::Refuse(refused) => refused.refusal.code(),
            other => panic!("{other:?}"),
        }
    }
    fn hello(protocol: Value, client: Value) -> Value {
        json!({ "type": "hello", "protocol": protocol, "client": client })
    }

    proptest! {
        #[test]
        fn every_kind_of_client_can_say_hello(bytes in proptest::collection::vec(any::<u8>(), 0..80)) {
            let hello = Hello { protocol: PROTOCOL, ..Sample::sample(&mut Source::new(bytes)) };
            prop_assert_eq!(read_hello(&write_hello(&hello)), FirstMessage::Hello { protocol: PROTOCOL.speaks, hello: Box::new(hello) });
        }
        #[test]
        fn no_bytes_make_it_panic(bytes in proptest::collection::vec(any::<u8>(), 0..80)) {
            prop_assert!(matches!(read_hello(&bytes), FirstMessage::Refuse(_)));
        }
    }

    #[test]
    fn another_version_is_told_which_side_is_old() {
        let client = || json!({ "kind": "program", "token": "t" });
        assert_eq!(refusal(hello(json!({ "speaks": 1, "accepts": 1 }), client())), ErrorCode::ClientOutdated);
        assert_eq!(refusal(hello(json!({ "speaks": 9, "accepts": 9, "new": true }), json!({ "kind": "unheard of" }))), ErrorCode::CoreOutdated);
        assert!(matches!(first(hello(json!({ "speaks": 9, "accepts": 2 }), client())), FirstMessage::Hello { protocol: 2, .. }));
        // One without a version is no older one.
        for none in [json!(null), json!(1), json!({}), json!({ "speaks": 1 }), json!({ "speaks": 2 }), json!({ "speaks": 9 }), json!({ "accepts": 2 }), json!({ "speaks": "2", "accepts": 2 })] {
            assert_eq!(refusal(hello(none.clone(), client())), ErrorCode::BadMessage, "{none}");
        }
        assert_eq!(refusal(hello(json!({ "speaks": 2, "accepts": -1 }), client())), ErrorCode::BadMessage);
        assert_eq!(refusal(json!({ "type": "hello", "token": "t" })), ErrorCode::BadMessage);
    }

    #[test]
    fn only_a_known_client_gets_in() {
        let ours = || json!({ "speaks": 2, "accepts": 2 });
        for kind in ["sandboxed", "core", "user", "app", "", "Window"] {
            assert_eq!(refusal(hello(ours(), json!({ "kind": kind, "token": "t" }))), ErrorCode::BadMessage, "{kind}");
        }
        assert_eq!(refusal(hello(ours(), json!({ "kind": "window" }))), ErrorCode::BadMessage, "without its token");
        assert_eq!(refusal(hello(ours(), json!({ "kind": "program", "token": "t", "caller": "user" }))), ErrorCode::BadMessage, "it can't say who it is");
        assert_eq!(refusal(json!({ "type": "command" })), ErrorCode::HelloFirst);
        assert_eq!(refusal(json!([])), ErrorCode::HelloFirst);
        assert_eq!(refusal(hello(ours(), json!({ "kind": "program", "token": "t".repeat(HELLO_BYTES_MAX as usize) }))), ErrorCode::TooLarge);
    }

    #[test]
    fn a_hostile_first_message_is_answered() {
        let deep = b"[".repeat(HELLO_BYTES_MAX as usize);
        let nested = [br#"{"type":"hello","x":"#.as_slice(), &b"[".repeat(5000), &b"]".repeat(5000), b"}"].concat();
        let not_utf8 = b"{\"type\":\"hello\",\"x\":\"\xff\xfe\"}".to_vec();
        for hostile in [deep, nested, not_utf8, br#"{"type":"hello","type":"hello"}"#.to_vec()] {
            assert!(matches!(read_hello(&hostile), FirstMessage::Refuse(refused) if refused.refusal.code() == ErrorCode::HelloFirst), "{}", String::from_utf8_lossy(&hostile[..40.min(hostile.len())]));
        }
    }

    #[test]
    fn a_refusal_never_repeats_the_token() {
        let token = "hunter2";
        let FirstMessage::Refuse(refused) = first(hello(json!({ "speaks": 2, "accepts": 2 }), json!({ "kind": "program", "token": [token] }))) else { panic!() };
        assert!(!serde_json::to_string(&refused).unwrap().contains(token));
    }
}
