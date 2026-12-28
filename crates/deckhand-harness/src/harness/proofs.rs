//! What a wish comes to, judged by what the session holder was asked, what is stored, and who is refused.

mod chosen;
mod desk;
mod finds;
mod given;
mod install;
mod login;
mod orders;
mod picks;
mod rules;
mod signed;
mod texts;

use std::time::Duration;

use deckhand_holder_wire::{
    ChildKey,
    launch::{Launch, Size},
};
use deckhand_protocol::{
    activity::{ActivityState, Outcome, Seen},
    agent::{Confinement, ConversationFact},
    caller::{AgentRole, Caller, Placement},
    error::{Detail, ErrorCode, Refusal},
    id::{ConversationId, ProjectId, SandboxId, SessionId, TabId},
    policy::{Bounds, Reach},
    text::{Line, Text, Wall},
    version::Release,
};

use super::{
    find::{Places, Shell},
    scripted::told,
    *,
};
use crate::{
    activity::{Account, Title, testing::ENDED_AGENTS_KEPT_MAX},
    engine::{
        io::Work,
        testing::{Ends, a_worker, disk::Disk, holder::Asked, probe::Probe},
    },
    launch::{
        Launches, MayRun, Owner,
        testing::{self, closes as lets_go},
    },
    model::place::{Place, Words},
    policy::{self, StartedBy},
    workspace::WorksIn,
};
use desk::Desk;

fn agent(n: u64) -> AgentId {
    AgentId::here(n)
}
fn place(path: &str) -> Place {
    Place::new(path).unwrap()
}
fn talk(name: &str) -> ConversationId {
    ConversationId::named(name).unwrap()
}
fn goes_on(name: &str) -> Talk {
    Talk::GoesOn { conversation: talk(name), began: None, or_new: false }
}
fn line(text: &str) -> Line {
    Line::new(text).unwrap()
}
const SIZE: Size = Size { columns: 80, rows: 24, width: 0, height: 0 };

/// Agent `n`, in the tab of that number. Nobody could be asked about it.
fn wish(n: u64, talk: Talk) -> Wish {
    Wish {
        agent: agent(n),
        owner: Owner::Tab(TabId::here(n)),
        session: Some(SessionId::here(n)),
        harness: "scripted".parse().unwrap(),
        by: StartedBy::User { role: AgentRole::TabAgent, asked: None },
        by_hand: false,
        gives_flags: false,
        unwatched: false,
        use_default_for_now: false,
        warned: vec![],
        project: Some(ProjectId::here(1)),
        folder: place("/w/site"),
        placement: Placement::Host,
        title: None,
        talk,
        atlas: None,
        anew: false,
        chosen: Chosen::default(),
        picked: None,
        prompt: None,
        tools: vec![],
        size: Some(SIZE),
    }
}
/// This release of the program is there, and so is every conversation.
fn saw(major: u32, wish: &Wish) -> Saw {
    let is = Disk::default();
    is.put("/w/program", "");
    let is = is.thing("/w/program").unwrap().id;
    let program = Program { at: place("/home/ada/bin/scripted"), is, version: Some(Release { major, minor: 0, patch: 0 }) };
    let them = match &wish.talk {
        Talk::New => vec![],
        Talk::GoesOn { conversation, .. } | Talk::CopyOf(conversation) => vec![Conversation { conversation: conversation.clone(), folder: None, began: None, file: None }],
    };
    Saw { prepared: None, resolved_home: None, looked: looked(wish), program: Sought::There(program), conversation: Some(Found { them, whole: Ok(()) }), works_in: WorksIn::named(&wish.folder) }
}
fn looked(wish: &Wish) -> Looks {
    let conversation = if let Talk::GoesOn { conversation, .. } | Talk::CopyOf(conversation) = &wish.talk { Some(conversation.clone()) } else { None };
    let harness: &'static dyn Harness = match wish.harness.as_str() {
        "silent" => &scripted::SILENT,
        "shares" => &scripted::SHARES,
        _ => &scripted::NAMES,
    };
    let setup = crate::engine::testing::setup();
    Looks {
        harness,
        data: setup.data,
        installed: setup.installed,
        home: place(&format!("/home/ada/.{}", wish.harness)),
        resolve_home: false,
        sure: None,
        source: None,
        preparation: None,
        retained: None,
        conversation,
        folder: wish.folder.clone(),
        or_new: matches!(wish.talk, Talk::GoesOn { or_new: true, .. }),
        places: Places::by(0, "bin:/home/ada/bin:/usr/bin", &place("/home/ada"), |_| None, harness.facts()),
        shell: Shell::HasNone,
        mcp: None,
        own: None,
    }
}
/// The same, and it was looked for just now.
fn now(cx: &Cx<'_>, it: &Wish, saw: &Saw) -> Saw {
    let own = cx.model[Harnesses].started.get(&it.agent).and_then(started::Row::last).map(|its| (its.child, its.conversation.clone()));
    let account = adapter::of(cx.model, &it.harness).and_then(|harness| choices::account(cx.model, it, harness)).ok().flatten();
    let (home, sure) = account.map_or((saw.looked.home.clone(), None), |it| (it.account.folder, it.sure));
    Saw { looked: Looks { own, home, sure, ..saw.looked.clone() }, ..saw.clone() }
}
fn again(cx: &mut Cx<'_>, it: &Wish) -> Result<Option<ChildKey>, Refusal> {
    let saw = now(cx, it, &saw(2, it));
    restarts(cx, it, &saw)
}

/// A core with a link to its holder, which knows the user's environment.
fn desk() -> Desk {
    let mut desk = Desk::new();
    desk.attaches();
    knows(&mut desk);
    desk.does(|cx| cx.model[Probe].set("keeps", "1"));
    desk
}
fn knows(desk: &mut Desk) {
    let users = [("HOME", "/home/ada"), ("PATH", "bin:/home/ada/bin:/usr/bin"), ("EDITOR", "vi")];
    desk.does(|cx| {
        launch::users_environment(cx, users.map(|(name, is)| (name.into(), is.into())).into());
        accounts::anew(cx);
    });
    while desk.is_at_work("Scans(") {
        desk.works("Scans(");
    }
}
/// As a command does it, in one unit. (`probe` has the program: `child.N` of a tab, or `next.N` of one that takes its place.)
fn starts_as(desk: &mut Desk, wish: &Wish, saw: &Saw) -> Result<Begun, Refusal> {
    let whose = match &wish.owner {
        Owner::Tab(tab) => tab.local.to_string(),
        Owner::Agent(agent) => format!("agent-{}", agent.local),
        other => panic!("no test has one for {other:?}"),
    };
    desk.tries(|cx| {
        let saw = now(cx, wish, saw);
        let begun = start(cx, wish, &saw)?;
        let row = if cx.model[Probe].row(&format!("child.{whose}")).is_some() { "next" } else { "child" };
        cx.model[Probe].set(&format!("{row}.{whose}"), &begun.child.get().to_string());
        cx.model[Probe].set(&format!("agent.{whose}"), &wish.agent.local.to_string());
        Ok(begun)
    })
}
fn starts(desk: &mut Desk, wish: &Wish) -> Result<Begun, Refusal> {
    starts_as(desk, wish, &saw(2, wish))
}
/// The same, and its program runs.
fn runs(desk: &mut Desk, wish: &Wish) -> ChildKey {
    let child = starts(desk, wish).unwrap().child;
    begins(desk, child);
    child
}
fn begins(desk: &mut Desk, child: ChildKey) {
    desk.holder(|holder| holder.reads_all());
    desk.holder(|holder| vec![holder.starts(child)]);
}
fn ends(desk: &mut Desk, child: ChildKey) {
    desk.holder(|holder| vec![holder.ends(child, Some(0))]);
}
/// The tab goes, with its agent and its program.
fn closes(desk: &mut Desk, n: u64) {
    desk.does(|cx| {
        lets_go(cx, &format!("child.{n}"));
        activity::forgotten(cx, agent(n));
    });
}
/// The integration of agent `n` names the conversation that it is in.
fn says(desk: &mut Desk, n: u64, child: ChildKey, name: &str) {
    let conversation = Some(ConversationFact { conversation: talk(name), file: None, folder: None, resumed: Some(true), permission_mode: None, position: None });
    let seen = Seen { began: None, conversation, facts: vec![] };
    desk.does(|cx| drop(activity::saw(cx, agent(n), child, seen).unwrap()));
}
fn last(desk: &Desk) -> Launch {
    let world = desk.there.0.borrow();
    world.holder.ran.last().unwrap().launch.clone()
}
fn code<T>(came: &Result<T, Refusal>) -> Option<ErrorCode> {
    came.as_ref().err().map(Refusal::code)
}
/// Of what it runs with, or is to run with.
fn has_row(desk: &Desk, n: u64) -> bool {
    desk.model()[Harnesses].started.get(&agent(n)).is_some()
}

