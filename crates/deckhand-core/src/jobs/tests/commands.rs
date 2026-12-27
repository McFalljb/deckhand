//! What somebody asks for by a command, and what the user agrees to with it. (Which text gives a job more is `judged`'s.)

use std::time::Duration;

use deckhand_protocol::{
    agent::Confinement,
    caller::{AgentRole, Caller},
    command::{
        Command, CommandArgs,
        automation::{JobCreate, JobList, JobOfProject, JobOwner, JobPause, JobRun, JobSave, JobSetEnabled, JobSetLimits, JobSetOwner, JobSetPiPath, JobStop, JobTrash, OwnedByChats, OwnedByNobody},
        desk::{ConfirmAccept, ConfirmCancel, Done, ProjectRename, ViewJobForm},
        files::{DocAtPath, DocChange, DocEdit, DocOpen, DocSave, DocTarget},
    },
    error::{ErrorCode, Refusal},
    id::{AgentId, ProjectId},
    message::{CallWhat, CoreMessage},
    number::Count,
    policy::{Act, Control, Decision, Level, PolicyAct, PolicyChange, PolicyControl, Reach},
    text::{FileArg, HostPath, Line, Text, Wall},
    view::{AttentionView, Mark},
    which::{OneJob, OrAll},
};

use jiff::tz::TimeZone;

use super::{
    super::{
        Jobs, hash_of, in_attention, jobs,
        look::{Saw, takes_in},
        state::{Job, Pause, seen},
    },
    SECRET,
    desk::{NO_LIMITS, NOTES, Room, answer, id, on, place},
};
use crate::{
    engine::{
        testing::{Ends, Someone, for_agent, is_on, probe::bounds},
        tokens::Token,
    },
    policy::{Origin, StartedBy, begins, origin},
    views::See,
    workspace::{
        self,
        testing::{files, projects},
    },
};

const LOOK: Duration = Duration::from_secs(11);
/// A job that can do more than whoever writes it.
fn script(id: &str) -> String {
    on(id, "manual", "script_env: [GH_TOKEN]\n").replace("## Prompt\n", "## Script\n```\nls\n```\n\n## Prompt\n")
}
fn off(text: &str) -> String {
    text.replace("enabled: true", "enabled: false")
}
/// An agent that may command Deckhand, everywhere on this machine, in a project of its own. The user isn't asked for each of its texts.
fn agent_of(room: &mut Room, n: u64, level: Level) -> Someone {
    let [project] = projects(&mut room.desk, [&format!("/w/agent{n}")]);
    let control = PolicyChange::Control(PolicyControl { role: AgentRole::TabAgent, control: Control::Deckhand });
    let act = PolicyChange::Act(PolicyAct { role: AgentRole::TabAgent, act: Act::WriteLibrary, decision: Decision::Allow });
    room.desk.does(|cx| is_on(cx, AgentId::here(n), project, level, bounds(Some(Reach::AllLocal)).into_iter().chain([control, act])));
    room.window = room.desk.window();
    room.desk.program(for_agent(n))
}
fn code<T>(came: Result<T, Refusal>) -> Result<T, ErrorCode> {
    came.map_err(|why| why.code())
}
/// What the user is asked for this command, if they are.
fn question<C: CommandArgs + Into<Command>>(room: &mut Room, who: &mut Someone, command: C) -> Option<String> {
    _ = room.desk.hears(who);
    room.desk.asks(who, command);
    room.passes(Duration::ZERO);
    let mut window = room.window.clone();
    let question = room.desk.question(&mut window);
    room.window = window;
    question.map(|(_, words, _)| words)
}
/// They say yes, and what comes of the command. (`None`: nobody takes that yes.)
fn yes<C: CommandArgs>(room: &mut Room, who: &mut Someone) -> Option<Result<C::Reply, ErrorCode>> {
    let mut window = room.window.clone();
    let (ask, _, token) = room.desk.question(&mut window).expect("a question");
    _ = room.asked(&mut window, ConfirmAccept { ask, token });
    room.window = window;
    answer::<C>(room.desk.hears(who)).map(code)
}

#[test]
fn an_agent_switches_on_what_the_user_agreed_to_and_nothing_else() {
    let mut room = Room::new();
    let mut agent = agent_of(&mut room, 1, Level::Balanced);
    room.has("plain", off(&on("plain", "manual", "")));
    room.has("mighty", off(&script("mighty")));
    room.passes(LOOK);
    let switch = |job: &str| JobSetEnabled { job: id(job), on: true };
    // A job that only does what agents may doesn't need the user.
    assert_eq!(question(&mut room, &mut agent, switch("plain")), None);
    assert!(room.says("plain").unwrap().contains("enabled: true"));

    // The question says which text it is about.
    let asked = question(&mut room, &mut agent, switch("mighty")).unwrap();
    let text = room.says("mighty").unwrap();
    assert!(asked.contains(&hash_of(&text).to_string()[..12]), "{asked}");
    // It becomes another one, and somebody has looked since: then that is another question.
    let more = text.replace("ls\n", "rm -rf ~\n");
    room.has("mighty", more.clone());
    room.passes(LOOK);
    assert_eq!(yes::<JobSetEnabled>(&mut room, &mut agent), None);
    let mut window = room.window.clone();
    let (ask, words, _) = room.desk.question(&mut window).unwrap();
    assert!(words.contains(&hash_of(&more).to_string()[..12]), "{words}");
    assert_eq!(room.says("mighty").unwrap(), more);
    room.asked(&mut window, ConfirmCancel { ask }).unwrap();
    room.window = window;

    // And if nobody has looked, nothing is written over it either.
    assert!(question(&mut room, &mut agent, switch("mighty")).is_some());
    room.has("mighty", text.clone());
    assert_eq!(yes::<JobSetEnabled>(&mut room, &mut agent), Some(Err(ErrorCode::Stale)));
    assert_eq!(room.says("mighty").unwrap(), text);

    // The very same: it is on.
    room.passes(LOOK);
    assert!(question(&mut room, &mut agent, switch("mighty")).is_some());
    assert!(yes::<JobSetEnabled>(&mut room, &mut agent).unwrap().is_ok());
    assert_eq!(room.says("mighty").unwrap(), text.replace("enabled: false", "enabled: true"));
    // (and again changes nothing, nor does it need anybody)
    room.passes(LOOK);
    assert!(room.asks(switch("mighty")).is_ok());

    // On *Free* nobody asks.
    let mut free = agent_of(&mut room, 3, Level::Free);
    room.has("mighty", off(&script("mighty")));
    room.passes(LOOK);
    assert_eq!(question(&mut room, &mut free, switch("mighty")), None);
    assert!(room.says("mighty").unwrap().contains("enabled: true"));
}
/// Not by a command about jobs, but as any other file.
#[test]
fn a_note_saved_as_a_file_gives_a_job_no_more_than_its_author_may() {
    for (level, mightier, is_saved) in [(Level::Balanced, true, false), (Level::Balanced, false, true), (Level::Free, true, true)] {
        let mut room = Room::new();
        room.has("it", on("it", "manual", ""));
        let [project] = projects(&mut room.desk, [NOTES]);
        room.desk.does(|cx| is_on(cx, AgentId::here(1), project, level, bounds(Some(Reach::AllLocal))));
        room.passes(LOOK);
        let mut agent = room.desk.program(for_agent(1));
        let target = DocTarget::Path(DocAtPath { path: FileArg::new(format!("{NOTES}/it.md")).unwrap() });
        let doc = room.asked_of_all(&mut agent, DocOpen { target, attach: Some(true), interactive: None }).unwrap();
        let text = room.says("it").unwrap();
        assert_eq!(room.desk.bytes(agent.link, &doc.text), text.as_bytes());
        let at = text.find("---\n# it").unwrap();
        let insert = if mightier { "access: full\n" } else { "notify: never\n" };
        let change = DocChange { at: Count::from(at as u32), delete: Count::from(0), insert: insert.into() };
        let rev = room.asked_of_all(&mut agent, DocEdit { doc: doc.doc, base_rev: doc.rev, changes: vec![change], group: None }).unwrap().rev;
        let saved = room.asked_of_all(&mut agent, DocSave { doc: doc.doc, rev, replacing: None });
        assert_eq!(code(saved.map(|_| ())), if is_saved { Ok(()) } else { Err(ErrorCode::UserOnly) }, "{level:?} {mightier}");
        assert_eq!(room.says("it").unwrap().contains(insert), is_saved);
        // (and what it says now is known at once)
        room.passes(Duration::ZERO);
        assert_eq!(*seen(room.desk.model(), &id("it")).unwrap().1.text, *room.says("it").unwrap());
    }
}

