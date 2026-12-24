//! What a start promises, judged by the session holder's own list of what it was asked and what it ran.

mod orders;

use deckhand_holder_wire::{
    ChildKey,
    launch::Role,
    message::Code,
    record::{Program, Step as At},
};
use deckhand_protocol::{
    agent::Confinement,
    caller::{AgentRole, Caller, Placement},
    command::desk::Done,
    error::{ErrorCode, Refusal},
    hello::{Client, ProgramHello},
    id::{AgentId, SandboxId, SessionId, TabId},
    policy::{AgentRights, Level, Policies, Policy},
    text::Secret,
};

use super::*;
use crate::{
    engine::{
        Outcome, Step, Unasked,
        io::Peer,
        on,
        testing::{Desk, Ends, program},
    },
    model::place::Place,
    policy,
};

const AGENT: u64 = 7;

fn rights(level: Level) -> AgentRights {
    Policies::new(Policy::preset(level)).rights(None, AgentRole::TabAgent, Confinement::None, true).unwrap()
}
fn may(desk: &mut Desk, rights: Option<AgentRights>) {
    desk.does(|cx| policy::put(cx.model, AgentId::here(AGENT), rights));
}
/// A core with a link to its holder, an agent that may be started, and a user with a shell.
fn desk() -> Desk {
    let mut desk = Desk::new();
    desk.attaches();
    knows(&mut desk);
    desk
}
/// What `harness` and `policy` tell a new core.
fn knows(desk: &mut Desk) {
    let users = [("HOME", "/home/ada"), ("PATH", "/home/ada/bin:/bin"), ("EDITOR", "vi"), ("API_KEY", "the user's secret")];
    desk.does(|cx| users_environment(cx, users.map(|(name, is)| (name.into(), is.into())).into()));
    may(desk, Some(rights(Level::Balanced)));
}
fn spec() -> Spec {
    let place = |path: &str| Place::new(path).unwrap();
    Spec { program: place("/home/ada/bin/pi"), args: vec!["--key".into(), "an argument's secret".into()], folder: place("/w/site"), env: Env { is_for: For::User, sets: BTreeMap::new() } }
}
fn plan(speaker: Speaker) -> LaunchPlan {
    let speaks = Speaks { speaker, tab: Some(TabId::here(1)), session: Some(SessionId::here(1)) };
    LaunchPlan { spec: spec(), role: Role::Stdio, placement: Placement::Host, speaks: Some(speaks) }
}
/// Tab `n` has a program from now on.
fn begins(desk: &mut Desk, n: u64, plan: LaunchPlan) -> Result<ChildKey, Refusal> {
    let mut child = None;
    desk.does(|cx| {
        let started = start(cx, Owner::Tab(TabId::here(n)), plan);
        if let Ok(child) = started {
            cx.model.probe.set(&format!("child.{n}"), &child.get().to_string());
        }
        child = Some(started);
    });
    child.unwrap()
}
/// The same, and the holder has it running.
fn running(desk: &mut Desk, n: u64, speaker: Speaker) -> ChildKey {
    let child = begins(desk, n, plan(speaker)).unwrap();
    desk.holder(|holder| holder.reads_all());
    desk.holder(|holder| vec![holder.starts(child)]);
    child
}
/// It closes: the row of the tab, and its program, in one unit.
fn closes(desk: &mut Desk, n: u64, child: ChildKey) {
    desk.does(|cx| {
        cx.model.probe.unset(&format!("child.{n}"));
        let_go(cx, child);
    });
}
/// What its owner has heard since this was last asked.
fn heard(desk: &mut Desk) -> Vec<String> {
    let all = desk.model().probe.live("launched").map_or(vec![], |all| all.lines().map(String::from).collect());
    desk.does(|cx| cx.model.probe.forget("launched"));
    all
}
fn says(child: ChildKey, how: &str) -> String {
    format!("{} {how}", child.get())
}
/// What is left of any start: its record, and its token, whoever knows of that.
fn left(desk: &Desk) -> (usize, usize) {
    let tokens = desk.there.0.borrow().store.keys().filter(|(table, _)| table == "tokens").count();
    (desk.model().launch.starts.len(), tokens)
}
/// What the program was given to ask Deckhand with.
fn secret(launch: &deckhand_holder_wire::launch::Launch) -> Secret {
    Secret::new(launch.env.iter().find_map(|it| it.strip_prefix("DECKHAND_TOKEN=")).expect("it has a token"))
}
/// The last program that the holder ran.
fn last(desk: &Desk) -> (Secret, Program) {
    let world = desk.there.0.borrow();
    let ran = world.holder.ran.last().unwrap();
    (secret(&ran.launch), ran.program)
}
/// Whether whoever has this token gets in. `line`: they, and whoever started them.
fn gets_in(desk: &mut Desk, token: &Secret, line: &[u32]) -> Result<Caller, ErrorCode> {
    let line = line.iter().map(|pid| program(*pid)).collect();
    let hello = Client::Program(ProgramHello { token: token.clone() });
    desk.opens(Peer::Program { line, ours: false }, hello).map(|it| it.welcome.caller).map_err(|why| why.code())
}
/// The system says that this one runs.
fn is_there(desk: &Desk, pid: i32) -> u32 {
    let pid = pid.unsigned_abs();
    desk.there.0.borrow_mut().runs.insert(program(pid));
    pid
}