/// Everything about it is wrong. It hears of one thing after the other, in the order that `start.rs` says, and until the last is
/// mended nothing has begun.
#[test]
fn a_wish_is_refused_before_anything_of_it_has_begun() {
    let mut desk = Desk::new();
    let other = {
        desk.attaches();
        knows(&mut desk);
        desk.does(|cx| cx.model[Probe].set("keeps", "1"));
        runs(&mut desk, &wish(1, goes_on("taken")))
    };
    desk.cuts(0);
    let mut it = wish(2, goes_on("taken"));
    it.by = StartedBy::Agent { agent: agent(9), place: Reach::OwnSession, beside: false, for_job: false, asked: None };
    it.chosen = Chosen { thinking: Some(line("high")), account: Some("work".parse().unwrap()), flags: vec!["--fast".into(), "--go-on=a secret".into()], ..Chosen::default() };
    it.tools = ["deckhand_ask", "bg_control", "bg_shell", "its_own"].map(line).into();
    let mut seen = Saw {
        resolved_home: None,
        looked: looked(&it),
        prepared: None,
        program: Sought::Unsure(Refusal::new(ErrorCode::Busy, "Not everywhere.")),
        conversation: Some(Found { them: vec![], whole: Err(Refusal::new(ErrorCode::NoAccess, "It can't be read.")) }),
        works_in: WorksIn::named(&it.folder),
    };
    (it.harness, it.placement) = ("gemini".parse().unwrap(), Placement::Sandbox(SandboxId::new(1u64)));
    let old = |major| if let Sought::There(program) = saw(major, &wish(2, Talk::New)).program { Sought::There(program) } else { unreachable!() };

    type Mend<'a> = Box<dyn Fn(&mut Wish, &mut Saw) + 'a>;
    // (what it hears, whether that is known before anybody looks at the disk, and what is mended then)
    let steps: Vec<(ErrorCode, bool, &str, Mend<'_>)> = vec![
        (ErrorCode::Unsupported, true, "gemini", Box::new(|it, _| it.harness = "scripted".parse().unwrap())),
        (ErrorCode::NoSandbox, true, "sandbox", Box::new(|it, _| it.placement = Placement::Host)),
        (ErrorCode::Unsupported, true, "always thinks the same", Box::new(|it, _| it.chosen.thinking = None)),
        (ErrorCode::BadArguments, true, "`--go-on`", Box::new(|it, _| it.chosen.flags.truncate(1))),
        (ErrorCode::NotFound, true, "work", Box::new(|it, _| it.chosen.account = None)),
        (ErrorCode::StillRunning, true, "another tab", Box::new(|it, _| it.talk = goes_on("mine"))),
        (ErrorCode::Stale, false, "something else than what was looked for", Box::new(|it, seen| seen.looked = looked(it))),
        (ErrorCode::Busy, false, "Not everywhere", Box::new(|_, seen| seen.program = Sought::NotThere)),
        (ErrorCode::NotInstalled, false, "isn't installed", Box::new(|_, seen| seen.program = old(0))),
        (ErrorCode::NotInstalled, false, "0.0.0 is too old: Deckhand can start 1.0.0", Box::new(|_, seen| seen.program = old(2))),
        (ErrorCode::NoAccess, false, "can't be read", Box::new(|_, seen| seen.conversation.as_mut().unwrap().whole = Ok(()))),
        (ErrorCode::Gone, false, "isn't there any more", Box::new(|it, seen| *seen = saw(2, it))),
        (ErrorCode::GivenLess, false, "may not start one there", Box::new(|it, _| it.by = StartedBy::User { role: AgentRole::TabAgent, asked: None })),
        (ErrorCode::MissingTools, false, "doesn't have bg_shell, bg_control.", Box::new(|it, _| it.tools.retain(|tool| tool.as_str().contains('_') && !tool.as_str().starts_with("bg")))),
        (ErrorCode::Busy, false, "can't start one just now", Box::new(|_, _| {})),
    ];
    for (why, is_known, words, mend) in steps {
        let before = desk.there.0.borrow().store.clone();
        let mut early = None;
        desk.does(|cx| early = looks(cx, &it).err());
        let refused = starts_as(&mut desk, &it, &seen).unwrap_err();
        assert_eq!((refused.code(), refused.message().contains(words)), (why, true), "{words}: {refused:?}");
        assert_eq!(early.map(|early| early.to_string()), is_known.then(|| refused.to_string()), "{words}: before anybody looks");
        assert!(!refused.message().contains("secret"), "{refused:?}");
        if why == ErrorCode::StillRunning {
            let Some(Detail::Held(held)) = refused.detail() else { panic!("{refused:?}") };
            assert_eq!((held.agent, held.tab), (agent(1), Some(TabId::here(1))), "its tab is named, to go there");
        }
        assert!(desk.there.0.borrow().store == before && !has_row(&desk, 2), "{words}: something is left of it");
        mend(&mut it, &mut seen);
    }
    desk.attaches();
    assert!(starts_as(&mut desk, &it, &seen).is_ok());
    assert_eq!(launch::may_run(desk.model(), other), MayRun::Yes);
}

/// One unit: its rights, its record, its program, and what that was started with.
#[test]
fn a_wish_becomes_a_program_that_is_known_everywhere() {
    let mut desk = desk();
    let parent = runs(&mut desk, &wish(1, Talk::New));
    let mut it = wish(2, Talk::New);
    it.by = StartedBy::Agent { agent: agent(1), place: Reach::SameProject, beside: true, for_job: false, asked: None };
    it.title = Some(Title { text: Words::new("The site"), by_user: true });
    it.chosen = Chosen { model: Some(line("large")), flags: vec!["--ask-nothing".into()], ..Chosen::default() };
    it.prompt = Some(Text::new("Build it").unwrap());
    it.by_hand = true;
    let begun = starts(&mut desk, &it).unwrap();
    assert_eq!((begun.warnings.len(), &begun.prompt), (0, &None));
    desk.holder(|holder| holder.reads_all());
    desk.holder(|holder| vec![holder.starts(begun.child)]);

    let row = started(desk.model(), agent(2)).unwrap().clone();
    let is_called = row.conversation.clone().unwrap().local.as_str().to_string();
    let is_uuid = is_called.split('-').map(str::len).eq([8, 4, 4, 4, 12]) && is_called.as_bytes()[14] == b'4' && b"89ab".contains(&is_called.as_bytes()[19]);
    assert!(is_uuid && is_called.bytes().all(|it| it == b'-' || it.is_ascii_hexdigit()), "{is_called}");
    let launch = last(&desk);
    assert_eq!(launch.argv, ["/home/ada/bin/scripted", "--new", &is_called, "--model", "large", "--ask-nothing", "Build it"]);
    assert_eq!((&*launch.cwd, launch.role), ("/w/site", deckhand_holder_wire::launch::Role::Terminal(SIZE)));
    assert!(!launch.env.iter().any(|it| it.starts_with("SCRIPTED_HOME=")), "without an account it isn't set");
    assert_eq!((row.child, row.terminal, row.folder), (begun.child, true, place("/w/site")));
    let model = desk.model();
    assert_eq!(policy::rights_of(model, &agent(2)).map(|rights| rights.role), Some(AgentRole::TabAgent));
    assert_eq!(policy::origin(model, &agent(2)).unwrap().confinement, Confinement::None);
    // What it was started with is written nowhere where somebody would read it.
    assert!(!format!("{:?} {:?}", started(model, agent(2)), it).contains("ask-nothing"));
    // Its first hook says that it is there, and not yet that it is at its prompt.
    says(&mut desk, 2, begun.child, &is_called);
    let (does, _) = activity::does(desk.model(), agent(2)).unwrap();
    assert!(matches!(does, ActivityState::Working(_)), "it was given a prompt: {does:?}");

    // It goes on: the same agent, still its parent's, and called as before.
    ends(&mut desk, begun.child);
    let chosen = Chosen { flags: vec!["--ask-nothing".into()], ..Chosen::default() };
    let again = Wish { title: None, prompt: None, chosen, by_hand: false, talk: goes_on(&is_called), by: StartedBy::User { role: AgentRole::TabAgent, asked: None }, ..it };
    let next = runs(&mut desk, &again);
    assert_eq!(last(&desk).argv, ["/home/ada/bin/scripted", "--go-on", &is_called, "--model", "large", "--ask-nothing"], "what it had stays its own");
    let mut title = None;
    desk.does(|cx| activity::known(cx, agent(2), |its| title = its.title.clone()));
    assert_eq!(title.map(|title| title.text.told().to_string()), Some("The site".into()));
    let StartedBy::Agent { agent: whose, .. } = policy::origin(desk.model(), &agent(2)).unwrap().by else { panic!("it isn't its parent's any more") };
    assert_eq!((whose, started(desk.model(), agent(2)).unwrap().child), (agent(1), next));
    assert_eq!(launch::may_run(desk.model(), parent), MayRun::Yes);
}