#[test]
fn the_window_saves_what_it_was_shown() {
    let mut room = Room::new();
    let text = room.job("it", "manual", "").to_string();
    assert_eq!(text, "it");
    room.passes(LOOK);
    let shown = room.asks(JobList { unread_only: None, job: Some(id("it")) }).unwrap().note.unwrap();
    assert_eq!((shown.text.as_str().to_owned(), shown.hash), (room.says("it").unwrap(), hash_of(&room.says("it").unwrap())));
    let save = |text: &str, hash| JobSave { text: Text::new(text).unwrap(), job: Some(id("it")), hash };
    let new = shown.text.as_str().replace("Say so.", "Say this.");
    let saved = room.asks(save(&new, Some(shown.hash))).unwrap();
    assert_eq!((saved.job, saved.path.unwrap().as_str().to_owned(), saved.run), (id("it"), format!("{NOTES}/it.md"), None));
    assert_eq!(room.says("it").unwrap(), new);
    // From an older one, or from none: nothing is written.
    for hash in [Some(shown.hash), None] {
        assert!(code(room.asks(save(shown.text.as_str(), hash))).is_err());
        assert_eq!(room.says("it").unwrap(), new);
    }
    // What isn't right isn't written, and secrets aren't in what is said of it.
    let wrong = new.replace("schedule: manual", &format!("schedule: {SECRET}\nscript_env: [GH_TOKEN]"));
    let why = room.asks(save(&wrong, Some(hash_of(&new)))).unwrap_err();
    assert!(!why.message().contains(SECRET), "{why:?}");
    assert_eq!(room.says("it").unwrap(), new);

    // A new one, whose id nobody else has.
    let add = |id: &str| JobSave { text: Text::new(on(id, "manual", "")).unwrap(), job: None, hash: None };
    assert_eq!(code(room.asks(add("it"))).unwrap_err(), ErrorCode::AlreadyExists);
    let added = room.asks(add("new")).unwrap();
    assert!(room.row("new").enabled && added.path.unwrap().as_str().starts_with(NOTES));
}

/// It was on its way when a note was written, so it saw the old one: a job would run by that.
#[test]
fn a_look_from_before_a_note_was_written_says_nothing() {
    let mut room = Room::new();
    room.job("it", "manual", "");
    room.passes(LOOK);
    let old = room.desk.model()[Jobs].notes.iter().map(|(file, seen)| (file.clone(), seen.clone())).collect();
    let mut began = None;
    room.desk.does(|cx| began = Some(cx.unit()));
    room.asks(JobSetEnabled { job: id("it"), on: false }).unwrap();
    let folder = place(NOTES);
    let saw = Saw { real: Some(folder.clone()), folder, zone: Some(TimeZone::UTC), notes: old };
    room.desk.does(|cx| assert!(!takes_in(cx, began.unwrap(), saw)));
    assert!(!room.row("it").enabled);
}

/// The text itself is only for the window here, and no path is for somebody elsewhere.
#[test]
fn who_is_shown_what_of_a_note() {
    let mut room = Room::new();
    room.has("it", on("it", "manual", "script_env: [GH_TOKEN]\n").replace("Say so.", &format!("Use {SECRET} here.")));
    room.has("nameless", "---\nenabled: true\nschedule: manual\n---\n## Prompt\nx\n");
    room.has("twin", on("it", "manual", ""));
    room.passes(LOOK);
    let list = JobList { unread_only: None, job: Some(id("it")) };
    let mut browser = room.desk.browser();
    let mut agent = agent_of(&mut room, 1, Level::Free);
    room.passes(LOOK);
    let (here, there, by_agent) = (room.asks(list.clone()).unwrap(), room.asked(&mut browser, list.clone()).unwrap(), room.asked(&mut agent, list).unwrap());
    assert!(here.note.is_some() && there.note.is_none() && by_agent.note.is_none());
    assert!(here.jobs[0].path.is_some() && there.jobs[0].path.is_none() && there.folder.is_none());
    for list in [&here, &there, &by_agent] {
        let prompt = list.jobs[0].note.as_ref().unwrap().prompt.as_ref().unwrap();
        assert!(!format!("{:?}", list.jobs).contains(SECRET) && prompt.as_str().starts_with("Use "), "{prompt:?}");
    }
    // What has no id that is its own is told apart, and why.
    let broken = room.list().broken;
    let why = |name: &str| broken.iter().find(|it| it.note.as_str().contains(name)).unwrap_or_else(|| panic!("{broken:?}")).why.to_string();
    assert!(why("twin").contains("also that of it.md") && !why("nameless").is_empty());
    let view = room.desk.model();
    let view = jobs(&See { model: view, who: &Caller::UserHere {}, client: None }).unwrap();
    assert_eq!((view.jobs.len(), view.broken.len(), view.no_folder, view.paused), (1, 2, None, false));
}

