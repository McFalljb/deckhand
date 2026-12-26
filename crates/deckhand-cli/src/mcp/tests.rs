//! What a harness is told, without a core: every order of a few calls, cancels, lists, ends and writes, and each kind of line.

use std::{
    collections::{BTreeMap, BTreeSet, HashSet, VecDeque},
    hash::{DefaultHasher, Hash, Hasher},
    sync::LazyLock,
};

use deckhand_protocol::{
    catalogue::tools::{Harness, Profile},
    hello::Welcome,
};
use serde_json::{Value, json};

use super::{
    offers::{Looked, Offers, Unknown},
    rpc::Done,
    server::{Came, Do, LIMITS, Limits, Number, Server},
};

const CLAUDE: Profile = Profile { harness: Harness::Claude, shell: true };

fn offers(profile: Profile, role: &str, commands: &[&str]) -> Offers {
    let core = json!({ "machine": "0123456789abcdef", "name": "x", "epoch": "1", "os": "x", "arch": "x", "managed": false });
    let caller = json!({ "kind": "agent", "agent": "agt_1", "role": role });
    let welcome = json!({ "protocol": 2, "core": core, "store_epoch": "0000000000000001", "caller": caller, "commands": commands });
    Offers::of(profile, &serde_json::from_value::<Welcome>(welcome).unwrap())
}
fn unknown(is_final: bool) -> Looked {
    Err(Unknown { why: "Nobody knows.".into(), is_final })
}

// ---- every order

/// What can happen next. A request is known by its number: they are counted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Now {
    Calls,
    Lists,
    Begins,
    /// A request comes with the id of this one.
    Again(u64),
    Cancels(u64),
    /// What the agent has is now this many tools, or nobody knows, for good or not.
    Has(usize),
    IsUnknown(bool),
    IsLate,
    Ends,
    IsDeaf,
    Does(Number),
    IsGone(Number),
    Wrote,
}
#[derive(Debug, Clone, Copy, PartialEq)]
enum Request {
    Call,
    List,
    Begin,
}

/// All that it has to hold to, from what goes in and out alone.
#[derive(Debug, Clone, Default)]
struct Judge {
    requests: Vec<Request>,
    cancelled: BTreeSet<u64>,
    answered: BTreeSet<u64>,
    /// Those that were refused, for there was no room.
    refused: BTreeSet<u64>,
    twice: usize,
    /// Which request each call is of, and what is over for it by now.
    begun: BTreeMap<Number, u64>,
    stopped: BTreeSet<Number>,
    done: BTreeSet<Number>,
    taken: BTreeMap<Number, bool>,
    gone: BTreeSet<Number>,
    /// The line that is written now.
    writes: Option<Value>,
    /// What was known, one after the other, and how much of that was when each request came.
    known: Vec<Option<usize>>,
    since: Vec<usize>,
    looked: usize,
    /// What the harness takes for its tools. `None`: it hasn't asked, or knows that it has to ask again.
    believes: Option<Value>,
    is_over: bool,
}
const SMALL: Limits = Limits { run: 2, wait: 1, ..LIMITS };
const HAS: [&[&str]; 2] = [&[], &["wait", "agent.stop"]];

/// `None`: that nobody knows it.
fn list(known: Option<usize>) -> Value {
    static LISTS: LazyLock<Vec<Value>> = LazyLock::new(|| HAS.iter().map(|has| serde_json::to_value(offers(CLAUDE, "tab_agent", has).server(CLAUDE).tools).unwrap()).collect());
    known.map_or(Value::Null, |many| LISTS[many].clone())
}

