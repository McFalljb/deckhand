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
    server::{Came, Do, LIMITS, LINE_MIN, Limits, Number, Server},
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
    /// For something that there isn't.
    AsksWrong,
    /// The same with the id of this one.
    Twice(u64),
    Cancels(u64),
    /// What the core says to this look.
    Looked(Number, Word),
    LooksAgain,
    IsLate,
    Ends,
    IsDeaf,
    Does(Number),
    IsGone(Number),
    Wrote,
}
/// The agent has so many tools, or nobody can say it: for good, or because nobody could ask.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Word {
    Has(usize),
    IsUnknown,
    IsAway,
}
#[derive(Debug, Clone, Copy, PartialEq)]
enum Request {
    Call,
    List,
    Begin,
    Wrong,
}

/// All that it has to hold to, from what goes in and out alone.
#[derive(Debug, Clone, Default)]
struct Judge {
    requests: Vec<Request>,
    cancelled: BTreeSet<u64>,
    answered: BTreeSet<u64>,
    /// Those that were refused, for there was no room, and those that came when there may have been none.
    refused: BTreeSet<u64>,
    full: BTreeSet<u64>,
    twice: usize,
    /// Which request each call is of, and what is over for it by now.
    begun: BTreeMap<Number, u64>,
    stopped: BTreeSet<Number>,
    done: BTreeSet<Number>,
    taken: BTreeMap<Number, bool>,
    gone: BTreeSet<Number>,
    /// The line that is written now.
    writes: Option<Value>,
    /// Each look, in the order in which they began, with the call whose link it is, and which of them are over.
    looks: Vec<(Number, Option<Number>)>,
    looked: BTreeSet<Number>,
    /// What was known, one after the other: by which look, and which tools.
    known: Vec<(usize, Option<usize>)>,
    /// How many looks there were when each request came, and how much was known.
    since: Vec<(usize, usize)>,
    /// The last of the server's own looks couldn't ask. So there is another one only after a while.
    is_away: bool,
    /// Nobody could ask for too long, and those that waited then.
    is_late: bool,
    late: BTreeSet<u64>,
    /// What the harness takes for its tools. `None`: it hasn't asked, or knows that it has to ask again.
    believes: Option<Value>,
    is_over: bool,
    is_deaf: bool,
}
/// By how many tools the agent has.
static OFFERS: LazyLock<[Offers; 2]> = LazyLock::new(|| [&[][..], &["agent.stop"]].map(|has| offers(CLAUDE, "tab_agent", has)));

/// `None`: that nobody knows it.
fn list(known: Option<usize>) -> Value {
    static LISTS: LazyLock<Vec<Value>> = LazyLock::new(|| OFFERS.iter().map(|offers| serde_json::to_value(offers.server(CLAUDE).tools).unwrap()).collect());
    known.map_or(Value::Null, |many| LISTS[many].clone())
}