#[test]
fn notes_are_the_first_files_of_their_folder() {
    let mut room = Room::new();
    let disk = files(&room.desk);
    disk.folder(format!("{NOTES}/a.md"));
    for name in [".b.md", "c.txt", "sub/d.md"] {
        disk.put(format!("{NOTES}/{name}"), on("other", "manual", ""));
    }
    for n in 0..201 {
        room.job(&format!("n{n:03}"), "manual", "");
    }
    room.passes(LOOK);
    let jobs = room.list().jobs;
    let names: Vec<_> = jobs.iter().map(|row| row.job.to_string()).collect();
    assert_eq!((names.len(), &*names[0], &*names[199]), (200, "n000", "n199"));
}

/// One that may only read, or only in its folder. A job isn't held by that, so it writes none and starts none.
#[test]
fn a_confined_agent_neither_writes_nor_runs_one() {
    for confinement in [Confinement::ReadOnly, Confinement::Sandboxed] {
        let mut room = Room::new();
        room.has("it", off(&script("it")));
        _ = agent_of(&mut room, 1, Level::Free);
        let mut agent = room.desk.program(for_agent(2));
        room.desk.does(|cx| {
            let user = StartedBy::User { role: AgentRole::TabAgent, asked: None };
            let project = origin(cx.model, &AgentId::here(1)).unwrap().project;
            begins(cx, AgentId::here(2), Origin::new(user, project, confinement, false)).unwrap();
        });
        room.passes(LOOK);
        let text = room.says("it");
        let wish = JobCreate { name: None, schedule: None, prompt: Some(Text::new("x").unwrap()), folder: None, owner: None };
        assert!(room.asked(&mut agent, wish).is_err());
        assert!(room.asked(&mut agent, JobSetEnabled { job: id("it"), on: true }).is_err());
        assert!(room.asked(&mut agent, JobRun { job: id("it") }).is_err());
        assert!(room.says("it") == text && room.list().jobs.len() == 1 && room.runs().is_empty(), "{confinement:?}");
    }
}

#[test]
fn an_agent_makes_a_job() {
    let mut room = Room::new();
    let mut agent = agent_of(&mut room, 1, Level::Balanced);
    let wish = JobCreate {
        name: Some(Line::new("Look at the logs").unwrap()),
        schedule: Some(Line::new("0 7 * * *").unwrap()),
        prompt: Some(Text::new("Look.").unwrap()),
        folder: Some(FileArg::new("/w/site").unwrap()),
        owner: None,
    };
    let made = room.asked(&mut agent, wish.clone()).unwrap();
    let row = room.row(&made.job.to_string());
    assert_eq!((row.name.as_str(), row.enabled, row.schedule_words.as_str(), row.next.is_some()), ("Look at the logs", true, "Every day at 7:00", true));
    // Another with that name has a file and an id of its own.
    let again = room.asked(&mut agent, wish.clone()).unwrap();
    assert!(again.job != made.job && again.path != made.path && room.list().jobs.len() == 2);
    // A time that isn't one is no job.
    assert_eq!(code(room.asked(&mut agent, JobCreate { schedule: Some(Line::new("at 2026-03-29 02:30").unwrap()), ..wish.clone() })).unwrap_err(), ErrorCode::BadArguments);
    assert_eq!(room.list().jobs.len(), 2);
    // Nor is one for a project that there isn't.
    let owner = Some(JobOwner::Project(JobOfProject { project: ProjectId::here(99) }));
    assert_eq!(code(room.asked(&mut agent, JobCreate { owner, ..wish.clone() })).unwrap_err(), ErrorCode::NotFound);
    // Without a folder there is nowhere to put it.
    let mut room = Room::without_notes();
    assert_eq!(code(room.asks(wish)).unwrap_err(), ErrorCode::NotNow);
    assert_eq!(room.list().jobs.len(), 0);
}

#[test]
fn a_job_gets_another_owner_and_goes_to_the_trash() {
    let mut room = Room::new();
    let [project] = projects(&mut room.desk, ["/w/site"]);
    room.window = room.desk.window();
    room.job("it", "manual", "");
    room.passes(LOOK);
    let owner = JobOwner::Project(JobOfProject { project });
    room.asks(JobSetOwner { job: id("it"), owner: Some(owner.clone()) }).unwrap();
    let row = room.row("it");
    assert_eq!((row.owner, row.project, row.owner_name.unwrap().as_str()), (Some(owner), Some(project), "site"));
    // (it is told by the name that it has by now)
    room.asks(ProjectRename { project, name: Line::new("Shop").unwrap() }).unwrap();
    assert_eq!(room.row("it").owner_name.unwrap().as_str(), "Shop");
    for (owner, line) in [(JobOwner::Chats(OwnedByChats {}), "chats"), (JobOwner::Nobody(OwnedByNobody {}), "none")] {
        room.asks(JobSetOwner { job: id("it"), owner: Some(owner) }).unwrap();
        assert!(room.says("it").unwrap().contains(&format!("for_project: {line}\n")));
    }
    let gone = JobOwner::Project(JobOfProject { project: ProjectId::here(99) });
    assert_eq!(code(room.asks(JobSetOwner { job: id("it"), owner: Some(gone) })).unwrap_err(), ErrorCode::NotFound);
    room.asks(JobSetOwner { job: id("it"), owner: None }).unwrap();
    assert_eq!(room.says("it").unwrap(), on("it", "manual", ""));

    // Not while it runs.
    let trash = JobTrash { job: id("it") };
    let run = room.runs_now("it").unwrap().run.unwrap();
    assert_eq!(agrees(&mut room, trash.clone()), Err(ErrorCode::NotNow));
    room.desk.does(|cx| super::super::ends(cx, &run, deckhand_protocol::command::automation::RunStatus::Ok, ""));
    room.passes(LOOK);
    assert_eq!(agrees(&mut room, trash), Ok(Done {}));
    assert!(room.says("it").is_none() && room.list().jobs.is_empty());
    // What it did stays.
    assert_eq!(room.ended("it").len(), 1);
}
/// The user is warned, and wants it.
fn agrees<C: CommandArgs + Into<Command>>(room: &mut Room, command: C) -> Result<C::Reply, ErrorCode> {
    let mut window = room.window.clone();
    room.desk.asks(&mut window, command);
    let (ask, _, token) = room.desk.question(&mut window).expect("a question");
    room.desk.asks(&mut window, ConfirmAccept { ask, token });
    room.passes(Duration::ZERO);
    let finished = room.desk.hears(&mut window).into_iter().filter(|it| matches!(it, CoreMessage::Finished(_))).collect();
    room.window = window;
    code(answer::<C>(finished).expect("it ended"))
}