/// It never has more than whoever starts it, and one that can't be held to that isn't started.
#[test]
fn a_harness_that_cant_be_kept_to_less_isnt_started_with_less() {
    let mut desk = desk();
    runs(&mut desk, &wish(1, Talk::New));
    let child_of = |harness: &str, parent, asked: Bounds| Wish {
        harness: harness.parse().unwrap(),
        by: StartedBy::Agent { agent: agent(parent), place: Reach::SameProject, beside: false, for_job: false, asked: Some(Box::new(asked)) },
        ..wish(2, Talk::New)
    };
    let (all, reads) = (Bounds::none(), Bounds { confinement: Confinement::ReadOnly, ..Bounds::none() });
    let no_shell = Bounds { shell: false, ..Bounds::none() };
    for asked in [&reads, &no_shell] {
        let it = child_of("silent", 1, asked.clone());
        assert_eq!(code(&starts(&mut desk, &it)), Some(ErrorCode::CantNarrow));
    }
    runs(&mut desk, &child_of("scripted", 1, reads));
    assert!(last(&desk).argv.contains(&"--read-only".into()));
    assert_eq!(policy::origin(desk.model(), &agent(2)).unwrap().confinement, Confinement::ReadOnly);
    // Whoever that one starts can't write either, though nobody asked for less.
    for (harness, is) in [("silent", Some(ErrorCode::CantNarrow)), ("scripted", None)] {
        let it = Wish { agent: agent(3), owner: Owner::Tab(TabId::here(3)), ..child_of(harness, 2, all.clone()) };
        assert_eq!(code(&starts(&mut desk, &it)), is, "{harness}");
    }
    // Whoever has it go on, it stays the child of that one.
    let old = started(desk.model(), agent(2)).unwrap().child;
    ends(&mut desk, old);
    runs(&mut desk, &wish(2, goes_on("one")));
    assert!(last(&desk).argv.contains(&"--read-only".into()), "the user has it go on, and it can write now");
}

/// What an adapter says is compared: only what is as strict as it was to be will do. Nobody is held by what nobody knows.
#[test]
fn a_program_is_confined_as_it_was_to_be_or_more() {
    use Confinement::{None, NotKnown, ReadOnly, Sandboxed};
    let mut desk = desk();
    runs(&mut desk, &wish(1, Talk::New));
    let mut n = 1;
    for (asked, enough) in [(None, &[None, Sandboxed, ReadOnly, NotKnown][..]), (Sandboxed, &[Sandboxed, ReadOnly]), (ReadOnly, &[ReadOnly]), (NotKnown, &[ReadOnly])] {
        for is in Confinement::ALL {
            n += 1;
            let word = serde_json::to_value(is).unwrap();
            let it = Wish {
                by: StartedBy::Agent { agent: agent(1), place: Reach::SameProject, beside: false, for_job: false, asked: Some(Box::new(Bounds { confinement: asked, ..Bounds::none() })) },
                chosen: Chosen { flags: vec![format!("--confined={}", word.as_str().unwrap())], ..Chosen::default() },
                ..wish(n, Talk::New)
            };
            let refused = code(&starts(&mut desk, &it));
            assert_eq!(refused, (!enough.contains(is)).then_some(ErrorCode::CantNarrow), "it was to be {asked:?}, and is {is:?}");
        }
    }
}

/// What a release or a way to run it lacks is refused in its own words, and what comes only later is kept.
#[test]
fn what_an_agent_can_depends_on_its_release_and_on_how_it_runs() {
    let mut desk = desk();
    let prompt = Text::new("Go").unwrap();
    let it = Wish { prompt: Some(prompt.clone()), ..wish(1, Talk::New) };
    let old = starts_as(&mut desk, &it, &saw(1, &it)).unwrap_err();
    assert_eq!((old.code(), old.message()), (ErrorCode::Unsupported, "Scripted takes a prompt from release 2 on."));
    let mut unknown = saw(2, &it);
    if let Sought::There(program) = &mut unknown.program {
        program.version = None;
    }
    let begun = starts_as(&mut desk, &it, &unknown).unwrap();
    assert_eq!(begun.warnings, [line("Deckhand can't tell which release of Scripted this is.")]);
    let only_one = begun.child;
    let only = starts(&mut desk, &Wish { harness: "silent".parse().unwrap(), size: None, ..wish(2, Talk::New) }).unwrap_err();
    assert_eq!((only.code(), only.message()), (ErrorCode::Unsupported, "Silent runs only in a terminal."));

    // Without a terminal it has to connect first. Its prompt comes back, and isn't among its arguments.
    let it = Wish { prompt: Some(prompt.clone()), size: None, ..wish(3, Talk::New) };
    let begun = starts(&mut desk, &it).unwrap();
    assert_eq!(begun.prompt.as_ref(), Some(&prompt));
    let give = Do::Prompt(prompt);
    let old = wish(4, Talk::New);
    let all = [starts_as(&mut desk, &old, &saw(1, &old)).unwrap().child, only_one, begun.child];
    desk.holder(|holder| holder.reads_all());
    desk.holder(|holder| all.map(|child| holder.starts(child)).into());
    let is = |desk: &Desk, n| can(desk.model(), agent(n), &give);
    assert_eq!([is(&desk, 1), is(&desk, 4)], [Can::Yes, Can::No("Scripted takes a prompt from release 2 on.")]);
    assert_eq!([is(&desk, 3), is(&desk, 9)], [Can::NotYet("It hasn't connected to Deckhand yet."), Can::NotYet("It doesn't run now.")]);
    let tells = |desk: &mut Desk, n, what: Do| desk.tries(|cx| tell(cx, agent(n), what).map(drop));
    assert_eq!([code(&tells(&mut desk, 3, give.clone())), code(&tells(&mut desk, 4, give.clone()))], [Some(ErrorCode::NotNow), Some(ErrorCode::Unsupported)]);
    assert_eq!(told(desk.model()), None, "a refused one reaches no adapter");
    for (what, says) in [(give, "is given Go"), (Do::Interrupt, "is interrupted"), (Do::Reload, "reloads"), (Do::Rename(line("Ada")), "is called Ada"), (Do::Model(line("small")), "has small")] {
        tells(&mut desk, 1, what).unwrap();
        assert_eq!(told(desk.model()), Some(&*format!("agt_1 {says}")));
    }
}

/// A program is looked for on the user's `PATH`, and a conversation in the harness's home. What couldn't be looked at isn't gone.
#[test]
fn what_couldnt_be_looked_at_isnt_gone() {
    let mut desk = desk();
    let disk = Disk::default();
    let sees = |desk: &mut Desk, it: &Wish| {
        let looks = desk.tries(|cx| looks(cx, it)).unwrap();
        looks.work(&mut a_worker(disk.files())).unwrap()
    };
    let it = wish(1, goes_on("one"));
    let nothing = sees(&mut desk, &it);
    assert_eq!(
        nothing,
        Saw { prepared: None, resolved_home: None, looked: looked(&it), program: Sought::NotThere, conversation: Some(Found { them: vec![], whole: Ok(()) }), works_in: WorksIn::named(&it.folder) }
    );
    // (neither a folder nor a file that nobody can run is a program, and what stands nowhere in particular isn't looked at)
    disk.folder("/home/ada/bin/scripted");
    disk.put("/w/bin/scripted", "");
    disk.put("/usr/bin/scripted", "");
    assert_eq!(sees(&mut desk, &it).program, Sought::NotThere);
    disk.mode("/usr/bin/scripted", 0o755);
    disk.put("/home/ada/.scripted/talks/one", "7");
    let there = sees(&mut desk, &it);
    let Sought::There(program) = &there.program else { panic!("{there:?}") };
    assert_eq!((&program.at, program.is), (&place("/usr/bin/scripted"), disk.thing("/usr/bin/scripted").unwrap().id));
    assert_eq!(there.conversation.unwrap().them[0].began, Some(Wall::at(7)));
    assert_eq!(sees(&mut desk, &wish(1, Talk::New)).conversation, None);

    // Nobody may look into those folders now.
    disk.mode("/usr/bin", 0);
    disk.mode("/home/ada/.scripted/talks", 0);
    let shut = sees(&mut desk, &it);
    let Sought::Unsure(why) = &shut.program else { panic!("{shut:?}") };
    assert!(why.code() == ErrorCode::Busy && why.message().starts_with("Deckhand couldn't look everywhere for Scripted."), "{why:?}");
    assert!(shut.conversation.unwrap().whole.is_err());
}

