//! The same again, everything in every order, and what `check` sees.

use super::*;

/// The same events give the same bytes, in every message, file and row.
#[test]
fn a_run_can_be_repeated() {
    let run = || {
        let mut desk = Desk::new();
        let mut window = desk.window();
        let mut agent = desk.agent(1, Level::Free);
        desk.runs(&mut agent, "look a; set b 1; save /w/a.md x; act c");
        desk.works("Looks");
        desk.works("Save");
        desk.works("Acts");
        desk.runs(&mut window, "open https://a.example; bell x");
        desk.hears(&mut window);
        desk.later(Duration::from_secs(40));
        desk.restart(Ends::Killed);
        desk.comes_back(&mut agent);
        let mut world = desk.there.0.borrow_mut();
        let world = &mut *world;
        assert_eq!(world.files.get("/w/a.md").as_deref(), Some(&b"x"[..]));
        (std::mem::take(&mut world.said), std::mem::take(&mut world.trail), world.store.clone(), world.on_drive.clone(), world.happened.clone())
    };
    assert!(run() == run());
}

/// What `check` holds, it sees when it isn't so. Each time a core that is as it should be, but for one thing.
#[test]
fn what_doesnt_fit_together_is_seen() {
    let id = |client, seq: u64| RequestId { epoch: StoreEpoch(1), client, seq: seq.into() };
    let record = |end| requests::Record { by: Caller::UserHere {}, command: deckhand_protocol::command::CommandName::TabClose, end };
    type Breaks<'a> = (&'a str, &'a dyn Fn(&mut Core));
    let many_ask = |core: &mut Core| {
        let one = core.model.engine.asks.iter().next().unwrap().1.clone();
        for n in 1..=crate::limits::ASKS_PER_CALLER_MAX as u64 {
            let mut one = one.clone();
            one.asked.id.seq = (100 + n).into();
            core.model.engine.asks.insert(AskId::here(100 + n), one);
        }
    };
    let many_away = |core: &mut Core| {
        let one = |n| (1000 + n, Client::from_before(Caller::UserHere {}, StoreEpoch(1), Moment(u64::MAX)));
        core.clients.0.extend((0..=crate::limits::CLIENTS_AWAY_MAX as u64).map(one));
    };
    let many_links = |core: &mut Core| {
        let one = core.model.engine.links.iter().next().unwrap().1.clone();
        (0..crate::limits::LINKS_MAX as u64).for_each(|n| drop(core.model.engine.links.insert(LinkId(1000 + n), Link { client: None, ..one.clone() })));
    };
    let breaks: &[Breaks<'_>] = &[
        ("has no record", &|core| drop(core.model.engine.requests.remove_each(|_, record| record.end == requests::End::Running))),
        ("nothing will end it", &|core| drop(core.model.engine.requests.insert(id(1, 77), record(requests::End::Running)))),
        ("nobody comes for the answer", &|core| drop(core.model.engine.requests.insert(id(88, 1), record(requests::End::Untold)))),
        ("nobody knows", &|core| core.clients.0.clear()),
        ("something is left of it", &|core| core.life.lose("requests")),
        ("isn't in one place", &|core| core.life.lose("waits")),
        ("isn't in one place", &|core| core.life.lose("once")),
        ("isn't in one place", &|core| drop(core.model.engine.asks.remove(&AskId::here(1)))),
        ("waits for a part that isn't there", &|core| core.life.lose("wholes")),
        ("its store and its setup", &|core| drop(core.model.engine.setup.remove_each(|_, _| true))),
        ("too many questions", &many_ask),
        ("too many clients are away", &many_away),
        ("too many links", &many_links),
        ("sees something old", &|core| core.model[Probe].set("question", "ask_9")),
    ];
    for (what, breaks) in breaks {
        let mut desk = Desk::new();
        let (mut window, mut agent) = (desk.window(), desk.agent(1, Level::Free));
        desk.does(|cx| cx.model[Probe].set("lost.x", "npm"));
        desk.runs(&mut window, "do (act a)");
        desk.runs(&mut agent, "of x; set a 1");
        desk.core.check();
        breaks(&mut desk.core);
        desk.core.model.settle();
        let seen = silently(|| desk.core.check()).expect_err(what);
        let seen = seen.downcast_ref::<String>().map(String::as_str).or(seen.downcast_ref::<&str>().copied()).unwrap();
        assert!(seen.contains(what), "{what}: {seen}");
    }
}

