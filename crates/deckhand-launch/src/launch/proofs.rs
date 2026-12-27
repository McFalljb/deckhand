//! What a start promises, judged by the session holder's own list of what it was asked and what it ran.

mod orders;

use deckhand_holder_wire::{ChildKey, launch::Service, message::Code, record::Step as At};
use deckhand_protocol::{
    caller::{AgentRole, Caller, Placement},
    command::desk::Done,
    error::{ErrorCode, Refusal},
    hello::{Client, ProgramHello},
    id::{AgentId, SandboxId, TabId},
    policy::Level,
    text::Secret,
};

use super::{
    testing::{AGENT, gone, launch as begin, plan, spec},
    *,
};
use crate::{
    engine::{
        Outcome, Step, Unasked,
        io::{Peer, Pool},
        on,
        testing::{self, Desk, Ends, Heard, Someone, finished, holder::Asked, program},
    },
    policy,
    probe::Probe,
};

/// Whether the agent may anything from now on.
fn may(desk: &mut Desk, anything: bool) {
    desk.does(|cx| if anything { testing::may(cx, AGENT, Level::Balanced, None) } else { policy::forgotten(cx, &AgentId::here(AGENT)) });
}
/// A core with a link to its holder, an agent that may be started, and a user with a shell.
fn desk() -> Desk {
    let mut desk = Desk::new();
    desk.attaches();
    knows(&mut desk);
    may(&mut desk, true);
    desk
}
/// What `harness` tells a new core.
fn knows(desk: &mut Desk) {
    let users = [("HOME", "/home/ada"), ("PATH", "/home/ada/bin:/bin"), ("EDITOR", "vi"), ("API_KEY", "the user's secret")];
    desk.does(|cx| users_environment(cx, users.map(|(name, is)| (name.into(), is.into())).into()));
}
/// Tab `n` has a program from now on.
fn begins(desk: &mut Desk, n: u64, plan: LaunchPlan) -> Result<ChildKey, Refusal> {
    let mut child = None;
    desk.does(|cx| child = Some(begin(cx, &format!("child.{n}"), plan)));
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
        cx.model[Probe].unset(&format!("child.{n}"));
        let_go(cx, child);
    });
}
/// What its owner has heard since this was last asked.
fn heard(desk: &mut Desk) -> Vec<String> {
    let all = desk.model()[Probe].live("launched").map_or(vec![], |all| all.lines().map(String::from).collect());
    if !all.is_empty() {
        desk.does(|cx| cx.model[Probe].forget("launched"));
    }
    all
}
fn says(child: ChildKey, how: &str) -> String {
    format!("{} {how}", child.get())
}
/// What is left of any start: its record, and its token, whoever knows of that.
fn left(desk: &Desk) -> (usize, usize) {
    let tokens = desk.there.0.borrow().store.keys().filter(|(table, _)| table == "tokens").count();
    (desk.model()[Launches].starts.len(), tokens)
}
/// What the program was given to ask Deckhand with.
fn secret(launch: &deckhand_holder_wire::launch::Launch) -> Secret {
    Secret::new(launch.env.iter().find_map(|it| it.strip_prefix("DECKHAND_TOKEN=")).expect("it has a token"))
}
/// The last program that the holder ran.
fn last(desk: &Desk) -> (Secret, ProcessId) {
    let world = desk.there.0.borrow();
    let ran = world.holder.ran.last().unwrap();
    (secret(&ran.launch), ran.id())
}
/// Whoever has this token connects. `line`: they, and whoever started them.
fn comes(desk: &mut Desk, token: &Secret, line: &[ProcessId]) -> Result<Someone, ErrorCode> {
    let hello = Client::Program(ProgramHello { token: token.clone() });
    desk.opens(Peer::Program { line: line.into(), ours: None }, hello).map_err(|why| why.code())
}
fn gets_in(desk: &mut Desk, token: &Secret, line: &[ProcessId]) -> Result<Caller, ErrorCode> {
    comes(desk, token, line).map(|it| it.welcome.caller)
}

#[test]
fn a_program_is_started_as_its_plan_says_and_has_a_token_of_its_own() {
    let mut desk = desk();
    let child = begins(&mut desk, 1, plan(Speaker::Agent(AgentId::here(AGENT)))).unwrap();
    desk.holder(|holder| holder.reads_all());
    desk.there.0.borrow_mut().holder.begins(child);
    let (token, ran) = last(&desk);
    assert_eq!(gets_in(&mut desk, &token, &[ran]), Err(ErrorCode::UnknownToken), "nobody has said yet whose program it is");
    desk.holder(|holder| vec![holder.says(child)]);
    assert_eq!(heard(&mut desk), [says(child, "runs 1000 1")]);
    {
        let world = desk.there.0.borrow();
        let it = &world.holder.ran[0].launch;
        assert_eq!((it.argv.join(" "), &*it.cwd, &*it.label), ("/home/ada/bin/pi --key an argument's secret".into(), "/w/site", "1.0-0123456789ab"));
        for has in ["DECKHAND_SOCKET=/run/deckhand/core.sock", "EDITOR=vi", "TERM_PROGRAM=Deckhand"] {
            assert!(it.env.iter().any(|it| it == has), "{has}");
        }
    }
    let is_it = Ok(Caller::Agent { agent: AgentId::here(AGENT), role: AgentRole::TabAgent });
    let what_it_starts = [program(31), program(30), ran, program(1)];
    assert_eq!([gets_in(&mut desk, &token, &[ran]), gets_in(&mut desk, &token, &what_it_starts)], [is_it.clone(), is_it], "it, and what it starts");
    assert_eq!(gets_in(&mut desk, &token, &[program(30), program(1)]), Err(ErrorCode::UnknownToken), "nobody else, whatever they know");
    // It ends, and with it its token, however long the owner keeps the rest.
    desk.does(|cx| cx.model[Probe].set("keeps", "1"));
    desk.there.0.borrow_mut().holder.stops(child, Some(3));
    assert_eq!(gets_in(&mut desk, &token, &[ran]), Err(ErrorCode::UnknownToken), "also before anybody hears of it");
    desk.holder(|holder| vec![holder.says(child)]);
    assert_eq!((heard(&mut desk), gets_in(&mut desk, &token, &[ran]), left(&desk)), (vec![says(child, "over Some(Code(3))")], Err(ErrorCode::UnknownToken), (1, 0)));
}