#[test]
fn a_program_is_started_as_its_plan_says_and_has_a_token_of_its_own() {
    let mut desk = desk();
    let child = begins(&mut desk, 1, plan(Speaker::Agent(AgentId::here(AGENT)))).unwrap();
    desk.holder(|holder| holder.reads_all());
    let ahead = secret(&desk.there.0.borrow().holder.launch(child));
    assert_eq!(gets_in(&mut desk, &ahead, &[1000]), Err(ErrorCode::UnknownToken), "nobody knows yet whose program it is");
    desk.holder(|holder| vec![holder.starts(child)]);
    assert_eq!(heard(&mut desk), [says(child, "runs 1000")]);
    {
        let world = desk.there.0.borrow();
        let it = &world.holder.ran[0].launch;
        assert_eq!((it.argv.join(" "), &*it.cwd, &*it.label), ("/home/ada/bin/pi --key an argument's secret".into(), "/w/site", "1.0-0123456789ab"));
        for has in ["DECKHAND_SOCKET=/run/deckhand/core.sock", "EDITOR=vi", "TERM_PROGRAM=Deckhand"] {
            assert!(it.env.iter().any(|it| it == has), "{has}");
        }
    }
    let (token, ran) = last(&desk);
    assert_eq!(gets_in(&mut desk, &token, &[1000]), Err(ErrorCode::UnknownToken), "the system doesn't know it");
    let pid = is_there(&desk, ran.pid);
    let is_it = Ok(Caller::Agent { agent: AgentId::here(AGENT), role: AgentRole::TabAgent });
    assert_eq!([gets_in(&mut desk, &token, &[pid]), gets_in(&mut desk, &token, &[31, 30, pid, 1])], [is_it.clone(), is_it], "it, and what it starts");
    assert_eq!(gets_in(&mut desk, &token, &[30, 1]), Err(ErrorCode::UnknownToken), "nobody else, whatever they know");
    // It ends, and with it its token, however long the owner keeps the rest.
    desk.does(|cx| cx.model.probe.set("keeps", "1"));
    desk.holder(|holder| vec![holder.ends(child, Some(3))]);
    assert_eq!((heard(&mut desk), gets_in(&mut desk, &token, &[pid]), left(&desk)), (vec![says(child, "over Some(Code(3))")], Err(ErrorCode::UnknownToken), (1, 0)));
}

/// How it ended is written down, and what comes later doesn't change it: a link, a core, a holder.
#[test]
fn how_a_program_ended_stays_until_its_owner_lets_it_go() {
    let mut desk = desk();
    desk.does(|cx| cx.model.probe.set("keeps", "1"));
    let child = running(&mut desk, 1, Speaker::Script);
    desk.holder(|holder| vec![holder.ends(child, Some(3))]);
    let is_over = [says(child, "over Some(Code(3))")];
    heard(&mut desk);
    for holder_dies in [false, true] {
        desk.restart(Ends::Killed);
        if holder_dies {
            desk.there.0.borrow_mut().holder.dies();
        }
        assert_eq!(desk.model().launch.get(child).unwrap().how, How::Over(Some(Exit::Code(3))), "also before there is a link");
        desk.attaches();
        assert_eq!(heard(&mut desk), is_over, "said once more, and once");
    }
    closes(&mut desk, 1, child);
    assert_eq!(left(&desk), (0, 0));
}