// ---- one writer

/// One that never talked begins anew only where nothing was written of it, and if that is sure. Once it has talked, what was looked for
/// before counts for nothing.
#[test]
fn one_that_never_talked_begins_a_new_conversation_if_its_own_surely_isnt_there() {
    let or_new = |or_new| wish(1, Talk::GoesOn { conversation: talk("one"), began: None, or_new });
    let nothing = |it: &Wish, whole| Saw { conversation: Some(Found { them: vec![], whole }), ..saw(2, it) };
    let mut desk = desk();
    let unread = || Err(Refusal::new(ErrorCode::NoAccess, "It can't be read."));
    assert_eq!(code(&starts_as(&mut desk, &or_new(true), &nothing(&or_new(true), unread()))), Some(ErrorCode::NoAccess));
    assert_eq!(code(&starts_as(&mut desk, &or_new(false), &nothing(&or_new(false), Ok(())))), Some(ErrorCode::Gone));
    assert_eq!(code(&starts_as(&mut desk, &or_new(false), &nothing(&or_new(true), Ok(())))), Some(ErrorCode::Stale));
    let child = starts_as(&mut desk, &or_new(true), &nothing(&or_new(true), Ok(()))).unwrap().child;
    desk.holder(|holder| holder.reads_all());
    desk.holder(|holder| vec![holder.starts(child)]);
    assert_eq!(last(&desk).argv[1], "--new");
    assert_ne!(started(desk.model(), agent(1)).unwrap().conversation, Some(talk("one")));
    ends(&mut desk, child);
    runs(&mut desk, &or_new(true));
    assert_eq!(last(&desk).argv[1..], ["--go-on", "one"], "it is there");
}

/// Whether it could start.
fn may(desk: &mut Desk, it: &Wish) -> Option<ErrorCode> {
    let came = desk.tries(|cx| {
        let saw = now(cx, it, &saw(2, it));
        start(cx, it, &saw)?;
        // (only to see whether it could)
        Err::<(), _>(Refusal::new(ErrorCode::Cancelled, "It could."))
    });
    code(&came).filter(|code| *code != ErrorCode::Cancelled)
}
/// Whether it could be ended for that: it isn't.
fn may_again(desk: &mut Desk, it: &Wish, saw: &Saw) -> Option<ErrorCode> {
    let came = desk.tries(|cx| {
        let saw = now(cx, it, saw);
        restarts(cx, it, &saw)?;
        Err::<(), _>(Refusal::new(ErrorCode::Cancelled, "It could."))
    });
    code(&came).filter(|code| *code != ErrorCode::Cancelled)
}
fn question(desk: &Desk, it: &Wish) -> Option<String> {
    warns(desk.model(), it).map(|warning| format!("{warning:?}"))
}
/// The user reads what `warns` says, and agrees.
fn agree(desk: &Desk, it: &Wish) -> Wish {
    Wish { warned: agreed(desk.model(), it), ..it.clone() }
}

/// Whoever has it ends, `orders` says. A copy takes nothing from them, nor does another harness, and where it is certain nobody is asked.
#[test]
fn a_conversation_that_somebody_has_is_one_of_their_harness_alone() {
    let mut desk = desk();
    runs(&mut desk, &wish(1, goes_on("one")));
    let it = wish(2, goes_on("one"));
    let (copy, another) = (Wish { talk: Talk::CopyOf(talk("one")), ..it.clone() }, Wish { harness: "silent".parse().unwrap(), ..it.clone() });
    assert_eq!([&it, &copy, &another, &wish(2, goes_on("two"))].map(|it| may(&mut desk, it)), [Some(ErrorCode::StillRunning), None, None, None]);
    let hand = Wish { by_hand: true, ..it };
    let agreed = agree(&desk, &hand);
    assert_eq!((may(&mut desk, &agreed), question(&desk, &hand)), (Some(ErrorCode::StillRunning), None));
}

/// Its holder died before it said what became of the start.
#[test]
fn where_nobody_knows_the_user_decides_and_a_job_doesnt() {
    let mut desk = desk();
    let child = starts(&mut desk, &wish(1, goes_on("one"))).unwrap().child;
    desk.holder_dies();
    desk.attaches();
    assert_eq!(launch::may_run(desk.model(), child), MayRun::NobodyKnows);
    // The agent itself, and somebody else; also if that one begins a conversation of its own.
    for it in [wish(1, goes_on("one")), wish(1, Talk::New), wish(2, goes_on("one"))] {
        let hand = Wish { by_hand: true, ..it.clone() };
        assert_eq!([may(&mut desk, &it), may(&mut desk, &hand)], [Some(ErrorCode::Busy); 2], "{it:?}: nobody was asked");
        let asked = question(&desk, &it).expect("they are asked");
        assert!(asked.contains(&child.get().to_string()) && asked == question(&desk, &hand).unwrap(), "{asked}");
        assert_eq!((asked.contains("Deckhand ends it"), asked.contains("it goes on")), (it.agent == agent(1), it.agent != agent(1)), "{asked}");
        let agreed = agree(&desk, &it);
        assert_eq!(may(&mut desk, &agreed), None);
    }
    assert_eq!([may(&mut desk, &wish(2, Talk::New)), may(&mut desk, &wish(2, goes_on("two")))], [None, None]);
}

/// A harness that chooses the names of its conversations itself: until its integration says which one it has, it may be one of those that
/// began since, there.
#[test]
fn whoever_hasnt_said_which_conversation_it_has_may_have_one_of_those_that_began_since() {
    let mut desk = desk();
    // (a file's time can be in whole seconds)
    desk.later(Duration::from_millis(100_500));
    let silent = |n, talk| Wish { harness: "silent".parse().unwrap(), ..wish(n, talk) };
    let child = runs(&mut desk, &silent(1, Talk::New));
    let since = |ms| Talk::GoesOn { conversation: talk("one"), began: Some(Wall::at(ms)), or_new: false };
    let it = silent(2, since(100_000));
    assert_eq!([may(&mut desk, &it), may(&mut desk, &silent(2, goes_on("one")))], [Some(ErrorCode::Busy); 2], "nor if nobody knows when it began");
    assert!(question(&desk, &it).is_some());
    let agreed = agree(&desk, &it);
    assert_eq!(may(&mut desk, &agreed), None);
    // Somebody who sits at it is told, and not asked.
    let hand = Wish { by_hand: true, ..it.clone() };
    assert_eq!((may(&mut desk, &hand), question(&desk, &hand)), (None, None));
    let warnings = desk.tries(|cx| Err::<(), _>(Refusal::new(ErrorCode::Cancelled, start(cx, &hand, &saw(2, &hand))?.warnings[0].as_str()))).unwrap_err();
    assert!(warnings.message().contains("hasn't said yet"), "{warnings:?}");
    // It can't be one of before, of another folder, or of another harness.
    let elsewhere = Wish { folder: place("/w/other"), ..it.clone() };
    let another = Wish { harness: "scripted".parse().unwrap(), ..it.clone() };
    for free in [&silent(2, since(99_999)), &elsewhere, &another] {
        assert_eq!((may(&mut desk, free), question(&desk, free)), (None, None), "{free:?}");
    }
    // The disk knows better than whoever wishes it.
    let mut old = saw(2, &silent(2, goes_on("one")));
    old.conversation.as_mut().unwrap().them[0].began = Some(Wall::at(99_999));
    let came = desk.tries(|cx| start(cx, &silent(2, goes_on("one")), &old).and_then(|_| Err::<(), _>(Refusal::new(ErrorCode::Cancelled, ""))));
    assert_eq!(code(&came), Some(ErrorCode::Cancelled));
    // It says it. Then it is certain, either way.
    says(&mut desk, 1, child, "other");
    assert_eq!([may(&mut desk, &it), may(&mut desk, &silent(2, goes_on("other")))], [None, Some(ErrorCode::StillRunning)]);
    says(&mut desk, 1, child, "one");
    assert_eq!([may(&mut desk, &it), may(&mut desk, &silent(2, goes_on("other")))], [Some(ErrorCode::StillRunning), None]);
    // Of one that somebody else has said is theirs it is certain, too: also when that one has ended.
    runs(&mut desk, &silent(3, Talk::New));
    let taken = silent(4, since(200_000));
    assert_eq!((may(&mut desk, &taken), question(&desk, &taken)), (Some(ErrorCode::StillRunning), None));
    ends(&mut desk, child);
    assert_eq!((may(&mut desk, &taken), question(&desk, &taken)), (None, None));
}