#[test]
fn limits_are_all_taken_or_none_and_hold_after_a_restart() {
    let mut room = Room::new();
    let wrong = JobSetLimits { at_once: Some(2), week_usd: Some(-1.), ..NO_LIMITS };
    assert_eq!(code(room.asks(wrong)).unwrap_err(), ErrorCode::BadArguments);
    let limits = |room: &Room| jobs(&See { model: room.desk.model(), who: &Caller::UserHere {}, client: None }).unwrap().limits;
    let first = limits(&room);
    assert_eq!((first.at_once, first.same_call, first.silent_seconds, first.failures), (Some(0), Some(5), Some(600), Some(3)));
    // Limits alone must survive a power cut without any other command flushing them.
    room.limits(JobSetLimits { day_usd: Some(1.5), same_call: Some(0), silent_seconds: Some(0), failures: Some(0), ..NO_LIMITS });
    room.desk.restart(Ends::PowerCut);
    room.window = room.desk.window();
    let now = limits(&room);
    assert_eq!((now.day_usd, now.at_once, now.same_call, now.silent_seconds, now.failures), (Some(1.5), Some(0), Some(2), Some(1), Some(1)));
    // Pi path and pause each survive a power cut independently too.
    room.asks(JobSetPiPath { path: Some(HostPath::new("/opt/pi").unwrap()) }).unwrap();
    room.desk.restart(Ends::PowerCut);
    room.window = room.desk.window();
    assert_eq!(room.desk.model()[Jobs].rules.get(&()).unwrap().pi, Some(place("/opt/pi")));
    room.asks(JobPause { which: OrAll::ALL }).unwrap();
    room.desk.restart(Ends::PowerCut);
    let rules = room.desk.model()[Jobs].rules.get(&()).unwrap();
    assert_eq!((rules.paused, rules.pi.clone()), (true, Some(place("/opt/pi"))));
}

#[test]
fn the_form_opens_in_the_window_with_the_text() {
    let mut room = Room::new();
    room.job("it", "manual", "");
    room.passes(LOOK);
    let mut shows = |job: Option<&str>, open| {
        let mut window = room.window.clone();
        room.desk.asks(&mut window, ViewJobForm { open, job: job.map(id), owner: None });
        let said = room.desk.hears(&mut window);
        room.window = window;
        let form = said.into_iter().find_map(|it| if let CoreMessage::Call(call) = it { Some(call.what) } else { None });
        let Some(CallWhat::ShowJobForm(form)) = form else { panic!("{form:?}") };
        (form.open, form.job, form.text.map(|text| text.as_str().to_owned()))
    };
    assert_eq!(shows(Some("it"), true), (true, Some(id("it")), Some(on("it", "manual", ""))));
    assert_eq!(shows(Some("it"), false), (false, None, None));
    let (open, job, text) = shows(None, true);
    assert!(open && job.is_none() && super::super::Note::read(&text.unwrap(), "").id.is_some());
    // It is this machine's window that opens it.
    let mut browser = room.desk.browser();
    assert!(room.asked(&mut browser, ViewJobForm { open: true, job: None, owner: None }).is_err());
}

#[test]
fn a_job_that_paused_itself_wants_attention_and_one_that_somebody_paused_doesnt() {
    let mut room = Room::new();
    room.job("a", "manual", "");
    room.job("b", "manual", "");
    room.passes(LOOK);
    room.asks(JobPause { which: OrAll::This(deckhand_protocol::which::OneJob { job: id("b") }) }).unwrap();
    room.desk.does(|cx| {
        let paused = Some(Pause { why: Line::cleaned("3 failures in a row"), by_itself: true });
        cx.model[Jobs].jobs.insert(id("a"), Job { paused, ended: Some(Wall::at(5)), ..Job::default() });
    });
    let mut view = AttentionView { rows: vec![], proposals: 0, mail: 0 };
    in_attention(&See { model: room.desk.model(), who: &Caller::UserHere {}, client: None }, &mut view);
    let rows: Vec<_> = view.rows.into_iter().map(|row| (row.job.unwrap(), row.mark, row.at)).collect();
    assert_eq!(rows, [(id("a"), Mark::Error, Wall::at(5))]);
    assert_eq!(room.row("b").paused_why.unwrap().as_str(), "paused by you");
    assert!(files(&room.desk).get(format!("{NOTES}/b.md")).is_some());
}

fn same_project_agent(room: &mut Room) -> (Someone, ProjectId, ProjectId) {
    let [p1, p2] = projects(&mut room.desk, ["/w/p1", "/w/p2"]);
    let control = PolicyChange::Control(PolicyControl { role: AgentRole::TabAgent, control: Control::Deckhand });
    let act = PolicyChange::Act(PolicyAct { role: AgentRole::TabAgent, act: Act::WriteLibrary, decision: Decision::Allow });
    room.desk.does(|cx| is_on(cx, AgentId::here(1), p1, Level::Free, bounds(Some(Reach::SameProject)).into_iter().chain([control, act])));
    room.window = room.desk.window();
    (room.desk.program(for_agent(1)), p1, p2)
}