/// Why it didn't start is said so that somebody can do something about it, and nothing of it stays.
#[test]
fn a_start_that_fails_leaves_nothing_and_says_why() {
    use ErrorCode as E;
    let ways = [
        (At::Folder, 2, E::NotFound, "The folder that it starts in isn't there any more."),
        (At::Folder, 20, E::NotFound, "The folder that it starts in isn't there any more."),
        (At::Folder, 13, E::NoAccess, "The folder that it starts in can't be used: the system doesn't let Deckhand."),
        (At::Program, 2, E::NotFound, "Its program isn't there any more."),
        (At::Program, 13, E::NoAccess, "Its program can't be used: the system doesn't let Deckhand."),
        (At::Program, 8, E::WrongKind, "Its program is none that this system can run."),
        (At::Prepare, 24, E::Busy, "The system has no room for another program just now."),
        (At::Time, 0, E::Busy, "It took too long to start, and was stopped before it ran."),
        (At::Log, 28, E::DiskFull, "The file for what it prints can't be written: the disk is full."),
        (At::Lock, if cfg!(target_os = "macos") { 35 } else { 11 }, E::AlreadyExists, "It runs already."),
    ];
    for (step, errno, code, words) in ways {
        let why = why::failed(step, errno);
        assert_eq!((why.code(), why.message()), (code, words), "{step:?} {errno}");
        let mut desk = desk();
        let child = begins(&mut desk, 1, plan(Speaker::Script)).unwrap();
        desk.holder(|holder| holder.reads_all());
        desk.holder(|holder| vec![holder.fails(child, step, errno)]);
        assert_eq!((heard(&mut desk), left(&desk), desk.model().probe.row("child.1")), (vec![says(child, &format!("failed {code}"))], (0, 0), None));
        desk.holder(|holder| holder.reads_all());
        assert_eq!(desk.there.0.borrow().holder.forgot, [child], "the holder needn't keep it either");
    }
    for (said, code) in [(Code::NoRoom, E::QueueFull), (Code::Launch, E::BadArguments), (Code::Kind, E::CoreOutdated), (Code::Confinement, E::CoreOutdated), (Code::Other(99), E::CoreOutdated)] {
        let mut desk = desk();
        let child = begins(&mut desk, 1, plan(Speaker::Script)).unwrap();
        desk.holder(|holder| vec![holder.turns_away(said)]);
        assert_eq!((heard(&mut desk), left(&desk), desk.there.0.borrow().holder.unread()), (vec![says(child, &format!("failed {code}"))], (0, 0), 0));
    }
    assert_eq!(why::never_arrived().code(), E::Busy);
}
/// What the holder refuses of a program that it has is about that, and not about its start.
#[test]
fn a_refusal_of_something_else_is_no_failed_start() {
    let mut desk = desk();
    let child = begins(&mut desk, 1, plan(Speaker::Script)).unwrap();
    desk.holder(|holder| holder.reads_all());
    desk.does(|cx| cx.tell(terminal::News::Refused { child, code: Code::InputFull }));
    assert_eq!((heard(&mut desk), left(&desk)), (vec![], (1, 1)));
}

#[test]
fn what_cant_be_started_is_refused_and_nothing_is_begun() {
    let agent = Speaker::Agent(AgentId::here(AGENT));
    let mut desk = desk();
    let trail = desk.there.0.borrow().trail.len();
    let refused = |plan: LaunchPlan, desk: &mut Desk| {
        let why = begins(desk, 1, plan).unwrap_err();
        assert_eq!((left(desk), desk.there.0.borrow().holder.unread()), ((0, 0), 0));
        why.code()
    };
    assert_eq!(refused(LaunchPlan { placement: Placement::Sandbox(SandboxId::new(1u64)), ..plan(agent) }, &mut desk), ErrorCode::NoSandbox);
    may(&mut desk, None);
    assert_eq!(refused(plan(agent), &mut desk), ErrorCode::GivenLess, "nobody may start it any more");
    may(&mut desk, Some(rights(Level::Free)));
    let with = |env: Env| LaunchPlan { spec: Spec { env, ..spec() }, ..plan(agent) };
    for name in ["", "A=B", "=A"] {
        assert_eq!(refused(with(Env { is_for: For::User, sets: [(name.to_string(), Some("1".to_string()))].into() }), &mut desk), ErrorCode::BadArguments, "{name:?}");
    }
    let sets = |is: String| with(Env { is_for: For::User, sets: [("A".to_string(), Some(is))].into() });
    assert_eq!([refused(sets("a\0b".into()), &mut desk), refused(sets("x".repeat(1 << 20)), &mut desk)], [ErrorCode::BadArguments, ErrorCode::TooLarge]);
    // The holder can't be told: it is full, or away.
    desk.there.0.borrow_mut().holder.full = true;
    assert_eq!(refused(plan(agent), &mut desk), ErrorCode::Busy);
    desk.cuts(0);
    assert_eq!(refused(plan(agent), &mut desk), ErrorCode::Busy);
    // Nothing of it was even written down.
    assert!(!desk.there.0.borrow().trail[trail..].iter().any(|it| it == "holder"));
    assert!(begins(&mut Desk::new(), 1, plan(agent)).is_err(), "a core that knows nothing yet");
}