#[derive(Debug, Clone)]
struct World {
    server: Server,
    judge: Judge,
}
impl World {
    fn new() -> Self {
        Self { server: Server::new(CLAUDE, SMALL), judge: Judge::default() }
    }
    fn can(&self, bounds: &Bounds) -> Vec<Now> {
        let judge = &self.judge;
        let ids = || 1..=judge.requests.len() as u64;
        let mut can = vec![];
        if !judge.is_over {
            if judge.requests.len() < bounds.requests {
                can.extend(bounds.asks);
            }
            can.extend(ids().filter(|id| !judge.cancelled.contains(id)).map(Now::Cancels));
            can.extend(ids().filter(|id| judge.twice == 0 && self.waits(*id)).map(Now::Again));
            can.push(Now::Ends);
        }
        if judge.looked < bounds.looks {
            can.extend([Now::Has(0), Now::Has(1), Now::IsUnknown(false), Now::IsUnknown(true)]);
            can.extend(judge.known.is_empty().then_some(Now::IsLate));
        }
        can.push(Now::IsDeaf);
        can.extend(judge.begun.keys().filter(|call| !judge.done.contains(call)).map(|call| Now::Does(*call)));
        can.extend(judge.taken.keys().filter(|call| !judge.gone.contains(call)).map(|call| Now::IsGone(*call)));
        can.extend(judge.writes.is_some().then_some(Now::Wrote));
        can
    }
    /// Whether an answer to this request is still to come.
    fn waits(&self, id: u64) -> bool {
        let under_way = self.judge.writes.as_ref().is_some_and(|line| line["id"] == id);
        !self.judge.cancelled.contains(&id) && (under_way || !self.judge.answered.contains(&id))
    }
    fn goes_on(&mut self, now: Now) {
        let line = |line: Value| Came::Line(line.to_string().into_bytes());
        let asks = |judge: &mut Judge, what, method: &str, params: Value| {
            judge.requests.push(what);
            judge.since.push(judge.known.len());
            line(json!({ "jsonrpc": "2.0", "id": judge.requests.len(), "method": method, "params": params }))
        };
        let judge = &mut self.judge;
        let came = match now {
            Now::Calls => {
                let arguments = json!({ "time_ms": judge.requests.len() + 1 });
                asks(judge, Request::Call, "tools/call", json!({ "name": "wait", "arguments": arguments }))
            }
            Now::Lists => asks(judge, Request::List, "tools/list", json!({})),
            Now::Begins => asks(judge, Request::Begin, "initialize", json!({ "protocolVersion": "1" })),
            Now::Again(id) => line(json!({ "id": id, "method": "ping" })),
            Now::Cancels(id) => line(json!({ "method": "notifications/cancelled", "params": { "requestId": id } })),
            Now::Has(many) => {
                judge.known.push(Some(many));
                Came::Looked(Ok(offers(CLAUDE, "tab_agent", HAS[many])))
            }
            Now::IsUnknown(is_final) => {
                if is_final {
                    judge.known.push(None);
                }
                Came::Looked(unknown(is_final))
            }
            Now::IsLate => {
                judge.known.push(None);
                Came::Late
            }
            Now::Ends => Came::End,
            Now::IsDeaf => Came::Deaf,
            Now::Does(call) => {
                judge.done.insert(call);
                Came::Did(call, Done { text: format!("of {}", judge.begun[&call]), ..Done::default() })
            }
            Now::IsGone(call) => {
                judge.gone.insert(call);
                Came::Gone(call)
            }
            Now::Wrote => Came::Wrote,
        };
        match now {
            Now::Cancels(id) => {
                judge.cancelled.insert(id);
            }
            Now::Ends | Now::IsDeaf => judge.is_over = true,
            Now::Again(_) => judge.twice += 1,
            Now::Has(_) | Now::IsUnknown(_) | Now::IsLate => judge.looked += 1,
            _ => {}
        }
        let written = if now == Now::Wrote { judge.writes.take() } else { None };
        for what in self.server.takes(came) {
            judge.hears(now, written.as_ref(), what);
        }
        judge.holds();
    }
    /// Nothing more is asked, and all else that has to happen does. `known`: somebody says which tools there are.
    fn ends(mut self) {
        if self.judge.known.is_empty() {
            self.goes_on(Now::Has(1));
        }
        while let Some(now) = self.can(&NOTHING_MORE).into_iter().find(|now| matches!(now, Now::Does(_) | Now::IsGone(_) | Now::Wrote)) {
            self.goes_on(now);
        }
        let judge = &self.judge;
        for (id, _) in (1..).zip(&judge.requests) {
            assert!(judge.is_over || judge.cancelled.contains(&id) || judge.answered.contains(&id), "{id} has no answer: {self:#?}");
        }
        assert_eq!(judge.begun.len(), judge.gone.len(), "a call that began ends");
        assert!(judge.is_over || judge.believes.as_ref().is_none_or(|believes| Some(believes) == judge.known.last().map(|known| list(*known)).as_ref()), "what it knows is old: {self:#?}");
        assert!(self.server.is_done() || !judge.is_over, "{self:#?}");
    }
}
impl Judge {
    fn hears(&mut self, now: Now, written: Option<&Value>, what: Do) {
        match what {
            Do::Write(line) => {
                assert!(self.writes.is_none() && line.ends_with('\n') && line.matches('\n').count() == 1, "one line after the other: {line:?} during {:?}", self.writes);
                let line: Value = serde_json::from_str(&line).unwrap();
                match (line["id"].as_u64(), line["method"].as_str()) {
                    (Some(id), None) => self.is_answered(id, &line),
                    (None, None) => assert!(self.twice == 1 && line["error"]["code"] == -32600, "{line}"),
                    (None, Some("notifications/tools/list_changed")) if line.get("id").is_none() => self.believes = None,
                    _ => panic!("{line}"),
                }
                self.writes = Some(line);
            }
            Do::Begin(call, tool, arguments) => {
                let id = arguments.read::<Value>().unwrap()["time_ms"].as_u64().unwrap();
                assert!(tool.name() == "wait" && self.requests[id as usize - 1] == Request::Call);
                assert!(!self.cancelled.contains(&id) && !self.answered.contains(&id) && !self.is_over, "nobody wants it any more");
                assert!(self.begun.values().all(|before| *before < id) && self.begun.keys().all(|before| *before < call), "each once, and in their order");
                self.begun.insert(call, id);
                assert!(self.begun.len() - self.gone.len() <= SMALL.run, "too many at a time");
            }
            Do::Stop(call) => {
                let is_cancelled = matches!(now, Now::Cancels(id) if id == self.begun[&call]);
                assert!(is_cancelled || matches!(now, Now::Ends | Now::IsDeaf), "somebody else's call is stopped");
                assert!(!self.done.contains(&call) && self.stopped.insert(call), "it is over");
            }
            Do::Taken(call, is_taken) => {
                let is_written = written.is_some_and(|line| line["id"] == self.begun[&call]);
                assert_eq!(is_taken, is_written, "{call}: only what was written is read");
                assert!(self.done.contains(&call) && self.taken.insert(call, is_taken).is_none(), "it is told once");
            }
            Do::Look => assert_eq!(now, Now::Lists),
        }
    }
    fn is_answered(&mut self, id: u64, line: &Value) {
        assert!(self.answered.insert(id), "{id} has two answers");
        assert!(!self.cancelled.contains(&id), "{id} was cancelled");
        match self.requests[id as usize - 1] {
            Request::Call if line["result"]["isError"] == true => {
                assert!(line["result"]["content"][0]["text"].as_str().unwrap().starts_with("deckhand: queue_full\n"), "{line}");
                self.refused.insert(id);
            }
            Request::Call => assert_eq!(line["result"], json!({ "content": [{ "type": "text", "text": format!("of {id}") }], "isError": false })),
            Request::List => {
                // (it had its turn a little later than it was made)
                let since = &self.known[self.since[id as usize - 1].saturating_sub(1)..];
                let tools = if line["error"]["code"] == -32603 { Value::Null } else { line["result"]["tools"].clone() };
                assert!(since.iter().any(|known| list(*known) == tools), "{line} for {since:?}");
                self.believes = Some(tools);
            }
            Request::Begin => assert!(line["result"]["protocolVersion"] == "1" && line["result"]["instructions"].is_string() && !self.known.is_empty(), "{line}"),
        }
    }
    fn holds(&self) {
        assert!(!self.known.is_empty() || self.answered.iter().all(|id| self.requests[*id as usize - 1] == Request::Call), "nobody knew it yet");
        let running = self.begun.len() - self.gone.len();
        assert!(running <= SMALL.run);
        // (it is begun as soon as there is a place)
        let waits = (1..).zip(&self.requests).filter(|(id, what)| **what == Request::Call && !self.cancelled.contains(id) && !self.answered.contains(id) && !self.begun.values().any(|of| of == id));
        assert!(waits.count() <= SMALL.wait + 1 || self.is_over);
    }
}

