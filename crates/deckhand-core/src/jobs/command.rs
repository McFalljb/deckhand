//! The commands about jobs. **Consent is to bytes:** what a command gives a job is judged by its note as it was read last and by what that
//! would say then, the question names both, and it is written over nothing but the first (D19).

use std::sync::Arc;

use deckhand_protocol::{
    authority::{Is, Target},
    caller::Caller,
    command::{
        automation::{
            JobCreate, JobList, JobListReply, JobOwner, JobPause, JobReply, JobResume, JobRun, JobSave, JobSetEnabled, JobSetLimits, JobSetOwner, JobSetPiPath, JobStop, JobTrash, RunStatus,
        },
        desk::{CountReply, Done, ViewJobForm},
    },
    error::{ErrorCode, Refusal},
    id::{JobId, ProjectId},
    message::{CallWhat, ShowJobForm},
    number::Count,
    policy::{Level, Reach},
    text::{FileArg, FileKind, Line, Sha256, Text},
    which::OrAll,
};
use jiff::{civil::Date, tz::TimeZone};

use super::{
    Jobs, Note, Secrets,
    admit::{self, named},
    clock, create, edit, file_name, hash_of, judge,
    look::{self, Change, Changed, Written},
    save, secrets_of,
    state::{self, Pause, Rules, Seen, current},
    text_for, view,
};
use crate::{
    docs,
    engine::{Cx, Handle, Outcome, Step, UnitNo, Warning, on},
    model::{Model, place::Place},
    policy, workspace,
};

// ---- what a command is about

/// How far from the caller a job of this owner is.
fn at(cx: &Cx<'_>, owner: Option<JobOwner>) -> Reach {
    let own: Option<ProjectId> = if let Caller::Agent { agent, .. } = cx.caller { policy::origin(cx.model, agent).and_then(|origin| origin.project) } else { None };
    let theirs = if let Some(JobOwner::Project(it)) = owner { Some(it.project) } else { None };
    policy::between(cx.model, own, theirs)
}
/// Of one that is gone by its own doing, nobody asks any more.
fn about(cx: &Cx<'_>, job: &JobId, is: impl FnOnce(&Seen) -> Is, gone: Is) -> Result<Target, Refusal> {
    match named(cx.model, job) {
        Ok((_, seen)) => Ok(Target::new(at(cx, view::places(cx.model).whose(&seen.note.for_project, &seen.note.folder).owner), is(seen))),
        Err(_) if cx.has_begun() => Ok(Target::new(Reach::OwnSession, gone)),
        Err(why) => Err(why),
    }
}
fn about_job(cx: &Cx<'_>, job: &JobId) -> Result<Target, Refusal> {
    about(cx, job, |_| Is::Job, Is::Job)
}
/// `new`: what its note would say. What can't be written is refused for that, and not asked about.
fn about_text(cx: &Cx<'_>, job: &JobId, new: impl FnOnce(&Seen) -> Option<String>) -> Result<Target, Refusal> {
    let is = |seen: &Seen| Is::JobText { beyond_author: new(seen).is_some_and(|new| judge(Some(&seen.text), &new).beyond_author) };
    about(cx, job, is, Is::JobText { beyond_author: false })
}
fn about_all(cx: &Cx<'_>, which: &OrAll<deckhand_protocol::which::OneJob>) -> Result<Target, Refusal> {
    match which {
        OrAll::This(one) => about_job(cx, &one.job),
        OrAll::All(_) => Ok(Target::new(Reach::AllLocal, Is::Job)),
    }
}
/// The very text that somebody agrees to.
fn version(hash: Sha256) -> String {
    hash.to_string()[..12].into()
}
fn note_of(cx: &Cx<'_>, job: &JobId) -> String {
    named(cx.model, job).map_or_else(|_| "a text that is gone".into(), |(_, seen)| version(seen.hash()))
}

// ---- looking

