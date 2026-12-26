//! What a client and the core promise each other: the list at the head of `deckhand_protocol::message`, by its numbers.

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet, VecDeque},
    rc::Rc,
};

use deckhand_protocol::{
    command::Replied,
    error::{Detail, Liftable, PresentDetail},
    frame::Channel,
    hello::{Again, BrowserHello, Client as Kind, ClientRun, Hello, PluginHello, ProgramHello, Welcome, WindowHello, write_hello},
    id::{AgentId, ClientId},
    message::{AgentRequest, CallWhat, CopyText, FromCore, Ping, Received, ViewSubscribe, read_core},
    plugin::PluginCapability,
    text::Text,
    version::OrNew,
    view::{Asked, AskedToConfirm, Replica},
};
use proptest::prelude::*;

use super::{
    super::{
        life::At,
        stand_in::{self, Out, Shows, StandIn, Then, Who},
    },
    *,
};
use crate::policy;

// ---- 1. a link is of one run

/// Over the nth link of those on which it can be.
#[derive(Debug, Clone, Copy)]
enum Does {
    Opens,
    /// With how many answers it says to have, and as which of two scripts. Both are the same caller, and each has a token of
    /// its own.
    Hello(usize, u32, usize),
    Sends(usize),
    Ends(usize),
}
fn steps() -> impl Strategy<Value = Vec<Does>> {
    let which = 0..4_usize;
    let who = prop_oneof![5 => Just(0_usize), 1 => Just(1)];
    let received = prop_oneof![2 => Just(0), 1 => 0..5_u32];
    let hello = (which.clone(), received, who).prop_map(|(link, received, who)| Does::Hello(link, received, who));
    proptest::collection::vec(prop_oneof![2 => Just(Does::Opens), 3 => hello, 4 => which.clone().prop_map(Does::Sends), 2 => which.prop_map(Does::Ends)], 1..24)
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Is {
    Silent,
    Let,
    /// By the core, which has to say why.
    Ended,
    /// By the client.
    Closed,
}
/// What the core has to know of a run, for as long as there is anything to come back for.
struct Known {
    who: usize,
    newest: usize,
    /// How many answers it has given, and how many arrived.
    answers: (u32, u32),
}

fn the_last_has_it(steps: impl IntoIterator<Item = Does>) -> Result<(), TestCaseError> {
    let mut desk = Desk::new();
    let scripts = [1, 2].map(|_| desk.program(Token { caller: Caller::Script {}, gets: tokens::Gets::Nothing, tab: None, session: None, good: always() }));
    let (epoch, run) = (scripts[0].epoch, 7);
    let mut known: Option<Known> = None;
    let mut links: Vec<(LinkId, Is)> = vec![];
    let mut hellos = vec![];
    // (what was sent, over which link, and whether that had the run)
    let mut sent = BTreeMap::new();
    for (seq, step) in (1_u64..).zip(steps) {
        let (which, can): (usize, fn(Is) -> bool) = match step {
            Does::Opens => (0, |_| false),
            Does::Hello(n, ..) => (n, |is| is == Is::Silent),
            Does::Sends(n) => (n, |is| matches!(is, Is::Let | Is::Ended)),
            Does::Ends(n) => (n, |is| is != Is::Closed),
        };
        let on: Vec<_> = (0..links.len()).filter(|n| can(links[*n].1)).collect();
        let on = on.get(which % on.len().max(1)).copied();
        match (step, on) {
            (Does::Opens, _) if links.len() < 4 => links.push((desk.connects(&scripts[0].end().0), Is::Silent)),
            (Does::Hello(_, received, who), Some(n)) => {
                desk.says_hello(links[n].0, &scripts[who].end().1, Some(ClientRun { id: ClientId(run), received: received.into() }));
                hellos.push(links[n].0);
                if known.as_ref().is_some_and(|it| it.newest > n || it.who != who) {
                    links[n].1 = Is::Ended;
                    continue;
                }
                let it = known.get_or_insert(Known { who, newest: n, answers: (0, 0) });
                (it.newest, it.answers.1) = (n, it.answers.1.max(received.min(it.answers.0)));
                links.iter_mut().filter(|(_, is)| *is == Is::Let).for_each(|(_, is)| *is = Is::Ended);
                links[n].1 = Is::Let;
            }
            (Does::Sends(_), Some(n)) => {
                let id = RequestId { epoch, client: run, seq: seq.into() };
                let command = a_script(&format!("set {seq} 1"));
                desk.turn(Event::Said { link: links[n].0, bytes: write(&ClientMessage::Command(Request { id, command })) });
                let has_run = links[n].1 == Is::Let;
                prop_assert_eq!(row(&desk, &seq.to_string()).is_some(), has_run, "command {} on link {}", seq, n);
                sent.insert(id, (links[n].0, has_run));
                known.iter_mut().filter(|_| has_run).for_each(|it| it.answers.0 += 1);
            }
            (Does::Ends(_), Some(n)) => {
                desk.turn(Event::Closed { link: links[n].0, by_them: false });
                if links[n].1 == Is::Let {
                    known.take_if(|it| it.answers.0 == it.answers.1);
                }
                if links[n].1 != Is::Ended {
                    links[n].1 = Is::Closed;
                }
            }
            _ => {}
        }
    }
    for (link, is) in links {
        let mut said = desk.reads(link);
        if is == Is::Ended {
            let last = said.pop();
            let why = if let Some(CoreMessage::Refused(it)) = &last { Some(it.refusal.code()) } else { None };
            prop_assert_eq!(why, Some(ErrorCode::AlreadyExists), "the last on {:?} is {:?}", link, last);
        }
        let mut answered = vec![];
        for message in said {
            match message {
                CoreMessage::Result(it) => {
                    let is_done = matches!(it.result, Said::Final(Finally { answer: Final::Ok(_) }));
                    // (on the next that says hello it can come again)
                    let nth = |link| hellos.iter().position(|it| *it == link);
                    prop_assert!(is_done && sent.get(&it.id).is_some_and(|(over, _)| nth(*over) <= nth(link)), "{:?} on {:?}", it.id, link);
                    answered.push(it.id);
                }
                CoreMessage::Welcome(_) => {}
                other => prop_assert!(false, "{:?}", other),
            }
        }
        // Each command that it sent while it had the run is answered on it, before its last word.
        let its: Vec<_> = sent.iter().filter(|(_, (over, has_run))| *has_run && *over == link).map(|(id, _)| *id).collect();
        prop_assert!(its.iter().all(|id| answered.contains(id)), "{:?} wants {:?}, and has {:?}", link, its, answered);
    }
    Ok(())
}
proptest! {
    /// Whatever comes late, over whichever link, and also if the newer one is gone by then: the one that was opened last has
    /// the run, and every command on it is done. Nothing that another sent before its end is lost, and nothing is done that it
    /// sends after. Whoever has another token gets nothing of it.
    #[test]
    fn a_run_has_the_link_that_was_opened_last(steps in steps()) {
        the_last_has_it(steps)?;
    }
}
/// The newer link has come, asked something and gone, and only then the hello of the older one arrives.
#[test]
fn an_older_link_doesnt_get_the_run_when_the_newer_one_is_gone() {
    the_last_has_it([Does::Opens, Does::Opens, Does::Hello(1, 0, 0), Does::Sends(0), Does::Ends(1), Does::Hello(0, 0, 0)]).unwrap();
}
/// After a start of the core a run goes on for the same caller, also with a new token. A plugin that was given less since isn't
/// told what it couldn't ask for now, neither by asking what became of a request nor by sending it again: it hears that it was
/// done, or refused with which code. An agent that was resumed is told all.
#[test]
fn a_reply_is_told_later_only_to_whoever_may_ask_for_it_now() {
    let package = Sha256([5; 32]);
    let plugin = |may: &[PluginCapability], token: &str| Who::Plugin("notes".parse().unwrap(), package, may.into(), Secret::new(token));
    let agent = |token: &str| Who::Agent(AgentId::here(1), Level::Free, Secret::new(token));
    let shows = serde_json::json!({ "tabs": {} });
    let nothing = serde_json::json!({ "projects": [], "sessions": [], "tabs": [], "agents": [], "asks": [], "machines": [] });
    let done = Then::Done(stand_in::Done::read(CommandName::StateGet, nothing, BTreeMap::new()).unwrap());
    // (with a word, a setting and a detail that say something of what was asked)
    let lift = serde_json::from_str(r#"{"setting":{"kind":"switch","command":"web.set_access"},"also":[]}"#).unwrap();
    let detail = Detail::Present(PresentDetail { text: Text::new("the taxes").unwrap() });
    let refused = Then::Refused(Refusal::liftable(Liftable::NotPermitted, "Not while the taxes are open.", lift).with(detail));
    let shows = Shows::read(shows.as_object().unwrap()).unwrap();
    let mut desks = Desks::of(move |_, _, _| stand_in::Does { shows: shows.clone(), then: Then::Later { did: true } });
    let command: Command = serde_json::from_str(r#"{"type":"state.get"}"#).unwrap();
    let cases = [
        (plugin(&[PluginCapability::ReadState], "p"), plugin(&[PluginCapability::ReadState], "p"), true),
        (plugin(&[PluginCapability::ReadState], "p"), plugin(&[], "p"), false),
        (agent("a"), agent("b"), true),
    ];
    for ((before, now, is_told), then) in cases.iter().flat_map(|case| [&done, &refused].map(|then| (case, then))) {
        let mut first = desks.comes(before);
        assert!(matches!(desks.asks(&mut first, command.clone()), Said::Pending(_)));
        let id = RequestId { epoch: first.welcome.store_epoch, client: first.run, seq: first.seq.into() };
        desks.core.finish(id, &stand_in::Does { shows: Shows::default(), then: then.clone() }).unwrap();
        // (nobody but whoever has this very token goes on with the run, until the core is started anew)
        desks.core.restart(true, None);
        desks.core.out();
        let mut again = desks.goes_on(&first, now);
        let Said::Final(Finally { answer }) = desks.asks(&mut again, RequestOutcome { request: id }.into()) else { panic!() };
        let outcome = answer.read::<RequestOutcome>().unwrap();
        let mut twice = desks.says(again.link, write(&ClientMessage::Command(Request { id, command: command.clone() })));
        let Some(CoreMessage::Result(ResultMessage { result: Said::Final(Finally { answer: twice }), .. })) = twice.pop() else { panic!("{twice:?}") };
        match (then, outcome, twice) {
            (Then::Done(_), RequestOutcomeReply::Done(it), twice) => {
                assert_eq!(matches!(&*it.answer, Replied::StateGet(_)), *is_told, "{:?} for {now:?}", it.answer);
                let code = if let Final::Refused(it) = twice { Some(it.refusal.code()) } else { None };
                assert_eq!(code, (!is_told).then_some(ErrorCode::AlreadyDone), "{now:?}");
            }
            (Then::Refused(all), RequestOutcomeReply::Refused(it), Final::Refused(twice)) => {
                for told in [it.refusal, twice.refusal] {
                    let is_all = told == *all;
                    let is_code = told.code() == all.code() && told.lift().is_none() && told.detail().is_none() && !told.message().contains("taxes");
                    assert_eq!((is_all, is_code), (*is_told, !is_told), "{told:?} for {now:?}");
                }
            }
            other => panic!("{other:?}"),
        }
        desks.core.close(again.link, true).unwrap();
    }
}

// ---- 2. nothing is passed over in silence

/// A client that is older or newer than this core, for example. It hears which command it was and goes on, or that its link
/// ends.
#[test]
fn a_message_that_cant_be_read_costs_only_itself() {
    let command = |id: &str, command: &str| format!(r#"{{"type":"command"{id},"command":{command}}}"#);
    let who: [fn(&mut Desk) -> Someone; 4] = [Desk::window, Desk::browser, |desk| desk.agent(1, Level::Free), |desk| desk.pairs(a_machine()).unwrap()];
    for who in who {
        let mut desk = Desk::new();
        let mut client = who(&mut desk);
        let own = |seq: u64| format!(r#","id":"{}""#, RequestId { epoch: client.epoch, client: client.run, seq: seq.into() });
        let (another, reused) = (format!(r#","id":"{}""#, RequestId { epoch: client.epoch, client: 9, seq: 1.into() }), own(1));
        let deep = format!("{}1{}", "[".repeat(200), "]".repeat(200));
        let long = "x".repeat(deckhand_protocol::limits::FRAME_BYTES_MAX as usize);
        let goes_on = [
            (command(&own(901), r#"{"type":"set_pi_inline","on":false}"#), vec![Refused(ErrorCode::UnknownCommand)]),
            (command(&own(902), r#"{"type":"tab.close"}"#), vec![Refused(ErrorCode::BadArguments)]),
            (command(&own(903), &format!(r#"{{"type":"tab.close","tab":{deep}}}"#)), vec![Refused(ErrorCode::BadMessage)]),
            (command(&own(904), &format!(r#"{{"type":"tab.close","tab":"{long}"}}"#)), vec![Refused(ErrorCode::TooLarge)]),
            (r#"{"type":"term.prompts"}"#.into(), vec![]),
            (r#"{"type":"panes","panes":7}"#.into(), vec![]),
        ];
        let ends = [
            "no JSON".into(),
            r#"{"type":"ping"}"#.into(),
            r#"{"type":"view.subscribe","views":7}"#.into(),
            command("", r#"{"type":"tab.close","tab":"tab_1"}"#),
            command(&another, r#"{"type":"tab.close","tab":"tab_1"}"#),
            command(&another, "7"),
            // It is somebody already.
            String::from_utf8(write_hello(&Hello { protocol: PROTOCOL, client: client.end().1, version: None, run: Some(ClientRun { id: ClientId(client.run), received: Count::default() }) }))
                .unwrap(),
            r#"{"type":"hello"}"#.into(),
            format!(r#"{{"type":"hello"{reused}}}"#),
            // Said as it should be, by whoever it isn't for.
            if client.welcome.caller.is_user() { "7".into() } else { r#"{"type":"terminal.attach","tab":"tab_1","attach":1,"formats":["vt"]}"#.into() },
        ];
        for (message, answers) in goes_on {
            let (store, notes) = (desk.there.0.borrow().store.clone(), desk.there.0.borrow().notes.len());
            desk.turn(Event::Said { link: client.link, bytes: message.clone().into() });
            assert_eq!(desk.heard(&mut client), answers, "{message:.80}");
            assert!(desk.there.0.borrow().store == store && desk.there.0.borrow().notes.len() > notes, "{message:.80}");
            desk.runs(&mut client, "set a 1");
            assert_eq!(desk.answer(&mut client), Done, "after {message:.80}");
        }
        for message in ends {
            desk.turn(Event::Said { link: client.link, bytes: message.clone().into() });
            assert_eq!(desk.heard(&mut client), [Ended(ErrorCode::BadMessage)], "{message}");
            desk.runs(&mut client, "set b 1");
            assert_eq!((desk.heard(&mut client), row(&desk, "b")), (vec![], None));
            desk.comes_back(&mut client);
        }
        // A run that a link doesn't name can't send a command on it. All else it can.
        let (peer, kind) = client.end();
        let link = desk.connects(&peer);
        desk.says_hello(link, &kind, None);
        for message in [r#"{"type":"ping","n":1}"#.into(), command(&reused, r#"{"type":"tab.close","tab":"tab_1"}"#)] {
            desk.turn(Event::Said { link, bytes: message.into() });
        }
        let said = desk.reads(link);
        assert!(matches!(&said[..], [CoreMessage::Welcome(_), CoreMessage::Pong(_), CoreMessage::Refused(it)] if it.refusal.code() == ErrorCode::BadMessage), "{said:?}");
    }
}

/// Its first `result` is the one of the request. Another, about a message that only names it, would be taken for that. That is
/// so wherever the request is just then.
#[test]
fn what_cant_be_read_says_nothing_of_a_request_that_runs() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    let mut agent = desk.agent(1, Level::Free);
    let mut machine = desk.pairs(a_machine()).unwrap();
    let rights = policy::rights_of(desk.model(), &AgentId::here(1)).unwrap().clone();
    let deep = format!("{}1{}", "[".repeat(200), "]".repeat(200));
    let unreadable = [r#"{"type":"tab.close"}"#, r#"{"type":"set_pi_inline","on":false}"#, "7", &format!(r#"{{"type":"tab.close","tab":{deep}}}"#)];
    let sent_as = |id: RequestId, command: &str| format!(r#"{{"type":"command","id":"{id}","command":{command}}}"#).into_bytes();
    // (or it is another command, or somebody else's)
    let others = |id: RequestId| {
        let another = ClientMessage::Command(Request { id, command: RequestOutcome { request: id }.into() });
        let an_agents = ClientMessage::AgentCommand(AgentRequest { id, agent: AgentId::here(1), rights: rights.clone(), command: a_script("x") });
        [another, an_agents].map(|it| write(&it))
    };
    for client in [&mut agent, &mut machine] {
        for (place, nth) in (0..3).flat_map(|place| (0..unreadable.len() + 2).map(move |nth| (place, nth))) {
            desk.does(|cx| if place == 0 { cx.model[Probe].unset("lost") } else { cx.model[Probe].set("lost", "npm") });
            let id = desk.runs(client, "look x; set a 1");
            assert!(matches!((place, desk.answer(client)), (0, Pending) | (1 | 2, Asks(..))));
            let mut yes = desk.question(&mut window).map(|(ask, _, token)| ConfirmAccept { ask, token });
            if place == 2 {
                // So the next turn begins with it.
                life::backlog(&mut desk);
                desk.asks(&mut window, yes.take().unwrap());
            }
            let is_at = match desk.core.life.request(id).at {
                At::Waits(_) => 0,
                At::Asks(_) => 1,
                At::Next => 2,
            };
            assert_eq!(is_at, place);
            let bytes = unreadable.iter().map(|it| sent_as(id, it)).chain(others(id)).nth(nth).unwrap();
            let notes = desk.there.0.borrow().notes.len();
            desk.turn(Event::Said { link: client.link, bytes });
            assert_eq!(desk.heard(client), [], "{nth} at {place}");
            assert!(desk.there.0.borrow().notes.len() > notes);
            assert_eq!(outcome(&mut desk, client, id), "running");
            if let Some(yes) = yes {
                desk.asks(&mut window, yes);
            }
            desk.works("x");
            assert_eq!(desk.answer(client), finished(Done));
            // Once it is over, whoever waits for this one hears what is wrong with it.
            desk.turn(Event::Said { link: client.link, bytes: sent_as(id, "7") });
            assert_eq!(desk.answer(client), Refused(ErrorCode::BadMessage));
        }
    }
}

// ---- 3 and 4. every command has its answer in its turn, and no answer is lost

/// What a command does is in its own words.
#[derive(Debug, Clone, Copy, PartialEq)]
enum How {
    Done,
    Refused,
    Later,
}
#[derive(Debug, Clone, Copy)]
enum Step {
    Sends(How),
    /// One that it has sent before, as it was.
    SendsAgain(usize),
    Finishes(usize),
    Pings,
    /// It takes nothing more from its link, and all waits in the core until it reads again.
    Stops,
    /// So many more things arrive.
    Reads(usize),
    SaysWhatItHas,
    /// What hasn't arrived is lost.
    Leaves,
    /// And here too, if it still had a link: the core hasn't seen yet that it is gone. With or without its welcome.
    ComesBack(bool),
    /// The core is killed, and the next one finds its store.
    Restarts,
}
fn talks() -> impl Strategy<Value = Vec<Step>> {
    let how = prop_oneof![Just(How::Done), Just(How::Refused), Just(How::Later)];
    let step = prop_oneof![
        5 => how.prop_map(Step::Sends),
        4 => (0..20_usize).prop_map(Step::SendsAgain),
        3 => (0..20_usize).prop_map(Step::Finishes),
        2 => Just(Step::Pings),
        2 => Just(Step::Stops),
        5 => (1..6_usize).prop_map(Step::Reads),
        1 => Just(Step::SaysWhatItHas),
        2 => Just(Step::Leaves),
        3 => prop::bool::weighted(0.8).prop_map(Step::ComesBack),
        1 => Just(Step::Restarts),
    ];
    proptest::collection::vec(step, 1..40)
}

/// What is to come next. `finished` comes at any time between.
#[derive(Debug, PartialEq)]
enum Due {
    Result(RequestId),
    Pong(Count),
}
struct Sent {
    how: How,
    is_over: bool,
    /// By a core that ended since. Its answers went with it.
    was_before: bool,
    /// The core has what became of it, until the client has said that it has this answer. What an earlier core did stays for as
    /// long as the run is known.
    is_kept: bool,
    last: u32,
    /// Its core ended before it did.
    was_cut: bool,
    /// So many of each it has to get, and has.
    results: (u32, u32),
    finished: (u32, u32),
}
/// A client that knows what the list says and nothing else, and what the list says of the core.
struct Talk {
    core: StandIn,
    link: Option<LinkId>,
    links: u64,
    /// Whether it has read its welcome, and with what its ids begin.
    epoch: Option<StoreEpoch>,
    on_its_way: VecDeque<Out>,
    due: VecDeque<Due>,
    sent: BTreeMap<RequestId, Sent>,
    pings: u32,
    /// The last answer that it has, and the last that comes again.
    has: u32,
    up_to: u32,
    /// The stream that comes next, for an answer just told of it.
    stream: Option<(Channel, String)>,
    /// How many answers the core has counted, and up to which it was told that they are here. `None`: it knows nothing of
    /// this run.
    counted: Option<(u32, u32)>,
    /// What the welcome is to say.
    again: Option<Again>,
    /// Since the last welcome that this client read, the core was started anew or has forgotten this run. So it counts anew.
    is_anew: bool,
    /// How often each was begun.
    begun: Rc<RefCell<BTreeMap<RequestId, u32>>>,
}
const RUN: u64 = 7;
fn small(count: Count) -> u32 {
    count.get().try_into().unwrap()
}
impl Talk {
    fn new() -> Self {
        let begun = Rc::new(RefCell::new(BTreeMap::new()));
        let counts = begun.clone();
        let asks = move |id: RequestId, _: &Caller, command: &Command| {
            *counts.borrow_mut().entry(id).or_insert(0) += 1;
            let Command::DocImage(it) = command else { panic!("{command:?}") };
            let then = match &*it.source {
                "Done" => Self::done(id),
                "Refused" => Then::Refused(Refusal::new(ErrorCode::NotNow, "No.")),
                _ => Then::Later { did: true },
            };
            stand_in::Does { shows: Shows::default(), then }
        };
        let core = StandIn::new(None, None, Box::new(asks)).unwrap();
        let (link, epoch, stream, counted) = (None, None, None, None);
        Self { core, link, begun, again: None, is_anew: false, links: 0, epoch, on_its_way: VecDeque::new(), due: VecDeque::new(), sent: BTreeMap::new(), pings: 0, has: 0, up_to: 0, stream, counted }
    }
    /// With an image that says whose it is.
    fn done(id: RequestId) -> Then {
        let image = BTreeMap::from([("/image".into(), id.to_string().into_bytes().into())]);
        Then::Done(stand_in::Done::read(CommandName::DocImage, serde_json::json!({ "kind": "png" }), image).unwrap())
    }
    fn says(&mut self, bytes: Vec<u8>) {
        self.core.say(self.link.expect("it has one"), bytes).unwrap();
        self.hears();
    }
    fn hears(&mut self) {
        let link = self.link;
        let of = |out: &Out| match out {
            Out::Message(link, _) | Out::Stream(link, ..) | Out::Ended(link) => *link,
            Out::Did(..) | Out::Answered(..) => unreachable!("no agent runs"),
        };
        self.on_its_way.extend(self.core.out().into_iter().filter(|out| Some(of(out)) == link));
    }
    /// The number of the answer that the core gives now.
    fn counts(&mut self) -> u32 {
        let counted = &mut self.counted.as_mut().expect("it knows this run").0;
        *counted += 1;
        *counted
    }
    /// It says up to which answer it has all.
    fn is_told(&mut self) {
        if let Some((counted, had)) = &mut self.counted {
            *had = self.has.min(*counted);
            self.sent.values_mut().for_each(|it| it.is_kept &= it.last > self.has);
        }
    }
    fn waits(&self) -> impl Iterator<Item = &RequestId> {
        self.sent.iter().filter(|(_, it)| !it.is_over).map(|(id, _)| id)
    }
    fn sends(&mut self, id: RequestId, how: How) {
        if self.sent.get(&id).is_none_or(|it| it.is_over) {
            self.due.push_back(Due::Result(id));
            let last = self.counts();
            let new = Sent { how, is_over: how != How::Later, was_before: false, is_kept: how == How::Done, last, was_cut: false, results: (0, 0), finished: (0, 0) };
            let it = self.sent.entry(id).or_insert(new);
            (it.last, it.results.0) = (last, it.results.0 + 1);
        }
        let command = serde_json::from_value(serde_json::json!({ "type": "doc.image", "doc": "doc_1", "source": format!("{how:?}") })).unwrap();
        self.says(write(&ClientMessage::Command(Request { id, command })));
    }
    fn asks_what_became_of(&mut self, request: RequestId) -> RequestOutcomeReply {
        let id = RequestId { epoch: self.epoch.unwrap(), client: RUN, seq: (1_000 + request.seq.get()).into() };
        self.says(write(&ClientMessage::Command(Request { id, command: RequestOutcome { request }.into() })));
        let Some(Out::Message(_, message)) = self.on_its_way.pop_front() else { panic!("no answer") };
        let Ok(FromCore::Message(CoreMessage::Result(ResultMessage { result: Said::Final(Finally { answer }), .. }))) = read_core(&message) else { panic!() };
        answer.read::<RequestOutcome>().unwrap()
    }
    fn leaves(&mut self) {
        if let Some(link) = self.link.take() {
            self.core.close(link, false).unwrap();
            // (it is forgotten at once if there is nothing to come back for)
            let known = |of: &Self| of.waits().next().is_some() || of.sent.values().any(|it| it.is_kept);
            self.counted = self.counted.filter(|(counted, had)| had < counted || known(self));
            self.is_anew |= self.counted.is_none();
        }
    }
    fn comes(&mut self) {
        self.links += 1;
        let link = LinkId(self.links);
        (self.link, self.epoch, self.stream) = (Some(link), None, None);
        (self.on_its_way, self.due) = Default::default();
        // (one that the core knows nothing of has nothing, and counts from 1)
        self.again = self.counted.map(|(counted, _)| Again { after: self.has.min(counted).into(), up_to: counted.into() });
        self.is_told();
        self.counted.get_or_insert((0, 0));
        self.core.open(link, a_paired("dev_1")).unwrap();
        let run = ClientRun { id: ClientId(RUN), received: self.has.into() };
        self.says(write_hello(&Hello { protocol: PROTOCOL, client: Kind::Browser(BrowserHello { key: Secret::new("k") }), version: None, run: Some(run) }));
    }
    fn step(&mut self, step: Step) {
        let nth = |n: usize, of: Vec<RequestId>| (!of.is_empty()).then(|| of[n % of.len()]);
        match (step, self.epoch.filter(|_| self.link.is_some())) {
            (Step::Sends(how), Some(epoch)) => self.sends(RequestId { epoch, client: RUN, seq: (self.sent.len() as u64 + 1).into() }, how),
            (Step::SendsAgain(n), Some(_)) => {
                if let Some(id) = nth(n, self.sent.keys().copied().collect()) {
                    self.sends(id, self.sent[&id].how);
                }
            }
            (Step::Pings, Some(_)) => {
                self.pings += 1;
                self.due.push_back(Due::Pong(self.pings.into()));
                self.says(write(&ClientMessage::Ping(Ping { n: self.pings.into() })));
            }
            (Step::SaysWhatItHas, Some(_)) => {
                self.is_told();
                self.says(write(&ClientMessage::Received(Received { serial: self.has.into() })));
            }
            (Step::Finishes(n), _) => {
                if let Some(id) = nth(n, self.waits().copied().collect()) {
                    let last = self.counts();
                    let it = self.sent.get_mut(&id).unwrap();
                    (it.is_over, it.is_kept, it.last, it.finished.0) = (true, true, last, 1);
                    self.core.finish(id, &stand_in::Does { shows: Shows::default(), then: Self::done(id) }).unwrap();
                    self.hears();
                }
            }
            (Step::Stops, _) => self.link.into_iter().for_each(|link| self.core.read(link, false).unwrap()),
            (Step::Reads(n), _) => {
                if let Some(link) = self.link {
                    self.core.read(link, true).unwrap();
                    self.hears();
                    (0..n).for_each(|_| self.reads());
                }
            }
            (Step::Leaves, _) => self.leaves(),
            (Step::ComesBack(reads), _) => {
                self.comes();
                if reads {
                    self.reads();
                }
            }
            (Step::Restarts, _) => {
                self.core.restart(true, None);
                self.core.out();
                (self.link, self.counted, self.is_anew) = (None, None, true);
                for it in self.sent.values_mut() {
                    // (what it hasn't been told by now it hears only if it asks once more)
                    if !it.is_over {
                        (it.is_over, it.is_kept, it.was_cut) = (true, true, true);
                    }
                    (it.was_before, it.last) = (true, u32::MAX);
                    (it.results.0, it.finished.0) = (it.results.1, it.finished.1);
                }
            }
            _ => {}
        }
    }
    fn reads(&mut self) {
        let Some(out) = self.on_its_way.pop_front() else { return assert_eq!(self.stream, None, "it never came") };
        if let Some((channel, of)) = self.stream.take() {
            return assert_eq!(out, Out::Stream(self.link.unwrap(), channel, of.into_bytes().into()), "right behind its answer");
        }
        let Out::Message(_, message) = out else { panic!("nothing told of {out:?}") };
        let FromCore::Message(message) = read_core(&message).unwrap() else { panic!() };
        assert_eq!(matches!(message, CoreMessage::Welcome(_)), self.epoch.is_none(), "the welcome is the first: {message:?}");
        match message {
            CoreMessage::Welcome(it) => {
                self.epoch = Some(it.store_epoch);
                assert_eq!(it.again, self.again);
                let is_below = it.again.is_some_and(|again| small(again.after) < self.has);
                assert!(!is_below || self.is_anew, "{:?}, and it has {}", it.again, self.has);
                self.is_anew = false;
                (self.has, self.up_to) = it.again.map_or((0, 0), |it| (small(it.after), small(it.up_to)));
            }
            CoreMessage::Pong(it) => assert_eq!(self.due.pop_front(), Some(Due::Pong(it.n))),
            CoreMessage::Result(it) => {
                let is_new = self.numbered(it.serial);
                if is_new {
                    assert_eq!(self.due.pop_front(), Some(Due::Result(it.id)), "each in its turn");
                }
                let sent = self.sent.get_mut(&it.id).unwrap();
                sent.results.1 += 1;
                match (it.result, sent.how) {
                    (Said::Final(Finally { answer }), How::Done) if sent.results.1 == 1 && !sent.was_before => self.is_done(is_new, it.id, &answer),
                    (Said::Final(Finally { answer: Final::Refused(_) }), _) => assert!(sent.is_over && (sent.how == How::Refused || sent.was_before || sent.results.1 > 1)),
                    (Said::Pending(_), How::Later) => assert_eq!(sent.results.1, 1),
                    (other, how) => panic!("{how:?}: {other:?}"),
                }
            }
            CoreMessage::Finished(it) => {
                let is_new = self.numbered(it.serial);
                let sent = self.sent.get_mut(&it.id).unwrap();
                sent.finished.1 += 1;
                assert!(sent.results.1 > 0, "its result comes first");
                self.is_done(is_new, it.id, &it.answer);
            }
            other => panic!("{other:?}"),
        }
    }
    /// Whether it is told the first time.
    fn numbered(&mut self, serial: Count) -> bool {
        self.has += 1;
        assert_eq!(serial, self.has.into(), "one is missing, or came twice");
        self.has > self.up_to
    }
    fn is_done(&mut self, is_new: bool, id: RequestId, answer: &Final) {
        let Final::Ok(it) = answer else { panic!("{answer:?}") };
        let reply: serde_json::Value = serde_json::from_str(it.reply.text()).unwrap();
        let channel = serde_json::from_value(reply["image"]["channel"].clone()).unwrap();
        self.stream = is_new.then(|| (channel, id.to_string()));
    }
}
fn holds(steps: impl IntoIterator<Item = Step>) {
    let mut talk = Talk::new();
    talk.comes();
    talk.reads();
    steps.into_iter().for_each(|step| talk.step(step));
    talk.leaves();
    talk.comes();
    while !talk.on_its_way.is_empty() {
        talk.reads();
    }
    talk.reads();
    for (id, sent) in std::mem::take(&mut talk.sent) {
        assert_eq!((sent.results.0, sent.finished.0), (sent.results.1, sent.finished.1), "{id}");
        assert!(sent.how == How::Refused || talk.begun.borrow()[&id] == 1, "{id}");
        let became = talk.asks_what_became_of(id);
        let is_right = match became {
            RequestOutcomeReply::Done(_) => sent.is_kept && !sent.was_cut,
            RequestOutcomeReply::Running(_) => !sent.is_over,
            RequestOutcomeReply::Unknown(_) => sent.is_over && (!sent.is_kept || sent.was_cut),
            RequestOutcomeReply::NotRun(_) => sent.how == How::Refused,
            RequestOutcomeReply::Refused(_) => false,
        };
        assert!(is_right, "{id}, {:?}: {became:?}", sent.how);
    }
}
/// The core is started anew, and the link of whoever comes back breaks once more, with or without its welcome.
fn flickers(reads: bool) -> [Step; 4] {
    [Step::Restarts, Step::ComesBack(reads), Step::Leaves, Step::ComesBack(true)]
}
proptest! {
    /// Whatever is lost, whenever it comes back, whether or not the core has seen that its link was gone, and also if the core
    /// was started anew, at any place. Nothing that changes something is begun twice, and what became of it the core can say
    /// until the client has said that it knows.
    #[test]
    fn a_client_has_every_answer_once_and_in_its_turn(steps in talks(), flicker in proptest::option::of((0..40_usize, any::<bool>()))) {
        let mut steps = steps;
        if let Some((at, reads)) = flicker {
            let at = at.min(steps.len());
            steps.splice(at..at, flickers(reads));
        }
        holds(steps);
    }
}
/// The next core has no answers for this run, but still what became of its requests.
#[test]
fn a_link_that_breaks_right_after_its_hello_costs_nothing() {
    for reads in [false, true] {
        holds([Step::Sends(How::Done)].into_iter().chain(flickers(reads)));
    }
}
/// The core forgets a run that has nothing to come back for. When that comes again all the same and its first link breaks, the
/// next one says less than what the client has, as after a start of the core.
#[test]
fn a_run_that_was_forgotten_is_counted_anew() {
    holds([Step::Sends(How::Done), Step::Reads(2), Step::SaysWhatItHas, Step::Leaves, Step::ComesBack(false), Step::ComesBack(true), Step::Sends(How::Done)]);
}
/// Of too many answers the first are let go. The welcome says after which it goes on, and a `finished` can come without its
/// `pending`.
#[test]
fn what_was_let_go_is_a_gap_that_the_welcome_names() {
    let mut desk = Desk::new();
    let mut agent = desk.agent(1, Level::Free);
    let late = desk.runs(&mut agent, "look x; set a 1");
    (1..crate::limits::ANSWERS_KEPT_MAX).for_each(|_| _ = desk.runs(&mut agent, "set a 1"));
    desk.leaves(&agent);
    desk.works("x");
    desk.comes_back(&mut agent);
    let last = 1 + crate::limits::ANSWERS_KEPT_MAX as u32;
    assert_eq!(agent.welcome.again, Some(Again { after: 1.into(), up_to: last.into() }));
    let said = desk.reads(agent.link);
    assert!(matches!(said.last(), Some(CoreMessage::Finished(it)) if it.id == late), "{:?}", said.last());
    assert!(!said.iter().any(|it| matches!(it, CoreMessage::Result(it) if it.id == late)));
}
/// The answers of a client that never says what it has are as many as are kept. The one that runs is one more, and at the next
/// core it is over: nobody can say how, and so it is the first to go. Not the one that came last, though it was sent first.
#[test]
fn a_core_starts_with_no_more_than_it_keeps_of_a_client() {
    let mut desk = Desk::new();
    let mut agent = desk.agent(1, Level::Free);
    let early = desk.runs(&mut agent, "set a 1; look x");
    let runs = desk.runs(&mut agent, "set a 1; wait");
    let ids: Vec<_> = (1..crate::limits::ANSWERS_KEPT_MAX).map(|_| desk.runs(&mut agent, "set a 1")).collect();
    desk.works("x");
    desk.restart(Ends::Killed);
    desk.comes_back(&mut agent);
    // (each answer to these is kept as well, and pushes the oldest out)
    assert_eq!([early, ids[0], runs, *ids.last().unwrap()].map(|id| outcome(&mut desk, &mut agent, id)), ["done", "done", "unknown", "done"]);
}
/// Not even if both wait for a client that doesn't read. So whoever sent a command and has the `pong` of a later `ping`, but no
/// `result`, knows that something was lost.
#[test]
fn a_pong_doesnt_overtake_an_answer() {
    holds([Step::Stops, Step::Sends(How::Done), Step::Pings, Step::Reads(1), Step::Reads(2)]);
}
/// Nobody was there for its stream. So whoever asks once more isn't told of one that never comes.
#[test]
fn an_answer_that_names_a_stream_isnt_said_again_without_it() {
    holds([Step::Sends(How::Later), Step::Leaves, Step::Finishes(0), Step::ComesBack(true), Step::SendsAgain(0)]);
}

/// Also before what a domain says to whoever comes, in that very turn.
#[test]
fn the_welcome_and_what_comes_again_are_the_first() {
    let mut desk = Desk::new();
    desk.does(|cx| cx.model[Probe].set("greets", "1"));
    let mut browser = desk.browser();
    desk.runs(&mut browser, "set a 1");
    desk.leaves(&browser);
    desk.comes_back(&mut browser);
    let said = desk.reads(browser.link);
    assert!(matches!(said[..], [CoreMessage::Result(_), CoreMessage::Toast(_)]), "{said:?}");
}

// ---- 5 and 7. what each may do, as they are told

/// Everybody at a stand-in core. Each reads at once all that comes.
struct Desks {
    core: StandIn,
    links: u64,
    said: BTreeMap<LinkId, Vec<CoreMessage>>,
}
struct Visitor {
    who: Who,
    link: LinkId,
    run: u64,
    welcome: Welcome,
    seq: u64,
    views: Replica,
}
impl Desks {
    /// Every command does nothing but say so.
    fn new() -> Self {
        Self::of(|_, _, _| stand_in::Does { shows: Shows::default(), then: Then::Refused(Refusal::new(ErrorCode::Busy, "It was done.")) })
    }
    fn of(does: impl FnMut(RequestId, &Caller, &Command) -> stand_in::Does + 'static) -> Self {
        Self { core: StandIn::new(None, None, Box::new(does)).unwrap(), links: 0, said: BTreeMap::new() }
    }
    fn comes(&mut self, who: &Who) -> Visitor {
        self.says_hello(who, None)
    }
    /// The same run of a client on a new link.
    fn goes_on(&mut self, before: &Visitor, who: &Who) -> Visitor {
        Visitor { seq: before.seq, ..self.says_hello(who, Some(before.run)) }
    }
    fn says_hello(&mut self, who: &Who, run: Option<u64>) -> Visitor {
        self.links += 1;
        let link = LinkId(self.links);
        self.core.open(link, who.clone()).unwrap();
        let client = match who {
            Who::Browser(_, key) => Kind::Browser(BrowserHello { key: key.clone().unwrap() }),
            Who::Window => Kind::Window(WindowHello { token: Secret::new("window") }),
            Who::Agent(_, _, token) | Who::Script(token) => Kind::Program(ProgramHello { token: token.clone() }),
            Who::Plugin(_, package, _, token) => Kind::Plugin(PluginHello { token: token.clone(), package: *package }),
        };
        let run = run.unwrap_or(link.0);
        let its = ClientRun { id: ClientId(run), received: Count::default() };
        let [CoreMessage::Welcome(welcome)] = &self.says(link, write_hello(&Hello { protocol: PROTOCOL, client, version: None, run: Some(its) }))[..] else { panic!() };
        Visitor { who: who.clone(), link, run, welcome: welcome.clone(), seq: 0, views: Replica::default() }
    }
    fn says(&mut self, link: LinkId, bytes: Vec<u8>) -> Vec<CoreMessage> {
        self.core.say(link, bytes).unwrap();
        self.reads(link)
    }
    fn reads(&mut self, link: LinkId) -> Vec<CoreMessage> {
        for out in self.core.out() {
            let Out::Message(link, message) = out else { panic!("{out:?}") };
            let Ok(FromCore::Message(message)) = read_core(&message) else { panic!() };
            self.said.entry(link).or_default().push(message);
        }
        std::mem::take(self.said.entry(link).or_default())
    }
    /// Its views are taken in, and nothing else comes but the answer.
    fn asks(&mut self, of: &mut Visitor, command: Command) -> Said {
        of.seq += 1;
        let id = RequestId { epoch: of.welcome.store_epoch, client: of.run, seq: of.seq.into() };
        let said = self.says(of.link, write(&ClientMessage::Command(Request { id, command })));
        let mut answers: Vec<_> = said.into_iter().filter_map(|it| if let CoreMessage::Result(it) = sees(of, it)? { Some(it.result) } else { None }).collect();
        assert_eq!(answers.len(), 1, "{answers:?}");
        answers.pop().unwrap()
    }
    fn question(&mut self, of: &mut Visitor) -> Option<(AskId, AskedToConfirm)> {
        self.reads(of.link).into_iter().for_each(|it| _ = sees(of, it));
        let (ask, row) = of.views.views().confirmations.as_ref()?.0.first_key_value()?;
        let Asked::Confirm(it) = &row.asked else { panic!("{row:?}") };
        Some((*ask, it.clone()))
    }
}
/// Takes views in, and gives back everything else.
fn sees(of: &mut Visitor, message: CoreMessage) -> Option<CoreMessage> {
    match message {
        CoreMessage::ViewFull(it) => of.views.full(it),
        CoreMessage::ViewDelta(it) => of.views.delta(it).unwrap(),
        other => return Some(other),
    }
    None
}
fn everybody() -> Vec<Who> {
    let agent = |level| Who::Agent(AgentId::here(1), level, Secret::new("of the agent"));
    let plugin = |may: &[PluginCapability]| Who::Plugin("notes".parse().unwrap(), Sha256([5; 32]), may.into(), Secret::new("of the plugin"));
    let script = Who::Script(Secret::new("of the script"));
    vec![Who::Window, a_paired("dev_1"), agent(Level::Strict), agent(Level::Balanced), agent(Level::Free), script, plugin(&[]), plugin(&[PluginCapability::ReadState]), plugin(PluginCapability::ALL)]
}
fn a_paired(browser: &str) -> Who {
    Who::Browser(browser.parse().unwrap(), Some(Secret::new("k")))
}
/// All that can be sent without a word more, and some that the user is asked about. (What the rest says of authority is the
/// same table's.)
fn commands() -> Vec<(CommandName, Command)> {
    let short: Vec<_> = CommandName::ALL.iter().map(|name| format!(r#"{{"type":"{name}"}}"#)).filter(|it| serde_json::from_str::<Command>(it).is_ok()).collect();
    assert!(short.len() > 40, "{}", short.len());
    let longer = [
        r#"{"type":"tab.close","tab":"tab_1"}"#,
        r#"{"type":"session.close","session":"ses_1"}"#,
        r#"{"type":"agent.stop","agent":"agt_1"}"#,
        r#"{"type":"doc.reload","doc":"doc_1"}"#,
        r#"{"type":"skill.scope","skill":"tidy","scope":{"all":true}}"#,
        r#"{"type":"memory.note","text":"It is so."}"#,
    ];
    let all = short.iter().map(|it| &**it).chain(longer).map(|it| serde_json::from_str::<Command>(it).unwrap_or_else(|why| panic!("{it}: {why}")));
    all.map(|command| (command.name(), command)).collect()
}

/// The two others who say so are the gate, for every command, and this list, which was written by hand.
#[test]
fn whoever_is_offered_a_command_can_do_something_with_it_and_nobody_else() {
    // (how many were done at once, after a yes, and not at all)
    let mut each = [0; 3];
    use CommandName::*;
    let of_the_user = [StateGet, TabClose, FileSearch, ConfirmAccept];
    let by_hand: [(&[CommandName], &[CommandName]); 9] = [
        (&[of_the_user[0], of_the_user[1], of_the_user[2], of_the_user[3], WebSetAccess, PolicySet], &[AgentReport, AgentInbox]),
        (&of_the_user, &[PolicySet, UpdateInstall, AgentReport, AgentInbox]),
        (&[StateGet, TabClose, AgentReport, AgentInbox], &[ConfirmAccept, PolicySet, WebSetAccess, MemoryNote]),
        (&[StateGet, TabClose, AgentReport, AgentInbox, MemoryNote], &[ConfirmAccept, PolicySet, WebSetAccess]),
        (&[StateGet, TabClose, AgentReport, AgentInbox, MemoryNote], &[ConfirmAccept, PolicySet, WebSetAccess]),
        (&[StateGet, TabClose], &[ConfirmAccept, PolicySet, WebSetAccess, MemoryNote, AgentReport]),
        (&[], &[StateGet, TabClose, ConfirmAccept, PolicySet, MemoryNote, AgentReport]),
        (&[StateGet], &[TabClose, ConfirmAccept, PolicySet, MemoryNote, AgentReport]),
        (&[StateGet, TabClose], &[ConfirmAccept, PolicySet, WebSetAccess, MemoryNote, AgentReport]),
    ];
    for (who, (can, cant)) in everybody().into_iter().zip(by_hand) {
        let mut desks = Desks::new();
        let mut it = desks.comes(&who);
        for (names, is_offered) in [(can, true), (cant, false)] {
            names.iter().for_each(|name| assert_eq!(it.welcome.commands.contains(&OrNew::Known(*name)), is_offered, "{name} for {who:?}"));
        }
        let offered: Vec<_> = it.welcome.commands.clone();
        for (name, command) in commands() {
            let how = match desks.asks(&mut it, command) {
                Said::Final(Finally { answer: Final::Refused(it) }) if it.refusal.code() == ErrorCode::Busy => 0,
                Said::NeedsConfirmation(it) => {
                    desks.core.decide(it.ask, false).unwrap();
                    1
                }
                Said::Final(Finally { answer: Final::Refused(_) }) => 2,
                other => panic!("{name}: {other:?}"),
            };
            desks.reads(it.link);
            each[how] += 1;
            assert_eq!(offered.contains(&OrNew::Known(name)), how < 2, "{name} for {who:?}");
        }
    }
    assert!(each.iter().all(|times| *times > 0), "{each:?}");
}

/// Whoever asked and whoever reads it, in the answer or among the views. Each tries both, also with the token that somebody
/// else was told.
#[test]
fn a_question_says_what_its_reader_may_answer() {
    let [window, browser, _, agent, _, script, .., plugin] = &everybody()[..] else { panic!() };
    let mut desks = Desks::new();
    let mut all: Vec<_> = [window, browser, &a_paired("dev_2"), agent, script, plugin].map(|who| desks.comes(who)).into();
    let views = [ViewName::Confirmations].map(|view| deckhand_protocol::view::Selector::View(deckhand_protocol::view::OneView { view }));
    for it in &mut all {
        let said = desks.says(it.link, write(&ClientMessage::ViewSubscribe(ViewSubscribe { views: views.clone().into() })));
        said.into_iter().for_each(|message| _ = sees(it, message));
    }
    let ok = |said: &Said| matches!(said, Said::Final(Finally { answer: Final::Ok(_) }));
    // (yes and no, by whom they were allowed and by whom not)
    let mut each = [0; 4];
    // (one of each kind: two with the same row in the table of authority are the same here)
    let mut rows = BTreeSet::new();
    for (name, command) in commands().into_iter().filter(|(name, _)| rows.insert(format!("{:?}", deckhand_protocol::authority::row(*name)))) {
        desks.core.ask_first(name, Some("Something would be lost."));
        for asker in 0..all.len() {
            if !all[asker].welcome.commands.contains(&OrNew::Known(name)) {
                continue;
            }
            for reader in 0..all.len() {
                for says_yes in [true, false] {
                    let said = desks.asks(&mut all[asker], command.clone());
                    let Said::NeedsConfirmation(told) = said else { panic!("{name}: {said:?}") };
                    let read: Vec<_> = all.iter_mut().map(|it| desks.question(it).filter(|(ask, _)| *ask == told.ask).map(|(_, it)| (it.token, it.may_cancel))).collect();
                    let tokens: Vec<_> = read.iter().flatten().filter_map(|(token, _)| token.clone()).chain(told.token.clone()).collect();
                    // (what only an agent does nobody can agree to)
                    let guess = serde_json::from_str(r#""guess""#).unwrap();
                    let token = tokens.first().unwrap_or(&guess);
                    assert!(tokens.iter().all(|it| it == token));
                    let as_told = (told.token.clone(), told.may_cancel);
                    assert!(read[asker].as_ref().is_none_or(|it| *it == as_told), "{name}: the same in both");
                    let its = if reader == asker { Some(&as_told) } else { read[reader].as_ref() };
                    let may = its.is_some_and(|(token, may_cancel)| if says_yes { token.is_some() } else { *may_cancel });
                    let answer: Command = if says_yes { ConfirmAccept { ask: told.ask, token: token.clone() }.into() } else { ConfirmCancel { ask: told.ask }.into() };
                    let said = desks.asks(&mut all[reader], answer);
                    assert_eq!(ok(&said), may, "{name} of {:?}, yes: {says_yes}, for {:?}: {said:?}", all[asker].who, all[reader].who);
                    assert!(says_yes || may || !matches!(all[reader].who, Who::Window), "the user at this machine may drop any");
                    assert!(says_yes || may || reader != asker, "{name}: {:?} may drop what it asked itself", all[asker].who);
                    each[usize::from(says_yes) * 2 + usize::from(may)] += 1;
                    if !may {
                        desks.core.decide(told.ask, false).unwrap();
                    }
                    all.iter_mut().for_each(|it| assert_eq!(desks.question(it), None, "{name}: it isn't asked any more"));
                }
            }
        }
        desks.core.ask_first(name, None);
    }
    assert!(each.iter().all(|times| *times > 20), "{each:?}");
}

/// In the reply and in the view, for every command that there is: one whose question can't be read would cost its reader the whole
/// view.
#[test]
fn every_command_that_waits_for_a_yes_is_named_to_whoever_reads_it() {
    let [window, .., agent, script, _, _, plugin] = &everybody()[..] else { panic!() };
    let mut desks = Desks::new();
    let mut askers = [window, agent, script, plugin].map(|who| desks.comes(who));
    let views = vec![deckhand_protocol::view::Selector::View(deckhand_protocol::view::OneView { view: ViewName::Confirmations })];
    let said = desks.says(askers[0].link, write(&ClientMessage::ViewSubscribe(ViewSubscribe { views })));
    said.into_iter().for_each(|message| _ = sees(&mut askers[0], message));
    let (mut never, mut of_a_machine) = (vec![], vec![]);
    for (name, command) in crate::policy::matrix::commands::one_of_each() {
        let Some(asker) = askers.iter_mut().find(|it| it.welcome.commands.contains(&OrNew::Known(name))) else {
            of_a_machine.push(name);
            continue;
        };
        desks.core.ask_first(name, Some("Something would be lost."));
        let said = desks.asks(asker, command);
        desks.core.ask_first(name, None);
        let Said::NeedsConfirmation(told) = said else {
            never.push(name);
            continue;
        };
        let (ask, read) = desks.question(&mut askers[0]).unwrap_or_else(|| panic!("the window isn't asked about {name}"));
        assert_eq!((ask, &read.command), (told.ask, &OrNew::Known(name)));
        assert!(!read.summary.as_str().is_empty(), "{name}");
        desks.core.decide(ask, false).unwrap();
        assert_eq!(desks.question(&mut askers[0]), None, "{name}");
    }
    assert_eq!(of_a_machine, [CommandName::ConversationReceiveCopy], "nobody here may do it");
    // (they answer a question, or ask what became of a request)
    assert_eq!(never, [CommandName::ConfirmAccept, CommandName::ConfirmCancel, CommandName::RequestCancel, CommandName::RequestOutcome]);
}

/// One of each kind there is, each named by the one before. So a new kind doesn't build until it has its place here, and is
/// tried below.
fn kinds() -> impl Iterator<Item = Caller> {
    let after = |caller: &Caller| {
        Some(match caller {
            Caller::UserHere {} => Caller::UserInBrowser { device: "dev_1".parse().unwrap() },
            Caller::UserInBrowser { .. } => Caller::UserElsewhere { machine: MachineId([7; 8]) },
            Caller::UserElsewhere { .. } => an_agent(),
            Caller::Agent { .. } => Caller::Sandboxed { sandbox: "box_1".parse().unwrap(), session: "ses_1".parse().unwrap() },
            Caller::Sandboxed { .. } => Caller::Script {},
            Caller::Script {} => Caller::Plugin { plugin: "notes".parse().unwrap() },
            Caller::Plugin { .. } => Caller::App { tab: "tab_1".parse().unwrap() },
            Caller::App { .. } => Caller::TabHost { tab: "tab_1".parse().unwrap() },
            Caller::TabHost { .. } => Caller::Core {},
            Caller::Core {} => return None,
        })
    };
    std::iter::successors(Some(Caller::UserHere {}), after)
}
/// Whoever is told that they may say no can, and nobody else, whichever kind asked and whichever reads it. The gate says the
/// second, and doesn't look at what was told.
#[test]
fn whoever_is_told_that_they_may_decline_gets_past_the_gate() {
    let mut desk = Desk::new();
    desk.does(|cx| cx.model[Probe].set("lost", "x"));
    desk.does(|cx| may(cx, 1, Level::Free, None));
    let mut runs = BTreeMap::new();
    for (run, caller) in (1..).zip(kinds()) {
        let gets = match &caller {
            Caller::Plugin { .. } => tokens::Gets::Plugin { package: Sha256([5; 32]), may: PluginCapability::ALL.into() },
            _ => tokens::Gets::Nothing,
        };
        desk.does(|cx| _ = tokens::give(cx, Token { caller: caller.clone(), gets, tab: None, session: None, good: always() }));
        desk.core.clients.0.insert(run, Client::from_before(caller.clone(), StoreEpoch(1), Moment(u64::MAX)));
        runs.insert(run, caller);
    }
    let mut seq = 0;
    let mut sends = |desk: &mut Desk, run: u64, command: Command| {
        seq += 1;
        let id = RequestId { epoch: desk.core.model.engine.epoch(), client: run, seq: seq.into() };
        desk.core.command(requests::Asked::new(&desk.core.model, id, runs[&run].clone(), None, command, UnitNo::default())).unwrap();
        desk.core.go_on_with_all().unwrap();
        desk.core.check();
    };
    let asks = |desk: &Desk| desk.model().engine.asks.iter().next().map(|(ask, question)| (*ask, question.clone()));
    let (mut askers, mut each) = (vec![], [0; 2]);
    for asker in 1..=runs.len() as u64 {
        for reader in 1..=runs.len() as u64 {
            sends(&mut desk, asker, a_script("set a 1"));
            let Some((ask, question)) = asks(&desk) else { continue };
            askers.push(asker);
            let told = question.told(&See { model: &desk.core.model, who: &runs[&reader], client: None }).may_cancel;
            sends(&mut desk, reader, ConfirmCancel { ask }.into());
            assert_eq!(asks(&desk).is_none(), told, "asked by {:?}, for {:?}", runs[&asker], runs[&reader]);
            assert!(told || reader != asker, "{:?} may drop what it asked itself", runs[&asker]);
            each[usize::from(told)] += 1;
            if !told {
                desk.does(|cx| cx.turn_down(ask, full()));
            }
        }
    }
    askers.dedup();
    let askers: Vec<_> = askers.iter().map(|run| &runs[run]).collect();
    assert!(
        matches!(askers[..], [Caller::UserHere {}, Caller::UserInBrowser { .. }, Caller::UserElsewhere { .. }, Caller::Agent { .. }, Caller::Script {}, Caller::Plugin { .. }, Caller::Core {}]),
        "{askers:?}"
    );
    assert!(each.iter().all(|times| *times > 10), "{each:?}");
}

// ---- 6. a link that the core ends says why

/// Each way there is, and the list has a word for each: whoever writes a client goes by nothing else.
#[test]
fn a_link_that_the_core_ends_says_why_with_a_code_of_the_list() {
    let list = include_str!("../../../../deckhand-protocol/src/message.rs");
    let list = list.split_once("\n//! 6. ").unwrap().1.split_once("\n//! 7. ").unwrap().0;
    let of_list: BTreeSet<_> = list.split('`').skip(1).step_by(2).filter_map(ErrorCode::from_name).map(ErrorCode::as_str).collect();

    let mut desk = Desk::new();
    let mut heard = BTreeSet::new();
    let mut ended = |desk: &mut Desk, link: LinkId, why: ErrorCode| {
        let last = desk.reads(link).pop();
        assert!(matches!(&last, Some(CoreMessage::Refused(it)) if it.refusal.code() == why), "{why}: {last:?}");
        assert!(desk.there.0.borrow().dropped.contains(&link), "{why}");
        // Whatever it says after that, nothing comes.
        desk.turn(Event::Said { link, bytes: br#"{"type":"ping","n":1}"#.into() });
        assert_eq!(desk.reads(link), []);
        desk.turn(Event::Closed { link, by_them: false });
        heard.insert(why.as_str());
    };
    use ErrorCode::*;
    let (agent, browser) = (desk.agent(1, Level::Free), desk.browser());
    // As its first message.
    let ((paired, key), here) = (a_browser(), Peer::Program { line: vec![program(9)], ours: signed("a build") });
    let another = Peer::Browser { device: "dev_b2".parse().unwrap() };
    let hello = |client: &Kind, run: u64| Hello { protocol: PROTOCOL, client: client.clone(), version: None, run: Some(ClientRun { id: ClientId(run), received: Count::default() }) };
    let with = |of: &str, it: serde_json::Value| {
        let mut hello = serde_json::to_value(serde_json::from_slice::<serde_json::Value>(&write_hello(&hello(&key, 1))).unwrap()).unwrap();
        hello[of] = it;
        hello.to_string().into_bytes()
    };
    let protocol = |version: u16| with("protocol", serde_json::json!({ "speaks": version, "accepts": version }));
    for (peer, first, why) in [
        (&paired, b"Hello?".to_vec(), HelloFirst),
        (&paired, protocol(1), ClientOutdated),
        (&paired, protocol(9), CoreOutdated),
        (&paired, with("client", serde_json::json!({ "kind": "toaster" })), BadMessage),
        (&paired, with("version", "x".repeat(1 << 20).into()), TooLarge),
        (&paired, write_hello(&hello(&Kind::Window(WindowHello { token: Secret::new(WINDOW) }), 1)), NotDeckhand),
        (&here, write_hello(&hello(&Kind::Program(ProgramHello { token: Secret::new("guess") }), 1)), UnknownToken),
        (&another, write_hello(&hello(&key, 1)), NotAccepting),
        (&paired, write_hello(&hello(&key, agent.run)), AlreadyExists),
    ] {
        let link = desk.connects(peer);
        desk.turn(Event::Said { link, bytes: first });
        ended(&mut desk, link, why);
    }
    let silent = desk.connects(&paired);
    desk.later(crate::limits::HELLO_WAIT);
    ended(&mut desk, silent, Timeout);
    let many: Vec<_> = (desk.model().engine.links.len()..crate::limits::LINKS_MAX).map(|_| desk.connects(&paired)).collect();
    let one_more = desk.connects(&paired);
    ended(&mut desk, one_more, TooManyLinks);
    many.into_iter().for_each(|link| desk.turn(Event::Closed { link, by_them: false }));
    // And at any time later.
    let text = Text::new("x".repeat(1 << 20)).unwrap();
    while !desk.there.0.borrow().dropped.contains(&browser.link) {
        let call = Call { call: 1.into(), what: CallWhat::CopyText(CopyText { text: text.clone() }) };
        desk.does(|cx| cx.send(browser.link, CoreMessage::Call(call)));
    }
    ended(&mut desk, browser.link, QueueFull);
    let (browser, agent) = (desk.browser(), desk.agent(2, Level::Free));
    let off = serde_json::from_str::<Refusal>(r#"{"code":"switched_off","message":"Web access is off."}"#).unwrap();
    desk.does(|cx| cx.end_link(browser.link, off));
    ended(&mut desk, browser.link, SwitchedOff);
    desk.does(|cx| tokens::revoke(cx, |caller| matches!(caller, Caller::Agent { .. })));
    ended(&mut desk, agent.link, UnknownToken);
    assert_eq!(heard, of_list);
}

/// Whoever sent something can't know yet that their link has ended. It is done, and they hear of it on the next one.
#[test]
fn a_link_that_ends_takes_nothing_with_it_that_was_asked() {
    let mut desk = Desk::new();
    let mut browser = desk.browser();
    desk.runs(&mut browser, "look x; set a 1");
    let text = Text::new("x".repeat(1 << 20)).unwrap();
    while !desk.there.0.borrow().dropped.contains(&browser.link) {
        desk.does(|cx| cx.send(browser.link, CoreMessage::Call(Call { call: 1.into(), what: CallWhat::CopyText(CopyText { text: text.clone() }) })));
    }
    desk.runs(&mut browser, "set b 1");
    desk.leaves(&browser);
    desk.works("x");
    desk.comes_back(&mut browser);
    assert_eq!((desk.heard(&mut browser), row(&desk, "a"), row(&desk, "b")), (vec![Pending, Done, finished(Done)], Some("1".into()), Some("1".into())));
}

// ---- 8 and 9. the views come whole, and never go back

/// What the next core finds.
#[derive(Debug, Clone, Copy)]
enum Finds {
    ItsStore,
    /// The user has deleted it.
    Nothing,
    /// They have put back one that they had saved before.
    AnOlderStore,
}
#[derive(Debug, Clone, Copy)]
enum Moves {
    Bell,
    /// One view is there from now on, or isn't.
    Comes(bool),
    Asks,
    /// One of `SETS`.
    Watches(usize),
    Unsubscribes,
    Leaves,
    ComesBack,
    /// So long that a client that is away is forgotten.
    TimePasses,
    Saves,
    /// The user sets it back, by more than has gone by.
    ClockGoesBack,
    Restarts(Finds),
}
const SETS: [&[ViewName]; 4] = [&[], &[ViewName::Notifications], &[ViewName::Recoverable, ViewName::Client], &[ViewName::Confirmations, ViewName::Notifications, ViewName::Recoverable]];
fn moves() -> impl Strategy<Value = Vec<Moves>> {
    let finds = prop_oneof![Just(Finds::ItsStore), Just(Finds::Nothing), Just(Finds::AnOlderStore)];
    let one = prop_oneof![
        4 => Just(Moves::Bell),
        2 => any::<bool>().prop_map(Moves::Comes),
        3 => Just(Moves::Asks),
        4 => (0..SETS.len()).prop_map(Moves::Watches),
        1 => Just(Moves::Unsubscribes),
        1 => Just(Moves::Leaves),
        3 => Just(Moves::ComesBack),
        1 => Just(Moves::TimePasses),
        1 => Just(Moves::Saves),
        1 => Just(Moves::ClockGoesBack),
        2 => finds.prop_map(Moves::Restarts),
    ];
    proptest::collection::vec(one, 1..40)
}
struct Watcher {
    desk: Desk,
    client: Someone,
    is_here: bool,
    watches: &'static [ViewName],
    views: Replica,
    /// The highest revision that it was ever shown, and the highest that an answer needed.
    shown: Option<ViewRev>,
    needs: Option<ViewRev>,
    /// The clock was set back once. From then on a core that doesn't find the store of the one before can have a lower epoch.
    was_set_back: bool,
    went_down: bool,
    saved: BTreeMap<(String, String), String>,
}
impl Watcher {
    fn new() -> Self {
        let mut desk = Desk::new();
        // (a core that finds no store counts its runs by the time that it is)
        desk.there.0.borrow_mut().wall = 1 << 40;
        desk.restart(Ends::Killed);
        let client = desk.browser();
        let saved = desk.there.0.borrow().store.clone();
        Self { desk, client, is_here: true, watches: &[], views: Replica::default(), shown: None, needs: None, was_set_back: false, went_down: false, saved }
    }
    /// How many times all came whole.
    fn reads(&mut self) -> usize {
        let mut wholes = 0;
        for message in self.desk.reads(self.client.link) {
            let at = match message {
                CoreMessage::ViewFull(it) => {
                    let at = it.at;
                    self.views.full(it);
                    assert!(self.needs.is_none_or(|needs| self.views.covers(needs)), "{at:?} doesn't cover {:?}", self.needs);
                    wholes += 1;
                    at
                }
                CoreMessage::ViewDelta(it) => {
                    let at = it.at;
                    self.views.delta(it).expect("each follows the one before");
                    at
                }
                CoreMessage::Result(it) => {
                    self.client.serial = it.serial;
                    self.needs = self.needs.max(Some(it.needs));
                    assert!(self.watches.is_empty() || self.views.covers(it.needs), "its view comes first");
                    continue;
                }
                other => panic!("{other:?}"),
            };
            assert!(!self.watches.is_empty() && Some(at) > self.shown, "{at:?} after {:?}", self.shown);
            self.shown = Some(at);
        }
        wholes
    }
    /// It is as it is now, whatever its number: so it shows what every answer spoke of that was held back on an earlier link.
    fn has_what_is_there_now(&mut self) {
        let mut another = self.desk.browser();
        self.desk.watch(&mut another, self.watches);
        assert_eq!(self.views.views(), another.views.views());
        self.desk.leaves(&another);
    }
    /// All of it comes whole, once. An empty one brings nothing.
    fn watches(&mut self, views: &'static [ViewName]) {
        self.watches = views;
        self.desk.subscribes(&self.client, views);
        assert_eq!(self.reads(), usize::from(!views.is_empty()));
    }
    fn comes(&mut self) {
        (self.is_here, self.watches) = (true, &[]);
        self.desk.comes_back(&mut self.client);
        self.reads();
        self.watches(SETS[3]);
        self.has_what_is_there_now();
    }
    fn step(&mut self, step: Moves) {
        match step {
            Moves::Bell => self.desk.does(|cx| crate::activity::post(cx, NoticeKind::Finished, "x", None)),
            Moves::Comes(is_there) => self.desk.does(|cx| cx.model[Probe].set("recoverable", if is_there { "yes" } else { "no" })),
            Moves::Asks if self.is_here => _ = self.desk.runs(&mut self.client, "bell y"),
            Moves::Watches(n) if self.is_here => self.watches(SETS[n]),
            Moves::Unsubscribes if self.is_here => {
                self.watches = &[];
                self.desk.says(&self.client, &ClientMessage::ViewUnsubscribe(deckhand_protocol::message::ViewUnsubscribe {}));
            }
            Moves::Leaves if self.is_here => {
                self.desk.leaves(&self.client);
                self.is_here = false;
            }
            Moves::ComesBack => self.comes(),
            Moves::TimePasses => {
                self.desk.is_needed();
                self.desk.later(crate::limits::CLIENT_WAIT);
            }
            Moves::Saves => self.saved = self.desk.there.0.borrow().store.clone(),
            Moves::ClockGoesBack => {
                self.desk.there.0.borrow_mut().wall -= 1 << 34;
                self.was_set_back = true;
            }
            Moves::Restarts(finds) => {
                let before = self.desk.core.run();
                // (no core has ended and the next one begun in the same millisecond)
                self.desk.later(Duration::from_millis(1));
                match finds {
                    Finds::ItsStore => {}
                    Finds::Nothing => self.desk.there.0.borrow_mut().store.clear(),
                    Finds::AnOlderStore => self.desk.there.0.borrow_mut().store = self.saved.clone(),
                }
                self.desk.restart(Ends::Killed);
                let Peer::Browser { device } = a_browser().0 else { panic!() };
                self.desk.does(|cx| cx.model[Probe].pair(&device, Some("k")));
                self.is_here = false;
                if self.desk.core.run() <= before {
                    assert!(self.was_set_back && !matches!(finds, Finds::ItsStore), "{before:?} was higher");
                    // (what it was shown and told till now says nothing of the revisions that come)
                    (self.shown, self.needs, self.went_down) = (None, None, true);
                }
            }
            _ => {}
        }
        if self.is_here {
            self.reads();
        }
    }
}
proptest! {
    /// Whatever the core knows of a client that comes, and whichever store it has found.
    ///
    /// The epoch is the run of the core, and a later one is always higher: a core counts on from the run that its store names,
    /// and never begins below the milliseconds that the clock on the wall shows (`requests::begin_run`). So it goes up with an
    /// older core that finds the store of a newer one (*Use previous core*), and by the clock alone if the store is gone or an
    /// older one was put back. Only if the store isn't the one before *and* the clock was set back can it be lower. Then the
    /// first whole of a link has a lower number than what was shown before it, and still shows all that there is.
    #[test]
    fn views_come_whole_and_never_go_back(steps in moves()) {
        watches(steps);
    }
}
fn watches(steps: impl IntoIterator<Item = Moves>) -> Watcher {
    let mut watcher = Watcher::new();
    steps.into_iter().for_each(|step| watcher.step(step));
    watcher.comes();
    watcher
}
#[test]
fn an_epoch_goes_down_only_with_another_store_and_a_clock_that_was_set_back() {
    for finds in [Finds::ItsStore, Finds::Nothing, Finds::AnOlderStore] {
        for is_set_back in [false, true] {
            let clock = is_set_back.then_some(Moves::ClockGoesBack);
            let steps = [Moves::Saves, Moves::Restarts(Finds::ItsStore), Moves::ComesBack, Moves::Bell, Moves::Asks].into_iter().chain(clock).chain([
                Moves::Restarts(finds),
                Moves::Bell,
                Moves::ComesBack,
                Moves::Asks,
            ]);
            assert_eq!(watches(steps).went_down, is_set_back && !matches!(finds, Finds::ItsStore), "{finds:?}, {is_set_back}");
        }
    }
}
