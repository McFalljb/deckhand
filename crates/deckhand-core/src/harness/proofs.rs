//! What a wish comes to, judged by what the session holder was asked, what is stored, and who is refused.

mod orders;

use std::time::Duration;

use deckhand_holder_wire::{
    ChildKey,
    launch::{Launch, Size},
};
use deckhand_protocol::{
    activity::{ActivityState, Seen},
    agent::{Confinement, ConversationFact},
    caller::{AgentRole, Caller, Placement},
    error::{Detail, ErrorCode, Refusal},
    id::{ConversationId, ProjectId, SandboxId, SessionId, TabId},
    policy::{Bounds, Reach},
    text::{Line, Text, Wall},
    version::Release,
};

use super::*;
use crate::{
    activity::{Account, Title},
    engine::{
        io::Work,
        testing::{Desk, Ends, a_worker, disk::Disk},
    },
    launch::{For, MayRun, Owner},
    limits::ENDED_AGENTS_KEPT_MAX,
    model::place::{Place, Words},
    policy::{self, StartedBy},
    probe,
};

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
    Talk::GoesOn { conversation: talk(name), began: None }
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
        by: StartedBy::User { role: AgentRole::TabAgent },
        by_hand: false,
        warned: false,
        project: Some(ProjectId::here(1)),
        folder: place("/w/site"),
        placement: Placement::Host,
        is_for: For::User,
        title: None,
        talk,
        chosen: Chosen::default(),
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
        Talk::GoesOn { conversation, .. } | Talk::CopyOf(conversation) => vec![Conversation { conversation: conversation.clone(), folder: None, began: None }],
    };
    Saw { program: Sought::There(program), conversation: Some(Found { them, whole: Ok(()) }) }
}