impl Handle<Jobs> for JobList {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<JobListReply> {
        let (mut jobs, mut broken) = view::all(&cx.see());
        let unread = view::unread(&jobs);
        let note = match &self.job {
            Some(job) => {
                let (_, seen) = named(cx.model, job)?;
                broken.clear();
                jobs.retain(|row| row.job == *job);
                text_for(cx.caller, &seen.text)
            }
            None => None,
        };
        if self.unread_only == Some(true) {
            jobs.retain(|row| row.unread.get() > 0);
        }
        let folder = cx.model[Jobs].folder.get(&()).and_then(|folder| cx.see().host(&folder.named));
        let paused = state::rules(cx.model).is_none_or(|rules| rules.paused);
        Ok(JobListReply { jobs, broken, paused, unread, folder, note }.into())
    }
}

// ---- writing a note

/// Where a new one goes.
fn folder(cx: &Cx<'_>) -> Result<Place, Refusal> {
    let folder = cx.model[Jobs].folder.get(&()).ok_or_else(|| Refusal::new(ErrorCode::NotNow, "There is no folder for jobs yet. The user can choose a main folder in Settings."))?;
    Ok(folder.real.clone().unwrap_or_else(|| folder.named.clone()))
}
fn zone(model: &Model) -> Option<&TimeZone> {
    model[Jobs].folder.get(&())?.zone.as_ref()
}
fn today(cx: &Cx<'_>) -> Date {
    clock::local(zone(cx.model).unwrap_or(&TimeZone::UTC), cx.now().wall).date()
}
/// Short, as people see it in their notes, and no other job's.
fn new_id(cx: &mut Cx<'_>) -> JobId {
    loop {
        let id = JobId::named(&cx.nonce()[..6]).expect("letters and digits");
        if state::seen(cx.model, &id).is_none() && cx.model[Jobs].jobs.find(&id).is_none() {
            return id;
        }
    }
}
fn makes(cx: &mut Cx<'_>, id: JobId, text: String) -> Outcome<JobReply> {
    let note = Note::read(&text, "");
    let name = file_name(note.told(&secrets_of(cx.model, &note)).name.as_str());
    let change = Change::New { folder: folder(cx)?, name, text: text.into() };
    cx.wait(on::work(change), Written(id))
}
/// Over the text that it was made from, and no other. Nothing is written that is there already.
fn changes(cx: &mut Cx<'_>, job: &JobId, new: impl FnOnce(&Seen) -> Result<String, Refusal>) -> Outcome<Done> {
    let (file, seen) = named(cx.model, job)?;
    let text = edit::that_fits(new(seen)?)?;
    if *text == *seen.text {
        return Ok(Done {}.into());
    }
    let change = Change::Text { file: file.clone(), is: seen.hash(), text: text.into() };
    cx.wait(on::work(change), Changed)
}

impl Handle<Jobs> for JobSave {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        let Some(job) = &self.job else {
            let note = Note::read(self.text.as_str(), "");
            let owner = view::places(cx.model).whose(&note.for_project, &note.folder).owner;
            return Ok(Target::new(at(cx, owner), Is::JobText { beyond_author: judge(None, self.text.as_str()).beyond_author }));
        };
        about_text(cx, job, |_| Some(self.text.as_str().into()))
    }
    fn asks(&self, _: &Cx<'_>) -> String {
        let new = version(hash_of(self.text.as_str()));
        match (&self.job, self.hash) {
            (Some(job), Some(old)) => format!("Save the note of the job {job}: text {new} in place of {}.", version(old)),
            _ => format!("Save a new job: text {new}."),
        }
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<JobReply> {
        folder(cx)?;
        let note = Note::read(self.text.as_str(), "").here(zone(cx.model));
        let secrets = secrets_of(cx.model, &note);
        let old = self.job.as_ref().map(|job| named(cx.model, job)).transpose()?.map(|(file, seen)| (file.clone(), seen.text.clone()));
        let text = save(old.as_ref().map(|(_, text)| &**text), self.text.as_str(), self.hash, &secrets)?;
        if let Some(why) = note.why_broken() {
            return Err(edit::cant_be(why, &secrets));
        }
        let id = note.id.expect("one that isn't broken has one");
        match old {
            Some((file, old)) => {
                let is = hash_of(&old);
                cx.wait(on::work(Change::Text { file, is, text: text.into() }), Written(id))
            }
            None if state::seen(cx.model, &id).is_some() => Err(Refusal::new(ErrorCode::AlreadyExists, format!("There is a job with the id {id} already. Give this one its own."))),
            None => makes(cx, id, text),
        }
    }
}