/// Two accounts can be in one folder, and an account is what its folder is.
#[test]
fn an_agent_of_another_account_has_none_of_this_one() {
    let mut desk = desk();
    let silent = |n, talk| Wish { harness: "silent".parse().unwrap(), ..wish(n, talk) };
    runs(&mut desk, &silent(1, Talk::New));
    let account = |name: &str, folder: &str| Some(Account { name: line(name), folder: place(folder) });
    let is = |desk: &mut Desk, its: Option<Account>, wishes: Option<Account>| {
        desk.does(|cx| cx.model[Harnesses].started.change(&agent(1)).unwrap().runs.as_mut().unwrap().account = its);
        !started::others(desk.model(), &silent(2, goes_on("one")), wishes.as_ref(), None).doubts.is_empty()
    };
    assert!(is(&mut desk, None, None) && is(&mut desk, account("work", "/home/ada/.w"), account("job", "/home/ada/.w")));
    // (of one that has none written down nobody knows it)
    assert!(is(&mut desk, None, account("work", "/home/ada/.w")) && !is(&mut desk, account("work", "/home/ada/.w"), account("work", "/home/ada/.v")));
}

/// `/resume` in one terminal leads into the conversation of the other.
#[test]
fn two_that_a_harness_leads_into_one_conversation_go_on_and_nobody_else_comes() {
    let mut desk = desk();
    let [one, two] = [1, 2].map(|n| runs(&mut desk, &wish(n, goes_on(["one", "two"][n as usize - 1]))));
    let warnings = |desk: &mut Desk| {
        let bell: Vec<_> = activity::bell(&See { model: desk.model(), who: &Caller::UserHere {}, client: None }).map(|it| it.tab).collect();
        [1, 2].map(|n| bell.iter().filter(|tab| **tab == Some(TabId::here(n))).count())
    };
    says(&mut desk, 1, one, "one");
    says(&mut desk, 2, two, "two");
    assert_eq!(warnings(&mut desk), [0, 0]);
    says(&mut desk, 2, two, "one");
    says(&mut desk, 2, two, "one");
    assert_eq!(warnings(&mut desk), [1, 1], "the user is told of both, once");
    // What is for one of them goes to it.
    for n in [1, 2] {
        assert_eq!(can(desk.model(), agent(n), &Do::Interrupt), Can::Yes);
    }
    // Nobody else goes on with it, and neither of the two can start again.
    assert_eq!([may(&mut desk, &wish(3, goes_on("one"))), may(&mut desk, &wish(3, goes_on("two")))], [Some(ErrorCode::StillRunning), None]);
    for (n, other) in [(1, 2), (2, 1)] {
        let it = wish(n, goes_on("one"));
        let refused = desk.tries(|cx| again(cx, &it)).unwrap_err();
        let Some(Detail::Held(held)) = refused.detail() else { panic!("{refused:?}") };
        assert_eq!((refused.code(), held.tab), (ErrorCode::StillRunning, Some(TabId::here(other))));
    }
    ends(&mut desk, two);
    let it = wish(1, goes_on("one"));
    assert_eq!((may_again(&mut desk, &it, &saw(2, &it)), may(&mut desk, &wish(2, goes_on("one")))), (None, Some(ErrorCode::StillRunning)), "whoever has ended has it no longer");
}

/// Everything that can be known of the new one is known before the old one ends, and it doesn't begin before that is gone.
#[test]
fn an_agent_starts_again_only_when_its_old_program_is_gone() {
    let mut desk = desk();
    let old = runs(&mut desk, &wish(1, goes_on("one")));
    let it = wish(1, goes_on("one"));
    let fits = may_again;
    assert_eq!(fits(&mut desk, &it, &Saw { program: Sought::NotThere, ..saw(2, &it) }), Some(ErrorCode::NotInstalled));
    assert_eq!(fits(&mut desk, &it, &saw(2, &it)), None);
    desk.there.0.borrow_mut().holder.full = true;
    assert_eq!(fits(&mut desk, &it, &saw(2, &it)), Some(ErrorCode::Busy), "nor may it end if the holder can't start the next");
    desk.there.0.borrow_mut().holder.full = false;
    assert_eq!((may(&mut desk, &it), launch::may_run(desk.model(), old)), (Some(ErrorCode::Busy), MayRun::Yes));

    assert_eq!(desk.tries(|cx| again(cx, &it)), Ok(Some(old)));
    assert_eq!(may(&mut desk, &it), Some(ErrorCode::Busy), "it was told to end, and hasn't yet");
    assert_ne!(can(desk.model(), agent(1), &Do::Interrupt), Can::Yes, "whatever it is told now is lost");
    desk.later(Duration::ZERO);
    desk.works("End(");
    desk.holder(|holder| vec![holder.says(old)]);
    assert!(matches!(activity::does(desk.model(), agent(1)).unwrap().0, ActivityState::Exited(it) if matches!(it.outcome, Outcome::Stopped(_))), "somebody ended it");
    assert_eq!(desk.tries(|cx| again(cx, &it)), Ok(None), "there is nothing left to end");
    let new = starts(&mut desk, &it).unwrap().child;
    assert!(desk.model()[Launches].get(old).is_some(), "its screen stays until the new one runs");
    desk.holder(|holder| holder.reads_all());
    desk.holder(|holder| vec![holder.starts(new)]);
    assert!(desk.model()[Launches].get(old).is_none());
    assert_eq!(started(desk.model(), agent(1)).unwrap().child, new);
}

/// Whoever started it gets only so far. An agent that would go on out of their reach is told so before its program is ended.
#[test]
fn nothing_is_ended_for_a_start_that_policy_refuses() {
    let mut desk = desk();
    runs(&mut desk, &wish(1, Talk::New));
    let by = StartedBy::Agent { agent: agent(1), place: Reach::SameProject, beside: false, for_job: false, asked: None };
    let near = Wish { by, ..wish(2, goes_on("one")) };
    // (how far that is `policy` works out from the two projects, whatever the wish says)
    let far = Wish { project: Some(ProjectId::here(2)), ..near.clone() };
    let old = runs(&mut desk, &near);
    let said = [&near, &far].map(|it| may_again(&mut desk, it, &saw(2, it)));
    ends(&mut desk, old);
    let refused = [&far, &near].map(|it| code(&starts(&mut desk, it)));
    assert_eq!(refused, [Some(ErrorCode::OutOfReach), None]);
    assert_eq!(said, [refused[1], refused[0]]);
}

/// `activity` keeps so many that ended. One of which nobody knows whether it runs is still in the way when it is forgotten there.
#[test]
fn what_a_forgotten_agent_has_is_known_until_its_program_is_gone() {
    let mut desk = desk();
    runs(&mut desk, &wish(1, Talk::New));
    let by = |parent| StartedBy::Agent { agent: agent(parent), place: Reach::OwnSession, beside: false, for_job: false, asked: None };
    let child = |n: u64| Wish { by: by(1), owner: Owner::Agent(agent(n)), size: None, ..wish(n, goes_on(&format!("talk-{n}"))) };
    // (nobody reads what they print, so each is over with its program)
    let runs_alone = |desk: &mut Desk, it: &Wish| {
        let child = starts(desk, it).unwrap().child;
        desk.does(|cx| activity::was_read(cx, it.agent, child));
        child
    };
    let old = runs_alone(&mut desk, &child(2));
    desk.holder_dies();
    desk.attaches();
    assert_eq!(launch::may_run(desk.model(), old), MayRun::NobodyKnows);
    for n in 3..3 + ENDED_AGENTS_KEPT_MAX as u64 {
        let its = runs_alone(&mut desk, &child(n));
        desk.holder(|holder| holder.reads_all());
        desk.holder(|holder| vec![holder.starts(its)]);
        ends(&mut desk, its);
        desk.does(|cx| _ = lets_go(cx, &format!("child.agent-{n}")));
    }
    desk.does(|cx| _ = lets_go(cx, "child.agent-2"));
    assert!(!activity::is_there(desk.model(), agent(2)) && has_row(&desk, 2));
    let it = wish(99, goes_on("talk-2"));
    assert_eq!(may(&mut desk, &it), Some(ErrorCode::Busy));
    let agreed = agree(&desk, &it);
    starts(&mut desk, &agreed).unwrap();
    assert!(!has_row(&desk, 2), "the user went on without knowing");
    assert!(!desk.there.0.borrow().holder.on_its_way().contains(&Asked::Release(old)), "only its record goes");
}