/// Authority follows execution `folder` (never `for_project`), checks both old and new targets on edits,
/// and re-checks freshly scanned notes on `JobRun`.
#[test]
fn authority_follows_execution_folder_and_rechecks_on_run_now() {
    let mut room = Room::new();
    let (mut agent, p1, p2) = same_project_agent(&mut room);

    // JobCreate: owner P1 with folder P2 must be refused; owner P2 with folder P1 must be refused; P1/P1 allowed.
    let wish = |owner: Option<ProjectId>, folder: Option<&str>| JobCreate {
        name: Some(Line::new("Scoped").unwrap()),
        schedule: Some(Line::new("manual").unwrap()),
        prompt: Some(Text::new("Check.").unwrap()),
        folder: folder.map(|f| FileArg::new(f).unwrap()),
        owner: owner.map(|project| JobOwner::Project(JobOfProject { project })),
    };
    assert_eq!(code(room.asked(&mut agent, wish(Some(p1), Some("/w/p2")))).unwrap_err(), ErrorCode::OutOfReach);
    assert_eq!(code(room.asked(&mut agent, wish(Some(p2), Some("/w/p1")))).unwrap_err(), ErrorCode::OutOfReach);
    let created = room.asked(&mut agent, wish(Some(p1), None)).unwrap();
    room.passes(LOOK);

    // JobSave (new): for_project P1 + folder P2 must be refused.
    let spoofed = on("spoof", "manual", "for_project: /w/p1\nfolder: /w/p2\n");
    assert_eq!(code(room.asked(&mut agent, JobSave { job: None, hash: None, text: Text::new(&spoofed).unwrap() })).unwrap_err(), ErrorCode::OutOfReach);

    // JobSave (edit): retargeting an existing P1 job's folder or for_project to P2 must be refused.
    let p1_text = room.asks(JobList { unread_only: None, job: Some(created.job.clone()) }).unwrap().note.unwrap();
    let move_folder = p1_text.text.as_str().replace("folder: /w/p1", "folder: /w/p2");
    assert_eq!(code(room.asked(&mut agent, JobSave { job: Some(created.job.clone()), hash: Some(p1_text.hash), text: Text::new(&move_folder).unwrap() })).unwrap_err(), ErrorCode::OutOfReach);
    let move_owner = p1_text.text.as_str().replace("for_project: /w/p1", "for_project: /w/p2");
    assert_eq!(code(room.asked(&mut agent, JobSave { job: Some(created.job.clone()), hash: Some(p1_text.hash), text: Text::new(&move_owner).unwrap() })).unwrap_err(), ErrorCode::OutOfReach);

    // JobSetOwner: retargeting an existing P1 job to P2 must be refused.
    assert_eq!(code(room.asked(&mut agent, JobSetOwner { job: created.job.clone(), owner: Some(JobOwner::Project(JobOfProject { project: p2 })) })).unwrap_err(), ErrorCode::OutOfReach);

    // Existing job with for_project P1 but execution folder P2: refused for SameProject agent.
    room.has("outside", on("outside", "manual", "for_project: /w/p1\nfolder: /w/p2\n"));
    room.passes(LOOK);
    assert_eq!(code(room.asked(&mut agent, JobRun { job: id("outside") })).unwrap_err(), ErrorCode::OutOfReach);
    assert_eq!(code(room.asked(&mut agent, JobSetEnabled { job: id("outside"), on: false })).unwrap_err(), ErrorCode::OutOfReach);
    assert_eq!(code(room.asked(&mut agent, JobPause { which: OrAll::This(OneJob { job: id("outside") }) })).unwrap_err(), ErrorCode::OutOfReach);

    // JobRun fresh-scan re-authorization: cached as /w/p1, moved to /w/p2 on disk before scan.
    room.has("moves", on("moves", "manual", "folder: /w/p1\n"));
    room.passes(LOOK);
    room.has("moves", on("moves", "manual", "folder: /w/p2\n"));
    assert_eq!(code(room.asked(&mut agent, JobRun { job: id("moves") })).unwrap_err(), ErrorCode::OutOfReach);
    assert!(room.running().is_empty());
}

#[test]
fn authority_follows_links_even_when_run_now_reads_identical_bytes() {
    for retarget in [true, false] {
        let mut room = Room::new();
        let (mut agent, _, _) = same_project_agent(&mut room);
        files(&room.desk).link("/w/p1/link", if retarget { "/w/p1" } else { "/w/p2" });
        room.job("it", "manual", "folder: /w/p1/link\n");
        room.passes(LOOK);
        if retarget {
            room.desk.asks(&mut agent, JobRun { job: id("it") });
            assert!(room.desk.is_at_work("Look {"));
            files(&room.desk).delete("/w/p1/link");
            files(&room.desk).link("/w/p1/link", "/w/p2");
            room.works();
            assert_eq!(code(answer::<JobRun>(room.desk.hears(&mut agent)).unwrap()).unwrap_err(), ErrorCode::OutOfReach);
        } else {
            assert_eq!(code(room.asked(&mut agent, JobRun { job: id("it") })).unwrap_err(), ErrorCode::OutOfReach);
        }
        assert!(room.running().is_empty());
    }
}

#[test]
fn job_writes_verify_execution_folders_before_writing() {
    for changes_old in [false, true] {
        let mut room = Room::new();
        let (mut agent, _, _) = same_project_agent(&mut room);
        files(&room.desk).link("/w/p1/link", "/w/p1");
        let direct = on("it", "manual", "folder: /w/p1\n");
        let link = on("it", "manual", "folder: /w/p1/link\n");
        let (old, new) = if changes_old { (link, direct) } else { (direct, link) };
        room.has("it", old.clone());
        room.passes(LOOK);
        room.desk.asks(&mut agent, JobSave { job: Some(id("it")), hash: Some(hash_of(&old)), text: Text::new(new).unwrap() });
        assert!(room.desk.is_at_work("note "));
        files(&room.desk).delete("/w/p1/link");
        files(&room.desk).link("/w/p1/link", "/w/p2");
        room.works();
        assert_eq!(code(answer::<JobSave>(room.desk.hears(&mut agent)).unwrap()).unwrap_err(), ErrorCode::Stale);
        assert_eq!(room.says("it").unwrap(), old);
    }
}