/// With its folder as this machine names it: a browser says it by a handle.
fn of_here(cx: &Cx<'_>, wish: &JobCreate) -> Result<JobCreate, Refusal> {
    let folder = match &wish.folder {
        Some(folder) if !cx.see().is_elsewhere() && matches!(folder.kind(), FileKind::Whole(_) | FileKind::Home(_)) => Some(folder.clone()),
        Some(folder) => Some(FileArg::from(cx.place(folder, None)?.told())),
        None => None,
    };
    Ok(JobCreate { folder, ..wish.clone() })
}
impl Handle<Jobs> for JobCreate {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        let places = view::places(cx.model);
        // (whatever id it gets)
        let text = create(&of_here(cx, self)?, &places, &JobId::named("new").expect("a name"), today(cx), &Secrets::default())?;
        let note = Note::read(&text, "");
        Ok(Target::new(at(cx, places.whose(&note.for_project, &note.folder).owner), Is::JobText { beyond_author: judge(None, &text).beyond_author }))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<JobReply> {
        folder(cx)?;
        let id = new_id(cx);
        let text = create(&of_here(cx, &self)?, &view::places(cx.model), &id, today(cx), &Secrets::default())?;
        if let Some(why) = Note::read(&text, "").here(zone(cx.model)).why_broken() {
            return Err(edit::cant_be(why, &Secrets::default()));
        }
        makes(cx, id, text)
    }
}
impl Handle<Jobs> for JobSetEnabled {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        // (one that is switched off starts nothing)
        let about = about_text(cx, &self.job, |seen| edit::switched(&seen.text, self.on).ok())?;
        Ok(Target { harmless: !self.on, ..about })
    }
    fn asks(&self, cx: &Cx<'_>) -> String {
        format!("Switch the job {} {}, as its note is now: text {}.", self.job, if self.on { "on" } else { "off" }, note_of(cx, &self.job))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let (_, seen) = named(cx.model, &self.job)?;
        let is_over = |schedule| cx.model[Jobs].jobs.get(&self.job).is_some_and(|job| admit::is_used_up(job, schedule));
        if self.on && seen.note.schedule.as_ref().is_some_and(is_over) {
            return Err(Refusal::new(ErrorCode::NotNow, "This job runs once, and its time is over. Give it another one."));
        }
        let secrets = secrets_of(cx.model, &seen.note);
        changes(cx, &self.job, |seen| edit::switched(&seen.text, self.on).map_err(|why| edit::cant_be(&why, &secrets)))
    }
}
impl Handle<Jobs> for JobSetOwner {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        about_text(cx, &self.job, |seen| view::places(cx.model).set_owner(&seen.text, self.owner.as_ref())?.ok())
    }
    fn asks(&self, cx: &Cx<'_>) -> String {
        format!("Give the job {} another owner in the list of jobs, as its note is now: text {}.", self.job, note_of(cx, &self.job))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let places = view::places(cx.model);
        let secrets = secrets_of(cx.model, &named(cx.model, &self.job)?.1.note);
        changes(cx, &self.job, |seen| {
            let text = places.set_owner(&seen.text, self.owner.as_ref()).ok_or_else(|| Refusal::new(ErrorCode::NotFound, "There is no such project."))?;
            text.map_err(|why| edit::cant_be(&why, &secrets))
        })
    }
}
impl Handle<Jobs> for JobTrash {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        about_job(cx, &self.job)
    }
    fn warns(&self, cx: &Cx<'_>) -> Option<Warning> {
        let (file, seen) = named(cx.model, &self.job).ok()?;
        let name = seen.note.told(&secrets_of(cx.model, &seen.note)).name;
        Some(Warning::new(&(&self.job, seen.hash()), format!("The note of the job {name:?} ({}) goes to the Trash. Its run history stays in Deckhand's data folder.", cx.see().named(file))))
    }
    fn asks(&self, _: &Cx<'_>) -> String {
        format!("Move the job {} to the Trash.", self.job)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let (file, seen) = named(cx.model, &self.job)?;
        if current(cx.model, &self.job).is_some() {
            return Err(Refusal::new(ErrorCode::NotNow, "This job is running: stop it first."));
        }
        let change = Change::Trash { file: file.clone(), is: seen.hash() };
        cx.wait(on::work(change), Changed)
    }
}