/// Two links, three requests, and everything that can come between, in every order.
mod every_order {
    use super::*;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Then {
        LookEnds,
        WindowAnswers,
        ActEnds,
        CancelLook,
        CancelCall,
        CancelAct,
        AllLate,
        TargetGone,
        WindowLeaves,
        /// Or it comes back.
        AgentLeaves,
        /// Or there is room again.
        DiskFull,
        Killed,
    }
    use Then::*;
    const ALL: [Then; 12] = [LookEnds, WindowAnswers, ActEnds, CancelLook, CancelCall, CancelAct, AllLate, TargetGone, WindowLeaves, AgentLeaves, DiskFull, Killed];
    /// What each does, and what is there once it is done.
    const REQUESTS: [(&str, &str); 3] = [("look a; set x 1", "x"), ("copy b; set y 1", "y"), ("act c; set z 1", "z")];

    /// The core, and beside it what the judge knows from the events alone.
    struct Seen {
        desk: Desk,
        window: Someone,
        agent: Someone,
        agent_is_here: bool,
        ids: [RequestId; 3],
        call: Count,
        /// Nothing has ended the wait of each yet.
        waits: [bool; 3],
        /// What did, if that wasn't what it waited for, or if the rest couldn't be done then. Only the first counts.
        why: [Option<ErrorCode>; 3],
        gone: bool,
        killed: bool,
        /// What it waited for came in time, and nothing stood in the way of the rest: it has to be done.
        in_time: [bool; 3],
        /// The one end that each was told of.
        ends: [Option<Final>; 3],
    }
    impl Seen {
        fn new() -> Self {
            let mut desk = Desk::new();
            let (mut window, mut agent) = (desk.window(), desk.agent(1, Level::Free));
            let ids = REQUESTS.map(|(script, _)| desk.runs(&mut agent, script));
            assert_eq!(desk.heard(&mut agent), [Pending, Pending, Pending]);
            let Called(call) = desk.answer(&mut window) else { panic!() };
            let (waits, ends) = ([true; 3], [const { None }; 3]);
            Self { desk, window, agent, agent_is_here: true, ids, call, waits, why: [None; 3], gone: false, killed: false, in_time: [false; 3], ends }
        }
        fn hears(&mut self) {
            if !self.agent_is_here {
                return;
            }
            for message in self.desk.hears(&mut self.agent) {
                match message {
                    // (the answer to a cancel, or to one that came too late)
                    CoreMessage::Result(ResultMessage { id, .. }) => assert!(!self.ids.contains(&id), "it was told already that it waits"),
                    CoreMessage::Finished(crate::engine::Finished { id, answer, .. }) => {
                        let n = self.ids.iter().position(|it| *it == id).expect("one of the three");
                        assert!(self.ends[n].replace(answer).is_none(), "it ended twice");
                    }
                    other => panic!("{other:?}"),
                }
            }
        }
        /// What this request waited for has come.
        fn came(&mut self, n: usize) {
            let is_full = self.desk.there.0.borrow().trouble.is_some();
            let stands_in_the_way = self.gone.then_some(ErrorCode::NotFound).or(is_full.then(|| full().code()));
            // (what acted isn't called undone)
            let stands_in_the_way = stands_in_the_way.map(|why| if n == 2 { ErrorCode::Interrupted } else { why });
            self.in_time[n] |= self.waits[n] && stands_in_the_way.is_none();
            self.ends(n, stands_in_the_way);
        }
        fn ends(&mut self, n: usize, why: Option<ErrorCode>) {
            if std::mem::take(&mut self.waits[n]) {
                self.why[n] = why;
            }
        }
        fn does(&mut self, then: Then) {
            let desk = &mut self.desk;
            let runs = |desk: &Desk, job: &str| desk.there.0.borrow().jobs.values().any(|it| format!("{it:?}").contains(job));
            match then {
                LookEnds if runs(desk, "Looks") => {
                    desk.works("Looks");
                    self.came(0);
                }
                ActEnds if runs(desk, "Acts") => {
                    desk.works("Acts");
                    self.came(2);
                }
                LookEnds | ActEnds => {}
                WindowAnswers => {
                    desk.answers(&self.window, self.call, done());
                    self.came(1);
                }
                CancelLook | CancelCall | CancelAct if !self.agent_is_here => {}
                CancelLook | CancelCall | CancelAct => {
                    let n = then as usize - CancelLook as usize;
                    desk.asks(&mut self.agent, RequestCancel { request: self.ids[n] });
                    // (a worker that acts stops where it is, and can't tell how far that was)
                    self.ends(n, Some(if n < 2 { ErrorCode::Cancelled } else { ErrorCode::Interrupted }));
                }
                AllLate => {
                    desk.later(Duration::from_secs(60));
                    // (what acts can have been done)
                    [ErrorCode::Timeout, ErrorCode::Timeout, ErrorCode::Interrupted].into_iter().enumerate().for_each(|(n, why)| self.ends(n, Some(why)));
                }
                TargetGone => {
                    // (a disk that is full keeps this out of the model, too)
                    desk.does(|cx| cx.model[Probe].set("gone", "1"));
                    self.gone |= row(desk, "gone").is_some();
                }
                WindowLeaves => {
                    desk.leaves(&self.window);
                    self.ends(1, Some(ErrorCode::NoWindow));
                }
                AgentLeaves => {
                    self.agent_is_here = !self.agent_is_here;
                    if self.agent_is_here { desk.comes_back(&mut self.agent) } else { desk.leaves(&self.agent) }
                }
                DiskFull => {
                    let mut world = desk.there.0.borrow_mut();
                    world.trouble = if world.trouble.is_some() { None } else { Some(full()) };
                }
                Killed => {
                    desk.restart(Ends::Killed);
                    desk.comes_back(&mut self.window);
                    desk.comes_back(&mut self.agent);
                    (self.waits, self.agent_is_here, self.killed) = ([false; 3], true, true);
                }
            }
            self.hears();
        }
    }

