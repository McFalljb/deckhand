//! What a client and the core promise each other: the list at the head of `deckhand_protocol::message`, by its numbers.

use std::collections::{BTreeMap, VecDeque};

use deckhand_protocol::{
    frame::Channel,
    hello::{Again, BrowserHello, Client as Kind, ClientRun, Hello, write_hello},
    id::ClientId,
    message::{FromCore, Ping, Received, read_core},
};
use proptest::prelude::*;

use super::{
    super::stand_in::{self, Out, Shows, StandIn, Then, Who},
    *,
};

// ---- 1. a link is of one run

#[derive(Debug, Clone, Copy)]
enum Does {
    Opens,
    /// With how many answers it says to have. So two tabs of a browser, one made from the other, take each other for nobody.
    Hello(usize, u32),
    Sends(usize),
    Ends(usize),
}
fn steps() -> impl Strategy<Value = Vec<Does>> {
    let which = 0..4_usize;
    let hello = (which.clone(), 0..5_u32).prop_map(|(link, received)| Does::Hello(link, received));
    proptest::collection::vec(prop_oneof![2 => Just(Does::Opens), 3 => hello, 4 => which.clone().prop_map(Does::Sends), 1 => which.prop_map(Does::Ends)], 1..20)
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

proptest! {
    /// Whatever comes late, over whichever link: the one that was opened last has the run, and every command on it is done.
    /// Nothing that another sent before its end is lost, and nothing is done that it sends after.
    #[test]
    fn a_run_has_the_link_that_was_opened_last(steps in steps()) {
        let mut desk = Desk::new();
        let browser = desk.browser();
        let ((peer, kind), epoch, run) = (browser.end(), browser.epoch, 7);
        let mut links: Vec<(LinkId, Is)> = vec![];
        // (what was sent, over which link, and whether that had the run)
        let mut sent = BTreeMap::new();
        for (seq, step) in (1_u64..).zip(steps) {
            match step {
                Does::Opens if links.len() < 4 => links.push((desk.connects(&peer), Is::Silent)),
                Does::Hello(n, received) if links.get(n).is_some_and(|(_, is)| *is == Is::Silent) => {
                    desk.says_hello(links[n].0, &kind, Some(ClientRun { id: ClientId(run), received: received.into() }));
                    let is_late = links[n + 1..].iter().any(|(_, is)| *is == Is::Let);
                    links.iter_mut().filter(|(_, is)| !is_late && *is == Is::Let).for_each(|(_, is)| *is = Is::Ended);
                    links[n].1 = if is_late { Is::Ended } else { Is::Let };
                }
                Does::Sends(n) if links.get(n).is_some_and(|(_, is)| matches!(is, Is::Let | Is::Ended)) => {
                    let id = RequestId { epoch, client: run, seq: seq.into() };
                    let command = a_script(&format!("set {seq} 1"));
                    desk.turn(Event::Said { link: links[n].0, bytes: write(&ClientMessage::Command(Request { id, command })) });
                    let has_run = links[n].1 == Is::Let;
                    prop_assert_eq!(row(&desk, &seq.to_string()).is_some(), has_run, "command {} on link {}", seq, n);
                    sent.insert(id, (links[n].0, has_run));
                }
                Does::Ends(n) if links.get(n).is_some_and(|(_, is)| *is != Is::Closed) => {
                    desk.turn(Event::Closed { link: links[n].0, by_them: false });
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
                        // (on a later link it can come again)
                        prop_assert!(is_done && sent.get(&it.id).is_some_and(|(over, _)| *over <= link), "{:?} on {:?}", it.id, link);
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
            // Said as it should be, by whoever it isn't for.
            if client.welcome.caller.is_user() { "7".into() } else { r#"{"type":"terminal.attach","tab":"tab_1","formats":["vt"]}"#.into() },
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
    /// So many more things arrive.
    Reads(usize),
    SaysWhatItHas,
    /// What hasn't arrived is lost.
    Leaves,
    /// And here too, if it still had a link: the core hasn't seen yet that it is gone.
    ComesBack,
}
fn talks() -> impl Strategy<Value = Vec<Step>> {
    let how = prop_oneof![Just(How::Done), Just(How::Refused), Just(How::Later)];
    let step = prop_oneof![
        5 => how.prop_map(Step::Sends),
        1 => (0..20_usize).prop_map(Step::SendsAgain),
        3 => (0..20_usize).prop_map(Step::Finishes),
        1 => Just(Step::Pings),
        5 => (1..6_usize).prop_map(Step::Reads),
        1 => Just(Step::SaysWhatItHas),
        1 => Just(Step::Leaves),
        2 => Just(Step::ComesBack),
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
}
const RUN: u64 = 7;
fn small(count: Count) -> u32 {
    count.get().try_into().unwrap()
}
impl Talk {
    fn new() -> Self {
        let asks = |id: RequestId, _: &Caller, command: &Command| {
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
        Self { core, link, again: None, links: 0, epoch, on_its_way: VecDeque::new(), due: VecDeque::new(), sent: BTreeMap::new(), pings: 0, has: 0, up_to: 0, stream, counted }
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
        };
        self.on_its_way.extend(self.core.out().into_iter().filter(|out| Some(of(out)) == link));
    }
    fn counts(&mut self) {
        self.counted.as_mut().expect("it knows this run").0 += 1;
    }
    fn waits(&self) -> impl Iterator<Item = &RequestId> {
        self.sent.iter().filter(|(_, it)| !it.is_over).map(|(id, _)| id)
    }
    fn sends(&mut self, id: RequestId, how: How) {
        if self.sent.get(&id).is_none_or(|it| it.is_over) {
            self.due.push_back(Due::Result(id));
            self.counts();
            self.sent.entry(id).or_insert(Sent { how, is_over: how != How::Later, results: (0, 0), finished: (0, 0) }).results.0 += 1;
        }
        let command = serde_json::from_value(serde_json::json!({ "type": "doc.image", "doc": "doc_1", "source": format!("{how:?}") })).unwrap();
        self.says(write(&ClientMessage::Command(Request { id, command })));
    }
    fn leaves(&mut self) {
        if let Some(link) = self.link.take() {
            self.core.close(link, false).unwrap();
            // (it is forgotten at once if there is nothing to come back for)
            self.counted = self.counted.filter(|(counted, had)| had < counted || self.waits().next().is_some());
        }
    }
    fn comes(&mut self) {
        self.links += 1;
        let link = LinkId(self.links);
        (self.link, self.epoch, self.stream) = (Some(link), None, None);
        (self.on_its_way, self.due) = Default::default();
        // (one that the core knows nothing of has nothing, and counts from 1)
        self.again = self.counted.map(|(counted, _)| Again { after: self.has.min(counted).into(), up_to: counted.into() });
        self.counted = Some(self.counted.map_or((0, 0), |(counted, _)| (counted, self.has.min(counted))));
        self.core.open(link, Who::Browser("dev_1".parse().unwrap(), Some(Secret::new("k")))).unwrap();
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
                self.counted.as_mut().unwrap().1 = self.has;
                self.says(write(&ClientMessage::Received(Received { serial: self.has.into() })));
            }
            (Step::Finishes(n), _) => {
                if let Some(id) = nth(n, self.waits().copied().collect()) {
                    self.counts();
                    let it = self.sent.get_mut(&id).unwrap();
                    (it.is_over, it.finished.0) = (true, 1);
                    self.core.finish(id, &stand_in::Does { shows: Shows::default(), then: Self::done(id) }).unwrap();
                    self.hears();
                }
            }
            (Step::Reads(n), _) if self.link.is_some() => (0..n).for_each(|_| self.reads()),
            (Step::Leaves, _) => self.leaves(),
            (Step::ComesBack, _) => self.comes(),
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
                    (Said::Final(Finally { answer }), How::Done) if sent.results.1 == 1 => self.is_done(is_new, it.id, &answer),
                    (Said::Final(Finally { answer: Final::Refused(_) }), _) => assert!(sent.is_over && (sent.how == How::Refused || sent.results.1 > 1)),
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
proptest! {
    /// Whatever is lost, whenever it comes back, and whether or not the core has seen that its link was gone.
    #[test]
    fn a_client_has_every_answer_once_and_in_its_turn(steps in talks()) {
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
        for (id, sent) in talk.sent {
            assert_eq!((sent.results.0, sent.finished.0), (sent.results.1, sent.finished.1), "{id}");
        }
    }
}

/// Also before what a domain says to whoever comes, in that very turn.
#[test]
fn the_welcome_and_what_comes_again_are_the_first() {
    let mut desk = Desk::new();
    desk.does(|cx| cx.model.probe.set("greets", "1"));
    let mut browser = desk.browser();
    desk.runs(&mut browser, "set a 1");
    desk.leaves(&browser);
    desk.comes_back(&mut browser);
    let said = desk.reads(browser.link);
    assert!(matches!(said[..], [CoreMessage::Result(_), CoreMessage::Toast(_)]), "{said:?}");
}