/// How much happens in an order.
struct Bounds {
    /// So many requests come, each one of these.
    requests: usize,
    asks: &'static [Now],
    /// So often somebody says which tools there are, or that nobody knows.
    looks: usize,
    /// `usize::MAX`: until nothing more can happen.
    steps: usize,
}
const NOTHING_MORE: Bounds = Bounds { requests: 0, asks: &[], looks: 0, steps: 0 };

type Seen = (&'static str, fn(&Judge) -> bool);
/// Follows every order there is. Those that lead to the same are followed once. `sometimes`: what has to be among them.
fn every_order(bounds: &Bounds, sometimes: &[Seen]) {
    let (mut seen, mut next, mut times) = (HashSet::new(), VecDeque::from([(World::new(), 0)]), vec![0; sometimes.len()]);
    while let Some((world, steps)) = next.pop_front() {
        for ((_, is_so), times) in sometimes.iter().zip(&mut times) {
            *times += usize::from(is_so(&world.judge));
        }
        world.clone().ends();
        if steps == bounds.steps {
            continue;
        }
        for now in world.can(bounds) {
            let mut world = world.clone();
            world.goes_on(now);
            let mut is = DefaultHasher::new();
            format!("{world:?}").hash(&mut is);
            if seen.insert(is.finish()) {
                next.push_back((world, steps + 1));
            }
        }
    }
    println!("{} states", seen.len());
    for ((what, _), times) in sometimes.iter().zip(times) {
        println!("{times} times: {what}");
        assert!(times > 0, "never: {what}");
    }
}

#[test]
fn whatever_the_order_each_call_has_one_answer_and_only_it_is_stopped() {
    every_order(
        &Bounds { requests: 3, asks: &[Now::Calls], looks: 0, steps: usize::MAX },
        &[
            ("a call waits for its place", |judge| judge.begun.len() == 2 && judge.requests.len() == 3 && !judge.answered.contains(&3)),
            ("two run, and one of them is stopped", |judge| judge.begun.len() == 2 && judge.stopped.len() == 1 && !judge.is_over),
            ("an answer is dropped before it is written", |judge| judge.taken.iter().any(|(call, is_taken)| !is_taken && !judge.stopped.contains(call))),
            ("a cancel comes too late", |judge| judge.cancelled.iter().any(|id| judge.answered.contains(id))),
            ("a call begins after a cancelled one", |judge| judge.cancelled.iter().any(|id| judge.begun.values().any(|of| of > id))),
        ],
    );
}
#[test]
fn whatever_the_order_the_list_is_told_once_it_is_known_and_again_when_it_changed() {
    every_order(
        &Bounds { requests: 2, asks: &[Now::Lists, Now::Begins], looks: 2, steps: usize::MAX },
        &[
            ("two wait for it", |judge| judge.requests.len() == 2 && judge.answered.is_empty()),
            ("the harness hears that it changed", |judge| judge.answered.len() == 2 && judge.believes.is_none() && judge.requests.contains(&Request::List)),
            ("it hears that nobody knows", |judge| judge.believes == Some(Value::Null)),
        ],
    );
}
/// The same all at once, for the first steps, with one call more than there is room for.
#[test]
fn whatever_the_order_neither_holds_up_the_other() {
    every_order(
        &Bounds { requests: 4, asks: &[Now::Calls, Now::Lists], looks: 1, steps: 5 },
        &[
            ("a call is refused, for there is no room", |judge| !judge.refused.is_empty()),
            ("a call has its answer before the list is known", |judge| !judge.answered.is_empty() && judge.known.is_empty() && judge.requests.contains(&Request::List)),
        ],
    );
}

// ---- how much waits

fn line(id: usize, method: &str, params: &Value) -> Came {
    Came::Line(json!({ "id": id, "method": method, "params": params }).to_string().into_bytes())
}

/// So many lie here that none is lost, and so few that no harness can fill the machine with them.
#[test]
fn what_waits_has_a_bound_in_number_and_in_bytes() {
    let text = "x".repeat(1000);
    let call = |id| line(id, "tools/call", &json!({ "name": "agent_send", "arguments": { "agent": "agt_5", "text": text } }));
    let refused = |does: &[Do]| does.iter().any(|what| matches!(what, Do::Write(line) if line.contains("queue_full") && line.contains("This one wasn't begun.")));
    let bytes = if let Came::Line(line) = call(10) { line.len() } else { unreachable!() };
    for (limits, most) in [(Limits { wait: 5, ..LIMITS }, LIMITS.run + 5), (Limits { bytes: 12 * bytes, ..LIMITS }, 12)] {
        let mut server = Server::new(CLAUDE, limits);
        // (two digits each, so that all are of one length)
        let begun: usize = (0..most).map(|id| server.takes(call(id + 10)).iter().filter(|what| matches!(what, Do::Begin(..))).count()).sum();
        assert_eq!(begun, LIMITS.run);
        assert!(refused(&server.takes(call(90))) && !server.is_deaf());
        // One is done and its answer taken, so there is room again.
        server.takes(Came::Wrote);
        server.takes(Came::Did(1, Done::default()));
        server.takes(Came::Wrote);
        assert!(server.takes(Came::Gone(1)).iter().any(|what| matches!(what, Do::Begin(9, ..))), "the next one has its place");
        assert!(!refused(&server.takes(call(91))));
    }
    // Whoever asks and asks and takes no answer is taken for one who is gone.
    let mut server = Server::new(CLAUDE, Limits { untaken: 50 << 10, ..LIMITS });
    let taken = (0..).take_while(|id| {
        server.takes(line(*id, "ping", &json!({})));
        !server.is_deaf()
    });
    assert_eq!(taken.count(), 51, "one is under way, and 50 wait");
}

/// One that nobody but it can use up: a call that never ends ends with the last line, and only what is written keeps it there.
#[test]
fn it_is_done_once_nothing_is_left() {
    let mut server = Server::new(CLAUDE, LIMITS);
    server.takes(line(1, "tools/call", &json!({ "name": "wait" })));
    server.takes(line(2, "ping", &json!({})));
    assert_eq!(server.takes(Came::End), [Do::Stop(1)]);
    for came in [Came::Wrote, Came::Did(1, Done::default())] {
        assert!(!server.is_done());
        server.takes(came);
    }
    server.takes(Came::Gone(1));
    assert!(server.is_done() && !server.is_deaf());
}