#[test]
fn a_restored_store_does_not_free_a_surviving_writer_that_it_lacks() {
    let mut desk = desk();
    let before = desk.there.0.borrow().store.clone();
    let old = runs(&mut desk, &Wish { size: None, ..wish(1, goes_on("one")) });
    desk.there.0.borrow_mut().copy = Some(before);
    desk.restart(Ends::PutBack);
    knows(&mut desk);
    desk.attaches();
    desk.holder_dies();
    desk.attaches();

    assert!(desk.there.0.borrow().holder.ran.iter().any(|it| it.key == old && it.runs));
    assert_eq!(launch::may_run(desk.model(), old), MayRun::Yes);
    let next = Wish { size: None, ..wish(2, goes_on("one")) };
    assert!(may(&mut desk, &next).is_some(), "the old writer still runs");

    desk.later(Duration::from_secs(10));
    desk.works("End(");
    assert!(!desk.there.0.borrow().holder.ran.iter().any(|it| it.key == old && it.runs));
    assert_eq!(may(&mut desk, &next), None);
}

#[test]
fn a_restored_binding_is_not_proof_of_the_surviving_programs_conversation() {
    let mut desk = desk();
    let old = runs(&mut desk, &wish(1, goes_on("one")));
    says(&mut desk, 1, old, "one");
    let before = desk.there.0.borrow().store.clone();
    says(&mut desk, 1, old, "two");
    desk.there.0.borrow_mut().copy = Some(before);
    desk.restart(Ends::PutBack);
    knows(&mut desk);
    desk.attaches();

    assert!(desk.there.0.borrow().holder.running().contains(&old));
    assert!(may(&mut desk, &wish(2, goes_on("two"))).is_some());
    says(&mut desk, 1, old, "two");
    assert_eq!(may(&mut desk, &wish(2, goes_on("one"))), None);
    assert_eq!(may(&mut desk, &wish(2, goes_on("two"))), Some(ErrorCode::StillRunning));
}

#[test]
fn a_doubt_found_only_on_the_disk_was_not_agreed_to() {
    let mut desk = desk();
    desk.later(Duration::from_secs(100));
    let silent = |n, talk| Wish { harness: "silent".parse().unwrap(), ..wish(n, talk) };
    runs(&mut desk, &silent(1, Talk::New));
    let it = Wish {
        by: StartedBy::Agent { agent: agent(1), place: Reach::SameProject, beside: true, for_job: false, asked: None },
        ..silent(2, Talk::GoesOn { conversation: talk("one"), began: Some(Wall::at(99_999)), or_new: false })
    };
    assert_eq!(question(&desk, &it), None);
    let it = agree(&desk, &it);
    assert!(desk.tries(|cx| looks(cx, &it)).is_ok());
    let mut found = saw(2, &it);
    found.conversation.as_mut().unwrap().them[0].began = Some(Wall::at(100_001));
    assert_eq!(code(&starts_as(&mut desk, &it, &found)), Some(ErrorCode::Busy));
    assert!(!has_row(&desk, 2));
}

#[test]
fn agreement_about_a_silent_program_is_not_about_its_replacement() {
    let mut desk = desk();
    let silent = |n, talk| Wish { harness: "silent".parse().unwrap(), ..wish(n, talk) };
    let old = runs(&mut desk, &silent(1, Talk::New));
    let it = silent(2, goes_on("one"));
    let (before, agreed) = (warns(desk.model(), &it).unwrap(), agree(&desk, &it));
    assert_eq!(may(&mut desk, &agreed), None);
    // Nor is it about another one that comes beside it.
    let beside = runs(&mut desk, &silent(3, Talk::New));
    assert_eq!(may(&mut desk, &agreed), Some(ErrorCode::Busy));
    ends(&mut desk, beside);
    ends(&mut desk, old);
    let new = runs(&mut desk, &silent(1, Talk::New));
    assert_ne!(old, new);
    assert_ne!(before, warns(desk.model(), &it).unwrap());
    assert_eq!(may(&mut desk, &agreed), Some(ErrorCode::Busy));
}

#[test]
fn a_replacement_that_never_ran_does_not_replace_what_was_applied() {
    let mut desk = desk();
    let mut it = wish(1, goes_on("one"));
    it.chosen.model = Some(line("small"));
    let old = runs(&mut desk, &it);
    ends(&mut desk, old);
    let applied = started(desk.model(), agent(1)).unwrap().clone();

    it.chosen.model = Some(line("large"));
    let next = starts(&mut desk, &it).unwrap().child;
    assert_eq!(may(&mut desk, &wish(2, goes_on("one"))), Some(ErrorCode::StillRunning));
    desk.holder(|holder| holder.reads_all());
    desk.holder(|holder| vec![holder.fails(next, deckhand_holder_wire::record::Step::Program, 2)]);

    assert!(desk.model()[Launches].get(old).is_some());
    assert_eq!(started(desk.model(), agent(1)), Some(&applied));
    assert_eq!(may(&mut desk, &wish(2, goes_on("one"))), None);
    desk.restart(Ends::Killed);
    assert_eq!(started(desk.model(), agent(1)), Some(&applied));
}

#[test]
fn a_failed_attempt_is_not_a_report_from_a_writer() {
    let mut desk = desk();
    let silent = |n, talk| Wish { harness: "silent".parse().unwrap(), ..wish(n, talk) };
    let first = runs(&mut desk, &silent(1, Talk::New));
    let next = silent(3, goes_on("one"));
    assert_eq!(may(&mut desk, &next), Some(ErrorCode::Busy));

    let hand = Wish { by_hand: true, ..silent(2, goes_on("one")) };
    let attempt = starts(&mut desk, &hand).unwrap().child;
    desk.holder(|holder| holder.reads_all());
    desk.holder(|holder| vec![holder.fails(attempt, deckhand_holder_wire::record::Step::Program, 2)]);
    assert_eq!(launch::may_run(desk.model(), first), MayRun::Yes);
    assert_eq!(may(&mut desk, &next), Some(ErrorCode::Busy));
    says(&mut desk, 1, first, "two");
    assert_eq!(may(&mut desk, &next), None);
}

#[test]
fn a_restart_cannot_use_the_lookup_of_another_conversation() {
    let mut desk = desk();
    let before = wish(1, goes_on("one"));
    let old = runs(&mut desk, &before);
    says(&mut desk, 1, old, "one");
    let disk = Disk::default();
    disk.put("/home/ada/bin/scripted", "");
    disk.mode("/home/ada/bin/scripted", 0o755);
    disk.put("/home/ada/.scripted/talks/one", "1");
    let work = desk.tries(|cx| looks(cx, &before)).unwrap();
    let found = work.work(&mut a_worker(disk.files())).unwrap();

    says(&mut desk, 1, old, "two");
    let now = wish(1, goes_on("two"));
    assert_eq!(may_again(&mut desk, &now, &found), Some(ErrorCode::Stale));
    assert_eq!(launch::may_run(desk.model(), old), MayRun::Yes);
}

#[test]
fn a_reservation_is_not_a_program_that_can_be_told_something() {
    let mut desk = desk();
    let child = starts(&mut desk, &wish(1, Talk::New)).unwrap().child;
    let give = Do::Prompt(Text::new("Go").unwrap());
    let refused = |desk: &mut Desk| {
        assert_ne!(can(desk.model(), agent(1), &give), Can::Yes);
        assert!(desk.tries(|cx| tell(cx, agent(1), give.clone()).map(drop)).is_err());
        assert_eq!(told(desk.model()), None);
    };
    refused(&mut desk);
    desk.holder(|holder| holder.reads_all());
    desk.holder(|holder| vec![holder.starts(child)]);
    assert_eq!(can(desk.model(), agent(1), &give), Can::Yes);
    closes(&mut desk, 1);
    assert_eq!(launch::may_run(desk.model(), child), MayRun::Yes);
    refused(&mut desk);
}

