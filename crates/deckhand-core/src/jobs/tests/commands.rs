//! What somebody asks for by a command, and what the user agrees to with it. (Which text gives a job more is `judged`'s.)

use std::time::Duration;

use deckhand_protocol::{
    agent::Confinement,
    caller::{AgentRole, Caller},
    command::{
        Command, CommandArgs,
        automation::{JobCreate, JobList, JobOfProject, JobOwner, JobPause, JobRun, JobSave, JobSetEnabled, JobSetLimits, JobSetOwner, JobSetPiPath, JobTrash, OwnedByChats, OwnedByNobody},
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
    which::OrAll,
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
    engine::testing::{Ends, Someone, for_agent, is_on, probe::bounds},
    policy::{Origin, StartedBy, begins, origin},
    views::See,
    workspace::testing::{files, projects},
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
    room.limits(JobSetLimits { day_usd: Some(1.5), same_call: Some(0), silent_seconds: Some(0), failures: Some(0), ..NO_LIMITS });
    room.asks(JobSetPiPath { path: Some(HostPath::new("/opt/pi").unwrap()) }).unwrap();
    room.asks(JobPause { which: OrAll::ALL }).unwrap();
    room.desk.restart(Ends::PowerCut);
    let now = limits(&room);
    assert_eq!((now.day_usd, now.at_once, now.same_call, now.silent_seconds, now.failures), (Some(1.5), Some(0), Some(2), Some(1), Some(1)));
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