/// How it ended is written down, and what comes later doesn't change it: a link, a core, a holder.
#[test]
fn how_a_program_ended_stays_until_its_owner_lets_it_go() {
    let mut desk = desk();
    desk.does(|cx| cx.model[Probe].set("keeps", "1"));
    let child = running(&mut desk, 1, Speaker::Script);
    desk.holder(|holder| vec![holder.ends(child, Some(3))]);
    let is_over = [says(child, "over Some(Code(3))")];
    heard(&mut desk);
    for holder_dies in [false, true] {
        desk.restart(Ends::Killed);
        if holder_dies {
            desk.there.0.borrow_mut().holder.dies();
        }
        assert_eq!(desk.model()[Launches].get(child).unwrap().how, How::Over(Some(Exit::Code(3))), "also before there is a link");
        desk.attaches();
        assert_eq!(heard(&mut desk), is_over, "said once more, and once");
    }
    closes(&mut desk, 1, child);
    assert_eq!(left(&desk), (0, 0));
}

/// Its owner hears of its end once, when all is read that it printed, or when its holder is gone before that.
#[test]
fn an_end_is_told_once_all_was_read() {
    let mut desk = desk();
    desk.does(|cx| cx.model[Probe].set("keeps", "1"));
    let size = deckhand_holder_wire::launch::Size { columns: 40, rows: 10, width: 320, height: 160 };
    let child = begins(&mut desk, 1, LaunchPlan { role: Role::Terminal(size), ..plan(Speaker::Script) }).unwrap();
    desk.holder(|holder| holder.reads_all());
    desk.holder(|holder| vec![holder.starts(child)]);
    heard(&mut desk);
    desk.there.0.borrow_mut().ticks = 4; // (so much time goes by at each look at the clock)
    desk.there.0.borrow_mut().holder.prints(child, &[b'.'; 1 << 10]);
    desk.holder(|holder| vec![holder.ends(child, Some(3))]);
    desk.holder(|holder| holder.sends(child));
    desk.holder_dies();
    assert_eq!(heard(&mut desk), [""; 0], "a part of it waits");
    desk.attaches();
    assert_eq!(heard(&mut desk), [says(child, "over Some(Code(3))")]);
}

