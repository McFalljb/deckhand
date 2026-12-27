//! Losses, restarts, late answers and a window that doesn't look, in random orders, against the real engine. **Each request ends
//! once, or is told as unknown, none is done twice, and once the link is live the copy is the core's.** The window goes by the steps of
//! `deckhand-shown` alone meanwhile (`rig::Screen`), and has what the core shows after each. The judge goes by the
//! engine's own list of what was done.

use std::{
    cell::RefCell,
    collections::BTreeMap,
    io::{BufRead, BufReader, Write},
    process::{Child, ChildStdin, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use deckhand_protocol::{error::ErrorCode, id::RequestId};
use deckhand_session::{End, LinkIs, WhyNot};
use proptest::{
    prelude::*,
    test_runner::{Config, TestRunner},
};
use serde_json::{Value, json};

use crate::rig::{Comes, Place, SOON, Window, close, program};

/// What the core does with a command.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Does {
    AtOnce,
    Refuses,
    /// `did`: something of it is done before the rest.
    Later {
        did: bool,
    },
}
#[derive(Debug, Clone, Copy)]
enum Step {
    Asks(Does),
    /// The command that has waited longest is done.
    Finishes,
    /// The link is lost after so many more bytes, this way or that.
    CutOnTheWay(usize),
    CutOnTheWayBack(usize),
    Cut,
    CoreEndsIt,
    Restart {
        keeps_store: bool,
    },
    /// The window takes no news from now on, or does again.
    Looks(bool),
    /// So many ms go by.
    Waits(u64),
}
fn step() -> impl Strategy<Value = Step> {
    prop_oneof![
        8 => prop_oneof![3 => Just(Does::AtOnce), 1 => Just(Does::Refuses), 3 => any::<bool>().prop_map(|did| Does::Later { did })].prop_map(Step::Asks),
        3 => Just(Step::Finishes),
        2 => (0..700usize).prop_map(Step::CutOnTheWay),
        3 => prop_oneof![0..600usize, 0..60_000usize].prop_map(Step::CutOnTheWayBack),
        1 => Just(Step::Cut),
        1 => Just(Step::CoreEndsIt),
        2 => any::<bool>().prop_map(|keeps_store| Step::Restart { keeps_store }),
        2 => any::<bool>().prop_map(Step::Looks),
        6 => (0..12u64).prop_map(Step::Waits),
    ]
}

#[derive(Debug, Default, Clone, Copy)]
struct Done {
    /// How often it ran, and how often something of it was done.
    ran: u32,
    did: u32,
}
struct Asked {
    id: RequestId,
    does: Does,
    done: Done,
}
struct Stage {
    window: Window,
    bridge: Child,
    to: ChildStdin,
    /// By its tab, from 1 on.
    asked: Vec<Asked>,
    /// Those that go on later: their request, and which one it is.
    later: Vec<(Value, usize)>,
    /// Lines that the bridge hasn't dealt with yet, each with which one it finishes.
    owes: std::collections::VecDeque<Option<usize>>,
    was_wrong: bool,
    links: u64,
    looks: bool,
    restarts: u32,
    /// Each thing that is done shows, so the copy is told of it.
    rows: u32,
    place: Place,
}
impl Drop for Stage {
    fn drop(&mut self) {
        let _ = self.bridge.kill();
        let _ = self.bridge.wait();
    }
}
impl Stage {
    fn new(large_view: u32) -> Self {
        let place = Place::new();
        let bridge = Command::new(program("examples/deckhand-bridge", "deckhand-client --examples"))
            .arg(program("deckhand-sim", "deckhand-sim"))
            .arg(place.run().join("core.sock"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn();
        let mut bridge = bridge.expect("it is built");
        let (mut to, mut lines) = (bridge.stdin.take().unwrap(), BufReader::new(bridge.stdout.take().unwrap()).lines());
        // (it knows who comes before the window dials: else that link is nobody's)
        for line in [json!({ "do": "begin", "large_view": large_view }), json!({ "do": "comes", "peer": { "kind": "window" } })] {
            writeln!(to, "{line}").unwrap();
            assert_eq!(lines.next().unwrap().unwrap(), r#"{"is":"done"}"#);
        }
        let (sender, comes) = std::sync::mpsc::channel();
        let says = sender.clone();
        // (it ends with the bridge)
        thread::spawn(move || lines.map_while(Result::ok).try_for_each(|line| says.send(Comes::Line(serde_json::from_str(&line).unwrap()))));
        let window = Window::with(place.door(), sender, comes);
        Self { window, bridge, to, asked: vec![], later: vec![], owes: [].into(), was_wrong: false, links: 0, looks: true, restarts: 0, rows: 0, place }
    }
    fn says(&mut self, line: Value) {
        self.owes.push_back(None);
        writeln!(self.to, "{line}").unwrap();
    }
    /// Another row each time, and at most five, some of them long.
    fn moves(&mut self) -> Value {
        self.rows += 1;
        let row = |n: u32| {
            let path = format!("/home/ada/{n}/{}", "x".repeat((n as usize * 977) % 4000));
            (format!("doc_{n}"), json!({ "doc": format!("doc_{n}"), "path": path, "rev": n, "disk": "same", "line_end": "lf", "readonly": false, "tabs": [], "recovery": "kept" }))
        };
        json!({ "docs": (self.rows.saturating_sub(5)..self.rows).map(|n| row(n + 1)).collect::<serde_json::Map<_, _>>() })
    }
    /// Goes on until something is so. `false`: it wasn't in that time.
    fn until(&mut self, most: Duration, is_so: impl Fn(&Self) -> bool) -> bool {
        let until = Instant::now() + most;
        loop {
            if self.looks {
                self.window.takes();
            }
            if is_so(self) {
                return true;
            }
            match self.window.comes.recv_timeout(until.saturating_duration_since(Instant::now())) {
                Ok(Comes::Line(line)) => self.hears(&line),
                Ok(Comes::Woken) => {}
                Err(_) => return false,
            }
        }
    }
    fn hears(&mut self, line: &Value) {
        match line["is"].as_str().unwrap() {
            "opened" => self.links = line["link"].as_u64().unwrap(),
            "wrong" => self.was_wrong = true,
            "done" => {
                // (one that nobody waits for any more is wrong)
                if let Some(at) = self.owes.pop_front().expect("it was told something")
                    && !self.was_wrong
                {
                    self.asked[at].done.did += 1;
                }
                self.was_wrong = false;
            }
            "runs" => {
                let tab: usize = line["command"]["tab"].as_str().unwrap().strip_prefix("tab_").unwrap().parse().unwrap();
                let at = tab - 1;
                let does = self.asked[at].does;
                self.asked[at].done.ran += 1;
                let (views, then) = match does {
                    Does::AtOnce => (self.moves(), json!({ "how": "done", "reply": {} })),
                    Does::Refuses => (json!({}), json!({ "how": "refused", "refusal": { "code": "busy", "message": "No." } })),
                    Does::Later { did } => (if did { self.moves() } else { json!({}) }, json!({ "how": "later", "did": did })),
                };
                self.asked[at].done.did += u32::from(matches!(does, Does::AtOnce | Does::Later { did: true }));
                if matches!(does, Does::Later { .. }) {
                    self.later.push((line["request"].clone(), at));
                }
                writeln!(self.to, "{}", json!({ "do": "does", "views": views, "then": then })).unwrap();
            }
            _ => {}
        }
    }
    fn finishes(&mut self) {
        if self.later.is_empty() {
            return;
        }
        let (request, at) = self.later.remove(0);
        let views = self.moves();
        // (of one that had begun, that was counted already)
        self.owes.push_back((self.asked[at].does == Does::Later { did: false }).then_some(at));
        writeln!(self.to, "{}", json!({ "do": "finish", "request": request, "does": { "views": views, "then": { "how": "done", "reply": {} } } })).unwrap();
    }
    fn does(&mut self, step: Step) {
        match step {
            Step::Asks(does) => {
                let id = self.window.session.ask(close(self.asked.len() as u64 + 1));
                self.asked.push(Asked { id, does, done: Done::default() });
            }
            Step::Finishes => self.finishes(),
            Step::CutOnTheWay(bytes) => self.says(json!({ "do": "cuts", "from_client": bytes })),
            Step::CutOnTheWayBack(bytes) => self.says(json!({ "do": "cuts", "to_client": bytes })),
            Step::Cut => self.says(json!({ "do": "cuts" })),
            Step::CoreEndsIt => self.says(json!({ "do": "end_link", "link": self.links, "why": { "code": "queue_full", "message": "x" } })),
            Step::Restart { keeps_store } => {
                self.restarts += 1;
                self.says(json!({ "do": "restart", "keeps_store": keeps_store }));
            }
            Step::Looks(looks) => self.looks = looks,
            Step::Waits(ms) => drop(self.until(Duration::from_millis(ms), |_| false)),
        }
    }
    /// Nothing is lost any more, and all that waits is done.
    fn settles(&mut self) -> bool {
        self.looks = true;
        self.says(json!({ "do": "cuts", "to_client": u32::MAX }));
        let is_over = |it: &Self| it.asked.iter().all(|asked| it.window.end_of(asked.id).is_some());
        let until = Instant::now() + SOON;
        while Instant::now() < until {
            // (one that never ran begins only now)
            self.finishes();
            if self.until(Duration::from_millis(5), |it| it.later.is_empty() && it.owes.is_empty() && *it.window.session.link() == LinkIs::Live && is_over(it)) {
                return true;
            }
        }
        false
    }
}

/// What it says of a request, if that is true.
fn judge(asked: &Asked, end: &End, restarts: u32) -> Result<&'static str, String> {
    let Done { ran, did } = asked.done;
    let (what, is_true) = match end {
        End::Done { .. } => ("done", did == 1),
        End::AlreadyDone => ("done, without its answer", did == 1),
        End::Refused(refusal) => ("refused", asked.does == Does::Refuses && refusal.code() == ErrorCode::Busy),
        End::NotRun(WhyNot::Offline) => ("not run", ran == 0),
        End::NotRun(why) => return Err(format!("{why:?}")),
        // (only a core that was started anew doesn't know)
        End::Unknown(_) => ("unknown", restarts > 0),
    };
    if is_true && did <= 1 { Ok(what) } else { Err(format!("{what}, and it ran {ran} times and did {did}")) }
}
fn plays(steps: &[Step], large_view: u32) -> Result<Vec<&'static str>, String> {
    let mut stage = Stage::new(large_view);
    stage.until(SOON, |it| *it.window.session.link() == LinkIs::Live);
    steps.iter().for_each(|step| stage.does(*step));
    // (a window can think that it is live, and its link is gone already: only what is done says that it isn't)
    let is_done = |it: &Stage| matches!(it.asked.last().map(|last| it.window.end_of(last.id)), Some(Some(End::Done { .. })));
    let mut is_settled = stage.settles();
    for _ in 0..20 {
        stage.does(Step::Asks(Does::AtOnce));
        is_settled &= stage.settles();
        if !is_settled || is_done(&stage) {
            break;
        }
    }
    if !is_settled || !is_done(&stage) {
        return Err(format!("it doesn't come to rest: {:?}, {} wait", stage.window.session.link(), stage.asked.iter().filter(|it| stage.window.end_of(it.id).is_none()).count()));
    }
    let mut seen = stage
        .asked
        .iter()
        .enumerate()
        .map(|(at, it)| judge(it, stage.window.end_of(it.id).unwrap(), stage.restarts).map_err(|why| format!("command {}: {why}", at + 1)))
        .collect::<Result<Vec<_>, _>>()?;
    let screen = &stage.window.screen;
    for (was, what) in [(stage.links > 1, "a lost link"), (screen.cores > 1, "another core"), (screen.at_once > 1, "many views in one step")] {
        if was {
            seen.push(what);
        }
    }
    // Another window is told everything whole.
    let copy = stage.window.session.views().cloned();
    let mut other = Window::new(stage.place.door());
    let until = Instant::now() + SOON;
    while *other.session.link() != LinkIs::Live && Instant::now() < until {
        other.takes();
        stage.until(Duration::from_millis(2), |_| false);
    }
    let theirs = other.session.views().cloned();
    // (each has a row of its own in this one)
    let same = |views: Option<deckhand_protocol::view::Views>| views.map(|it| deckhand_protocol::view::Views { client: None, ..it });
    if copy.is_none() || same(copy.clone()) != same(theirs.clone()) {
        return Err(format!("the copy is another one:\n{copy:?}\n{theirs:?}\n{:?}", other.session.link()));
    }
    Ok(seen)
}

#[test]
fn each_ends_once_nothing_is_done_twice_and_the_copy_is_the_cores() {
    each_ends_once(25, &["done", "a lost link", "another core"]);
}
#[test]
#[ignore = "the same for long: eight times as many histories"]
fn each_ends_once_in_many_more_histories_too() {
    each_ends_once(200, &["done", "refused", "not run", "unknown", "a lost link"]);
}
fn each_ends_once(cases: u32, comes: &[&str]) {
    let seen = RefCell::new(BTreeMap::<&str, u32>::new());
    let mut runner = TestRunner::new(Config { cases, max_shrink_iters: 200, failure_persistence: None, ..Config::default() });
    // (with few bytes in one message, the views come in pieces, too)
    let histories = (prop::collection::vec(step(), 1..40), prop_oneof![Just(3000_u32), Just(16 << 20)]);
    let played = runner.run(&histories, |(steps, large_view)| {
        plays(&steps, large_view).map_err(TestCaseError::fail)?.into_iter().for_each(|it| *seen.borrow_mut().entry(it).or_default() += 1);
        Ok(())
    });
    played.unwrap_or_else(|why| panic!("{why}"));
    let seen = seen.into_inner();
    println!("{seen:?}");
    for what in comes {
        assert!(seen.contains_key(what), "{what} never came: {seen:?}");
    }
}

/// The window looks away while the views move, and then sees it all at once.
#[test]
fn many_views_are_one_step() {
    let mut stage = Stage::new(16 << 20);
    assert!(stage.until(SOON, |it| *it.window.session.link() == LinkIs::Live));
    assert!(stage.settles());
    stage.window.screen.at_once = 0;
    // (how much is there at one look is the machine's to say: again, until it was more than one)
    let until = Instant::now() + Duration::from_secs(3);
    while stage.window.screen.at_once < 2 {
        let left = until.checked_duration_since(Instant::now()).expect("they never came together");
        stage.does(Step::Looks(false));
        (0..5).for_each(|_| stage.does(Step::Asks(Does::AtOnce)));
        assert!(stage.until(left, |it| it.asked.iter().all(|asked| asked.done.did == 1)));
        assert!(stage.settles());
    }
}

/// What never reached the core is sent once more by itself, and what did isn't.
#[test]
fn only_what_never_ran_goes_out_again() {
    for (cut, does, ran) in [(Step::CutOnTheWay(40), Does::AtOnce, 1), (Step::CutOnTheWayBack(30), Does::AtOnce, 1), (Step::Restart { keeps_store: true }, Does::Later { did: false }, 2)] {
        let mut stage = Stage::new(16 << 20);
        assert!(stage.until(SOON, |it| *it.window.session.link() == LinkIs::Live));
        if !matches!(cut, Step::Restart { .. }) {
            stage.does(cut);
            assert!(stage.until(SOON, |it| it.owes.is_empty()));
        }
        stage.does(Step::Asks(does));
        if !matches!(cut, Step::Restart { .. }) {
            assert!(stage.until(SOON, |it| it.links == 2));
        } else {
            assert!(stage.until(SOON, |it| it.later.len() == 1));
            stage.does(cut);
            stage.later.clear();
            assert!(stage.until(SOON, |it| it.later.len() == 1), "it runs anew");
        }
        assert!(stage.settles());
        assert!(matches!(stage.window.end_of(stage.asked[0].id), Some(End::Done { .. })), "{cut:?}");
        assert_eq!((stage.asked[0].done.ran, stage.asked[0].done.did, stage.links), (ran, 1, 2), "{cut:?}");
    }
}