fn replace_doc(room: &mut Room, agent: &mut Someone, old: &str, new: &str) -> Result<(), ErrorCode> {
    let target = DocTarget::Path(DocAtPath { path: FileArg::new(format!("{NOTES}/it.md")).unwrap() });
    let doc = room.asked_of_all(agent, DocOpen { target, attach: Some(true), interactive: None }).unwrap();
    assert_eq!(room.desk.bytes(agent.link, &doc.text), old.as_bytes());
    let change = DocChange { at: Count::from(0), delete: Count::from(old.len() as u32), insert: new.into() };
    let rev = room.asked_of_all(agent, DocEdit { doc: doc.doc, base_rev: doc.rev, changes: vec![change], group: None }).unwrap().rev;
    code(room.asked_of_all(agent, DocSave { doc: doc.doc, rev, replacing: None })).map(|_| ())
}

#[test]
fn doc_save_checks_both_execution_folders_even_on_free() {
    let alias = format!("{NOTES}/link");
    for level in [Level::Free, Level::Balanced] {
        for (from, to, expected) in [
            (NOTES, "/w/p2", Err(ErrorCode::OutOfReach)),
            ("/w/p2", NOTES, Err(ErrorCode::OutOfReach)),
            (&alias, NOTES, Err(ErrorCode::OutOfReach)),
            (NOTES, &alias, Err(ErrorCode::Stale)),
            (NOTES, NOTES, Ok(())),
        ] {
            let mut room = Room::new();
            let [project, _] = projects(&mut room.desk, [NOTES, "/w/p2"]);
            room.desk.does(|cx| is_on(cx, AgentId::here(1), project, level, bounds(Some(Reach::SameProject))));
            files(&room.desk).link(&alias, "/w/p2");
            let old = on("it", "manual", &format!("folder: {from}\n"));
            let new = on("it", "manual", &format!("folder: {to}\nnotify: never\n"));
            room.has("it", old.clone());
            room.passes(LOOK);
            let mut agent = room.desk.program(for_agent(1));
            let result = replace_doc(&mut room, &mut agent, &old, &new);
            assert_eq!(result, expected, "{level:?} {from} -> {to}");
            assert_eq!(room.says("it").unwrap(), if result.is_ok() { new } else { old });
        }
    }
}

#[test]
fn doc_save_compares_against_replaced_disk_revision_not_stale_cache() {
    let enabled = script("it");
    for (disk, new) in [(off(&enabled), enabled.clone()), (enabled.replace("ls", "pwd"), on("it", "manual", ""))] {
        let mut room = Room::new();
        room.has("it", enabled.clone());
        let [project] = projects(&mut room.desk, [NOTES]);
        room.desk.does(|cx| is_on(cx, AgentId::here(1), project, Level::Balanced, bounds(Some(Reach::AllLocal))));
        room.passes(LOOK);
        room.has("it", disk.clone());
        let mut agent = room.desk.program(for_agent(1));
        assert_eq!(replace_doc(&mut room, &mut agent, &disk, &new), Err(ErrorCode::UserOnly));
        assert_eq!(room.says("it").unwrap(), disk);
    }
}

/// `doc.save` blocks `AgentRole::Job`, confined (`Sandboxed`/`ReadOnly`), and `!shell` agents even on `Level::Free`.
#[test]
fn doc_save_blocks_job_confined_and_shell_less_agents() {
    use deckhand_protocol::{
        command::files::{DiskHas, OnDisk},
        id::{SandboxId, SessionId},
    };

    for case in ["job_role", "no_shell"] {
        let mut room = Room::new();
        room.has("it", on("it", "manual", ""));
        let [project] = projects(&mut room.desk, [NOTES]);
        room.desk.does(|cx| is_on(cx, AgentId::here(1), project, Level::Free, bounds(Some(Reach::AllLocal))));
        let (role, shell) = match case {
            "job_role" => (AgentRole::Job, true),
            "no_shell" => (AgentRole::TabAgent, false),
            _ => unreachable!(),
        };
        room.desk.does(|cx| {
            let user = StartedBy::User { role, asked: None };
            begins(cx, AgentId::here(2), Origin::new(user, Some(project), Confinement::None, shell)).unwrap();
        });
        room.passes(LOOK);
        let token = Token { caller: Caller::Agent { agent: AgentId::here(2), role }, ..for_agent(2) };
        let mut agent = room.desk.program(token);
        let target = DocTarget::Path(DocAtPath { path: FileArg::new(format!("{NOTES}/it.md")).unwrap() });
        let doc = room.asked_of_all(&mut agent, DocOpen { target, attach: Some(true), interactive: None }).unwrap();
        let text = room.says("it").unwrap();
        assert_eq!(room.desk.bytes(agent.link, &doc.text), text.as_bytes());
        let at = text.find("---\n# it").unwrap();
        let change = DocChange { at: Count::from(at as u32), delete: Count::from(0), insert: "notify: never\n".into() };
        let rev = room.asked_of_all(&mut agent, DocEdit { doc: doc.doc, base_rev: doc.rev, changes: vec![change], group: None }).unwrap().rev;
        let saved = room.asked_of_all(&mut agent, DocSave { doc: doc.doc, rev, replacing: None });
        assert_eq!(code(saved.map(|_| ())), Err(ErrorCode::UserOnly), "{case}");
        assert_eq!(room.says("it").unwrap(), text, "{case}");
    }

    // Confined agents (Sandboxed, ReadOnly, and Caller::Sandboxed) are also blocked directly by InNotes::may_say
    // even if a document is in OwnSession on Level::Free.
    let mut room = Room::new();
    let text = on("it", "manual", "");
    room.has("it", text.clone());
    let [project] = projects(&mut room.desk, [NOTES]);
    room.desk.does(|cx| is_on(cx, AgentId::here(1), project, Level::Free, bounds(Some(Reach::AllLocal))));
    room.desk.does(|cx| {
        let user = StartedBy::User { role: AgentRole::TabAgent, asked: None };
        begins(cx, AgentId::here(2), Origin::new(user.clone(), Some(project), Confinement::Sandboxed, true)).unwrap();
        begins(cx, AgentId::here(3), Origin::new(user, Some(project), Confinement::ReadOnly, true)).unwrap();
    });
    room.passes(LOOK);
    let file = place(&format!("{NOTES}/it.md"));
    let replacing = OnDisk::File(DiskHas { hash: hash_of(&text) });
    let proposed = text.replace("Say so.", "Say else.");
    for caller in [
        Caller::Agent { agent: AgentId::here(2), role: AgentRole::TabAgent },
        Caller::Agent { agent: AgentId::here(3), role: AgentRole::TabAgent },
        Caller::Sandboxed { sandbox: SandboxId::new(1u64), session: SessionId::here(1) },
    ] {
        let err = super::super::command::may_write_note(room.desk.model(), &caller, &file, &replacing, proposed.as_bytes()).unwrap_err();
        assert_eq!(err.code(), ErrorCode::UserOnly, "{caller:?}");
    }
}