// ---- running, and not

#[derive(Debug, Clone, PartialEq)]
struct RunsNow {
    job: JobId,
    began: UnitNo,
}
fn looks_first(cx: &mut Cx<'_>, job: JobId) -> Outcome<JobReply> {
    let look = look::look(cx.model).ok_or_else(|| Refusal::new(ErrorCode::NotFound, format!("There is no job {job}.")))?;
    let began = cx.unit();
    cx.wait(on::work(look), RunsNow { job, began })
}
impl Handle<Jobs> for JobRun {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        about_job(cx, &self.job)
    }
    /// What its note says now, and not what it said when somebody looked last.
    fn run(self, cx: &mut Cx<'_>) -> Outcome<JobReply> {
        looks_first(cx, self.job)
    }
}
impl Step for RunsNow {
    type Came = look::Saw;
    type Reply = JobReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<look::Saw, Refusal>) -> Outcome<JobReply> {
        if !look::takes_in(cx, self.began, came?) {
            return looks_first(cx, self.job);
        }
        admit::settle(cx);
        let run = admit::by_hand(cx, &self.job)?;
        let path = cx.see().host(named(cx.model, &self.job)?.0);
        Ok(JobReply { job: self.job, path, run: Some(run) }.into())
    }
}
impl Handle<Jobs> for JobStop {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        about_all(cx, &self.which)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<CountReply> {
        let one = if let OrAll::This(one) = &self.which { Some(&one.job) } else { None };
        let of = |job: &JobId| one.is_none_or(|one| one == job);
        let runs: Vec<_> = cx.model[Jobs].runs.iter().filter(|(_, run)| run.runs() && of(&run.job)).map(|(id, _)| id.clone()).collect();
        if one.is_some() && runs.is_empty() {
            return Err(Refusal::new(ErrorCode::NotNow, "This job isn't running."));
        }
        for run in &runs {
            admit::stops(cx, run, RunStatus::Stopped);
        }
        Ok(CountReply { count: Count::from(runs.len() as u32) }.into())
    }
}

/// What holds for all jobs, changed.
fn rules(cx: &mut Cx<'_>, change: impl FnOnce(&mut Rules)) -> Result<(), Refusal> {
    let was = state::rules(cx.model).ok_or_else(|| Refusal::new(ErrorCode::CoreOutdated, "A newer Deckhand wrote what holds for jobs, so this one can't change it."))?;
    let mut now = was.clone();
    change(&mut now);
    if now != was {
        cx.model[Jobs].rules.insert((), now);
        look::soon(cx);
    }
    Ok(())
}
impl Handle<Jobs> for JobPause {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        about_all(cx, &self.which)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        cx.lasts();
        let OrAll::This(one) = self.which else {
            rules(cx, |rules| rules.paused = true)?;
            return Ok(Done {}.into());
        };
        let why = match cx.caller {
            Caller::Agent { .. } | Caller::Sandboxed { .. } => "paused by an agent",
            who if who.is_user() => "paused by you",
            _ => "paused by a script",
        };
        named(cx.model, &one.job)?;
        let mut job = cx.model[Jobs].jobs.get(&one.job).cloned().unwrap_or_default();
        job.paused.get_or_insert(Pause { why: Line::cleaned(why), by_itself: false });
        cx.model[Jobs].jobs.insert(one.job, job);
        look::soon(cx);
        Ok(Done {}.into())
    }
}
impl Handle<Jobs> for JobResume {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        about_all(cx, &self.which)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let OrAll::This(one) = self.which else {
            rules(cx, |rules| rules.paused = false)?;
            return Ok(Done {}.into());
        };
        named(cx.model, &one.job)?;
        let jobs = &mut cx.model[Jobs];
        if jobs.jobs.get(&one.job).is_none_or(|job| job.paused.is_none()) {
            return Ok(Done {}.into());
        }
        // (its next time is from now on: what it missed isn't caught up)
        jobs.runs.remove_each(|_, run| run.job == one.job && run.waits());
        let job = jobs.jobs.change(&one.job).expect("just seen");
        (job.paused, job.failures, job.next) = (None, 0, None);
        look::soon(cx);
        Ok(Done {}.into())
    }
}
impl Handle<Jobs> for JobSetLimits {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let limits = state::rules(cx.model).unwrap_or_default().limits.with(&self);
        let limits = limits.ok_or_else(|| Refusal::new(ErrorCode::BadArguments, "Amounts must be 0 (off) or more."))?;
        rules(cx, |rules| rules.limits = limits)?;
        Ok(Done {}.into())
    }
}
impl Handle<Jobs> for JobSetPiPath {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let path = self.path.map(|path| Place::new(path.as_str())).transpose().map_err(|_| Refusal::new(ErrorCode::BadArguments, "Give a whole path."))?;
        rules(cx, |rules| rules.pi = path)?;
        Ok(Done {}.into())
    }
}