/// Why it didn't start is said so that somebody can do something about it, and nothing of it stays.
#[test]
fn a_start_that_fails_leaves_nothing_and_says_why() {
    use ErrorCode as E;
    let ways = [
        (At::Folder, 2, E::NotFound, "The folder that it starts in isn't there."),
        (At::Folder, 20, E::NotFound, "The folder that it starts in isn't there."),
        (At::Folder, 13, E::NoAccess, "The folder that it starts in can't be used: the system doesn't let Deckhand."),
        (At::Program, 2, E::NotFound, "Its program isn't there, or its first line names one that isn't."),
        (At::Program, 7, E::TooLarge, "Its arguments and its environment are more than this system gives a program. Pass a long text in a file."),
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
        assert_eq!((heard(&mut desk), left(&desk), desk.model()[Probe].row("child.1")), (vec![says(child, &format!("failed {code}"))], (0, 0), None));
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
    assert!(why::refused(Code::NoRoom).message().contains("one that has ended counts"));
}
/// What the holder refuses of a program that it has is about that, and not about its start.
#[test]
fn a_refusal_of_something_else_is_no_failed_start() {
    for has_read in [false, true] {
        let mut desk = desk();
        let child = begins(&mut desk, 1, plan(Speaker::Script)).unwrap();
        if has_read {
            desk.holder(|holder| holder.reads_all());
        }
        for code in [Code::InputFull, Code::NoChild, Code::Gap, Code::InputEnd, Code::Confirm] {
            desk.does(|cx| cx.tell(terminal::News::Refused { child, code }));
        }
        assert_eq!((heard(&mut desk), left(&desk)), (vec![], (1, 1)), "the holder has read it: {has_read}");
    }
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
    may(&mut desk, false);
    assert_eq!(refused(plan(agent), &mut desk), ErrorCode::GivenLess, "nobody may start it any more");
    may(&mut desk, true);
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

/// While a start is on its way, its agent can lose all that it may. Its token is good all the same: what it may is asked of
/// `policy` each time. So it may nothing for now, and can go on once it may again.
#[test]
fn an_agent_that_may_nothing_when_it_runs_can_go_on_later() {
    let mut desk = desk();
    let child = begins(&mut desk, 1, plan(Speaker::Agent(AgentId::here(AGENT)))).unwrap();
    may(&mut desk, false);
    desk.holder(|holder| holder.reads_all());
    desk.holder(|holder| vec![holder.starts(child)]);
    let (token, ran) = last(&desk);
    let mut agent = comes(&mut desk, &token, &[ran]).unwrap();
    for (anything, answer) in [(false, Heard::Refused(ErrorCode::UserOnly)), (true, Heard::Done)] {
        may(&mut desk, anything);
        desk.runs(&mut agent, "set did 1");
        assert_eq!((desk.answer(&mut agent), desk.model()[Probe].row("did").is_some()), (answer, anything));
    }
}

/// While the link to the holder is away, nobody tells the core that a program has ended. What that left running is connected
/// still, and may do nothing more in its name: neither what it asks now, nor what it asked and what waits for a place, for its
/// end or for the user. Its number is somebody else's by then.
#[test]
fn nobody_acts_in_the_name_of_a_program_that_is_gone() {
    for way in ["set did 1", "act x; set did 1", "act full; set did 1", "of ask; set did 1"] {
        let mut desk = desk();
        running(&mut desk, 1, Speaker::Agent(AgentId::here(AGENT)));
        let (token, ran) = last(&desk);
        let mut left = comes(&mut desk, &token, &[program(31), ran]).unwrap();
        let mut window = desk.window();
        desk.does(|cx| cx.model[Probe].set("lost.ask", "npm"));
        if way.contains("full") {
            (0..crate::limits::workers(Pool::Programs).0).for_each(|n| _ = desk.runs(&mut window, &format!("act other {n}")));
        }
        let asks_before = !way.starts_with("set");
        if asks_before {
            desk.runs(&mut left, way);
            assert!(matches!(desk.answer(&mut left), Heard::Pending | Heard::Asks(..)));
        }
        desk.cuts(0);
        {
            let mut world = desk.there.0.borrow_mut();
            world.holder.is_killed(ran);
            world.runs.insert(ProcessId { started: ran.started + 1, ..ran });
        }
        match way {
            "act x; set did 1" => desk.works("Acts(\"x\")"),
            "act full; set did 1" => desk.works("Acts(\"other 0\")"),
            "of ask; set did 1" => drop(desk.runs(&mut window, "")),
            _ => drop(desk.runs(&mut left, way)),
        }
        let refused = |code| if asks_before { finished(Heard::Refused(code)) } else { Heard::Refused(code) };
        let code = if way.starts_with("act x") { ErrorCode::Interrupted } else { ErrorCode::UnknownToken };
        let heard: Vec<_> = desk.hears(&mut left).into_iter().map(Heard::of).collect();
        assert_eq!((heard, desk.model()[Probe].row("did")), (vec![refused(code), Heard::Ended(ErrorCode::UnknownToken)], None), "{way}");
        assert!(!desk.there.0.borrow().trail.iter().any(|it| it.contains("Acts(\"full\")")), "it never began");
        let is_gone = tokens::get(desk.model(), &tokens::hash(&token)).is_none() && desk.there.0.borrow().dropped.contains(&left.link);
        assert!(is_gone, "its token is taken back, and its link ends: {way}");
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
    let gets = |desk: &mut Desk| [(&of_one, first), (&of_two, second), (&of_one, second), (&of_two, first)].map(|(token, it)| gets_in(desk, token, &[it]).is_ok());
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
    assert_eq!(gets_in(&mut desk, &late, &[ran]), Err(ErrorCode::UnknownToken));
    assert_eq!(desk.model()[Launches].get(new).unwrap().how, How::Sent, "that was the answer of another one");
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
        printed += &format!("{:?}", desk.model()[Launches].starts.iter().collect::<Vec<_>>());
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
    assert_eq!(heard(&mut desk), [says(children[1], "runs 1001 2")]);
}
/// The store is an older one, or the machine went down before the drive had all of it. A start that it knows only as sent can
/// have run since, ended and been let go of. So that no holder has it says nothing, and nobody is told that they can try again.
/// Neither by the next core, whose store lacks nothing any more, nor after one that couldn't read the record.
#[test]
fn an_older_store_never_says_that_nothing_ran() {
    let ways = [false, true].into_iter().flat_map(|ran| [false, true].map(|gone| (ran, gone)));
    for ((ran, gone), between) in ways.flat_map(|way| ["nobody", "a core", "an older core"].map(|between| (way, between))) {
        let mut desk = desk();
        let child = begins(&mut desk, 1, plan(Speaker::Script)).unwrap();
        let old = desk.there.0.borrow().store.clone();
        desk.holder(|holder| holder.reads_all());
        desk.holder(|holder| if ran { vec![holder.starts(child), holder.ends(child, Some(0))] } else { vec![holder.fails(child, At::Program, 2)] });
        if gone {
            desk.holder(|holder| holder.reads_all());
        }
        {
            let mut world = desk.there.0.borrow_mut();
            (world.store, world.may_lack) = (old, true);
        }
        if between == "an older core" {
            let at = ("starts".to_string(), child.get().to_string());
            let row = desk.there.0.borrow().store[&at].clone();
            desk.there.0.borrow_mut().store.insert(at.clone(), row.replace("Tab", "Ghost"));
            desk.restart(Ends::Killed);
            desk.there.0.borrow_mut().store.insert(at, row);
        } else if between == "a core" {
            desk.restart(Ends::Killed);
        }
        desk.restart(Ends::Killed);
        desk.attaches();
        let said = match (ran, gone) {
            (true, false) => vec!["runs 1000 1", "over Some(Code(0))"],
            (false, false) => vec!["failed not_found"],
            (_, true) => vec!["over None"],
        };
        assert_eq!(heard(&mut desk), said.into_iter().map(|how| says(child, how)).collect::<Vec<_>>(), "ran: {ran}, let go of: {gone}, {between} came between");
    }
    // One that this very core has sent never arrived, and its owner can try again.
    let mut desk = desk();
    desk.there.0.borrow_mut().may_lack = true;
    desk.restart(Ends::Killed);
    knows(&mut desk);
    desk.attaches();
    let child = begins(&mut desk, 1, plan(Speaker::Script)).unwrap();
    desk.cuts(0);
    desk.attaches();
    assert_eq!(heard(&mut desk), [says(child, "failed busy")]);
}
/// It failed while the link was away. The list says so, and with that the core is through with it.
#[test]
fn a_child_is_let_go_of_once() {
    let mut desk = desk();
    let child = begins(&mut desk, 1, plan(Speaker::Script)).unwrap();
    desk.cuts(1);
    desk.there.0.borrow_mut().holder.fails(child, At::Program, 2);
    desk.attaches();
    assert_eq!((heard(&mut desk), desk.there.0.borrow().holder.on_its_way()), (vec![says(child, "failed not_found")], vec![Asked::Release(child)]));
}

/// A holder that dies takes its terminals along. Whatever has none goes on in a group of its own, and is nobody's child. The core has
/// that ended (`orders`): but not one that has ended itself, whose number is somebody else's by now, and not a service, which is found
/// again by its lock.
#[test]
fn what_a_dead_holder_left_running_is_ended_but_not_whoever_has_its_number_and_no_service() {
    for (is_service, core_dies) in [false, true].into_iter().flat_map(|is_service| [false, true].map(|dies| (is_service, dies))) {
        let mut desk = desk();
        let mut child = None;
        desk.does(|cx| child = Some(begin(cx, if is_service { "child.u/web" } else { "child.1" }, plan(Speaker::Script)).unwrap()));
        let child = child.unwrap();
        desk.holder(|holder| holder.reads_all());
        desk.holder(|holder| vec![holder.starts(child)]);
        let ran = last(&desk).1;
        heard(&mut desk);
        desk.holder_dies();
        if !is_service {
            let mut world = desk.there.0.borrow_mut();
            world.holder.is_killed(ran);
            world.runs.insert(ProcessId { started: ran.started + 1, ..ran });
        }
        desk.attaches();
        assert_eq!(heard(&mut desk), [says(child, "over None")]);
        desk.later(Duration::from_secs(10));
        if core_dies {
            desk.restart(Ends::Killed);
            desk.later(Duration::from_secs(10));
        }
        if !is_service {
            desk.works(&format!("End({ran:?})"));
        }
        desk.later(Duration::from_secs(60));
        let world = desk.there.0.borrow();
        assert_eq!((world.holder.is_there(ran), world.trail.iter().any(|it| it.contains("End("))), (is_service, !is_service));
        assert_eq!((world.jobs.len(), world.store.keys().filter(|(table, _)| table == "to_end").count()), (0, 0), "nothing is left to do");
    }
}
/// Whether anything is written down of this program.
fn is_written(desk: &Desk, child: ChildKey) -> bool {
    let world = desk.there.0.borrow();
    ["starts", "to_end"].iter().any(|table| world.store.contains_key(&(table.to_string(), child.get().to_string())))
}
/// A start that nobody wants any more, and whose holder was never heard to say anything of it.
fn never_heard_of(desk: &mut Desk) -> ChildKey {
    let child = begins(desk, 1, plan(Speaker::Script)).unwrap();
    closes(desk, 1, child);
    child
}
/// The holder says that it has no such child once it has read that it is to let go of it. Then it may still be at it, and says so
/// again once it had its time. If the link goes before that, only the next list says that it didn't die at that.
#[test]
fn what_nobody_knew_is_gone_once_its_holder_had_its_time() {
    for link_goes in [false, true] {
        let mut desk = desk();
        let child = never_heard_of(&mut desk);
        desk.later(Duration::from_secs(60));
        assert_eq!(may_run(desk.model(), child), MayRun::Yes, "the holder hasn't read it");
        desk.holder(|holder| holder.reads_all());
        if link_goes {
            desk.later(Duration::from_secs(9));
            desk.cuts(0);
            desk.later(Duration::from_secs(60));
            desk.attaches();
        }
        desk.later(Duration::from_millis(9_999));
        assert_eq!(may_run(desk.model(), child), MayRun::Yes);
        assert_eq!(desk.there.0.borrow().holder.unread(), 0);
        desk.later(Duration::from_millis(1));
        assert_eq!((may_run(desk.model(), child), desk.there.0.borrow().holder.on_its_way()), (MayRun::Yes, vec![Asked::Release(child)]));
        desk.later(Duration::from_secs(3_600));
        assert_eq!(may_run(desk.model(), child), MayRun::Yes, "it is asked once, and doesn't answer");
        desk.holder(|holder| holder.reads_all());
        assert_eq!((may_run(desk.model(), child), ending(&desk)), (MayRun::No, (0, 0, 0)));
    }
}
/// Its holder is gone, so it stays written down, through any link and any core. Nothing outlives the machine's own start, and the
/// user can go on without knowing.
#[test]
fn what_nobody_will_ever_know_stays_until_the_machine_was_started_anew_or_the_user_goes_on() {
    #[derive(Debug, PartialEq)]
    enum Then {
        GivenUp,
        NewStart,
    }
    for (closed, then) in [false, true].into_iter().flat_map(|closed| [Then::GivenUp, Then::NewStart].map(|then| (closed, then))) {
        let mut desk = desk();
        desk.does(|cx| cx.model[Probe].set("keeps", "1"));
        let child = if closed { never_heard_of(&mut desk) } else { begins(&mut desk, 1, plan(Speaker::Script)).unwrap() };
        desk.does(|cx| given_up(cx, child));
        desk.holder_dies();
        assert_eq!(may_run(desk.model(), child), MayRun::Yes, "nobody has said yet that it is another one");
        for _ in 0..2 {
            desk.attaches();
            desk.later(Duration::from_secs(3_600));
            assert_eq!((may_run(desk.model(), child), ending(&desk)), (MayRun::NobodyKnows, (0, 0, 1)));
            desk.cuts(0);
            assert_eq!(may_run(desk.model(), child), MayRun::NobodyKnows);
            desk.restart(Ends::Killed);
        }
        desk.attaches();
        match then {
            Then::GivenUp => desk.does(|cx| given_up(cx, child)),
            Then::NewStart => {
                desk.restart(Ends::PowerCut);
                assert_eq!(may_run(desk.model(), child), MayRun::No, "nobody has to say that");
            }
        }
        assert_eq!((may_run(desk.model(), child), ending(&desk)), (MayRun::No, (0, 0, 0)), "{closed} {then:?}");
    }
    // The record of a start from before that. Nor is anything ended by a number that is somebody else's by then.
    for runs in [false, true] {
        let mut desk = desk();
        let child = if runs { running(&mut desk, 1, Speaker::Script) } else { begins(&mut desk, 1, plan(Speaker::Script)).unwrap() };
        heard(&mut desk);
        desk.restart(Ends::PowerCut);
        desk.attaches();
        assert_eq!((heard(&mut desk), may_run(desk.model(), child), ending(&desk)), (vec![says(child, "over None")], MayRun::No, (0, 0, 0)));
    }
}
/// An older core didn't write down in which start of the machine a program ran. So its number can be anybody's by now.
#[test]
fn nothing_is_ended_by_a_number_from_nobody_knows_when() {
    let old = |child: ChildKey, desk: &mut Desk, table: &str| {
        let mut world = desk.there.0.borrow_mut();
        let row = world.store.get_mut(&(table.into(), child.get().to_string())).unwrap();
        let mut it: serde_json::Value = serde_json::from_str(row).unwrap();
        it.as_object_mut().unwrap().remove("boot").expect("it says it now");
        *row = it.to_string();
    };
    // One that says it, and the machine was started anew since.
    {
        let mut desk = desk();
        let child = running(&mut desk, 1, Speaker::Script);
        closes(&mut desk, 1, child);
        let store = desk.there.0.borrow().store.clone();
        desk.there.0.borrow_mut().on_drive = store;
        desk.restart(Ends::PowerCut);
        desk.later(Duration::from_secs(10));
        assert_eq!((may_run(desk.model(), child), ending(&desk)), (MayRun::No, (0, 0, 0)));
    }
    // One that was to end already.
    for (then, is) in [(None, MayRun::No), (Some(Ends::PowerCut), MayRun::No), (Some(Ends::Killed), MayRun::NobodyKnows)] {
        let mut desk = desk();
        let child = running(&mut desk, 1, Speaker::Script);
        closes(&mut desk, 1, child);
        desk.holder(|holder| holder.reads_all());
        old(child, &mut desk, "to_end");
        desk.restart(Ends::Killed);
        desk.attaches();
        desk.later(Duration::from_secs(3_600));
        assert_eq!((may_run(desk.model(), child), ending(&desk)), (MayRun::NobodyKnows, (0, 0, 1)));
        if let Some(how) = then {
            let store = desk.there.0.borrow().store.clone();
            desk.there.0.borrow_mut().on_drive = store;
            desk.restart(how);
        } else {
            desk.does(|cx| given_up(cx, child));
        }
        assert_eq!(may_run(desk.model(), child), is);
        desk.later(Duration::from_secs(3_600));
        assert_eq!(ending(&desk), (0, 0, usize::from(is == MayRun::NobodyKnows)));
    }
    // One whose tab closes. If its holder still has it, that says which it is, and that it is from now.
    for its_holder in [false, true] {
        let mut desk = desk();
        let child = running(&mut desk, 1, Speaker::Script);
        old(child, &mut desk, "starts");
        desk.restart(Ends::Killed);
        if its_holder {
            desk.attaches();
        }
        closes(&mut desk, 1, child);
        desk.holder_dies();
        desk.attaches();
        desk.later(Duration::from_secs(10));
        assert_eq!((may_run(desk.model(), child), ending(&desk)), if its_holder { (MayRun::Yes, (1, 1, 1)) } else { (MayRun::NobodyKnows, (0, 0, 1)) });
    }
}
/// It has ended as far as its own record says, and that of its end is one of a newer core.
#[test]
fn an_unreadable_to_end_row_keeps_may_run_unknown_even_when_starts_is_over() {
    let mut desk = desk();
    desk.does(|cx| cx.model[Probe].set("keeps", "1"));
    let child = begins(&mut desk, 1, plan(Speaker::Script)).unwrap();
    desk.holder_dies();
    desk.attaches();
    assert_eq!(may_run(desk.model(), child), MayRun::NobodyKnows);
    desk.there.0.borrow_mut().store.insert(("to_end".into(), child.get().to_string()), r#"{"ghost":1}"#.into());
    desk.restart(Ends::Killed);
    assert_eq!(may_run(desk.model(), child), MayRun::NobodyKnows);
}
/// `Gone` says that there is none any more, and not that the work of ending it is done: its holder may still have to say so.
#[test]
fn gone_is_said_once_and_only_when_there_is_none() {
    for (ends_it, keeps) in [(true, true), (true, false), (false, true)] {
        let mut desk = desk();
        desk.does(|cx| cx.model[Probe].set("keeps", "1"));
        let child = running(&mut desk, 1, Speaker::Script);
        let gone = |desk: &Desk| desk.model()[Probe].live("gone").map_or(0, |all| all.lines().count());
        if ends_it {
            if keeps {
                desk.does(|cx| end(cx, child))
            } else {
                closes(&mut desk, 1, child)
            }
            desk.later(Duration::from_secs(10));
            desk.works("End(");
            assert_eq!(gone(&desk), usize::from(!keeps), "it is ended, and its holder hasn't said so");
        }
        assert_eq!(gone(&desk) > 0, may_run(desk.model(), child) == MayRun::No);
        if keeps {
            desk.holder(|holder| vec![if ends_it { holder.says(child) } else { holder.ends(child, Some(0)) }]);
        }
        assert_eq!((gone(&desk), may_run(desk.model(), child)), (1, MayRun::No));
        closes(&mut desk, 1, child);
        desk.holder(|holder| holder.reads_all());
        desk.later(Duration::from_secs(60));
        assert_eq!(gone(&desk), 1, "it is said once");
    }
}
/// The same, and the holder dies before it has read that it is to let go of that one. Nobody else would ever end it.
#[test]
fn a_restored_store_still_writes_down_and_ends_unowned_children_if_the_holder_dies() {
    let mut desk = desk();
    let _one = running(&mut desk, 1, Speaker::Script);
    let old = desk.there.0.borrow().store.clone();
    let two = running(&mut desk, 2, Speaker::Script);
    let ran = last(&desk).1;
    desk.there.0.borrow_mut().store = old;
    desk.restart(Ends::Killed);
    knows(&mut desk);
    desk.attaches();
    desk.holder_dies();
    assert!(desk.there.0.borrow().holder.is_there(ran));
    assert!(is_written(&desk, two));
    desk.attaches();
    desk.later(Duration::from_secs(10));
    desk.works(&format!("End({ran:?})"));
    assert!(!desk.there.0.borrow().holder.is_there(ran));
    let three = begins(&mut desk, 2, plan(Speaker::Script)).unwrap();
    assert!(three != two && agents(desk.model()).is_empty(), "nothing new gets its name, and it is no agent's");
}
/// One that hasn't begun is written down like that, too, and a service isn't: whoever wants that one finds it by its lock.
#[test]
fn what_no_start_names_is_written_down_but_for_a_service() {
    let service = Role::Service(Service { log: "/tmp/log".into(), run_lock: "/tmp/lock".into(), spec: "web".into() });
    for (role, is_said, is_one) in [(Role::Stdio, true, true), (Role::Stdio, false, true), (service, true, false)] {
        let mut desk = desk();
        let old = desk.there.0.borrow().store.clone();
        let child = begins(&mut desk, 1, LaunchPlan { role, ..plan(Speaker::Script) }).unwrap();
        desk.holder(|holder| holder.reads().unwrap());
        desk.there.0.borrow_mut().holder.begins(child);
        if is_said {
            desk.there.0.borrow_mut().holder.says(child);
        }
        desk.there.0.borrow_mut().store = old;
        desk.restart(Ends::Killed);
        desk.attaches();
        assert_eq!((may_run(desk.model(), child), is_written(&desk, child)), if is_one { (MayRun::Yes, true) } else { (MayRun::No, false) });
        desk.holder(|holder| holder.reads_all());
        assert_eq!((desk.there.0.borrow().holder.ran[0].runs, &*desk.there.0.borrow().holder.forgot), (false, &[child][..]));
        assert!(!is_one || is_written(&desk, child), "its holder needs its time to end it");
    }
}
/// It ends, and its owner keeps the record and the screen. Whoever waits to start another one needs no more than `Over`.
#[test]
fn a_program_is_ended_and_its_owner_keeps_what_it_printed() {
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Way {
        Runs,
        NoLink,
        StartsYet,
        NeverRuns,
        EndsItselfMeanwhile,
    }
    use Way::*;
    for way in [Runs, NoLink, StartsYet, NeverRuns, EndsItselfMeanwhile] {
        let mut desk = desk();
        desk.does(|cx| cx.model[Probe].set("keeps", "1"));
        let has_begun = !matches!(way, StartsYet | NeverRuns);
        let child = if has_begun { running(&mut desk, 1, Speaker::Script) } else { begins(&mut desk, 1, plan(Speaker::Script)).unwrap() };
        desk.does(|cx| end(cx, child));
        if !has_begun {
            desk.later(Duration::from_secs(60));
            assert_eq!(ending(&desk), (0, 0, 1), "nothing is ended by a guess");
            desk.holder(|holder| holder.reads_all());
            desk.holder(|holder| vec![if way == NeverRuns { holder.fails(child, At::Program, 2) } else { holder.starts(child) }]);
        }
        if way == NeverRuns {
            assert_eq!((heard(&mut desk), may_run(desk.model(), child), ending(&desk)), (vec![says(child, "failed not_found")], MayRun::No, (0, 0, 0)));
            continue;
        }
        if way == NoLink {
            desk.cuts(0);
        }
        heard(&mut desk);
        desk.later(Duration::ZERO);
        assert_eq!((ending(&desk), may_run(desk.model(), child)), ((1, 1, 1), MayRun::Yes), "{way:?}");
        if way == EndsItselfMeanwhile {
            desk.holder(|holder| vec![holder.ends(child, None)]);
            assert_eq!((heard(&mut desk), may_run(desk.model(), child)), (vec![says(child, "over None")], MayRun::No));
            desk.there.0.borrow_mut().cant_tell = true;
        }
        desk.works("End(");
        match way {
            NoLink => {
                desk.there.0.borrow_mut().holder.says(child); // (the list has it as the holder saw it last)
                desk.attaches();
            }
            EndsItselfMeanwhile => {}
            _ => desk.holder(|holder| vec![holder.says(child)]),
        }
        desk.later(Duration::from_secs(60));
        let world = desk.there.0.borrow();
        assert!(!world.holder.ran[0].runs || way == EndsItselfMeanwhile);
        assert!(world.holder.over().contains(&child) && desk.model()[Launches].get(child).is_some_and(|it| matches!(it.how, How::Over(_))), "its owner keeps it: {way:?}");
        drop(world);
        assert_eq!((may_run(desk.model(), child), ending(&desk)), (MayRun::No, (1, 0, 0)), "{way:?}");
    }
}
/// An older core can't read what a newer one has written down of it. So it can't tell, as long as the holder has it and doesn't say that
/// it is over. Of one that nobody has any more, nobody ever will.
#[test]
fn of_a_record_that_cant_be_read_nobody_knows() {
    let mut desk = desk();
    let children = [1, 2].map(|n| running(&mut desk, n, Speaker::Script));
    closes(&mut desk, 2, children[1]);
    for (table, child) in [("starts", children[0]), ("to_end", children[1])] {
        desk.there.0.borrow_mut().store.insert((table.into(), child.get().to_string()), r#"{"ghost":1}"#.into());
    }
    desk.restart(Ends::Killed);
    assert_eq!(children.map(|child| is_lost(desk.model(), child)), [false; 2], "no holder has said what it has");
    desk.attaches();
    desk.does(|cx| given_up(cx, ChildKey::new(77).unwrap()));
    assert_eq!(children.map(|child| (may_run(desk.model(), child), is_lost(desk.model(), child))), [(MayRun::NobodyKnows, false), (MayRun::NobodyKnows, true)]);
    desk.does(|cx| given_up(cx, children[1]));
    desk.holder(|holder| holder.reads_all());
    assert_eq!(children.map(|child| (may_run(desk.model(), child), is_written(&desk, child))), [(MayRun::NobodyKnows, true), (MayRun::No, false)]);
    let gone = |desk: &Desk| gone(desk.model()).filter(|child| *child == children[0]).count();
    for _ in 0..2 {
        // (its record stays, for the core that can read it)
        if desk.there.0.borrow().holder.running().contains(&children[0]) {
            desk.holder(|holder| vec![holder.ends(children[0], Some(0))]);
        }
        assert_eq!((may_run(desk.model(), children[0]), gone(&desk), is_written(&desk, children[0])), (MayRun::No, 1, true));
        desk.cuts(0);
        desk.attaches();
    }
}
/// Its holder says for certain that it never ran, whoever can read what was written down of it: while the core listens, or in a list.
#[test]
fn what_never_ran_is_in_no_doubt_though_nobody_can_read_its_record() {
    for in_a_list in [false, true] {
        let mut desk = desk();
        let child = begins(&mut desk, 1, plan(Speaker::Script)).unwrap();
        desk.holder(|holder| holder.reads_all());
        desk.there.0.borrow_mut().store.insert(("starts".into(), child.get().to_string()), r#"{"ghost":1}"#.into());
        desk.restart(Ends::Killed);
        if in_a_list {
            desk.there.0.borrow_mut().holder.fails(child, At::Program, 2);
            desk.attaches();
        } else {
            desk.attaches();
            assert_eq!(may_run(desk.model(), child), MayRun::NobodyKnows);
            desk.holder(|holder| vec![holder.fails(child, At::Program, 2)]);
        }
        assert_eq!(may_run(desk.model(), child), MayRun::No, "in a list: {in_a_list}");
    }
}
/// How many jobs that end a program have begun, how many of them aren't over, and how many programs are still to be ended.
fn ending(desk: &Desk) -> (usize, usize, usize) {
    let world = desk.there.0.borrow();
    let jobs = world.jobs.values().filter(|job| format!("{job:?}").starts_with("End("));
    (world.trail.iter().filter(|it| it.starts_with("start End(")).count(), jobs.count(), world.store.keys().filter(|(table, _)| table == "to_end").count())
}
/// It hangs a terminal up, and kills what is there 5 s later. Whoever looks before that would be in its way. The next core
/// can't know since when the holder is at it, and gives it all of its time.
#[test]
fn the_holder_has_its_time_to_end_a_program() {
    for (core_dies, hears_it) in [(true, false), (false, false), (false, true)] {
        let mut desk = desk();
        let child = running(&mut desk, 1, Speaker::Script);
        closes(&mut desk, 1, child);
        if hears_it {
            desk.holder(|holder| holder.reads_all());
        }
        if core_dies {
            desk.later(Duration::from_secs(9));
            desk.restart(Ends::Killed);
        }
        desk.later(Duration::from_millis(9_999));
        assert_eq!(ending(&desk), (0, 0, 1), "the core died: {core_dies}");
        desk.later(Duration::from_millis(1));
        assert_eq!(ending(&desk), (1, 1, 1), "the core died: {core_dies}");
        desk.works("End(");
        assert_eq!((ending(&desk), desk.there.0.borrow().holder.ran[0].runs), ((1, 0, 0), false), "whoever ended it");
    }
}
/// However long it has to wait for a place.
#[test]
fn a_program_is_ended_by_one_worker_at_a_time() {
    let mut desk = desk();
    running(&mut desk, 1, Speaker::Script);
    let mut window = desk.window();
    (0..crate::limits::workers(Pool::Programs).0).for_each(|n| _ = desk.runs(&mut window, &format!("act other {n}")));
    desk.holder_dies();
    desk.attaches();
    desk.later(Duration::from_secs(29));
    assert_eq!(ending(&desk), (0, 0, 1), "every place is taken");
    (0..2).for_each(|n| desk.works(&format!("Acts(\"other {n}\")")));
    desk.later(Duration::from_secs(2));
    assert_eq!(ending(&desk), (1, 1, 1));
}
/// The system doesn't say whether it is there, or nobody has a place for the work. So it is still to be ended.
#[test]
fn a_program_is_to_be_ended_until_it_is_surely_gone() {
    for has_room in [true, false] {
        let mut desk = desk();
        running(&mut desk, 1, Speaker::Script);
        if has_room {
            desk.there.0.borrow_mut().cant_tell = true;
        } else {
            let (places, queue) = crate::limits::workers(Pool::Programs);
            desk.does(|cx| (0..places + queue).for_each(|n| crate::probe::begin(cx, &format!("other {n}"), "").unwrap()));
        }
        desk.holder_dies();
        desk.attaches();
        desk.later(Duration::ZERO);
        if has_room {
            desk.works("End(");
        }
        let begun = usize::from(has_room);
        assert_eq!(ending(&desk), (begun, 0, 1));
        desk.there.0.borrow_mut().cant_tell = false;
        while !desk.there.0.borrow().jobs.is_empty() {
            desk.works("Acts(");
        }
        desk.later(Duration::from_millis(29_999));
        assert_eq!(ending(&desk), (begun, 0, 1), "not again and again");
        desk.later(Duration::from_millis(1));
        desk.works("End(");
        assert_eq!((ending(&desk), desk.there.0.borrow().holder.ran[0].runs), ((begun + 1, 0, 0), false));
    }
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
    assert_eq!(desk.model()[Probe].row("said"), Some("/home/ada/bin/pi --key an argument's secret"));
    assert_eq!((desk.there.0.borrow().holder.unread(), left(&desk)), (0, (0, 0)));
}
#[derive(Debug, Clone, PartialEq)]
struct Said;
impl Step for Said {
    type Came = Looked;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Looked, Refusal>) -> Outcome<Done> {
        cx.model[Probe].set("said", &String::from_utf8(came?.out).unwrap());
        Ok(Done {}.into())
    }
}
impl Unasked for Said {
    fn still(&self, _: &Cx<'_>) -> bool {
        true
    }
}

#[test]
fn a_launch_too_large_for_the_wire_fails_before_the_old_one_ends() {
    let mut desk = desk();
    let speaker = Speaker::Agent(AgentId::here(AGENT));
    let old = running(&mut desk, 1, speaker);
    let large = || LaunchPlan { spec: Spec { env: Env { is_for: For::User, sets: [("A".to_string(), Some("x".repeat(deckhand_holder_wire::limits::DATA_MAX)))].into() }, ..spec() }, ..plan(speaker) };
    let before = desk.tries(|cx| could(cx, large())).unwrap_err();
    let actual = begins(&mut desk, 2, large()).unwrap_err();
    assert_eq!((before.code(), actual.code()), (ErrorCode::TooLarge, ErrorCode::TooLarge));
    assert_eq!(may_run(desk.model(), old), MayRun::Yes);
}

#[test]
fn an_unreadable_to_end_row_never_blocks_attach_or_locks_a_dead_program() {
    let mut desk = desk();
    let child = running(&mut desk, 1, Speaker::Script);
    desk.there.0.borrow_mut().store.insert(("to_end".into(), child.get().to_string()), r#"{"ghost":1}"#.into());
    desk.restart(Ends::Killed);
    desk.there.0.borrow_mut().holder.dies();
    desk.attaches();
    assert!(desk.model()[Terminals].holder().is_some(), "attach must not be undone by an unreadable to_end row");
    assert_eq!(may_run(desk.model(), child), MayRun::NobodyKnows);
    desk.does(|cx| given_up(cx, child));
    assert_eq!(may_run(desk.model(), child), MayRun::No);
}

#[test]
fn an_unreadable_starts_row_with_not_said_to_end_is_not_stuck_running() {
    let mut desk = desk();
    let child = begins(&mut desk, 1, plan(Speaker::Script)).unwrap();
    desk.holder(|holder| holder.reads().unwrap());
    desk.does(|cx| end(cx, child));
    desk.there.0.borrow_mut().store.insert(("starts".into(), child.get().to_string()), r#"{"ghost":1}"#.into());
    desk.restart(Ends::Killed);
    desk.attaches();
    desk.holder(|holder| holder.reads_all());
    if desk.there.0.borrow().holder.starting().contains(&child) {
        desk.holder(|holder| vec![holder.starts(child)]);
        desk.later(Duration::from_secs(10));
        desk.works("End(");
    }
    desk.later(Duration::from_secs(60));
    desk.holder(|holder| holder.reads_all());
    assert_eq!(may_run(desk.model(), child), MayRun::NobodyKnows);
}

#[test]
fn unreadable_is_not_ownerless_when_the_holder_lists_a_starting_child() {
    let mut desk = desk();
    let child = begins(&mut desk, 1, plan(Speaker::Script)).unwrap();
    desk.holder(|holder| holder.reads().unwrap());
    desk.does(|cx| end(cx, child));
    desk.there.0.borrow_mut().store.insert(("starts".into(), child.get().to_string()), r#"{"ghost":1}"#.into());
    desk.restart(Ends::Killed);
    desk.attaches();

    assert_eq!(may_run(desk.model(), child), MayRun::NobodyKnows);
    assert!(!desk.there.0.borrow().holder.on_its_way().contains(&Asked::Release(child)));
    desk.holder(|holder| holder.reads_all());
    assert!(desk.there.0.borrow().holder.starting().contains(&child));
    desk.holder(|holder| vec![holder.starts(child)]);
    desk.later(Duration::from_secs(10));
    desk.works("End(");
    assert_eq!(may_run(desk.model(), child), MayRun::NobodyKnows);
    desk.does(|cx| given_up(cx, child));
    assert_eq!(may_run(desk.model(), child), MayRun::No);
}

/// Whoever goes on beside it doesn't keep it from ending.
#[test]
fn what_a_worker_is_to_end_is_not_lost() {
    let mut desk = desk();
    let child = running(&mut desk, 1, Speaker::Script);
    desk.does(|cx| end(cx, child));
    desk.there.0.borrow_mut().store.insert(("starts".into(), child.get().to_string()), r#"{"ghost":1}"#.into());
    desk.restart(Ends::Killed);
    desk.there.0.borrow_mut().holder.dies();
    desk.attaches();
    assert_eq!((may_run(desk.model(), child), is_lost(desk.model(), child)), (MayRun::NobodyKnows, false));
    desk.later(Duration::from_secs(10));
    desk.works("End(");
    assert_eq!((may_run(desk.model(), child), is_lost(desk.model(), child)), (MayRun::NobodyKnows, true));
    desk.does(|cx| given_up(cx, child));
    assert_eq!(may_run(desk.model(), child), MayRun::No);
}

#[test]
fn a_lost_release_of_an_ended_or_failed_child_does_not_repeat_gone() {
    for failed in [false, true] {
        let mut desk = desk();
        let child = begins(&mut desk, 1, plan(Speaker::Script)).unwrap();
        desk.holder(|holder| holder.reads_all());
        if failed {
            desk.holder(|holder| vec![holder.fails(child, At::Program, 2)]);
        } else {
            desk.holder(|holder| vec![holder.starts(child)]);
            desk.holder(|holder| vec![holder.ends(child, Some(0))]);
        }
        let count = |desk: &Desk| gone(desk.model()).filter(|key| *key == child).count();
        assert_eq!(count(&desk), 1);
        assert!(desk.there.0.borrow().holder.on_its_way().contains(&Asked::Release(child)));
        desk.cuts(0);
        desk.attaches();
        assert_eq!(may_run(desk.model(), child), MayRun::No);
        assert_eq!(count(&desk), 1, "failed: {failed}");
        desk.holder(|holder| holder.reads_all());
        assert_eq!(count(&desk), 1);
    }
}
