//! A core that serves gives its place to a version that is chosen meanwhile (`src/handover/way.rs`): the real core of two versions,
//! with the real session holder, what runs in that, and somebody who is connected.

use std::{
    collections::BTreeSet,
    fs,
    io::{BufRead, BufReader, Read, Write},
    os::unix::{fs::PermissionsExt, net::UnixStream, process::CommandExt},
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use deckhand_core::engine::tokens::{self, Gets, Good, Token};
use deckhand_holder_wire::message::Leave;
use deckhand_os::{
    lock,
    places::{self, CHANCES},
    process,
};
use deckhand_protocol::{
    caller::Caller,
    command::{
        Command as Asked, CommandArgs,
        agents::Wait,
        desk::{FolderProject, NewProject, NoticePost, ProjectAdd, RequestOutcome, RequestOutcomeReply},
        files::{DocAtPath, DocChange, DocClose, DocEdit, DocOpen, DocTarget},
    },
    error::Refusal,
    hello::{Client as Kind, ClientRun, Hello, ProgramHello, write_hello},
    id::{ClientId, RequestId, StoreEpoch},
    message::{ClientMessage, CoreMessage, FromCore, Ping, Request, Said, read_core, write},
    number::Count,
    text::{FileArg, Line, Secret},
    version::PROTOCOL,
    which::OrAll,
};
use deckhand_serve::handover::NOT_YET;
use rustix::process::Pid;
use serde_json::{Value, json};

use crate::{
    core::{Played, all_is_well, end, installed, nothing_runs},
    installs::damage,
    rig::{Rig, SOON},
    trials::{FILES, LONG_TRIAL, PATIENT, SHORT, each, is_as_launched, serves, some, starts, tried, waits_for, watches},
};

pub const TESTS: &[(&str, fn())] = &[
    ("a_core_that_serves_becomes_the_version_that_was_chosen", || each_that_serves(["all is kept", NOTHING_IS_KEPT], becomes_it)),
    ("one_that_fails_after_it_took_over_leaves_the_one_before", || each_that_serves(["ends, and nothing is kept", "serves, and hangs"], leaves_the_one_before)),
    ("a_holder_that_stands_still_ends_nothing", a_holder_that_stands_still_ends_nothing),
    ("one_that_cant_take_over_leaves_the_core_alone", one_that_cant_take_over_leaves_the_core_alone),
    ("nobody_takes_over_while_text_isnt_saved", nobody_takes_over_while_text_isnt_saved),
    ("what_a_worker_does_is_waited_for_and_the_rest_isnt", what_a_worker_does_is_waited_for_and_the_rest_isnt),
    ("whoever_launches_and_whatever_is_chosen_meanwhile_the_last_choice_counts", whoever_launches_and_whatever_is_chosen_meanwhile_the_last_choice_counts),
    ("an_answer_belongs_to_its_question", an_answer_belongs_to_its_question),
    ("a_launch_doesnt_undo_a_stop", a_launch_doesnt_undo_a_stop),
];

/// It prints a number after the other, a few at a time, for longer than any test. (Each `sleep` is a program that the machine has to start.)
const NUMBERS: &str = r#"echo "$0" >> "$1/ran"; n=0; while [ $n -lt 66000 ]; do for i in 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20; do n=$((n+1)); echo $n; done; sleep 0.1; done"#;
/// The one who is connected.
const TOKEN: &str = "a token of a test";

// ---- somebody who is connected

struct Client {
    link: BufReader<UnixStream>,
    epoch: StoreEpoch,
    seq: u64,
}
impl Client {
    const RUN: u64 = 5;

    /// The same one each time.
    fn new(rig: &Rig, seq: u64) -> Self {
        let link = UnixStream::connect(places::run_v2(&rig.run).join(places::CORE_SOCKET)).unwrap();
        link.set_read_timeout(Some(SOON)).unwrap();
        let mut its = Self { link: BufReader::new(link), epoch: StoreEpoch(0), seq };
        let run = Some(ClientRun { id: ClientId(Self::RUN), received: Count::default() });
        its.says(&write_hello(&Hello { protocol: PROTOCOL, client: Kind::Program(ProgramHello { token: Secret::new(TOKEN) }), version: None, run }));
        let Some(CoreMessage::Welcome(welcome)) = its.hears() else { panic!("its token is still good") };
        its.epoch = welcome.store_epoch;
        its
    }
    fn says(&mut self, message: &[u8]) {
        self.link.get_mut().write_all(&[message, b"\n"].concat()).unwrap();
    }
    /// `None`: the link has ended.
    fn hears(&mut self) -> Option<CoreMessage> {
        loop {
            let mut line = vec![];
            if self.link.read_until(b'\n', &mut line).unwrap() == 0 {
                return None;
            }
            if let Ok(FromCore::Message(message)) = read_core(line.trim_ascii_end()) {
                return Some(message);
            }
        }
    }
    fn is_there(&mut self) {
        self.says(&write(&ClientMessage::Ping(Ping { n: 1.into() })));
        while !matches!(self.hears().expect("it is connected"), CoreMessage::Pong(_)) {}
    }
    fn begins(&mut self, command: impl Into<Asked>) -> RequestId {
        self.seq += 1;
        let id = RequestId { epoch: self.epoch, client: Self::RUN, seq: self.seq.into() };
        self.says(&write(&ClientMessage::Command(Request { id, command: command.into() })));
        id
    }
    fn asks<C: CommandArgs + Into<Asked>>(&mut self, command: C) -> Result<C::Reply, Refusal> {
        let its = self.begins(command);
        loop {
            match self.hears().expect("it is connected") {
                CoreMessage::Result(it) if it.id == its => match it.result {
                    Said::Final(it) => return it.answer.read::<C>(),
                    Said::Pending(_) => {}
                    other => panic!("no answer: {other:?}"),
                },
                CoreMessage::Finished(it) if it.id == its => return it.answer.read::<C>(),
                _ => {}
            }
        }
    }
    fn became_of(&mut self, request: RequestId) -> RequestOutcomeReply {
        self.asks(RequestOutcome { request }).unwrap()
    }
}

// ---- a core that serves

type Row = (&'static str, Value, Value);
fn no_rows(_: &Rig) -> Vec<Row> {
    vec![]
}
/// The version `one` serves, and has a program. Then `two` was installed. `keeps`: as the user has set it. `rows`: what else its store
/// has.
fn serving(keeps: bool, orders: Value, rows: &dyn Fn(&Rig) -> Vec<Row>) -> (Rig, String, String) {
    let rig = installed();
    rig.play(json!({ "trial": LONG_TRIAL, "files": FILES }));
    rig.waits(["goodbye", "lets_go"].into_iter().filter_map(|wait| Some((wait.to_owned(), orders.get(wait)?.clone()))).collect::<serde_json::Map<_, _>>().into());
    rig.play(orders);
    rig.launch().unwrap();
    end(&rig);
    let one = rig.links()[0].clone().unwrap();
    let mut core = Played::new(&rig);
    core.begins(1, NUMBERS);
    let me = rustix::process::getpid();
    let programs = vec![deckhand_core::engine::io::ProcessId { pid: me.as_raw_nonzero().get().cast_unsigned(), started: process::born(me).unwrap() }];
    let token = Token { caller: Caller::Script {}, gets: Gets::Nothing, tab: None, session: None, good: Good::While(programs) };
    // (the holder hears of the setting only from the next core)
    let own = [("tokens", json!(tokens::hash(&Secret::new(TOKEN))), json!(token)), ("settings", json!("keep_sessions"), json!({ "name": "keep_sessions", "value": keeps }))];
    core.stores(&own.into_iter().chain(rows(&rig)).map(|(table, key, row)| (table, key, Some(row))).collect::<Vec<_>>());
    core.leaves(Leave::Stay);
    rig.launch().unwrap();
    let two = rig.has(&["one", "two"]).remove(1);
    assert_eq!((rig.links(), rig.trial(), serves(&rig)), ([some(&one), None, None], tried(&two, 0), some(&one)));
    (rig, one, two)
}
fn each_that_serves<const N: usize>(all: [&str; N], test: fn(&str, &Rig, &str, &str)) {
    each(all, |what| serving(!what.ends_with(NOTHING_IS_KEPT), json!({}), &no_rows), test);
}
const NOTHING_IS_KEPT: &str = "nothing is kept";

fn token(rig: &Rig) -> String {
    fs::read_to_string(places::run_v2(&rig.run).join(places::WINDOW_TOKEN)).unwrap()
}
/// What the core has said when it was told to look at last.
fn not_yet(rig: &Rig) -> Option<String> {
    fs::read_to_string(places::run_v2(&rig.run).join(NOT_YET)).ok()
}
/// Whoever is asked just now what they are.
fn asked(rig: &Rig) -> Vec<String> {
    rig.processes().into_iter().map(|(_, arguments)| arguments).filter(|arguments| arguments.ends_with(" check")).collect()
}
fn pid(of: Pid) -> i32 {
    of.as_raw_nonzero().get()
}

// ---- the tests themselves

/// It is the same process, beside the same holder with the same programs, and nobody else could have become the core meanwhile. Whoever
/// was connected comes back with the same token, and hears of each request what became of it.
fn becomes_it(what: &str, rig: &Rig, one: &str, two: &str) {
    let (core, holder, window) = (rig.core(), rig.holder(), token(rig));
    let mut client = Client::new(rig, 0);
    let post = NoticePost { title: Line::new("Hello").unwrap(), summary: None, kind: None, session: None };
    let done = client.begins(post);
    client.is_there();
    let waits = client.begins(serde_json::from_value::<Wait>(json!({ "any": [{ "kind": "time", "ms": 600_000 }], "timeout_ms": 600_000 })).unwrap());
    while !matches!(client.hears().unwrap(), CoreMessage::Result(it) if it.id == waits && matches!(it.result, Said::Pending(_))) {}
    let said = watches(rig, || {
        std::thread::scope(|scope| {
            let launch = scope.spawn(|| rig.launch().unwrap());
            while !launch.is_finished() {
                assert!(lock::take(&places::data_v2(&rig.data), Instant::now()).unwrap().is_none(), "somebody else could have become the core");
            }
            launch.join().unwrap()
        })
    });
    assert!(said.contains(&format!("the core gave its place to version {two} (process {core})")) && said.contains("is on trial: it becomes the current one"), "{said}");
    assert_eq!((rig.core(), rig.holder(), serves(rig).as_deref()), (core, holder, Some(two)));
    assert_eq!((rig.links(), rig.trial()), ([some(one), None, None], tried(two, 1)));
    assert_ne!(token(rig), window, "it lets in another window than the one before");
    while let Some(said) = client.hears() {
        assert!(!matches!(said, CoreMessage::Refused(_)), "it ends without a word: {said:?}");
    }
    let mut client = Client::new(rig, client.seq);
    assert!(matches!(client.became_of(done), RequestOutcomeReply::Done(_)));
    assert!(matches!(client.became_of(waits), RequestOutcomeReply::NotRun(_)));
    let all = rig.starts();
    let last = all.last().unwrap();
    assert_eq!((last["goes_on"].clone(), last["pid"].as_i64()), (json!(true), Some(pid(core).into())));
    is_as_launched("becomes it", &all[1], last);

    // What runs is kept also if the new one crashes before anybody knows whether it works, whatever the user has set
    // (its last look is awaited below, so the file has to be gone before that: it can't be written down that it works until then)
    rig.play(json!({ "cores": { two: "serves when told" }, "trial": PATIENT }));
    rig.kill(core);
    rig.wait_until("the holder starts one", || rig.trial() == tried(two, 2));
    let install = lock::take(rig.cores().folder(), Instant::now() + SOON).unwrap().unwrap();
    fs::write(rig.data.join("go-on"), "").unwrap();
    waits_for(rig, two);
    all_is_well(rig, &[1]);
    fs::remove_file(places::run_v2(&rig.run).join(NOT_YET)).unwrap();
    drop(install);
    rig.wait_until("it is known that it works", || rig.trial().is_none());
    assert_eq!((serves(rig).as_deref(), rig.links()), (Some(two), [some(two), some(one), None]));
    if what != NOTHING_IS_KEPT {
        end(rig);
        let mut core = Played::new(rig);
        let numbers = core.printed(1);
        assert!(numbers.len() > 100, "{}", numbers.len());
        assert!(numbers.iter().zip(1..).all(|(number, n)| *number == n), "none is missing, and none is there twice");
        core.leaves(Leave::Stay);
    } else {
        // (and from then on it counts again: the core looks once more when that is written down, and then the holder hears it)
        rig.wait_until("it has looked", || not_yet(rig).as_deref() == Some("\n"));
        Client::new(rig, 0).is_there();
        // (on a Mac what a core said counts only if it was read before its death. Then the next one says it again)
        while !rig.log("holder.log").contains("nothing is to be kept") {
            let gone = || rig.log("holder.log").matches("the core is gone").count();
            let before = gone();
            waits_for(rig, two);
            rig.kill(rig.core());
            rig.wait_until("the holder has seen that", || gone() > before);
        }
        rig.wait_until("nothing is kept", || nothing_runs(rig));
    }
}
/// It was counted, and nothing led back: so that is a death like any other. The holder alone starts the next one, for the launch that has
/// asked for it starts nobody any more.
fn leaves_the_one_before(how: &str, rig: &Rig, one: &str, two: &str) {
    let does = how.trim_end_matches(NOTHING_IS_KEPT).trim_end_matches(", and ");
    rig.play(json!({ "cores": { two: does }, "trial": SHORT }));
    let holder = rig.holder();
    let said = watches(rig, || {
        let said = rig.launch().unwrap();
        rig.wait_until("it has no chance left", || rig.trial() == tried(two, CHANCES));
        waits_for(rig, one);
        all_is_well(rig, &[1]);
        said
    });
    assert_eq!((rig.links(), rig.trial(), rig.holder()), ([some(one), None, None], tried(two, CHANCES), holder), "{how}");
    let order = starts(rig);
    assert_eq!(order.iter().map(|(version, _)| &**version).collect::<Vec<_>>(), [one, one, two, one, two, one], "{how}: {said}");
    assert!(order[1].1 == order[2].1 && order[3].1 == order[4].1, "{how}: {order:?}");
    // (the one that hangs has served before that, for a moment that a launch can miss)
    assert!(said.contains(&format!("version {two} didn't work here, so {one} serves")) || how == "serves, and hangs" && said.contains(&format!("version {two} is on trial")), "{how}: {said}");
}

/// The user wants nothing kept, and the holder stands still. Before it has said that it keeps all the same, the core serves on. After that
/// the next one comes, whatever the holder has heard by then. (On a Mac it passes over what it reads only now, since whoever wrote that is
/// another program: so it takes that for a crash, and has a core started, which finds the lock taken.)
fn a_holder_that_stands_still_ends_nothing() {
    let (rig, one, two) = serving(false, json!({ "goodbye": 1000 }), &no_rows);
    let (core, holder) = (rig.core(), rig.holder());
    let named = || rig.log("holder.log").matches("without a word, this is started").count();
    rig.wait_until("the holder watches over it", || named() >= 2);
    for starts in (2..20).step_by(2) {
        let heard = named();
        process::signal(holder, libc::SIGSTOP).unwrap();
        let said = rig.launch().unwrap();
        assert!(said.contains(&format!("version {two} hasn't taken over yet: the session holder doesn't answer yet")), "{said}");
        assert_eq!((rig.core(), rig.trial(), rig.starts().len()), (core, tried(&two, 0), starts));
        process::signal(holder, libc::SIGCONT).unwrap();
        while rig.trial() == tried(&two, 0) {}
        process::signal(holder, libc::SIGSTOP).unwrap();
        // (whether it has still to read which program comes)
        let is_in_time = named() == heard;
        rig.wait_for_starts(starts + 1);
        process::signal(core, libc::SIGSTOP).unwrap();
        process::signal(holder, libc::SIGCONT).unwrap();
        let sees = || ["started the core again", "a core attached"].iter().any(|what| rig.log("holder.log").rsplit("this is started").next().unwrap().contains(what));
        rig.wait_until("the holder has seen it", || cfg!(target_os = "linux") || !is_in_time || sees());
        process::signal(core, libc::SIGCONT).unwrap();
        waits_for(&rig, &two);
        all_is_well(&rig, &[1]);
        assert_eq!((rig.core(), rig.holder(), rig.trial()), (core, holder, tried(&two, 1)));
        if is_in_time {
            return assert_eq!(crate::core::ran(&rig), [1]);
        }
        rig.use_previous_from(&["--from", &two]).unwrap();
        rig.launch().unwrap();
        assert_eq!((serves(&rig), rig.use_previous().unwrap()), (some(&one), two.clone()));
    }
    panic!("it always hears in time which program comes");
}

/// Nobody who is connected notices. What it costs is what it costs at a start.
fn one_that_cant_take_over_leaves_the_core_alone() {
    let all =
        [(json!("no such library"), [1, 2], "`check` fails (1): no such library"), (json!({ "holder_wire": { "oldest": 900, "newest": 900 } }), [2, 2], "it can't speak with the session holder")];
    each(
        all,
        |_| serving(true, json!({}), &no_rows),
        |(check, tries, sentence), rig, _, two| {
            rig.play(json!({ "checks": { two: check } }));
            let (core, mut client) = (rig.core(), Client::new(rig, 0));
            for (n, tried_by_then) in tries.into_iter().enumerate() {
                let said = rig.launch().unwrap();
                assert_eq!((rig.core(), rig.trial()), (core, tried(two, tried_by_then)), "{sentence}: {said}");
                // (once it has no chance any more it isn't asked)
                let runs = format!("the core runs already (process {core})");
                let is_told = said.starts_with(&format!("{runs}. version {two} can't take over: ")) && said.contains(sentence);
                assert!(if n == 0 || tries[0] < CHANCES { is_told } else { said.trim_end() == runs }, "{sentence}: {said}");
            }
            client.is_there();
            assert_eq!(rig.starts().len(), 2, "{sentence}");
        },
    );
}
/// For however long. Then the version comes, without anybody asking for it; but not if the user has turned away from it meanwhile.
fn nobody_takes_over_while_text_isnt_saved() {
    let (rig, one, two) = serving(true, json!({}), &no_rows);
    let mut client = Client::new(&rig, 0);
    let folder = rig.home.join("site");
    fs::create_dir(&folder).unwrap();
    let file = folder.join("a.md");
    fs::write(&file, "text").unwrap();
    let path = |path: &Path| FileArg::new(path.to_str().unwrap()).unwrap();
    client.asks(ProjectAdd { what: NewProject::Folder(FolderProject { folder: path(&folder), machine: None }) }).unwrap();
    let opened = client.asks(DocOpen { target: DocTarget::Path(DocAtPath { path: path(&file) }), attach: Some(true), interactive: None }).unwrap();
    let changes = vec![DocChange { at: 0.into(), delete: 0.into(), insert: "new ".into() }];
    let edited = client.asks(DocEdit { doc: opened.doc, base_rev: opened.rev, changes, group: None }).unwrap();

    let core = rig.core();
    let runs = format!("the core runs already (process {core})");
    let waits = || {
        let said = watches(&rig, || rig.launch().unwrap());
        assert!(said.contains(&format!("{runs}. version {two} hasn't taken over yet: some text isn't saved yet")), "{said}");
        assert_eq!((rig.core(), rig.trial()), (core, tried(&two, 0)));
    };
    waits();
    assert_eq!(rig.use_previous_from(&["--from", &two]).unwrap(), one);
    assert_eq!((rig.launch().unwrap().trim_end(), not_yet(&rig).as_deref()), (&*runs, Some("\n")), "nothing waits any more");
    assert_eq!(rig.use_previous().unwrap(), two);
    waits();
    client.is_there();
    client.asks(DocClose { doc: opened.doc, which: OrAll::ALL, losing: Some(edited.rev) }).unwrap();
    waits_for(&rig, &two);
    assert_eq!((rig.core(), rig.trial(), fs::read_to_string(file).unwrap()), (core, tried(&two, 1), "text".into()));
    all_is_well(&rig, &[1]);
}

/// What a worker is in the middle of could be half of a file, so that is waited for in any case. What is still to begin is waited for only
/// so long, and then it is for the next core. (Here workers end programs that no holder has any more, eight at a time, and those take
/// 400 ms to end. The first of them wait until somebody has seen that.)
fn what_a_worker_does_is_waited_for_and_the_rest_isnt() {
    const SLOW: &str = r#"trap 'echo "$0" >> "$1/told"; while [ ! -e "$1/may-end" ]; do sleep 0.05; done; sleep 0.4; exit' TERM; for n in $(seq 660); do sleep 1; done"#;
    const ALL: u32 = 40;
    let (rig, _, two) = serving(true, json!({ "works_most": 800, "lets_go": 20 }), &|rig| {
        let boot = deckhand_os::machine::this_start().unwrap();
        let row = |n| {
            let mut program = Command::new("/bin/sh")
                .args(["-c", SLOW, &format!("slow {n}")])
                .arg(rig.root.path())
                .process_group(0)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap();
            let pid = Pid::from_child(&program);
            std::thread::spawn(move || program.wait());
            ("to_end", json!(100 + n), json!({ "pid": pid.as_raw_nonzero().get(), "started": process::born(pid).unwrap(), "boot": boot }))
        };
        (0..ALL).map(row).collect()
    });
    let told = || fs::read_to_string(rig.root.path().join("told")).unwrap_or_default().lines().map(|line| format!(" {line} ")).collect::<BTreeSet<_>>();
    rig.wait_until("the first are told to end", || !told().is_empty());
    let core = rig.core();
    let said = watches(&rig, || rig.launch().unwrap());
    assert!(said.contains(&format!(". version {two} hasn't taken over yet: this one is still at work")), "{said}");
    assert_eq!((rig.core(), rig.trial()), (core, tried(&two, 0)));
    // (the next core leaves the rest alone for as long as the released one, so nobody takes its work for this one's)
    rig.waits(json!({ "lets_go": 10_000 }));
    fs::write(rig.root.path().join("may-end"), "").unwrap();
    let still_there = || rig.processes().into_iter().filter(|(_, arguments)| told().iter().any(|its| arguments.contains(its))).count();
    rig.wait_until("it takes over", || rig.trial() == tried(&two, 1));
    assert_eq!(still_there(), 0, "it is in the middle of something");
    assert!(told().len() < ALL as usize, "it has waited for all of them");
    waits_for(&rig, &two);
    assert_eq!((rig.core(), rig.trial()), (core, tried(&two, 1)));
    all_is_well(&rig, &[1]);
}

/// While the core asks one version what it is, another one is chosen. That is asked once the first one has answered, and never beside it:
/// what still runs when the core becomes another program would be nobody's. (And its own version is repaired meanwhile. Then its folder has
/// other files, and only the core itself knows which one it is: that is no change.) Several launch at once. Later the user goes back to the one before:
/// that isn't on trial, since it has worked.
fn whoever_launches_and_whatever_is_chosen_meanwhile_the_last_choice_counts() {
    let (rig, one, two) = serving(true, json!({}), &no_rows);
    rig.play(json!({ "checks": { &two: "waits" } }));
    let (core, package) = (rig.core(), rig.package("one"));
    let asks_only_two = |is_repaired: bool| {
        let said = std::thread::scope(|scope| {
            let launch = scope.spawn(|| rig.launch_within(Duration::from_millis(500)).unwrap());
            rig.wait_until("its check runs", || !asked(&rig).is_empty());
            if is_repaired {
                damage(&rig, &one);
                assert_eq!(rig.install(&package), one);
            }
            launch.join().unwrap()
        });
        assert!(said.starts_with(&format!("the core runs already (process {core}). It doesn't say yet")), "{said}");
        let asked = asked(&rig);
        assert!(asked.len() == 1 && asked[0].contains(&two), "{asked:?}");
    };
    asks_only_two(cfg!(target_os = "linux"));
    let three = rig.install(&rig.package("three"));
    asks_only_two(false);
    assert_eq!((rig.core(), rig.trial()), (core, tried(&three, 0)));
    let said = watches(&rig, || {
        std::thread::scope(|scope| {
            let all = [0; 3].map(|_| scope.spawn(|| rig.launch().unwrap()));
            fs::write(rig.data.join("go-on"), "").unwrap();
            all.map(|launch| launch.join().unwrap())
        })
    });
    // (whoever is slow finds the new one)
    let is_told = |said: &String| said.contains(&format!("gave its place to version {three}")) || *said == format!("the core runs already (process {core})\n");
    assert!(said.iter().all(is_told), "{said:?}");
    assert_eq!((rig.core(), serves(&rig), rig.trial(), rig.starts().len()), (core, some(&three), tried(&three, 1), 3));
    all_is_well(&rig, &[1]);

    rig.play(json!({ "trial": PATIENT }));
    end(&rig);
    rig.launch().unwrap();
    rig.wait_until("it is known that it works", || rig.trial().is_none());
    let core = rig.core();
    assert_eq!(rig.use_previous().unwrap(), one);
    let said = rig.launch().unwrap();
    assert!(said.contains(&format!("gave its place to version {one} (process {core})")) && !said.contains("on trial"), "{said}");
    assert_eq!((rig.core(), serves(&rig), rig.links()), (core, some(&one), [some(&one), some(&three), some(&three)]));
    all_is_well(&rig, &[1]);
}

/// Whoever asks puts a new file there, and an answer goes into the one that was there when the core looked. If that can't be done, no older
/// answer is taken for one, and it is said.
fn an_answer_belongs_to_its_question() {
    let (rig, one, two) = serving(true, json!({}), &no_rows);
    rig.play(json!({ "checks": { &two: "waits" } }));
    let place = places::run_v2(&rig.run);
    fs::write(place.join(NOT_YET), "\n").unwrap();
    fs::set_permissions(&place, PermissionsExt::from_mode(0o500)).unwrap();
    let said = rig.launch_within(Duration::from_millis(300));
    fs::set_permissions(&place, PermissionsExt::from_mode(0o700)).unwrap();
    assert!(said.as_ref().is_ok_and(|said| said.contains("It doesn't say yet") && said.contains(NOT_YET)), "{said:?}");

    rig.launch_within(Duration::from_millis(300)).unwrap();
    assert_eq!(not_yet(&rig).as_deref(), Some(""), "nobody knows yet");
    let (mut first, mut said) = (fs::File::open(place.join(NOT_YET)).unwrap(), String::new());
    fs::write(place.join("another"), "").unwrap();
    fs::rename(place.join("another"), place.join(NOT_YET)).unwrap();
    assert_eq!(rig.use_previous_from(&["--from", &two]).unwrap(), one);
    fs::write(rig.data.join("go-on"), "").unwrap();
    rig.wait_until("the first one is answered", || first.read_to_string(&mut said).unwrap() > 0);
    assert_eq!((&*said, not_yet(&rig).as_deref()), ("\n", Some("")));
}

/// The core is told to end: when it was just launched, while it asks the other version what it is, or when that was just counted. Nobody
/// starts another one, and the launch says so.
fn a_launch_doesnt_undo_a_stop() {
    for (when, is_told, starts) in
        [("begins", "ended at once (exit code 0)", 4), ("asks", "has ended, and nobody answers. Launch again", 2), ("counts", "has ended, and nobody answers. Launch again", 3)]
    {
        let (rig, _, two) = serving(true, json!({}), &no_rows);
        if when == "begins" {
            end(&rig);
        }
        // (nobody comes further than to this check, or than to this lock)
        rig.play(json!({ "checks": { if when == "asks" { &two } else { "nobody" }: "waits" } }));
        let starts_here = (when != "asks").then(|| lock::take(&rig.run, Instant::now()).unwrap().unwrap());
        // (a core that ended on its way to another version may have become that one by the end of this)
        let within = Duration::from_millis(if when == "counts" && cfg!(target_os = "linux") { 3000 } else { 8000 });
        let why = std::thread::scope(|scope| {
            let launch = scope.spawn(|| rig.launch_within(within));
            rig.wait_until("it is so far", || if when == "asks" { asked(&rig).len() == 1 } else { rig.trial() == tried(&two, 1) && rig.starts().len() == starts });
            // (one that gives way counts the next one's try and ends: wait for the single live core and signal it without a gap)
            rig.wait_until("one runs and takes SIGTERM", || {
                let cores = rig.running("serve");
                matches!(cores[..], [core] if process::signal(core, libc::SIGTERM).is_ok())
            });
            drop(starts_here);
            launch.join().unwrap().unwrap_err()
        });
        assert!(why.contains(is_told), "{when}: {why}");
        assert_eq!((rig.running("serve"), rig.trial(), rig.starts().len()), (vec![], tried(&two, 0), starts), "{when}: {why}");
    }
}

/// Every other step of a core that serves, until it becomes the one on trial: from its last one or the one before that on, backwards, up
/// to where it hadn't begun to serve. (What the one on trial does then, the first chance has seen.) It is one of a version that isn't
/// chosen, so it looks as soon as it serves. `skips`: whether it begins with the last one. `None`: one step of each kind.
#[cfg(target_os = "linux")]
pub fn killed_at_any_step_of_giving_way(skips: Option<usize>) {
    let rig = installed();
    rig.play(json!({ "trial": LONG_TRIAL }));
    rig.launch().unwrap();
    end(&rig);
    let mut core = Played::new(&rig);
    core.begins(1, crate::core::LONG);
    core.leaves(Leave::Stay);
    let three = rig.install(&rig.package("three"));
    let two = rig.install(&rig.package("two"));
    let holder = rig.holder();
    let socket = places::run_v2(&rig.run).join(places::CORE_SOCKET);
    let killed_before = |step| {
        crate::steps::was_tried(&rig, 0);
        let mut core = rig.command(&rig.cores().program(&three, places::CORE), &["serve", "--run", rig.run.to_str().unwrap()]);
        let whole = crate::steps::kill_before(&mut core, step, true);
        let seen = (whole, rig.trial(), socket.exists());
        rig.launch().unwrap_or_else(|why| panic!("killed before step {step}: {why}"));
        waits_for(&rig, &two);
        all_is_well(&rig, &[1]);
        assert_eq!(rig.holder(), holder, "killed before step {step}");
        end(&rig);
        seen
    };
    let (all, trial, _) = killed_before(usize::MAX);
    assert_eq!(trial, tried(&two, 1), "it has become the other one");
    let all = all.unwrap();
    let steps: Vec<_> = skips.map_or_else(|| crate::steps::one_of_each(&all), |skips| (0..all.len()).rev().skip(skips).step_by(2).collect());
    let (mut has_served, mut counted, mut kills) = (false, 0, 0);
    for step in steps {
        let (_, trial, serves) = killed_before(step);
        assert!([tried(&two, 0), tried(&two, 1)].contains(&trial), "killed before step {step}: {trial:?}");
        if has_served && !serves && skips.is_some() {
            break;
        }
        (has_served, counted, kills) = (has_served || serves, counted + usize::from(trial == tried(&two, 1)), kills + 1);
    }
    println!("states: {kills} kills, {counted} after it was counted");
    assert!(has_served && (skips.is_none() || counted > 5 && kills - counted > 5), "{kills} {counted}");
    assert_eq!(crate::core::ran(&rig), [1]);
}