// ---- the form

#[derive(Debug, Clone, PartialEq)]
struct Shown;
impl Step for Shown {
    type Came = Done;
    type Reply = Done;
    fn go_on(self, _: &mut Cx<'_>, came: Result<Done, Refusal>) -> Outcome<Done> {
        came.map(Into::into)
    }
}
impl Handle<Jobs> for ViewJobForm {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let text = match &self.job {
            _ if !self.open => None,
            Some(job) => Some(named(cx.model, job)?.1.text.to_string()),
            None => {
                folder(cx)?;
                let id = new_id(cx);
                let wish = JobCreate { name: None, schedule: None, prompt: None, folder: None, owner: self.owner };
                Some(create(&wish, &view::places(cx.model), &id, today(cx), &Secrets::default())?)
            }
        };
        let text = text.map(Text::new).transpose().map_err(|_| Refusal::new(ErrorCode::NotReadable, "This note can't be shown as a form. Open the note itself."))?;
        cx.wait(on::call(None, CallWhat::ShowJobForm(ShowJobForm { open: self.open, job: self.job.filter(|_| self.open), text })), Shown)
    }
}

// ---- writes that are no command about jobs

/// Whoever writes a note as any other file (D19). An agent that isn't on *Free* gives a job no more than it may itself without the user's
/// yes, and only a command about jobs can ask for that.
pub struct InNotes;
impl docs::Rules for InNotes {
    fn may_say(&self, cx: &Cx<'_>, file: &Place, text: &[u8]) -> Result<(), Refusal> {
        let Some(folder) = cx.model[Jobs].folder.get(&()) else { return Ok(()) };
        let is_in = |folder: &Place| folder.way_to(file).is_some_and(|name| !name.contains('/') && look::is_note(name));
        let is_free = |agent| policy::rights_of(cx.model, agent).is_some_and(|rights| rights.level() == Level::Free);
        let asks = match cx.caller {
            Caller::Agent { agent, .. } => !is_free(agent),
            who => !who.is_user() && !matches!(who, Caller::Core {}),
        };
        if !asks || ![Some(&folder.named), folder.real.as_ref()].into_iter().flatten().any(is_in) {
            return Ok(());
        }
        let old = cx.model[Jobs].notes.get(file).map(|seen| Arc::clone(&seen.text));
        // (what isn't text is no note, and what can't be read could do the most)
        let judged = judge(old.as_deref(), &String::from_utf8_lossy(text));
        if !judged.beyond_author {
            return Ok(());
        }
        Err(Refusal::new(
            ErrorCode::UserOnly,
            "This job has a script, `script_env` or `access: full`, so its note isn't saved like any file. Use job.save, job.set_enabled or job.set_owner: the user is asked then.",
        ))
    }
}
/// Whether something in this news can have changed a note.
pub(super) fn heard(cx: &mut Cx<'_>, news: &crate::model::News) {
    let is_saved = news.of::<docs::News>().is_some();
    let folder = cx.model[Jobs].folder.get(&()).and_then(|folder| folder.real.clone());
    let is_near = matches!(news.of(), Some(workspace::News::OnDisk(places)) if folder.is_some_and(|folder| places.contains(&folder)));
    if is_saved || is_near {
        look::soon(cx);
    }
}