#[derive(Debug, Clone)]
struct World {
    server: Server,
    judge: Judge,
}
impl World {
    fn can(&self, bounds: &Bounds) -> Vec<Now> {
        let judge = &self.judge;
        let ids = || 1..=judge.requests.len() as u64;
        let mut can = vec![];
        if !judge.is_over {
            if judge.requests.len() < bounds.requests {
                can.extend(bounds.asks);
            }
            can.extend(ids().filter(|id| !judge.cancelled.contains(id)).map(Now::Cancels));
            can.extend(ids().filter(|id| bounds.asks.contains(&Now::AsksWrong) && judge.twice == 0 && judge.waits(*id)).map(Now::Twice));
            can.push(Now::Ends);
        }
        if judge.looked.len() < bounds.looks {
            // (after the end nobody hears of it)
            let words = &[Word::Has(1), Word::Has(0), Word::IsUnknown, Word::IsAway][..if judge.is_over { 1 } else { 4 }];
            // (whoever does a call says what the core said before it says what came of it)
            let out = judge.looks.iter().filter(|(look, call)| !judge.looked.contains(look) && call.is_none_or(|call| !judge.done.contains(&call)));
            can.extend(out.flat_map(|(look, _)| words.iter().map(|word| Now::Looked(*look, *word))));
            can.extend((!judge.is_over && !judge.is_looking()).then_some(Now::LooksAgain));
            can.extend(self.server.waits_for_a_look().is_some().then_some(Now::IsLate));
        }
        can.push(Now::IsDeaf);
        can.extend(judge.begun.keys().filter(|call| !judge.done.contains(call)).map(|call| Now::Does(*call)));
        can.extend(judge.taken.keys().filter(|call| !judge.gone.contains(call)).map(|call| Now::IsGone(*call)));
        can.extend(judge.writes.is_some().then_some(Now::Wrote));
        can
    }
    fn goes_on(&mut self, now: Now, limits: &Limits) {
        let line = |line: Value| Came::Line(line.to_string().into_bytes());
        let asks = |judge: &mut Judge, what, method: &str, params: Value| {
            let waiting = (1..=judge.requests.len() as u64).filter(|id| judge.waits(*id) && !judge.begun.values().any(|of| of == id)).count();
            judge.requests.push(what);
            judge.since.push((judge.looks.len(), judge.known.len()));
            let id = judge.requests.len();
            judge.full.extend((waiting >= limits.wait).then_some(id as u64));
            line(json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }))
        };
        let judge = &mut self.judge;
        let came = match now {
            Now::Calls => {
                let arguments = json!({ "time_ms": judge.requests.len() + 1 });
                asks(judge, Request::Call, "tools/call", json!({ "name": "wait", "arguments": arguments }))
            }
            Now::Lists => asks(judge, Request::List, "tools/list", json!({})),
            Now::Begins => asks(judge, Request::Begin, "initialize", json!({ "protocolVersion": "1" })),
            Now::AsksWrong => asks(judge, Request::Wrong, "resources/list", json!({})),
            Now::Twice(id) => line(json!({ "id": id, "method": "resources/list" })),
            Now::Cancels(id) => line(json!({ "method": "notifications/cancelled", "params": { "requestId": id } })),
            Now::Looked(look, word) => {
                let looked = match word {
                    Word::Has(many) => Ok(OFFERS[many].clone()),
                    Word::IsUnknown => unknown(true),
                    Word::IsAway => unknown(false),
                };
                Came::Looked(look, looked)
            }
            Now::LooksAgain => Came::Again,
            Now::IsLate => Came::Late,
            Now::Ends => Came::End,
            Now::IsDeaf => Came::Deaf,
            Now::Does(call) => Came::Did(call, Done { text: format!("of {}", judge.begun[&call]), ..Done::default() }),
            Now::IsGone(call) => Came::Gone(call),
            Now::Wrote => Came::Wrote,
        };
        judge.sees(now);
        let written = if now == Now::Wrote { judge.writes.take() } else { None };
        let does = self.server.takes(came);
        // (one that comes too late changes nothing: all goes on as without it)
        assert!(does.is_empty() || !matches!(now, Now::Cancels(id) if !judge.cancelled.contains(&id)), "it was over: {does:?}");
        if self.server.is_deaf() && !judge.is_deaf {
            let behind = (1..).zip(&judge.requests).filter(|(id, what)| **what != Request::Call || judge.full.contains(id)).filter(|(id, _)| judge.waits(*id)).count() + judge.twice;
            assert!(behind * LINE_MIN > limits.untaken, "it takes a harness that reads for one that doesn't: {self:#?}");
            (judge.is_over, judge.is_deaf) = (true, true);
        }
        for what in does {
            judge.hears(now, written.as_ref(), what);
        }
        assert!(judge.begun.len() - judge.gone.len() <= limits.run, "too many at a time");
        assert!(self.server.waits_for_a_look().is_none() || judge.is_looking() || judge.is_away, "somebody waits, and nobody looks: {self:#?}");
    }
    /// Nothing more is asked, and all else that has to happen does.
    fn ends(mut self, limits: &Limits) {
        while let Some(now) = self.can(&NOTHING_MORE).into_iter().find(|now| match now {
            Now::Does(_) | Now::IsGone(_) | Now::Wrote | Now::Looked(_, Word::Has(1)) => true,
            Now::LooksAgain => self.server.waits_for_a_look().is_some(),
            _ => false,
        }) {
            self.goes_on(now, limits);
        }
        let judge = &self.judge;
        for id in 1..=judge.requests.len() as u64 {
            assert!(judge.is_over || judge.cancelled.contains(&id) || judge.answered.contains(&id), "{id} has no answer: {self:#?}");
        }
        assert_eq!(judge.begun.len(), judge.gone.len(), "a call that began ends");
        let known = list(judge.known.last().and_then(|(_, tools)| *tools));
        assert!(judge.is_over || judge.believes.as_ref().is_none_or(|believes| *believes == known), "what it believes is old: {self:#?}");
        assert!(self.server.is_done() || !judge.is_over, "{self:#?}");
    }
}
impl Judge {
    /// Whether an answer to this request is still to come.
    fn waits(&self, id: u64) -> bool {
        let under_way = self.writes.as_ref().is_some_and(|line| line["id"] == id);
        !self.cancelled.contains(&id) && (under_way || !self.answered.contains(&id))
    }
    /// For the server itself, not over the link of a call.
    fn is_looking(&self) -> bool {
        self.looks.iter().any(|(look, call)| call.is_none() && !self.looked.contains(look))
    }
    fn sees(&mut self, now: Now) {
        match now {
            Now::Cancels(id) if !self.answered.contains(&id) => drop(self.cancelled.insert(id)),
            Now::Does(call) => drop(self.done.insert(call)),
            Now::IsGone(call) => drop(self.gone.insert(call)),
            Now::Twice(_) => self.twice += 1,
            Now::Ends => self.is_over = true,
            Now::IsDeaf => (self.is_over, self.is_deaf) = (true, true),
            Now::IsLate => self.is_late = true,
            Now::Looked(look, word) => {
                self.looked.insert(look);
                let at = self.looks.iter().position(|(one, _)| *one == look).unwrap();
                if self.looks[at].1.is_none() {
                    self.is_away = word == Word::IsAway;
                }
                let tools = if let Word::Has(many) = word { Some(many) } else { None };
                // (what an older one says is old)
                if word != Word::IsAway && self.known.last().is_none_or(|(newest, _)| at > *newest) {
                    self.known.push((at, tools));
                    self.is_late = false;
                }
            }
            _ => {}
        }
        if self.is_late {
            let waiting: Vec<_> = (1..=self.requests.len() as u64).filter(|id| self.waits(*id)).collect();
            self.late.extend(waiting);
        }
    }
    fn hears(&mut self, now: Now, written: Option<&Value>, what: Do) {
        match what {
            Do::Write(line) => {
                assert!(self.writes.is_none() && line.ends_with('\n') && line.matches('\n').count() == 1, "one line after the other: {line:?} during {:?}", self.writes);
                let line: Value = serde_json::from_str(&line).unwrap();
                match (line["id"].as_u64(), line["method"].as_str()) {
                    (Some(id), None) => self.is_answered(id, &line),
                    (None, None) => assert!(self.twice == 1 && line["error"]["code"] == -32600, "{line}"),
                    (None, Some("notifications/tools/list_changed")) if line.get("id").is_none() => {
                        let believed = self.believes.take();
                        assert!(believed.is_none_or(|believed| self.known.iter().any(|(_, tools)| list(*tools) != believed)), "nothing changed: {self:#?}");
                    }
                    _ => panic!("{line}"),
                }
                self.writes = Some(line);
            }
            Do::Begin { call, look, tool, arguments } => {
                let id = arguments.read::<Value>().unwrap()["time_ms"].as_u64().unwrap();
                assert!(tool.name() == "wait" && self.requests[id as usize - 1] == Request::Call);
                assert!(!self.cancelled.contains(&id) && !self.answered.contains(&id) && !self.is_over, "nobody wants it any more");
                assert!(self.begun.values().all(|before| *before < id) && self.begun.keys().all(|before| *before < call), "each once, and in their order");
                self.begun.insert(call, id);
                self.begins_a_look(look, Some(call));
            }
            Do::Stop(call) => {
                let is_cancelled = matches!(now, Now::Cancels(id) if id == self.begun[&call]);
                assert!(is_cancelled || self.is_over, "somebody else's call is stopped");
                assert!(!self.done.contains(&call) && self.stopped.insert(call), "it is over");
            }
            Do::Taken(call, is_taken) => {
                let is_written = written.is_some_and(|line| line["id"] == self.begun[&call]) && !self.is_deaf;
                assert_eq!(is_taken, is_written, "{call}: only what was written is read");
                assert!(self.done.contains(&call) && self.taken.insert(call, is_taken).is_none(), "it is told once");
            }
            Do::Look(look) => {
                assert!(!self.is_looking(), "one at a time");
                self.begins_a_look(look, None);
            }
        }
    }
    fn begins_a_look(&mut self, look: Number, call: Option<Number>) {
        assert!(self.looks.iter().all(|(before, _)| *before < look), "a later one has a higher number");
        self.looks.push((look, call));
    }
    fn is_answered(&mut self, id: u64, line: &Value) {
        assert!(self.answered.insert(id), "{id} has two answers");
        assert!(!self.cancelled.contains(&id), "{id} was cancelled");
        if line.to_string().contains("This one wasn't begun.") {
            assert!(self.full.contains(&id) && !self.begun.values().any(|of| *of == id), "there was room for {id}: {line}");
            self.refused.insert(id);
            return;
        }
        // Of what was known since it came, what somebody found out who began to look later. Or all of it, once nobody could ask
        // for too long. (It had its turn a little later than it was made.)
        let (looks, known) = self.since[id as usize - 1];
        let since = self.known[known.saturating_sub(1)..].iter().filter(|(look, _)| *look >= looks || self.late.contains(&id));
        let mut may_say: Vec<_> = since.map(|(_, tools)| list(*tools)).collect();
        may_say.extend((known == 0 && self.late.contains(&id)).then_some(Value::Null));
        match self.requests[id as usize - 1] {
            Request::Call => assert_eq!(line["result"], json!({ "content": [{ "type": "text", "text": format!("of {id}") }], "isError": false })),
            Request::Wrong => assert_eq!(line["error"]["code"], -32601, "{line}"),
            Request::Begin => assert!(line["result"]["protocolVersion"] == "1" && line["result"]["instructions"].is_string() && !may_say.is_empty(), "{line}"),
            Request::List => {
                let tools = if line["error"]["code"] == -32603 { Value::Null } else { line["result"]["tools"].clone() };
                assert!(may_say.contains(&tools), "{line} for {may_say:?}");
                self.believes = Some(tools);
            }
        }
    }
}