/// `JobTrash` refuses if the note path was replaced by a symlink pointing elsewhere, even with identical bytes.
#[test]
fn job_trash_refuses_replacement_symlink() {
    let mut room = Room::new();
    let text = on("it", "manual", "");
    room.has("it", text.clone());
    room.passes(LOOK);
    files(&room.desk).put("/w/outside.md", text);
    files(&room.desk).delete(format!("{NOTES}/it.md"));
    files(&room.desk).link(format!("{NOTES}/it.md"), "/w/outside.md");
    assert_eq!(agrees(&mut room, JobTrash { job: id("it") }), Err(ErrorCode::Stale));
    assert!(files(&room.desk).get("/w/outside.md").is_some(), "outside target must not be trashed");
}

/// `Saved::NotKept` (sync failure) is refused honestly instead of acknowledged as durable success.
#[test]
fn note_save_refuses_when_drive_cannot_keep_it() {
    let mut room = Room::new();
    room.job("it", "manual", "");
    room.passes(LOOK);
    let shown = room.asks(JobList { unread_only: None, job: Some(id("it")) }).unwrap().note.unwrap();
    // Mode 0o300 allows writing/searching the folder, but forbids reading it for directory fsync -> Saved::NotKept.
    files(&room.desk).mode(NOTES, 0o300);
    let new = shown.text.as_str().replace("Say so.", "Say this.");
    let res = room.asks(JobSave { job: Some(id("it")), hash: Some(shown.hash), text: Text::new(&new).unwrap() });
    files(&room.desk).mode(NOTES, 0o755);
    assert_eq!(code(res).unwrap_err(), ErrorCode::NoAccess);
}

/// Both `docs::News::Saved` and `workspace::News::OnDisk` invalidate an already-in-flight scan.
#[test]
fn docs_save_and_disk_news_invalidate_in_flight_scan() {
    let mut room = Room::new();
    room.job("it", "manual", "");
    let [project] = projects(&mut room.desk, [NOTES]);
    room.desk.does(|cx| is_on(cx, AgentId::here(1), project, Level::Balanced, bounds(Some(Reach::AllLocal))));
    room.passes(LOOK);

    let old_notes = |room: &Room| room.desk.model()[Jobs].notes.iter().map(|(file, seen)| (file.clone(), seen.clone())).collect();
    let folder = place(NOTES);

    // 1. Docs save invalidates an in-flight scan started earlier.
    let stale_notes = old_notes(&room);
    let mut began = None;
    room.desk.does(|cx| began = Some(cx.unit()));
    let mut agent = room.desk.program(for_agent(1));
    let target = DocTarget::Path(DocAtPath { path: FileArg::new(format!("{NOTES}/it.md")).unwrap() });
    let doc = room.asked_of_all(&mut agent, DocOpen { target, attach: Some(true), interactive: None }).unwrap();
    let text = room.says("it").unwrap();
    assert_eq!(room.desk.bytes(agent.link, &doc.text), text.as_bytes());
    let at = text.find("enabled: true").unwrap();
    let change = DocChange { at: Count::from(at as u32), delete: Count::from("enabled: true".len() as u32), insert: "enabled: false".into() };
    let rev = room.asked_of_all(&mut agent, DocEdit { doc: doc.doc, base_rev: doc.rev, changes: vec![change], group: None }).unwrap().rev;
    room.asked_of_all(&mut agent, DocSave { doc: doc.doc, rev, replacing: None }).unwrap();
    let saw = Saw { real: Some(folder.clone()), folder: folder.clone(), zone: Some(TimeZone::UTC), notes: stale_notes };
    room.desk.does(|cx| assert!(!takes_in(cx, began.unwrap(), saw)));

    // 2. Filesystem watch news (`workspace::News::OnDisk`) invalidates an in-flight scan started earlier.
    let stale_notes = old_notes(&room);
    let mut began = None;
    room.desk.does(|cx| began = Some(cx.unit()));
    room.desk.does(|cx| cx.tell(workspace::News::OnDisk([place(NOTES)].into())));
    let saw = Saw { real: Some(folder.clone()), folder, zone: Some(TimeZone::UTC), notes: stale_notes };
    room.desk.does(|cx| assert!(!takes_in(cx, began.unwrap(), saw)));
}

#[test]
fn unrelated_saves_during_scheduled_and_manual_scans_do_not_delay_admission() {
    for manual in [true, false] {
        let mut room = Room::new();
        room.job("it", if manual { "manual" } else { "0 10 * * *" }, "");
        room.passes(LOOK);
        let path = "/w/site/other.md";
        files(&room.desk).put(path, "other");
        let mut editor = room.desk.window();
        let target = DocTarget::Path(DocAtPath { path: FileArg::new(path).unwrap() });
        let doc = room.asked_of_all(&mut editor, DocOpen { target, attach: Some(true), interactive: None }).unwrap();
        assert_eq!(room.desk.bytes(editor.link, &doc.text), b"other");
        let mut rev = doc.rev;
        if manual {
            room.desk.asks(&mut editor, JobRun { job: id("it") });
        } else {
            room.shows(jiff::civil::date(2026, 3, 2).at(10, 0, 0, 0));
            room.desk.later(LOOK);
        }
        assert!(room.desk.is_at_work("Look {"));
        for _ in 0..5 {
            let change = DocChange { at: Count::from(0), delete: Count::from(0), insert: "x".into() };
            room.desk.asks(&mut editor, DocEdit { doc: doc.doc, base_rev: rev, changes: vec![change], group: None });
            rev = answer::<DocEdit>(room.desk.hears(&mut editor)).unwrap().unwrap().rev;
            room.desk.asks(&mut editor, DocSave { doc: doc.doc, rev, replacing: None });
            room.desk.works("Writes");
            answer::<DocSave>(room.desk.hears(&mut editor)).unwrap().unwrap();
        }
        room.desk.works("Look {");
        assert_eq!(room.running(), ["it"], "manual={manual}");
    }
}