/// A core with a link to its holder, which knows the user's environment.
fn desk() -> Desk {
    let mut desk = Desk::new();
    desk.attaches();
    knows(&mut desk);
    desk.does(|cx| cx.model.probe.set("keeps", "1"));
    desk
}
fn knows(desk: &mut Desk) {
    let users = [("HOME", "/home/ada"), ("PATH", "bin:/home/ada/bin:/usr/bin")];
    desk.does(|cx| launch::users_environment(cx, users.map(|(name, is)| (name.into(), is.into())).into()));
}
/// As a command does it, in one unit. (`probe` has the program: `child.N` of a tab, or `next.N` of one that takes its place.)
fn starts_as(desk: &mut Desk, wish: &Wish, saw: &Saw) -> Result<Begun, Refusal> {
    let whose = match &wish.owner {
        Owner::Tab(tab) => tab.local.to_string(),
        Owner::Agent(agent) => format!("agent-{}", agent.local),
        other => panic!("no test has one for {other:?}"),
    };
    desk.tries(|cx| {
        let begun = start(cx, wish, saw)?;
        let row = if cx.model.probe.row(&format!("child.{whose}")).is_some() { "next" } else { "child" };
        cx.model.probe.set(&format!("{row}.{whose}"), &begun.child.get().to_string());
        cx.model.probe.set(&format!("agent.{whose}"), &wish.agent.local.to_string());
        Ok(begun)
    })
}
fn starts(desk: &mut Desk, wish: &Wish) -> Result<Begun, Refusal> {
    starts_as(desk, wish, &saw(2, wish))
}
/// The same, and its program runs.
fn runs(desk: &mut Desk, wish: &Wish) -> ChildKey {
    let child = starts(desk, wish).unwrap().child;
    desk.holder(|holder| holder.reads_all());
    desk.holder(|holder| vec![holder.starts(child)]);
    child
}
fn ends(desk: &mut Desk, child: ChildKey) {
    desk.holder(|holder| vec![holder.ends(child, Some(0))]);
}
/// The tab goes, with its agent and its program.
fn closes(desk: &mut Desk, n: u64) {
    desk.does(|cx| {
        probe::closes(cx, &format!("child.{n}"));
        activity::forgotten(cx, agent(n));
    });
}
/// The integration of agent `n` names the conversation that it is in.
fn says(desk: &mut Desk, n: u64, child: ChildKey, name: &str) {
    let conversation = Some(ConversationFact { conversation: talk(name), file: None, folder: None, resumed: Some(true), permission_mode: None });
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
fn has_row(desk: &Desk, n: u64) -> bool {
    started(desk.model(), agent(n)).is_some()
}

/// Everything about it is wrong. It hears of one thing after the other, in the order that `start.rs` says, and until the last is
/// mended nothing has begun.
#[test]
fn a_wish_is_refused_before_anything_of_it_has_begun() {
    let mut desk = Desk::new();
    let other = {
        desk.attaches();
        knows(&mut desk);
        desk.does(|cx| cx.model.probe.set("keeps", "1"));
        runs(&mut desk, &wish(1, goes_on("taken")))
    };
    desk.cuts(0);
    let mut it = wish(2, goes_on("taken"));
    (it.harness, it.placement) = ("gemini".parse().unwrap(), Placement::Sandbox(SandboxId::new(1u64)));
    it.by = StartedBy::Agent { agent: agent(9), place: Reach::OwnSession, beside: false, for_job: false, asked: None };
    it.chosen = Chosen { thinking: Some(line("high")), account: Some("work".parse().unwrap()), flags: vec!["--fast".into(), "--go-on=a secret".into()], ..Chosen::default() };
    it.tools = ["deckhand_ask", "workflow", "bg_shell", "its_own"].map(line).into();
    let mut seen = Saw {
        program: Sought::Unsure(Refusal::new(ErrorCode::Busy, "Not everywhere.")),
        conversation: Some(Found { them: vec![], whole: Err(Refusal::new(ErrorCode::NoAccess, "It can't be read.")) }),
    };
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
        (ErrorCode::Busy, false, "Not everywhere", Box::new(|_, seen| seen.program = Sought::NotThere)),
        (ErrorCode::NotInstalled, false, "isn't installed", Box::new(|_, seen| seen.program = old(0))),
        (ErrorCode::NotInstalled, false, "0.0.0 is too old: Deckhand can start 1.0.0", Box::new(|_, seen| seen.program = old(2))),
        (ErrorCode::NoAccess, false, "can't be read", Box::new(|_, seen| seen.conversation.as_mut().unwrap().whole = Ok(()))),
        (ErrorCode::Gone, false, "isn't there any more", Box::new(|it, seen| *seen = saw(2, it))),
        (ErrorCode::GivenLess, false, "may not start one there", Box::new(|it, _| it.by = StartedBy::User { role: AgentRole::TabAgent })),
        (ErrorCode::MissingTools, false, "doesn't have bg_shell, workflow.", Box::new(|it, _| it.tools.retain(|tool| tool.as_str().contains('_') && !tool.as_str().starts_with("bg")))),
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
    assert_eq!((row.programs, row.terminal, row.folder), (vec![begun.child], true, place("/w/site")));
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
    let again = Wish { title: None, prompt: None, chosen: Chosen::default(), talk: goes_on(&is_called), by: StartedBy::User { role: AgentRole::TabAgent }, ..it };
    let next = runs(&mut desk, &again);
    assert_eq!(last(&desk).argv, ["/home/ada/bin/scripted", "--go-on", &is_called]);
    let mut title = None;
    desk.does(|cx| activity::known(cx, agent(2), |its| title = its.title.clone()));
    assert_eq!(title.map(|title| title.text.told().to_string()), Some("The site".into()));
    let StartedBy::Agent { agent: whose, .. } = policy::origin(desk.model(), &agent(2)).unwrap().by else { panic!("it isn't its parent's any more") };
    assert_eq!((whose, &started(desk.model(), agent(2)).unwrap().programs), (agent(1), &vec![next]));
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
    let old = started(desk.model(), agent(2)).unwrap().programs[0];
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
    let only = starts(&mut desk, &Wish { harness: "silent".parse().unwrap(), size: None, ..wish(2, Talk::New) }).unwrap_err();
    assert_eq!((only.code(), only.message()), (ErrorCode::Unsupported, "Silent runs only in a terminal."));

    // Without a terminal it has to connect first. Its prompt comes back, and isn't among its arguments.
    let it = Wish { prompt: Some(prompt.clone()), size: None, ..wish(3, Talk::New) };
    let begun = starts(&mut desk, &it).unwrap();
    assert_eq!(begun.prompt.as_ref(), Some(&prompt));
    let give = Do::Prompt(prompt);
    let old = Wish { ..wish(4, Talk::New) };
    starts_as(&mut desk, &old, &saw(1, &old)).unwrap();
    let is = |desk: &Desk, n| can(desk.model(), agent(n), &give);
    assert_eq!([is(&desk, 1), is(&desk, 4)], [Can::Yes, Can::No("Scripted takes a prompt from release 2 on.")]);
    assert_eq!([is(&desk, 3), is(&desk, 9)], [Can::NotYet("It hasn't connected to Deckhand yet."), Can::NotYet("It doesn't run now.")]);
    let tells = |desk: &mut Desk, n, what: Do| desk.tries(|cx| tell(cx, agent(n), what).map(drop));
    assert_eq!([code(&tells(&mut desk, 3, give.clone())), code(&tells(&mut desk, 4, give.clone()))], [Some(ErrorCode::NotNow), Some(ErrorCode::Unsupported)]);
    assert_eq!(desk.model().probe.row("told"), None, "a refused one reaches no adapter");
    for (what, told) in [(give, "is given Go"), (Do::Interrupt, "is interrupted"), (Do::Reload, "reloads"), (Do::Rename(line("Ada")), "is called Ada"), (Do::Model(line("small")), "has small")] {
        tells(&mut desk, 1, what).unwrap();
        assert_eq!(desk.model().probe.row("told"), Some(&*format!("agt_1 {told}")));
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
    assert_eq!(nothing, Saw { program: Sought::NotThere, conversation: Some(Found { them: vec![], whole: Ok(()) }) });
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

/// The user asks for it, and an agent or a job does. `warned`: they agreed to what `warns` says.
fn may(desk: &mut Desk, it: &Wish) -> Option<ErrorCode> {
    let came = desk.tries(|cx| {
        start(cx, it, &saw(2, it))?;
        // (only to see whether it could)
        Err::<(), _>(Refusal::new(ErrorCode::Cancelled, "It could."))
    });
    code(&came).filter(|code| *code != ErrorCode::Cancelled)
}
fn question(desk: &Desk, it: &Wish) -> Option<String> {
    warns(desk.model(), it).map(|warning| format!("{warning:?}"))
}

/// The two of a tab that is closed end one after the other: first nobody wants the program, and then it is gone.
#[test]
fn a_conversation_is_somebodys_until_their_program_is_surely_gone() {
    let mut desk = desk();
    let child = runs(&mut desk, &wish(1, goes_on("one")));
    let it = wish(2, goes_on("one"));
    let copy = Wish { talk: Talk::CopyOf(talk("one")), ..it.clone() };
    assert_eq!([may(&mut desk, &it), may(&mut desk, &copy), may(&mut desk, &wish(2, goes_on("two")))], [Some(ErrorCode::StillRunning), None, None]);
    let another = Wish { harness: "silent".parse().unwrap(), ..it.clone() };
    assert_eq!(may(&mut desk, &another), None, "what another harness calls so is another one");
    let agreed = Wish { by_hand: true, warned: true, ..it.clone() };
    assert_eq!((may(&mut desk, &agreed), question(&desk, &it)), (Some(ErrorCode::StillRunning), None), "where it is certain nobody is asked");

    closes(&mut desk, 1);
    assert_eq!((may(&mut desk, &it), has_row(&desk, 1)), (Some(ErrorCode::Busy), true), "its agent is forgotten, and it hasn't ended yet");
    desk.restart(Ends::Killed);
    knows(&mut desk);
    desk.attaches();
    assert_eq!((may(&mut desk, &it), has_row(&desk, 1)), (Some(ErrorCode::Busy), true));
    desk.holder(|holder| holder.reads_all());
    desk.later(Duration::from_secs(20));
    desk.works("End(");
    assert_eq!((may(&mut desk, &it), has_row(&desk, 1), launch::may_run(desk.model(), child)), (None, false, MayRun::No));
}

/// It ended, and its tab is still there: then somebody else can have the conversation, and then it can't go on itself.
#[test]
fn whoever_ended_has_a_conversation_no_longer() {
    let mut desk = desk();
    let first = runs(&mut desk, &wish(1, goes_on("one")));
    ends(&mut desk, first);
    runs(&mut desk, &wish(2, goes_on("one")));
    let again = starts(&mut desk, &wish(1, goes_on("one"))).unwrap_err();
    let Some(Detail::Held(held)) = again.detail() else { panic!("{again:?}") };
    assert_eq!((again.code(), held.agent), (ErrorCode::StillRunning, agent(2)));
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
        assert_eq!(may(&mut desk, &Wish { warned: true, ..it }), None);
    }
    assert_eq!([may(&mut desk, &wish(2, Talk::New)), may(&mut desk, &wish(2, goes_on("two")))], [None, None]);
    // They agree. From then on it is the second one's, for everybody.
    starts(&mut desk, &Wish { warned: true, ..wish(2, goes_on("one")) }).unwrap();
    assert_eq!((launch::may_run(desk.model(), child), may(&mut desk, &wish(1, goes_on("one")))), (MayRun::No, Some(ErrorCode::StillRunning)));

    // Or the machine was started anew.
    closes(&mut desk, 2);
    let child = starts(&mut desk, &wish(3, goes_on("three"))).unwrap().child;
    closes(&mut desk, 3);
    desk.holder_dies();
    desk.attaches();
    assert_eq!((launch::may_run(desk.model(), child), has_row(&desk, 3)), (MayRun::NobodyKnows, true));
    {
        // (the drive has all of that by then)
        let mut world = desk.there.0.borrow_mut();
        world.on_drive = world.store.clone();
    }
    desk.restart(Ends::PowerCut);
    knows(&mut desk);
    desk.attaches();
    assert_eq!((may(&mut desk, &wish(4, goes_on("three"))), has_row(&desk, 3)), (None, false));
}

/// A harness that chooses the names of its conversations itself: until its integration says which one it has, it may be one of those that
/// began since, there.
#[test]
fn whoever_hasnt_said_which_conversation_it_has_may_have_one_of_those_that_began_since() {
    let mut desk = desk();
    desk.later(Duration::from_secs(100));
    let silent = |n, talk| Wish { harness: "silent".parse().unwrap(), ..wish(n, talk) };
    let child = runs(&mut desk, &silent(1, Talk::New));
    let since = |ms| Talk::GoesOn { conversation: talk("one"), began: Some(Wall::at(ms)) };
    let it = silent(2, since(100_000));
    assert_eq!([may(&mut desk, &it), may(&mut desk, &silent(2, goes_on("one")))], [Some(ErrorCode::Busy); 2], "nor if nobody knows when it began");
    assert!(question(&desk, &it).is_some());
    assert_eq!(may(&mut desk, &Wish { warned: true, ..it.clone() }), None);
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
    // Of one that is somebody's already it is certain, too.
    runs(&mut desk, &silent(3, Talk::New));
    let taken = Wish { warned: false, ..silent(4, since(200_000)) };
    assert_eq!((may(&mut desk, &taken), question(&desk, &taken)), (Some(ErrorCode::StillRunning), None));
}

/// Two accounts can be in one folder, and an account is what its folder is.
#[test]
fn an_agent_of_another_account_has_none_of_this_one() {
    let mut desk = desk();
    let silent = |n, talk| Wish { harness: "silent".parse().unwrap(), ..wish(n, talk) };
    runs(&mut desk, &silent(1, Talk::New));
    let account = |name: &str, folder: &str| Some(Account { name: line(name), folder: place(folder) });
    let is = |desk: &mut Desk, its: Option<Account>, wishes: Option<Account>| {
        desk.does(|cx| cx.model.harness.started.change(&agent(1)).unwrap().account = its);
        !started::others(desk.model(), &silent(2, goes_on("one")), wishes.as_ref(), None).is_empty()
    };
    assert!(is(&mut desk, None, None) && is(&mut desk, account("work", "/home/ada/.w"), account("job", "/home/ada/.w")));
    assert!(!is(&mut desk, None, account("work", "/home/ada/.w")) && !is(&mut desk, account("work", "/home/ada/.w"), account("work", "/home/ada/.v")));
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
        let refused = desk.tries(|cx| could(cx, &it, &saw(2, &it))).unwrap_err();
        let Some(Detail::Held(held)) = refused.detail() else { panic!("{refused:?}") };
        assert_eq!((refused.code(), held.tab), (ErrorCode::StillRunning, Some(TabId::here(other))));
    }
    ends(&mut desk, two);
    assert_eq!(code(&desk.tries(|cx| could(cx, &wish(1, goes_on("one")), &saw(2, &wish(1, goes_on("one")))))), None);
}

/// Everything that can be known of the new one is known before the old one ends, and it doesn't begin before that is gone.
#[test]
fn an_agent_starts_again_only_when_its_old_program_is_gone() {
    let mut desk = desk();
    let old = runs(&mut desk, &wish(1, goes_on("one")));
    let it = wish(1, goes_on("one"));
    let fits = |desk: &mut Desk, it: &Wish, saw: &Saw| code(&desk.tries(|cx| could(cx, it, saw)));
    assert_eq!(fits(&mut desk, &it, &Saw { program: Sought::NotThere, ..saw(2, &it) }), Some(ErrorCode::NotInstalled));
    assert_eq!(fits(&mut desk, &it, &saw(2, &it)), None);
    desk.there.0.borrow_mut().holder.full = true;
    assert_eq!(fits(&mut desk, &it, &saw(2, &it)), Some(ErrorCode::Busy), "nor may it end if the holder can't start the next");
    desk.there.0.borrow_mut().holder.full = false;
    assert_eq!((may(&mut desk, &it), launch::may_run(desk.model(), old)), (Some(ErrorCode::Busy), MayRun::Yes));

    desk.does(|cx| launch::end(cx, old));
    assert_eq!(may(&mut desk, &it), Some(ErrorCode::Busy), "it was told to end, and hasn't yet");
    desk.later(Duration::ZERO);
    desk.works("End(");
    desk.holder(|holder| vec![holder.says(old)]);
    let new = starts(&mut desk, &it).unwrap().child;
    assert!(desk.model().launch.get(old).is_some(), "its screen stays until the new one runs");
    desk.holder(|holder| holder.reads_all());
    desk.holder(|holder| vec![holder.starts(new)]);
    assert!(desk.model().launch.get(old).is_none());
    assert_eq!(started(desk.model(), agent(1)).unwrap().programs, [new]);
}

/// Whoever started it gets only so far. An agent that would go on out of their reach is told so before its program is ended.
#[test]
fn nothing_is_ended_for_a_start_that_policy_refuses() {
    let mut desk = desk();
    runs(&mut desk, &wish(1, Talk::New));
    let child = |place| Wish { by: StartedBy::Agent { agent: agent(1), place, beside: false, for_job: false, asked: None }, ..wish(2, goes_on("one")) };
    let (near, far) = (child(Reach::SameProject), child(Reach::PairedMachines));
    let old = runs(&mut desk, &near);
    let could = |desk: &mut Desk, it: &Wish| code(&desk.tries(|cx| could(cx, it, &saw(2, it))));
    let said = [&near, &far].map(|it| could(&mut desk, it));
    ends(&mut desk, old);
    let refused = [&far, &near].map(|it| code(&starts(&mut desk, it)));
    assert_eq!(refused, [Some(ErrorCode::OutOfReach), None]);
    assert_eq!(said, [refused[1], refused[0]]);
}

/// Codex has a server beside its terminal, in the same conversation.
#[test]
fn an_agent_with_two_programs_has_its_conversation_while_one_of_them_runs() {
    let mut desk = desk();
    let first = runs(&mut desk, &wish(1, goes_on("one")));
    let mut second = None;
    desk.does(|cx| {
        let child = probe::launch(cx, "child.9", probe::plan(launch::Speaker::Agent(agent(1)))).unwrap();
        beside(cx, agent(1), child);
        second = Some(child);
    });
    let second = second.unwrap();
    desk.holder(|holder| holder.reads_all());
    desk.holder(|holder| vec![holder.starts(second)]);
    ends(&mut desk, first);
    assert_eq!(may(&mut desk, &wish(2, goes_on("one"))), Some(ErrorCode::StillRunning));
    assert_eq!(may(&mut desk, &wish(1, goes_on("one"))), Some(ErrorCode::Busy));
    ends(&mut desk, second);
    assert_eq!(may(&mut desk, &wish(2, goes_on("one"))), None);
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
        desk.does(|cx| _ = probe::closes(cx, &format!("child.agent-{n}")));
    }
    assert!(!activity::is_there(desk.model(), agent(2)) && has_row(&desk, 2));
    let it = wish(99, goes_on("talk-2"));
    assert_eq!(may(&mut desk, &it), Some(ErrorCode::Busy));
    starts(&mut desk, &Wish { warned: true, ..it }).unwrap();
    assert!(!has_row(&desk, 2), "the user went on without knowing");
}

/// A newer Deckhand wrote it, and this one can't read it. So that agent may be in any conversation.
#[test]
fn a_row_that_cant_be_read_allows_less() {
    let mut desk = desk();
    let child = runs(&mut desk, &wish(1, goes_on("one")));
    let key = ("started".to_string(), "\"agt_1\"".to_string());
    assert!(desk.there.0.borrow_mut().store.insert(key.clone(), "{\"new\":1}".into()).is_some());
    desk.restart(Ends::Killed);
    knows(&mut desk);
    desk.attaches();
    for name in ["one", "two"] {
        let it = wish(2, goes_on(name));
        assert_eq!([may(&mut desk, &it), may(&mut desk, &Wish { by_hand: true, ..it.clone() })], [Some(ErrorCode::Busy), None]);
        assert!(question(&desk, &it).is_some());
    }
    assert_eq!(may(&mut desk, &wish(2, Talk::New)), None);
    ends(&mut desk, child);
    assert_eq!(desk.there.0.borrow().store[&key], "{\"new\":1}");
}