/// The world did something, and that can't be undone. So if the drive didn't take the record, a program would run that nobody
/// knows of. Whoever wants one then starts it when it is due.
#[test]
fn nothing_starts_in_the_unit_of_something_that_has_happened() {
    let mut desk = desk();
    desk.happens(|cx| assert_eq!(start(cx, Owner::Tab(TabId::here(1)), plan(Speaker::Script)).unwrap_err().code(), ErrorCode::Busy));
    assert_eq!((left(&desk), desk.there.0.borrow().holder.unread()), ((0, 0), 0));
}

/// While a start is on its way, what the agent may can change, or be over. It gets what holds when it runs.
#[test]
fn a_token_is_good_for_what_the_agent_may_when_it_runs() {
    let (agent, less) = (Speaker::Agent(AgentId::here(AGENT)), rights(Level::Strict));
    for now in [Some(less.clone()), None] {
        let mut desk = desk();
        let child = begins(&mut desk, 1, plan(agent)).unwrap();
        may(&mut desk, now.clone());
        desk.holder(|holder| holder.reads_all());
        desk.holder(|holder| vec![holder.starts(child)]);
        let (token, ran) = last(&desk);
        let pid = is_there(&desk, ran.pid);
        let gets = tokens::get(desk.model(), &tokens::hash(&token)).map(|token| token.gets.clone());
        assert_eq!(gets, now.clone().map(|less| Gets::Rights(Box::new(less))));
        assert_eq!(gets_in(&mut desk, &token, &[pid]).is_ok(), now.is_some());
        assert_eq!(heard(&mut desk), [says(child, "runs 1000")], "it runs all the same");
    }
}

/// A terminal beside an app-server. And a tab that is started anew, while the start before is still on its way.
#[test]
fn a_token_is_only_its_own_programs() {
    let agent = Speaker::Agent(AgentId::here(AGENT));
    let mut desk = desk();
    let one = running(&mut desk, 1, agent);
    let (of_one, first) = last(&desk);
    running(&mut desk, 2, agent);
    let (of_two, second) = last(&desk);
    let (first, second) = (is_there(&desk, first.pid), is_there(&desk, second.pid));
    let gets = |desk: &mut Desk| [(&of_one, first), (&of_two, second), (&of_one, second), (&of_two, first)].map(|(token, pid)| gets_in(desk, token, &[pid]).is_ok());
    assert_eq!(gets(&mut desk), [true, true, false, false]);
    closes(&mut desk, 1, one);
    assert_eq!(gets(&mut desk), [false, true, false, false], "the other one goes on");
    desk.holder(|holder| holder.reads_all());

    let old = begins(&mut desk, 3, plan(agent)).unwrap();
    closes(&mut desk, 3, old);
    let new = begins(&mut desk, 3, plan(agent)).unwrap();
    desk.holder(|holder| holder.reads().unwrap());
    // (the core hears of the old one after it has let it go)
    desk.holder(|holder| vec![holder.starts(old)]);
    let (late, ran) = last(&desk);
    let pid = is_there(&desk, ran.pid);
    assert_eq!(gets_in(&mut desk, &late, &[pid]), Err(ErrorCode::UnknownToken));
    assert_eq!(desk.model().launch.get(new).unwrap().how, How::Sent, "that was the answer of another one");
}