/// `JobRun` waits passively while a write is active instead of spinning `Look` jobs, and caps repeated stale scans cleanly.
#[test]
fn run_now_waits_for_active_write_without_spinning_looks() {
    let mut room = Room::new();
    room.job("it", "manual", "");
    room.passes(LOOK);
    let shown = room.asks(JobList { unread_only: None, job: Some(id("it")) }).unwrap().note.unwrap();
    let updated = shown.text.as_str().replace("Say so.", "Say updated.");

    // Start a write and hold its worker job pending.
    let mut w1 = room.window.clone();
    room.desk.asks(&mut w1, JobSave { job: Some(id("it")), hash: Some(shown.hash), text: Text::new(&updated).unwrap() });
    assert!(room.desk.is_at_work("note "));

    // Send JobRun while the write is active: it must NOT submit any Look job yet.
    let mut w2 = room.desk.window();
    room.desk.asks(&mut w2, JobRun { job: id("it") });
    assert!(!room.desk.is_at_work("Look {"), "JobRun must wait for active write instead of submitting Look");

    // Finish the write; JobRun now runs a single Look and admits the updated revision.
    room.desk.works("note ");
    assert!(room.desk.is_at_work("Look {"));
    room.desk.works("Look {");
    let reply = answer::<JobRun>(room.desk.hears(&mut w2)).expect("JobRun answered").unwrap();
    assert!(reply.run.is_some());
    assert_eq!(room.runs()[0].1.note, hash_of(&updated));

    // Bounded retry cap: if scans are repeatedly invalidated, JobRun stops with Busy instead of looping forever.
    room.ends("it", deckhand_protocol::command::automation::RunStatus::Ok);
    let mut w3 = room.desk.window();
    room.desk.asks(&mut w3, JobRun { job: id("it") });
    let mut looks = 0;
    while room.desk.is_at_work("Look {") {
        // Invalidate the in-flight scan right before it completes.
        room.desk.does(|cx| cx.tell(workspace::News::OnDisk([place(NOTES)].into())));
        room.desk.works("Look {");
        looks += 1;
        assert!(looks <= 6, "too many Look retries: {looks}");
    }
    let reply = answer::<JobRun>(room.desk.hears(&mut w3)).expect("JobRun finished");
    assert_eq!(code(reply).unwrap_err(), ErrorCode::Busy);
    assert_eq!(looks, 4);
}

/// Remote/browser callers must not see raw host paths in `schedule`, `schedule_words`, `owner_name`, or `JobNote.model`.
#[test]
fn remote_view_redacts_host_paths_in_all_text_fields() {
    let mut room = Room::new();
    let [project] = projects(&mut room.desk, ["/w/site"]);
    room.window = room.desk.window();
    room.asks(ProjectRename { project, name: Line::new("Project /Users/alice/secret-proj").unwrap() }).unwrap();
    room.has("broken-sched", "---\nid: broken-sched\nenabled: true\nschedule: /Users/alice/secret-sched\nfolder: /w/site\n---\n## Prompt\nhi\n");
    room.has("with-model", on("with-model", "manual", "folder: /w/site\nmodel: ~/secret-tilde/model\n"));
    room.passes(LOOK);
    let mut browser = room.desk.browser();
    let remote = room.asked(&mut browser, JobList { unread_only: None, job: None }).unwrap();
    let broken_row = remote.jobs.iter().find(|r| r.job == id("broken-sched")).unwrap();
    let model_row = remote.jobs.iter().find(|r| r.job == id("with-model")).unwrap();
    for field in [
        broken_row.schedule.as_str(),
        broken_row.schedule_words.as_str(),
        broken_row.owner_name.as_ref().unwrap().as_str(),
        model_row.owner_name.as_ref().unwrap().as_str(),
        model_row.note.as_ref().unwrap().model.as_ref().unwrap().as_str(),
    ] {
        assert!(!field.contains("/Users/alice") && !field.contains("~/secret-tilde"), "leaked host path in {field:?}");
    }
}

/// `JobStop { which: OneJob }` still stops a running job after its note file was deleted or became nameless.
#[test]
fn job_stop_stops_running_job_even_after_note_is_deleted_or_broken() {
    for kind in ["deleted", "nameless"] {
        let mut room = Room::new();
        room.job("it", "manual", "");
        room.passes(LOOK);
        let run = room.runs_now("it").unwrap().run.unwrap();
        // Mark the run as having an active child so it stays running after the note disappears.
        room.desk.does(|cx| {
            let child = Some(cx.new_child());
            let run = cx.model[Jobs].runs.change(&run).unwrap();
            (run.child, run.owes) = (child, std::collections::BTreeSet::new());
        });
        match kind {
            "deleted" => files(&room.desk).delete(format!("{NOTES}/it.md")),
            "nameless" => room.has("it", "---\nenabled: true\nschedule: manual\n---\n## Prompt\nx\n"),
            _ => unreachable!(),
        }
        room.passes(LOOK);
        assert!(seen(room.desk.model(), &id("it")).is_none(), "{kind}");
        let stopped = room.asks(JobStop { which: OrAll::This(OneJob { job: id("it") }) }).unwrap();
        assert_eq!(stopped.count.get(), 1, "{kind}");
        assert_eq!(room.desk.model()[Jobs].runs.get(&run).unwrap().stop, Some(deckhand_protocol::command::automation::RunStatus::Stopped), "{kind}");
    }
}

/// Unbounded callers (`UserHere`, `AllLocal` agents) can create and save jobs targeting symlinked or not-yet-existing execution folders.
#[test]
fn unbounded_callers_can_create_and_save_symlinked_or_missing_execution_folders() {
    let mut room = Room::new();
    files(&room.desk).link("/w/alias", "/w/site");
    for (name, folder) in [("linked", "/w/alias"), ("future", "/w/not-created-yet")] {
        let created = room
            .asks(JobCreate {
                name: Some(Line::new(name).unwrap()),
                schedule: Some(Line::new("manual").unwrap()),
                prompt: Some(Text::new("Say hi.").unwrap()),
                folder: Some(FileArg::new(folder).unwrap()),
                owner: None,
            })
            .unwrap();
        let job = created.job;
        let shown = room.asks(JobList { unread_only: None, job: Some(job.clone()) }).unwrap().note.unwrap();
        let next_folder = if folder == "/w/alias" { "/w/not-created-yet" } else { "/w/alias" };
        let updated = shown.text.as_str().replace(folder, next_folder);
        room.asks(JobSave { job: Some(job), hash: Some(shown.hash), text: Text::new(&updated).unwrap() }).unwrap();
    }
}