#[test]
fn an_unreadable_started_row_neither_breaks_restart_nor_locks_jobs_after_reboot() {
    let mut desk = desk();
    let child = runs(&mut desk, &wish(1, goes_on("one")));
    let key = ("started".to_string(), "\"agt_1\"".to_string());
    desk.there.0.borrow_mut().store.insert(key.clone(), r#"{"new":1}"#.into());
    desk.restart(Ends::Killed);
    knows(&mut desk);
    desk.attaches();
    let restart = Wish { by_hand: true, ..wish(1, goes_on("one")) };
    assert_eq!(may_again(&mut desk, &restart, &saw(2, &restart)), Some(ErrorCode::CoreOutdated));
    assert_eq!(launch::may_run(desk.model(), child), MayRun::Yes);
    let other = Wish { by_hand: true, ..wish(2, goes_on("one")) };
    assert_eq!((may(&mut desk, &other), question(&desk, &other).is_some()), (Some(ErrorCode::Busy), true), "who sits at it is asked, too");
    ends(&mut desk, child);
    let store = desk.there.0.borrow().store.clone();
    desk.there.0.borrow_mut().on_drive = store;
    desk.restart(Ends::PowerCut);
    knows(&mut desk);
    desk.attaches();
    assert_eq!(may(&mut desk, &wish(2, goes_on("two"))), None);
    assert_eq!(desk.there.0.borrow().store[&key], r#"{"new":1}"#, "it stays as it is");
}

#[test]
fn a_running_holder_refuses_still_running_even_with_an_unknown_program_before_it() {
    let mut desk = desk();
    let unknown = starts(&mut desk, &wish(1, Talk::New)).unwrap().child;
    desk.holder_dies();
    desk.attaches();
    assert_eq!(launch::may_run(desk.model(), unknown), MayRun::NobodyKnows);
    runs(&mut desk, &wish(2, goes_on("one")));
    let it = wish(1, goes_on("one"));
    assert_eq!((may(&mut desk, &it), question(&desk, &it)), (Some(ErrorCode::StillRunning), None));
}

#[test]
fn weakening_flags_and_user_env_are_refused_for_agents_and_jobs() {
    let mut desk = desk();
    runs(&mut desk, &wish(1, Talk::New));
    let mut by_agent = wish(2, Talk::New);
    by_agent.by = StartedBy::Agent { agent: agent(1), place: Reach::SameProject, beside: false, for_job: false, asked: None };
    by_agent.chosen.flags = vec!["--ask-nothing".into()];
    let job = Wish { by: StartedBy::User { role: AgentRole::Job, asked: None }, ..by_agent.clone() };
    for (it, flag) in [&by_agent, &job].into_iter().flat_map(|it| [(it, "--ask-nothing"), (it, "--nobody-knows")]) {
        let mut it = it.clone();
        it.chosen.flags = vec![flag.into()];
        assert_eq!(code(&starts(&mut desk, &it)), Some(ErrorCode::BadArguments), "{flag}");
    }

    // A job, and whoever it starts, never gets the user's environment.
    let has_theirs = |desk: &Desk| last(desk).env.iter().any(|it| it == "EDITOR=vi");
    assert!(has_theirs(&desk));
    runs(&mut desk, &Wish { by: StartedBy::User { role: AgentRole::Job, asked: None }, ..wish(3, Talk::New) });
    assert!(!has_theirs(&desk));
    runs(&mut desk, &Wish { by: StartedBy::Agent { agent: agent(3), place: Reach::SameProject, beside: false, for_job: false, asked: None }, ..wish(4, Talk::New) });
    assert!(!has_theirs(&desk));
}

#[test]
fn could_matches_start_on_frame_size_and_stranded_restart() {
    use deckhand_protocol::{
        command::desk::PolicySet,
        policy::{PolicyChange, PolicyReach},
        which::{Place as At, Yes},
    };
    let mut desk = desk();
    let old = runs(&mut desk, &wish(1, goes_on("one")));
    let mut huge = wish(1, goes_on("one"));
    huge.prompt = Some(Text::new("x".repeat(1 << 20)).unwrap());
    assert_eq!(code(&desk.tries(|cx| again(cx, &huge))), Some(ErrorCode::TooLarge));
    assert_eq!(launch::may_run(desk.model(), old), MayRun::Yes);

    let near = Wish { by: StartedBy::Agent { agent: agent(1), place: Reach::SameProject, beside: false, for_job: false, asked: None }, ..wish(2, goes_on("two")) };
    runs(&mut desk, &near);
    let mut window = desk.window();
    desk.asks(&mut window, PolicySet { place: At::Default(Yes), change: PolicyChange::Reach(PolicyReach { role: AgentRole::TabAgent, reach: Reach::OwnSession }) });
    let in_own = Wish { by: StartedBy::Agent { agent: agent(1), place: Reach::OwnSession, beside: false, for_job: false, asked: None }, ..wish(2, goes_on("two")) };
    assert_eq!(code(&desk.tries(|cx| again(cx, &in_own))), None);
}

#[test]
fn agreeing_to_go_on_does_not_end_an_unrelated_unreadable_tab() {
    let mut desk = desk();
    let shell = desk
        .tries(|cx| {
            let plan = launch::LaunchPlan { role: deckhand_holder_wire::launch::Role::Terminal(SIZE), speaks: None, ..testing::plan(launch::Speaker::Script) };
            testing::launch(cx, "child.1", plan)
        })
        .unwrap();
    desk.holder(|holder| holder.reads_all());
    desk.holder(|holder| vec![holder.starts(shell)]);

    let key = ("starts".to_string(), shell.get().to_string());
    let newer = r#"{"new":1}"#;
    assert!(desk.there.0.borrow_mut().store.insert(key.clone(), newer.into()).is_some());
    desk.restart(Ends::Killed);
    knows(&mut desk);
    desk.attaches();

    let it = Wish { by_hand: true, ..wish(2, goes_on("one")) };
    assert!(question(&desk, &it).is_some());
    let agreed = agree(&desk, &it);
    starts(&mut desk, &agreed).unwrap();
    desk.holder(|holder| holder.reads_all());
    assert!(question(&desk, &Wish { by_hand: true, ..wish(3, goes_on("two")) }).is_some(), "whoever comes next is asked, too");

    let world = desk.there.0.borrow();
    assert!(world.holder.running().contains(&shell));
    assert!(!world.holder.forgot.contains(&shell));
    assert_eq!(world.store.get(&key).map(String::as_str), Some(newer));
}

/// The agent's row names the program, but nobody can read how it was started: so a yes ends nothing here either, and says so.
#[test]
fn an_agents_last_program_that_cant_be_read_is_not_ended_by_a_yes() {
    let mut desk = desk();
    let old = runs(&mut desk, &wish(1, goes_on("one")));
    let (key, newer) = (("starts".to_string(), old.get().to_string()), r#"{"new":1}"#);
    assert!(desk.there.0.borrow_mut().store.insert(key.clone(), newer.into()).is_some());
    desk.restart(Ends::Killed);
    knows(&mut desk);
    desk.attaches();

    let it = Wish { by_hand: true, ..wish(1, goes_on("one")) };
    let asked = question(&desk, &it).unwrap();
    assert!(asked.contains("it goes on") && !asked.contains("Deckhand ends it"), "{asked}");
    let agreed = agree(&desk, &it);
    starts(&mut desk, &agreed).unwrap();
    desk.holder(|holder| holder.reads_all());
    let world = desk.there.0.borrow();
    assert!(world.holder.running().contains(&old) && !world.holder.forgot.contains(&old));
    assert_eq!(world.store.get(&key).map(String::as_str), Some(newer));
}

#[test]
fn a_restored_launch_folder_is_not_the_surviving_writers_conversation_folder() {
    let mut desk = desk();
    let old = runs(&mut desk, &wish(1, goes_on("one")));
    says(&mut desk, 1, old, "one");
    let before = desk.there.0.borrow().store.clone();
    says(&mut desk, 1, old, "two");

    let next = Wish { folder: place("/w/other"), ..wish(2, goes_on("two")) };
    assert_eq!(may(&mut desk, &next), Some(ErrorCode::StillRunning));
    desk.there.0.borrow_mut().copy = Some(before);
    desk.restart(Ends::PutBack);
    knows(&mut desk);
    desk.attaches();

    assert!(desk.there.0.borrow().holder.running().contains(&old));
    assert_eq!(may(&mut desk, &next), Some(ErrorCode::Busy));
    assert_eq!(agreed(desk.model(), &next), vec![old]);
    says(&mut desk, 1, old, "two");
    assert_eq!(may(&mut desk, &next), Some(ErrorCode::StillRunning));
}

#[test]
fn a_restart_is_for_the_program_that_was_there_when_it_looked() {
    for replaced in [false, true] {
        let mut desk = desk();
        let it = wish(1, goes_on("one"));
        let old = runs(&mut desk, &it);
        says(&mut desk, 1, old, "one");
        let disk = Disk::default();
        disk.put("/home/ada/bin/scripted", "");
        disk.mode("/home/ada/bin/scripted", 0o755);
        disk.put("/home/ada/.scripted/talks/one", "1");
        let work = desk.tries(|cx| looks(cx, &it)).unwrap();

        let current = if replaced {
            ends(&mut desk, old);
            runs(&mut desk, &it)
        } else {
            says(&mut desk, 1, old, "two");
            old
        };
        let found = work.work(&mut a_worker(disk.files())).unwrap();
        let result = desk.tries(|cx| restarts(cx, &it, &found));
        assert_eq!(code(&result), Some(ErrorCode::Stale), "replaced: {replaced}");
        assert!(launch::runs_now(desk.model(), current));
        desk.later(Duration::ZERO);
        assert!(!desk.is_at_work("End("));
    }
}

#[test]
fn an_ended_program_is_not_callable_while_its_holder_has_yet_to_say_so() {
    for reboot in [false, true] {
        let mut desk = desk();
        let it = wish(1, goes_on("one"));
        let child = runs(&mut desk, &it);
        assert_eq!(can(desk.model(), agent(1), &Do::Interrupt), Can::Yes);
        if reboot {
            let store = desk.there.0.borrow().store.clone();
            desk.there.0.borrow_mut().on_drive = store;
            desk.restart(Ends::PowerCut);
            assert_eq!(launch::may_run(desk.model(), child), MayRun::No);
        } else {
            assert_eq!(desk.tries(|cx| again(cx, &it)), Ok(Some(child)));
            desk.later(Duration::ZERO);
            desk.works("End(");
            assert!(!desk.there.0.borrow().holder.running().contains(&child));
        }
        assert_ne!(can(desk.model(), agent(1), &Do::Interrupt), Can::Yes);
        assert!(desk.tries(|cx| tell(cx, agent(1), Do::Interrupt).map(drop)).is_err());
        assert_eq!(told(desk.model()), None);
    }
}

#[test]
fn a_successful_unreported_resume_is_not_evidence_against_a_silent_writer() {
    let mut desk = desk();
    let silent = |n, talk| Wish { harness: "silent".parse().unwrap(), ..wish(n, talk) };
    let first = runs(&mut desk, &silent(1, Talk::New));
    let hand = Wish { by_hand: true, ..silent(2, goes_on("one")) };
    let second = runs(&mut desk, &hand);
    ends(&mut desk, second);
    assert!(started(desk.model(), agent(2)).is_some());
    let next = silent(3, goes_on("one"));
    assert_eq!(may(&mut desk, &next), Some(ErrorCode::Busy));
    assert_eq!(agreed(desk.model(), &next), vec![first]);
    says(&mut desk, 1, first, "two");
    assert_eq!(may(&mut desk, &next), None);
}

/// Whoever keeps something for as long as a program may run hears that it can't any more: there is a row for it here.
#[test]
fn giving_up_an_unreadable_record_tells_listeners_it_is_gone() {
    let mut desk = desk();
    let child = ChildKey::new(5).unwrap();
    {
        let mut world = desk.there.0.borrow_mut();
        world.store.insert(("starts".into(), "5".into()), r#"{"ghost":1}"#.into());
        world.store.insert(
            ("started".into(), r#""agt_1""#.into()),
            r#"{"runs":{"child":5,"harness":"codex","began":1000,"terminal":false,"program":{"at":"/home/ada/bin/codex","is":{"dev":1,"ino":4,"born":0}},"folder":"/w/site","epoch":"dbc1b4c900ffe48d","confinement":"read_only"}}"#
                .into(),
        );
    }
    desk.restart(Ends::Killed);
    assert_eq!(launch::may_run(desk.model(), child), MayRun::NobodyKnows);
    desk.does(|cx| launch::given_up(cx, child));
    assert_eq!(launch::may_run(desk.model(), child), MayRun::No);
}

/// Whoever adds a limit names the test that shows what happens when it is full.
const _: fn(crate::limits::Which) -> fn() = |of| {
    use crate::limits::Which as W;
    match of {
        W::HELD_TEXTS_MAX | W::HELD_TEXT_BYTES_MAX => texts::so_many_texts_wait_and_none_is_too_long,
        W::FLAG_WORDS_MAX | W::FLAG_BYTES_MAX | W::FLAGS_BYTES_MAX => given::flags_can_be_so_many_and_so_long,
        W::ACCOUNTS_MAX | W::ACCOUNTS_FOUND_MAX | W::ACCOUNT_NAME_CHARS_MAX => signed::there_are_so_many_accounts_and_their_names_are_so_long,
        W::USER_RULES_MAX | W::PLUGIN_RULES_MAX | W::RULES_PER_OWNER_MAX | W::RULE_STATUS_MAX | W::RULE_CMD_BYTES_MAX | W::RULE_PATTERN_BYTES_MAX => {
            rules::harness_rules_enforce_separate_user_plugin_owner_and_size_limits
        }
    }
};

#[test]
fn delivery_uses_the_same_effective_choices_and_never_falls_back() {
    let mut desk = desk();
    for size in [None, Some(SIZE)] {
        let mut it = Wish { size, ..wish(9, Talk::New) };
        it.chosen.flags = ["--model", "picked", "--fast"].map(String::from).into();
        let seen = desk.tries(|cx| Ok(now(cx, &it, &saw(2, &it)))).unwrap();
        let facts = desk.tries(|cx| effective_launch(cx, &it, &seen)).unwrap();
        let mut unknown = seen.clone();
        unknown.looked.mcp = Some(McpFacts::Unavailable(ErrorCode::Unsupported));
        assert_eq!(desk.tries(|cx| effective_launch(cx, &it, &unknown)).unwrap().mcp, McpFacts::Unavailable(ErrorCode::Unsupported));
        assert_eq!(facts.model, Some(line("picked")));
        assert_eq!(facts.user_args, ["--fast"]);
        assert_eq!(facts.account.as_ref(), Some(seen.looked.home()));
        assert_eq!(facts.terminal, size.is_some());
        assert_eq!(facts.version, Some(Release::parse("2.0.0").unwrap()));
        let inputs = LaunchInputs { stage_dir: &place("/data/staged"), args: &["--skill".into()], env: &[], codex_skills_catalog: None, delivery_digest: deckhand_protocol::text::Sha256([4; 32]) };
        assert_eq!(code(&desk.tries(|cx| start_prepared(cx, &it, &seen, &facts, &inputs))), Some(ErrorCode::Unsupported));
        it.chosen.flags[1] = "different".into();
        assert_eq!(code(&desk.tries(|cx| restarts_prepared(cx, &it, &seen, &facts, &inputs))), Some(ErrorCode::Stale));
        assert!(activity::does(desk.model(), it.agent).is_none());
    }
}

#[test]
fn delivery_reads_only_checked_server_names_or_refuses() {
    let disk = Disk::default();
    let home = place("/accounts/mine");
    let read = |harness| start::mcp_facts(&mut disk.files(), harness, &home);
    assert_eq!(read("codex").unwrap(), McpFacts::Codex(None));
    for config in ["[mcp_servers.mine]\n[mcp_servers.deckhand]\n", "[mcp_servers]\nmine = {}", "mcp_servers = { mine = {} }", "[mcp_servers.mine.env]", "[mcp_servers.\"mine\"]"] {
        disk.put("/accounts/mine/config.toml", config);
        assert_eq!(read("codex").unwrap(), McpFacts::Codex(Some(vec!["mine".into()])));
    }
    for config in ["[mcp_servers.bad", "[mcp_servers.\"bad.name\"]", "mcp_servers = false"] {
        disk.put("/accounts/mine/config.toml", config);
        assert!(read("codex").is_err());
    }
    disk.put("/accounts/mine/config.toml", vec![b' '; (1 << 20) + 1]);
    assert!(read("codex").is_err());
    disk.delete("/accounts/mine/config.toml");
    disk.link("/accounts/mine/config.toml", "/elsewhere");
    assert!(read("codex").is_err());
    let managed = if cfg!(target_os = "macos") { "/Library/Application Support/ClaudeCode/managed-mcp.json" } else { "/etc/claude-code/managed-mcp.json" };
    assert_eq!(read("claude").unwrap(), McpFacts::Claude { managed: false });
    disk.put(managed, "{}");
    assert_eq!(read("claude").unwrap(), McpFacts::Claude { managed: true });
}

#[test]
fn copilot_configuration_is_protected_even_when_it_looks_empty() {
    let disk = Disk::default();
    let home = place(&format!("{}/.copilot", crate::engine::testing::HOME));
    let read = || start::mcp_facts(&mut disk.files(), "copilot", &home);
    assert_eq!(read().unwrap(), McpFacts::Copilot(None));
    disk.put(home.inside("mcp-config.json").unwrap().path(), "{}");
    assert_eq!(read().unwrap_err().code(), ErrorCode::Unsupported);
}