/// Neither what it was given nor what it was told is in a log, a message, the store or anything that is printed: when it runs, when
/// it fails, and when it couldn't even be sent.
#[test]
fn what_is_secret_is_only_in_the_programs_environment() {
    for way in 0..3 {
        let mut desk = desk();
        let mut window = desk.window();
        desk.there.0.borrow_mut().snapshots = Some(vec![]);
        if way == 2 {
            desk.there.0.borrow_mut().trouble = Some(Refusal::new(ErrorCode::DiskFull, "The disk is full."));
        }
        let mut printed = format!("{:?} {:?}", plan(Speaker::Script), spec());
        let started = begins(&mut desk, 1, plan(Speaker::Script));
        printed += &format!("{started:?}");
        if way < 2 {
            desk.holder(|holder| holder.reads_all());
        }
        let child = started.unwrap();
        let mut secrets = vec!["argument's secret".to_string(), "user's secret".into()];
        match way {
            0 => {
                desk.holder(|holder| vec![holder.starts(child)]);
                secrets.push(last(&desk).0.reveal().into());
            }
            1 => {
                secrets.push(secret(&desk.there.0.borrow().holder.launch(child)).reveal().into());
                desk.holder(|holder| vec![holder.fails(child, At::Program, 2)]);
            }
            _ => assert_eq!((left(&desk), desk.there.0.borrow().holder.unread()), ((0, 0), 0), "it isn't on the drive, so nobody hears of it"),
        }
        printed += &format!("{:?}", desk.model().launch.starts.iter().collect::<Vec<_>>());
        printed += &format!("{:?}", heard(&mut desk));
        desk.does(|cx| printed += &format!("{:?}", look(cx, spec()).unwrap()));
        desk.hears(&mut window);
        let world = desk.there.0.borrow();
        printed += &format!("{:?} {:?} {:?} {:?} {}", world.trail, world.notes, world.happened, world.snapshots, String::from_utf8_lossy(&world.said));
        for secret in secrets {
            assert!(!printed.contains(&secret), "{way}: {secret} is in {printed}");
        }
        assert!(printed.contains("LaunchPlan(pi)") && printed.contains("Look(pi)"));
    }
}

/// An older core finds rows of a newer one. Whose program that is, it can't tell, and ends nothing.
#[test]
fn a_program_whose_record_cant_be_read_goes_on() {
    let mut desk = desk();
    let children = [1, 2].map(|n| running(&mut desk, n, Speaker::Script));
    let row = ("starts".to_string(), children[0].get().to_string());
    desk.there.0.borrow_mut().store.insert(row.clone(), r#"{"owner":{"Ghost":1}}"#.into());
    desk.restart(Ends::Killed);
    desk.attaches();
    desk.holder(|holder| holder.reads_all());
    assert_eq!(desk.there.0.borrow().holder.running().len(), 2);
    assert_eq!(heard(&mut desk), [says(children[1], "runs 1001")]);
}
/// The store is older than what the holder has: nobody owns what was started since, and nothing new gets its name.
#[test]
fn a_store_that_was_put_back_leaves_no_program_without_an_owner() {
    let mut desk = desk();
    let one = running(&mut desk, 1, Speaker::Script);
    let old = desk.there.0.borrow().store.clone();
    let two = running(&mut desk, 2, Speaker::Script);
    desk.there.0.borrow_mut().store = old;
    desk.restart(Ends::Killed);
    knows(&mut desk);
    desk.attaches();
    let three = begins(&mut desk, 2, plan(Speaker::Script)).unwrap();
    desk.holder(|holder| holder.reads_all());
    let world = desk.there.0.borrow();
    assert_eq!((world.holder.running(), world.holder.starting(), &*world.holder.forgot), (vec![one], vec![three], &[two][..]));
}

/// A worker runs what only looks: it has the user's environment and no token, and nobody has to own it.
#[test]
fn what_only_looks_is_a_workers() {
    let mut desk = desk();
    desk.does(|cx| {
        let look = look(cx, spec()).unwrap();
        assert!(look.launch().env.iter().any(|it| it == "EDITOR=vi") && !look.launch().env.iter().any(|it| it.starts_with("DECKHAND_")));
        cx.begin(on::work(look), Said).unwrap();
    });
    desk.works("Look(pi)");
    assert_eq!(desk.model().probe.row("said"), Some("/home/ada/bin/pi --key an argument's secret"));
    assert_eq!((desk.there.0.borrow().holder.unread(), left(&desk)), (0, (0, 0)));
}
#[derive(Debug, Clone, PartialEq)]
struct Said;
impl Step for Said {
    type Came = Looked;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Looked, Refusal>) -> Outcome<Done> {
        cx.model.probe.set("said", &String::from_utf8(came?.out).unwrap());
        Ok(Done {}.into())
    }
}
impl Unasked for Said {
    fn still(&self, _: &Cx<'_>) -> bool {
        true
    }
}