/// How much happens in an order.
struct Bounds {
    /// So many requests come, each one of these.
    requests: usize,
    asks: &'static [Now],
    /// So often the core says something to a look, or can't be asked.
    looks: usize,
    /// `usize::MAX`: until nothing more can happen.
    steps: usize,
    limits: Limits,
}
const SMALL: Limits = Limits { run: 2, wait: 1, ..LIMITS };
const NOTHING_MORE: Bounds = Bounds { requests: 0, asks: &[], looks: usize::MAX, steps: 0, limits: SMALL };

type Seen = (&'static str, fn(&Judge) -> bool);
/// Follows every order there is. Those that lead to the same are followed once. `sometimes`: what has to be among them.
fn every_order(bounds: &Bounds, sometimes: &[Seen]) {
    let begun = std::time::Instant::now();
    let world = World { server: Server::new(CLAUDE, bounds.limits), judge: Judge::default() };
    let (mut seen, mut next, mut times) = (HashSet::new(), VecDeque::from([(world, 0)]), vec![0; sometimes.len()]);
    while let Some((world, steps)) = next.pop_front() {
        for ((_, is_so), times) in sometimes.iter().zip(&mut times) {
            *times += usize::from(is_so(&world.judge));
        }
        world.clone().ends(&bounds.limits);
        if steps == bounds.steps {
            continue;
        }
        for now in world.can(bounds) {
            let mut world = world.clone();
            world.goes_on(now, &bounds.limits);
            let mut is = DefaultHasher::new();
            format!("{world:?}").hash(&mut is);
            if seen.insert(is.finish()) {
                next.push_back((world, steps + 1));
            }
        }
    }
    println!("{} states in {:?}", seen.len(), begun.elapsed());
    for ((what, _), times) in sometimes.iter().zip(&times) {
        println!("{times} times: {what}");
    }
    for ((what, _), times) in sometimes.iter().zip(times) {
        assert!(times > 0, "never: {what}");
    }
}

fn calls(steps: usize) {
    every_order(
        &Bounds { requests: 3, asks: &[Now::Calls, Now::AsksWrong], looks: 0, steps, limits: Limits { untaken: LINE_MIN, ..SMALL } },
        &[
            ("a call waits for its place", |judge| judge.begun.len() == 2 && judge.requests == [Request::Call; 3] && !judge.answered.contains(&3)),
            ("two run, and one of them is stopped", |judge| judge.begun.len() == 2 && judge.stopped.len() == 1 && !judge.is_over),
            ("an answer is dropped before it is written", |judge| judge.taken.iter().any(|(call, is_taken)| !is_taken && !judge.stopped.contains(call))),
            ("a cancel would come too late, and is tried", |judge| !judge.is_over && !judge.answered.is_empty()),
            ("a call begins after a cancelled one", |judge| judge.cancelled.iter().any(|id| judge.begun.values().any(|of| of > id))),
            ("too much lies there that nobody takes", |judge| judge.is_deaf && judge.requests == [Request::Wrong; 3]),
            ("what is wrong waits for its turn", |judge| (1..).zip(&judge.requests).any(|(id, what)| *what == Request::Wrong && !judge.answered.contains(&id))),
        ],
    );
}
fn lists(steps: usize) {
    every_order(
        &Bounds { requests: 2, asks: &[Now::Lists, Now::Begins], looks: 2, steps, limits: Limits { wait: 2, ..SMALL } },
        &[
            ("two wait for it", |judge| judge.requests.len() == 2 && judge.answered.is_empty()),
            ("a look is too old for the one that came last", |judge| judge.known.len() == 1 && judge.answered == [1].into() && !judge.is_over && judge.writes.is_none() && judge.waits(2)),
            ("the harness hears that it changed", |judge| judge.answered.len() == 2 && judge.believes.is_none() && judge.requests.contains(&Request::List)),
            ("it hears that nobody knows", |judge| judge.believes == Some(Value::Null)),
            ("it hears what was known last", |judge| judge.is_late && judge.known.len() == 1 && judge.late == [2].into() && judge.believes == Some(list(Some(1)))),
        ],
    );
}
/// The same all at once, for the first steps, with less room than what comes needs.
fn all_at_once(steps: usize) {
    every_order(
        &Bounds { requests: 4, asks: &[Now::Calls, Now::Lists, Now::AsksWrong], looks: 2, steps, limits: SMALL },
        &[
            ("a call is refused, for there is no room", |judge| judge.refused.iter().any(|id| judge.requests[*id as usize - 1] == Request::Call)),
            ("a list is refused, for there is no room", |judge| judge.refused.iter().any(|id| judge.requests[*id as usize - 1] == Request::List)),
            ("a call has its answer before the list is known", |judge| !judge.answered.is_empty() && judge.known.is_empty() && judge.requests.contains(&Request::List)),
            ("the word of a call's link comes after that of a later look", |judge| {
                judge.known.last().is_some_and(|(newest, _)| judge.looked.iter().any(|look| judge.looks.iter().position(|(one, call)| one == look && call.is_some()).is_some_and(|at| at < *newest)))
            }),
        ],
    );
}

#[test]
fn whatever_the_order_each_call_has_one_answer_and_only_it_is_stopped() {
    calls(6);
}
#[test]
#[ignore = "the same for long: some seconds"]
fn whatever_the_order_each_call_has_one_answer_and_only_it_is_stopped_at_length() {
    calls(usize::MAX);
}
#[test]
fn whatever_the_order_a_list_is_told_by_a_look_that_began_later_and_again_when_it_changed() {
    lists(6);
}
#[test]
#[ignore = "the same for long: some seconds"]
fn whatever_the_order_a_list_is_told_by_a_look_that_began_later_and_again_when_it_changed_at_length() {
    lists(usize::MAX);
}
#[test]
fn whatever_the_order_neither_holds_up_the_other() {
    all_at_once(4);
}
#[test]
#[ignore = "the same for long: some seconds"]
fn whatever_the_order_neither_holds_up_the_other_at_length() {
    all_at_once(5);
}

// ---- how much waits

fn line(id: usize, method: &str, params: &Value) -> Came {
    Came::Line(json!({ "id": id, "method": method, "params": params }).to_string().into_bytes())
}
fn begun(does: &[Do]) -> Vec<Number> {
    does.iter().filter_map(|what| if let Do::Begin { call, .. } = what { Some(*call) } else { None }).collect()
}
fn written(does: &[Do]) -> Option<Value> {
    does.iter().find_map(|what| if let Do::Write(line) = what { Some(serde_json::from_str(line).unwrap()) } else { None })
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
        let calls: Vec<_> = (0..most).flat_map(|id| begun(&server.takes(call(id + 10)))).collect();
        assert_eq!(calls.len(), LIMITS.run);
        assert!(refused(&server.takes(call(90))) && !server.is_deaf());
        // One is done and its answer taken, so there is room again.
        server.takes(Came::Wrote);
        server.takes(Came::Did(calls[0], Done::default()));
        server.takes(Came::Wrote);
        assert_eq!(begun(&server.takes(Came::Gone(calls[0]))).len(), 1, "the next one has its place");
        assert!(!refused(&server.takes(call(91))));
    }
    // Whoever asks and asks and takes no answer is taken for one who is gone.
    let mut server = Server::new(CLAUDE, Limits { untaken: 50 * LINE_MIN, ..LIMITS });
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

/// A line that is wrong has its record like any other. So it can't be answered with the id of one that still runs.
#[test]
fn a_request_error_cannot_answer_a_different_live_request() {
    for method in ["resources/list", "tools/call"] {
        let mut server = Server::new(CLAUDE, LIMITS);
        let call = begun(&server.takes(line(7, "tools/call", &json!({ "name": "wait" }))))[0];
        let error = written(&server.takes(line(7, method, &json!({})))).unwrap();
        assert!(error["id"].is_null() && error["error"]["code"] == -32600, "{error}");
        server.takes(Came::Wrote);
        let result = written(&server.takes(Came::Did(call, Done { text: "original".into(), ..Done::default() }))).unwrap();
        assert!(result["id"] == 7 && result["result"]["content"][0]["text"] == "original", "{result}");
    }
}

#[test]
fn waiting_for_the_first_welcome_also_has_a_bound() {
    let long = json!({ "protocolVersion": "x".repeat(100) });
    for (limits, method, params) in [(Limits { wait: 1, ..LIMITS }, "tools/list", &json!({})), (Limits { bytes: 256, ..LIMITS }, "initialize", &long)] {
        let mut server = Server::new(CLAUDE, limits);
        let does = server.takes(line(1, method, params));
        let [Do::Look(look)] = does[..] else { panic!("{does:?}") };
        let refusal = written(&server.takes(line(2, method, params))).expect("there is no room for another request");
        assert!(refusal["id"] == 2 && refusal["error"]["code"] == -32603 && !server.is_deaf(), "{refusal}");
        server.takes(Came::Wrote);
        assert_eq!(written(&server.takes(Came::Looked(look, Ok(offers(CLAUDE, "tab_agent", &["wait"]))))).unwrap()["id"], 1);
    }
}

/// Its answers would lie here as long as they are, however few they are, and a harness that reads would be taken for one that doesn't.
#[test]
fn what_an_answer_says_again_has_a_bound() {
    let mut server = Server::new(CLAUDE, LIMITS);
    let huge = "x".repeat(LIMITS.untaken + 1);
    let [Do::Look(first)] = server.takes(Came::Again)[..] else { panic!("it looks") };
    assert!(server.takes(line(1, "initialize", &json!({ "protocolVersion": "1" }))).is_empty());
    assert!(server.takes(line(2, "initialize", &json!({ "protocolVersion": huge }))).is_empty());
    let has = || Ok(offers(CLAUDE, "tab_agent", &[]));
    let [Do::Look(second)] = server.takes(Came::Looked(first, has()))[..] else { panic!("a later one is asked for") };
    assert_eq!(written(&server.takes(Came::Looked(second, has()))).unwrap()["result"]["protocolVersion"], "1");
    assert!(server.takes(Came::Line(json!({ "id": huge, "method": "ping" }).to_string().into_bytes())).is_empty());
    let begun = written(&server.takes(Came::Wrote)).unwrap();
    assert!(begun["id"] == 2 && begun["result"]["protocolVersion"] == "2025-06-18", "{begun}");
    let error = written(&server.takes(Came::Wrote)).unwrap();
    assert!(error["id"].is_null() && error["error"]["code"] == -32600 && !server.is_deaf(), "{error}");
}

#[test]
fn one_answer_is_not_a_backlog() {
    let mut server = Server::new(CLAUDE, Limits { untaken: LINE_MIN, ..LIMITS });
    let id = "x".repeat(2 * LINE_MIN);
    let answer = written(&server.takes(Came::Line(json!({ "id": id, "method": "ping" }).to_string().into_bytes()))).unwrap();
    assert!(answer["id"] == id && answer["result"] == json!({}) && !server.is_deaf(), "{answer}");
}