    fn holds(then: &[Then]) -> [&'static str; 3] {
        let mut seen = Seen::new();
        then.iter().for_each(|it| seen.does(*it));
        // Everything comes to an end by itself, once there is room and the agent is back.
        if !seen.agent_is_here {
            seen.does(AgentLeaves);
        }
        seen.desk.there.0.borrow_mut().trouble = None;
        [AllLate, LookEnds, ActEnds].into_iter().for_each(|it| seen.does(it));
        assert!(seen.desk.core.life.requests().next().is_none(), "something waits for ever");
        let outcomes = seen.ids.map(|id| outcome(&mut seen.desk, &mut seen.agent, id));
        for (n, outcome) in outcomes.iter().enumerate() {
            let there = row(&seen.desk, REQUESTS[n].1).is_some();
            let refused = seen.ends[n].as_ref().map(|end| if let Final::Refused(it) = end { Some(it.refusal.code()) } else { None });
            let said = refused.map(|code| code.map_or("done", ErrorCode::as_str));
            let fits = match (*outcome, said) {
                ("done", Some("done")) => there,
                // it has its answer, and said so: nobody keeps it any longer
                ("unknown", Some("done")) => there && then.iter().any(|it| [AgentLeaves, Killed].contains(it)),
                ("unknown", Some(_)) => !there,
                ("refused" | "not run", Some(said)) => !there && said != "interrupted" && said != "done",
                // Only whoever was killed can owe somebody the end.
                ("done", None) => there && seen.killed,
                ("unknown" | "refused" | "not run", None) => !there && seen.killed,
                _ => false,
            };
            assert!(fits, "request {n} is {outcome}, was told {said:?}, and did something: {there}");
            assert!(!seen.in_time[n] || there, "what request {n} waited for came in time, and it wasn't done: {said:?}");
            assert!(refused.is_none_or(|code| code == seen.why[n]), "request {n} was told {said:?}, and it ended because of {:?}", seen.why[n]);
            assert!(!there || seen.in_time[n], "request {n} did something after it had ended because of {:?}", seen.why[n]);
            // What may have been done is never called undone.
            assert!(n != 2 || *outcome != "not run", "it had begun");
        }
        outcomes
    }

    /// `most`: how many things come between.
    fn each(first: usize, most: usize) {
        fn look(most: usize, then: &mut Vec<Then>, ends: &mut std::collections::BTreeSet<(usize, &'static str)>) {
            let ended = std::panic::catch_unwind(|| holds(then)).unwrap_or_else(|_| panic!("in this order: {then:?}"));
            ends.extend(ended.into_iter().enumerate());
            for next in ALL {
                if then.len() < most {
                    then.push(next);
                    look(most, then, ends);
                    then.pop();
                }
            }
        }
        let mut ends = Default::default();
        ALL.into_iter().skip(first).step_by(4).for_each(|it| look(most, &mut vec![it], &mut ends));
        // It got to every end that there is. (The fourth begins with what keeps the first request from being done.)
        for end in [(0, if first == 3 { "not run" } else { "done" }), (0, "not run"), (1, "done"), (1, "not run"), (2, "done"), (2, "unknown")] {
            assert!(ends.contains(&end), "{end:?} never came: {ends:?}");
        }
    }
    #[test]
    fn a() {
        each(0, 2);
    }
    #[test]
    fn b() {
        each(1, 2);
    }
    #[test]
    fn c() {
        each(2, 2);
    }
    #[test]
    fn d() {
        each(3, 2);
    }
    #[test]
    #[ignore = "the same for long: with two more"]
    fn of_four() {
        std::thread::scope(|threads| (0..4).for_each(|first| drop(threads.spawn(move || each(first, 4)))));
    }
}
