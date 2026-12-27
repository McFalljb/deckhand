//! The commands about jobs. **Consent is to bytes:** what a command gives a job is judged by its note as it was read last and by what that
//! would say then, the question names both, and it is written over nothing but the first (D19).

use std::time::Duration;

use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    agent::{Confinement, MailNews, NewsItem, Sender},
    authority::{Is, Target, Verdict, decide},
    caller::{AgentRole, Caller},
    command::{
        CommandName,
        automation::{
            JobCreate, JobFollowUp, JobList, JobListReply, JobMarkRead, JobOpen, JobOwner, JobPart, JobPause, JobReply, JobReport, JobReportReply, JobResume, JobRun, JobRuns, JobRunsReply, JobSave,
            JobSetEnabled, JobSetLimits, JobSetOwner, JobSetPiPath, JobStop, JobTrash, RunStatus,
        },
        desk::{CountReply, Done, OpenedReply, ViewJobForm},
        files::{DiskHas, OnDisk},
    },
    error::{ErrorCode, Refusal},
    id::{JobId, ProjectId, RunId},
    message::{CallWhat, RevealPath, ShowJobForm},
    number::Count,
    policy::{Level, Reach},
    text::{FileArg, FileKind, HarnessId, Line, Sha256, Text},
    which::OrAll,
};
use jiff::{civil::Date, tz::TimeZone};

use super::{
    Jobs, Note, Secrets,
    admit::{self, named},
    clock, create, edit, file_name, hash_of, judge,
    look::{self, Change, Changed, Written},
    report, save, script, secrets_of,
    state::{self, Pause, Phase, Rules, Seen, current},
    text_for, view,
};
use crate::{
    activity::{self, Voice},
    docs::{self, ExpectedFolders},
    engine::{
        Cx, Handle, Outcome, Step, UnitNo, Warning,
        io::{
            Effect, Outside, Pool, Work,
            files::{Kind, Last, Over},
        },
        on,
        tokens::Given,
    },
    model::{Model, place::Place},
    policy, sessions, workspace,
};

// ---- what a command is about

/// How far from the caller a project owner is.
fn at_owner(model: &Model, caller: &Caller, owner: Option<JobOwner>) -> Reach {
    let own: Option<ProjectId> = if let Caller::Agent { agent, .. } = caller { policy::origin(model, agent).and_then(|origin| origin.project) } else { None };
    let theirs = if let Some(JobOwner::Project(it)) = owner { Some(it.project) } else { None };
    policy::between(model, own, theirs)
}
/// The old execution directory is known by its real path. For a new name, reach is conditional on the worker
/// proving that it leads to itself. A missing directory never gives project-local reach.
fn execution(model: &Model, caller: &Caller, old: Option<&Seen>, proposed: Option<&Note>) -> (Reach, ExpectedFolders) {
    let places = view::places(model);
    let mut folders = ExpectedFolders::default();
    let mut reach = Reach::OwnSession;
    let bounded = matches!(caller, Caller::Agent { agent, .. } if policy::rights_of(model, agent).is_none_or(|r| r.reach() < Reach::AllLocal));
    let mut include = |named: Option<Place>, real: Option<&Place>| {
        let owner = real.and_then(|real| places.by_folder(real));
        let at = at_owner(model, caller, owner);
        reach = reach.max(at);
        if bounded
            && at < Reach::AllLocal
            && let (Some(named), Some(real)) = (named, real)
        {
            folders.0.push((named, real.clone()));
        }
    };
    if let Some(seen) = old {
        include(places.place(&seen.note.folder), seen.execution.as_ref());
    }
    if let Some(note) = proposed.filter(|note| old.is_none_or(|seen| seen.note.folder != note.folder)) {
        let named = places.place(&note.folder);
        include(named.clone(), named.as_ref());
    }
    (reach, folders)
}
fn replacement(model: &Model, caller: &Caller, old: Option<&Seen>, text: &str) -> (Target, ExpectedFolders) {
    let note = Note::read(text, "");
    let (mut reach, folders) = execution(model, caller, old, Some(&note));
    if !note.for_project.trim().is_empty() && old.is_none_or(|seen| seen.note.for_project != note.for_project) {
        let owner = view::places(model).whose(&note.for_project, &note.folder).owner;
        reach = reach.max(at_owner(model, caller, owner));
    }
    let judged = judge(old.map(|seen| &*seen.text), text);
    (Target::new(reach, Is::JobText { beyond_author: judged.beyond_author }), folders)
}
/// Of one that is gone by its own doing, nobody asks any more.
fn about(cx: &Cx<'_>, job: &JobId, is: impl FnOnce(&Seen) -> Is, gone: Is) -> Result<Target, Refusal> {
    match named(cx.model, job) {
        Ok((_, seen)) => Ok(Target::new(execution(cx.model, cx.caller, Some(seen), None).0, is(seen))),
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

const DEFAULT_RUNS_LIMIT: usize = 50;

/// Resolves a run of `job`: the explicit `run_id`, or else the newest ended run of `job`.
fn resolve_run<'a>(model: &'a Model, job: &JobId, run_id: Option<&RunId>) -> Result<(RunId, &'a state::Run), Refusal> {
    if let Some(id) = run_id {
        let run = model[Jobs].runs.get(id).filter(|r| r.job == *job).ok_or_else(|| Refusal::new(ErrorCode::NotFound, format!("There is no run {id} for job {job}.")))?;
        return Ok((id.clone(), run));
    }
    if let Some(last) = model[Jobs].jobs.get(job).and_then(|j| j.last.as_ref())
        && let Some(run) = model[Jobs].runs.get(last)
    {
        return Ok((last.clone(), run));
    }
    let mut ended: Vec<_> = model[Jobs].runs.iter().filter(|(_, r)| r.job == *job && matches!(r.phase, Phase::Ended(_))).collect();
    ended.sort_by_key(|(id, r)| {
        let at = if let Phase::Ended(end) = &r.phase { end.at.ms() } else { 0 };
        std::cmp::Reverse((at, (*id).clone()))
    });
    ended.into_iter().next().map(|(id, run)| (id.clone(), run)).ok_or_else(|| Refusal::new(ErrorCode::NotFound, format!("Job {job} has no finished runs yet.")))
}

impl Handle<Jobs> for JobRuns {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<JobRunsReply> {
        let has_job = state::seen(cx.model, &self.job).is_some() || cx.model[Jobs].jobs.get(&self.job).is_some() || state::runs(cx.model, &self.job).next().is_some();
        if !has_job {
            return Err(Refusal::new(ErrorCode::NotFound, format!("There is no job {}.", self.job)));
        }
        let limit = self.limit.map(|p| p.get() as usize).unwrap_or(DEFAULT_RUNS_LIMIT);
        let see = cx.see();
        let mut rows: Vec<_> = state::runs(cx.model, &self.job).filter_map(|(id, run)| view::run_row(&see, id, run)).collect();
        rows.sort_by(|a, b| b.started.ms().cmp(&a.started.ms()).then_with(|| b.run.cmp(&a.run)));
        rows.truncate(limit);
        Ok(JobRunsReply { runs: rows }.into())
    }
}

/// Reading inline does NOT mark the run read!
impl Handle<Jobs> for JobReport {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<JobReportReply> {
        let (run_id, run) = resolve_run(cx.model, &self.job, self.run.as_ref())?;
        let see = cx.see();
        let row = view::run_row(&see, &run_id, run).ok_or_else(|| Refusal::new(ErrorCode::NotNow, "This run has not started yet."))?;
        let (raw_text, truncated) = report::inline_report(cx.model, &run_id, run);
        let visible_text = if see.is_elsewhere() {
            // Strip local host paths for remote viewers.
            see.words(&crate::model::place::Words::new(&raw_text))
        } else {
            raw_text
        };
        let text = Text::new(&visible_text).unwrap_or_else(|_| Text::new(script::cut_utf8(&visible_text, report::REPORT_INLINE_BYTES_MAX)).expect("text"));
        Ok(JobReportReply { run: row, text, truncated }.into())
    }
}

impl Handle<Jobs> for JobMarkRead {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        about_all(cx, &self.which)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let one = match &self.which {
            OrAll::This(it) => Some(it.job.clone()),
            OrAll::All(_) => None,
        };
        if let Some(ref job) = one {
            let exists = state::seen(cx.model, job).is_some() || cx.model[Jobs].jobs.get(job).is_some() || state::runs(cx.model, job).next().is_some();
            if !exists {
                return Err(Refusal::new(ErrorCode::NotFound, format!("There is no job {job}.")));
            }
        }
        let mark_handled = self.handled == Some(true);
        let target_ids: Vec<RunId> = cx.model[Jobs]
            .runs
            .iter()
            .filter(|(id, run)| {
                one.as_ref().is_none_or(|j| *j == run.job) && self.run.as_ref().is_none_or(|r| r == *id) && matches!(run.phase, Phase::Ended(_)) && (!run.read || (mark_handled && !run.handled))
            })
            .map(|(id, _)| id.clone())
            .collect();
        if let Some(ref specific) = self.run {
            let exists = cx.model[Jobs].runs.get(specific).is_some_and(|r| one.as_ref().is_none_or(|j| *j == r.job));
            if !exists {
                return Err(Refusal::new(ErrorCode::NotFound, format!("There is no run {specific}.")));
            }
        }
        if !target_ids.is_empty() {
            cx.lasts();
            for id in target_ids {
                if let Some(run) = cx.model[Jobs].runs.change(&id) {
                    run.read = true;
                    if mark_handled {
                        run.handled = true;
                    }
                }
            }
        }
        Ok(Done {}.into())
    }
}

/// Step 2 of `JobFollowUp`: runs in a separate unit AFTER Step 1 durably committed `run.read = true`,
/// so even if sending to Atlas fails, the run remains marked read!
#[derive(Debug, Clone, PartialEq)]
struct SendFollowUp {
    job: JobId,
    run_id: RunId,
}
impl Step for SendFollowUp {
    type Came = ();
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, _came: Result<(), Refusal>) -> Outcome<Done> {
        let Some(run) = cx.model[Jobs].runs.get(&self.run_id).cloned() else {
            return Err(Refusal::new(ErrorCode::NotFound, format!("There is no run {}.", self.run_id)));
        };
        let secrets = state::seen(cx.model, &self.job).map_or_else(Secrets::default, |(_, s)| secrets_of(cx.model, &s.note));
        let (summary, _) = report::inline_report(cx.model, &self.run_id, &run);
        let see = cx.see();
        let path_line = if see.is_elsewhere() {
            String::new()
        } else {
            let p = state::report_path(cx.model, &self.job, &self.run_id);
            format!("\nReport file: {}\n", p.path().display())
        };
        let prompt_str = secrets.hide(&format!("Follow up on job `{}` run `{}`.{path_line}\n{summary}", self.job, self.run_id));

        sessions::shows_atlas(cx, true)?;
        let atlas = sessions::atlas_agent(cx.model).ok_or_else(|| Refusal::new(ErrorCode::NotNow, "Atlas has no running agent to follow up with."))?;
        let text = Text::new(&prompt_str).unwrap_or_else(|_| Text::new(script::cut_utf8(&prompt_str, 64 * 1024)).expect("text"));
        let mail = cx.new_id();
        let sender = Sender { agent: atlas, harness: HarnessId::new("pi").expect("pi"), title: Line::cleaned(&format!("Job {} follow-up", self.job)), tab: None, conversation: None };
        activity::tell(cx, atlas, NewsItem::Mail(MailNews { mail, from: sender, text, expects_reply: false, images: None }), Voice::Wakes);
        Ok(Done {}.into())
    }
}

/// Marks the run read BEFORE sending to Atlas, so even if sending fails `read` stays `true`.
impl Handle<Jobs> for JobFollowUp {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let (run_id, _) = resolve_run(cx.model, &self.job, self.run.as_ref())?;
        cx.lasts();
        if let Some(run) = cx.model[Jobs].runs.change(&run_id) {
            run.read = true;
        }
        // Commit `read = true` in this unit before attempting Atlas delivery in the next unit!
        cx.wait(on::word(Duration::ZERO), SendFollowUp { job: self.job, run_id })
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Revealed;
impl Step for Revealed {
    type Came = Done;
    type Reply = OpenedReply;
    fn go_on(self, _: &mut Cx<'_>, came: Result<Done, Refusal>) -> Outcome<OpenedReply> {
        came.map(|_| OpenedReply { tab: None }.into())
    }
}

#[derive(Debug, Clone, PartialEq)]
struct CheckReport(Place);
impl Work for CheckReport {
    type Made = ();
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(15);
    fn work(self, outside: &mut dyn Outside) -> Result<(), Refusal> {
        let f = outside.files();
        let found = f.at(&self.0, Last::Itself)?;
        if found.real != self.0 || !found.is.is_some_and(|t| t.kind == Kind::File) {
            return Err(Refusal::new(ErrorCode::NotFound, "The report is missing"));
        }
        f.read(&self.0, 1, Over::Head)?;
        Ok(())
    }
}
#[derive(Debug, Clone, PartialEq)]
struct OpenReport {
    path: Place,
    run_id: RunId,
    job: JobId,
}
impl Step for OpenReport {
    type Came = ();
    type Reply = OpenedReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<(), Refusal>) -> Outcome<OpenedReply> {
        came?;
        resolve_run(cx.model, &self.job, Some(&self.run_id))?;
        let tab = sessions::open_doc_tab(cx, self.path, &format!("Report {}", self.job))?;
        cx.lasts();
        cx.model[Jobs].runs.change(&self.run_id).unwrap().read = true;
        Ok(OpenedReply { tab: Some(tab) }.into())
    }
}

impl Handle<Jobs> for JobOpen {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        let reach = match state::seen(cx.model, &self.job) {
            Some((_, seen)) => execution(cx.model, cx.caller, Some(seen), None).0,
            None => Reach::AllLocal,
        };
        Ok(Target::new(reach, Is::Thing { started: false, taken_over: false }))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<OpenedReply> {
        match self.what {
            JobPart::Note => {
                let (file, seen) = named(cx.model, &self.job)?;
                let file = file.clone();
                let secrets = secrets_of(cx.model, &seen.note);
                let title = seen.note.told(&secrets).name.to_string();
                let tab = sessions::open_doc_tab(cx, file, &title)?;
                Ok(OpenedReply { tab: Some(tab) }.into())
            }
            JobPart::Report => {
                let (run_id, run) = resolve_run(cx.model, &self.job, None)?;
                if run.owes.contains(&state::Owed::Report) {
                    return Err(Refusal::new(ErrorCode::NotNow, "Report has not been saved yet"));
                }
                let path = state::report_path(cx.model, &self.job, &run_id);
                cx.wait(on::work(CheckReport(path.clone())), OpenReport { path, run_id, job: self.job })
            }
            JobPart::RunFolder => {
                let (run_id, _) = resolve_run(cx.model, &self.job, None)?;
                let dir = state::run_dir(cx.model, &self.job, &run_id);
                let Some(host_path) = cx.see().host(&dir) else {
                    return Err(Refusal::new(ErrorCode::UserOnly, "Revealing folders is only possible on this machine."));
                };
                cx.wait(on::call(None, CallWhat::Reveal(RevealPath { path: host_path })), Revealed)
            }
        }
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
    let (_, folders) = execution(cx.model, cx.caller, None, Some(&note));
    let change = Change::New { folder: folder(cx)?, name, text: text.into(), folders };
    cx.wait(on::work(change), Written(id))
}
/// Over the text that it was made from, and no other. Nothing is written that is there already.
fn changes(cx: &mut Cx<'_>, job: &JobId, new: impl FnOnce(&Seen) -> Result<String, Refusal>) -> Outcome<Done> {
    let (file, seen) = named(cx.model, job)?;
    let text = edit::that_fits(new(seen)?)?;
    if *text == *seen.text {
        return Ok(Done {}.into());
    }
    let (_, folders) = execution(cx.model, cx.caller, Some(seen), None);
    let change = Change::Text { file: file.clone(), is: seen.hash(), text: text.into(), folders };
    cx.wait(on::work(change), Changed(None))
}

impl Handle<Jobs> for JobSave {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        let old = match self.job.as_ref().map(|job| named(cx.model, job)).transpose() {
            Ok(found) => found.map(|(_, seen)| seen),
            Err(_) if cx.has_begun() => return Ok(Target::new(Reach::OwnSession, Is::JobText { beyond_author: false })),
            Err(why) => return Err(why),
        };
        Ok(replacement(cx.model, cx.caller, old, self.text.as_str()).0)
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
        let old = self.job.as_ref().map(|job| named(cx.model, job)).transpose()?;
        let text = save(old.map(|(_, seen)| &*seen.text), self.text.as_str(), self.hash, &secrets)?;
        if let Some(why) = note.why_broken() {
            return Err(edit::cant_be(why, &secrets));
        }
        let id = note.id.clone().expect("one that isn't broken has one");
        match old {
            Some((file, seen)) => {
                let (_, folders) = execution(cx.model, cx.caller, Some(seen), Some(&note));
                let change = Change::Text { file: file.clone(), is: seen.hash(), text: text.into(), folders };
                cx.wait(on::work(change), Written(id))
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
        Ok(replacement(cx.model, cx.caller, None, &text).0)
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
        let mut target = about_text(cx, &self.job, |seen| view::places(cx.model).set_owner(&seen.text, self.owner.as_ref())?.ok())?;
        if let Some(owner) = &self.owner {
            target.at = target.at.max(at_owner(cx.model, cx.caller, Some(owner.clone())));
        }
        Ok(target)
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
        if cx.model[Jobs].runs.has_unread() {
            return Err(Refusal::new(ErrorCode::CoreOutdated, "A newer Deckhand wrote a run record, so this one can't tell whether the job is running."));
        }
        if current(cx.model, &self.job).is_some() {
            return Err(Refusal::new(ErrorCode::NotNow, "This job is running: stop it first."));
        }
        let (_, folders) = execution(cx.model, cx.caller, Some(seen), None);
        let change = Change::Trash { file: file.clone(), is: seen.hash(), folders };
        cx.wait(on::work(change), Changed(None))
    }
}

// ---- running, and not

const RUN_LOOK_WAIT: Duration = Duration::from_secs(30);
const RUN_LOOK_TRIES_MAX: u8 = 4;

#[derive(Debug, Clone, PartialEq)]
struct WaitsWrite {
    job: JobId,
    was: Target,
    tries: u8,
    until: Moment,
}
#[derive(Debug, Clone, PartialEq)]
struct RunsNow {
    job: JobId,
    was: Target,
    began: UnitNo,
    tries: u8,
    until: Moment,
}
pub(super) fn write_ended(cx: &mut Cx<'_>) {
    cx.end(&(), |_: &WaitsWrite| true);
}
fn busy_writing() -> Refusal {
    Refusal::new(ErrorCode::Busy, "A job's note is still being written. Try again in a moment.")
}
fn looks_or_waits(cx: &mut Cx<'_>, job: JobId, was: Target, tries: u8, until: Moment) -> Outcome<JobReply> {
    if look::is_writing(cx) {
        let remaining = until.since(cx.now().mono);
        if remaining.is_zero() {
            return Err(busy_writing());
        }
        return cx.wait(on::word(remaining), WaitsWrite { job, was, tries, until });
    }
    let look = look::look(cx.model).ok_or_else(|| Refusal::new(ErrorCode::NotFound, format!("There is no job {job}.")))?;
    let began = cx.unit();
    cx.wait(on::work(look), RunsNow { job, was, began, tries, until })
}
impl Handle<Jobs> for JobRun {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        about_job(cx, &self.job)
    }
    /// What its note says now, and not what it said when somebody looked last.
    fn run(self, cx: &mut Cx<'_>) -> Outcome<JobReply> {
        let was = about_job(cx, &self.job)?;
        let until = cx.now().mono.after(RUN_LOOK_WAIT);
        looks_or_waits(cx, self.job, was, 0, until)
    }
}
impl Step for WaitsWrite {
    type Came = ();
    type Reply = JobReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<(), Refusal>) -> Outcome<JobReply> {
        match came {
            Ok(()) => looks_or_waits(cx, self.job, self.was, self.tries, self.until),
            Err(why) if why.code() == ErrorCode::Timeout => Err(busy_writing()),
            Err(why) => Err(why),
        }
    }
}
impl Step for RunsNow {
    type Came = look::Saw;
    type Reply = JobReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<look::Saw, Refusal>) -> Outcome<JobReply> {
        if !look::takes_in(cx, self.began, came?) {
            if look::is_writing(cx) {
                return looks_or_waits(cx, self.job, self.was, self.tries, self.until);
            }
            if self.tries + 1 >= RUN_LOOK_TRIES_MAX || self.until.since(cx.now().mono).is_zero() {
                return Err(busy_writing());
            }
            return looks_or_waits(cx, self.job, self.was, self.tries + 1, self.until);
        }
        admit::settle(cx);
        let now = about_job(cx, &self.job)?;
        match decide(cx.caller.asker(&Given(cx.model)), CommandName::JobRun, &now) {
            Verdict::Allow | Verdict::Granted => {}
            Verdict::Refuse(why) => return Err(why),
            Verdict::Ask if now == self.was => {}
            Verdict::Ask => {
                return Err(Refusal::new(ErrorCode::Stale, "Meanwhile the job's note changed, so it isn't what was agreed to any more."));
            }
        }
        let run = admit::by_hand(cx, &self.job)?;
        let path = cx.see().host(named(cx.model, &self.job)?.0);
        Ok(JobReply { job: self.job, path, run: Some(run) }.into())
    }
}
impl Handle<Jobs> for JobStop {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        match &self.which {
            OrAll::This(one) => match named(cx.model, &one.job) {
                Ok((_, seen)) => Ok(Target::new(execution(cx.model, cx.caller, Some(seen), None).0, Is::Job)),
                Err(_) if current(cx.model, &one.job).is_some() => Ok(Target::new(Reach::AllLocal, Is::Job)),
                Err(_) if cx.has_begun() => Ok(Target::new(Reach::OwnSession, Is::Job)),
                Err(why) => Err(why),
            },
            OrAll::All(_) => Ok(Target::new(Reach::AllLocal, Is::Job)),
        }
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
        Ok(CountReply { count: Count::from(runs.len() as u32), failures: None }.into())
    }
}

/// What holds for all jobs, changed.
fn rules(cx: &mut Cx<'_>, change: impl FnOnce(&mut Rules)) -> Result<(), Refusal> {
    let was = state::rules(cx.model).ok_or_else(|| Refusal::new(ErrorCode::CoreOutdated, "A newer Deckhand wrote what holds for jobs, so this one can't change it."))?;
    let mut now = was.clone();
    change(&mut now);
    if now != was {
        cx.lasts();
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
        let mut job = cx.model[Jobs]
            .jobs
            .find(&one.job)
            .transpose()
            .map_err(|_| Refusal::new(ErrorCode::CoreOutdated, "A newer Deckhand wrote what is known of this job, so this one can't change it."))?
            .cloned()
            .unwrap_or_default();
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
        let Some(found) = jobs.jobs.find(&one.job) else {
            return Ok(Done {}.into());
        };
        let job = found.map_err(|_| Refusal::new(ErrorCode::CoreOutdated, "A newer Deckhand wrote what is known of this job, so this one can't resume it."))?;
        if job.paused.is_none() {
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
    fn may_say(&self, cx: &Cx<'_>, file: &Place, replacing: &OnDisk, text: &[u8]) -> Result<ExpectedFolders, Refusal> {
        may_write_note(cx.model, cx.caller, file, replacing, text)
    }
}
pub(super) fn may_write_note(model: &Model, caller: &Caller, file: &Place, replacing: &OnDisk, text: &[u8]) -> Result<ExpectedFolders, Refusal> {
    if !model[Jobs].folder.get(&()).is_some_and(|folder| folder.contains_note(file)) {
        return Ok(ExpectedFolders::default());
    }
    let rights = match caller {
        who if who.is_user() || matches!(who, Caller::Core {}) => return Ok(ExpectedFolders::default()),
        Caller::Sandboxed { .. } => {
            return Err(Refusal::new(ErrorCode::UserOnly, "This agent is confined, and this would get past that."));
        }
        Caller::Agent { agent, role } => {
            if *role == AgentRole::Job {
                return Err(Refusal::new(ErrorCode::UserOnly, "A job can't create, change, start or stop jobs."));
            }
            let Some(rights) = policy::rights_of(model, agent) else {
                return Err(Refusal::new(ErrorCode::GivenLess, "Whoever started this agent, or its own machine, gave it fewer rights than this takes."));
            };
            if rights.role == AgentRole::Job {
                return Err(Refusal::new(ErrorCode::UserOnly, "A job can't create, change, start or stop jobs."));
            }
            if rights.bounds.confinement != Confinement::None || !rights.bounds.shell {
                return Err(Refusal::new(ErrorCode::UserOnly, "This agent is confined, and this would get past that."));
            }
            Some(rights)
        }
        _ => None,
    };
    let old = match replacing {
        OnDisk::Nothing(_) => None,
        OnDisk::File(DiskHas { hash }) => {
            let seen = model[Jobs].notes.get(file).filter(|seen| seen.hash() == *hash);
            Some(seen.ok_or_else(|| Refusal::new(ErrorCode::UserOnly, "Deckhand hasn't read this revision of the job yet. Wait for it to refresh before saving."))?)
        }
    };
    let (target, folders) = replacement(model, caller, old, &String::from_utf8_lossy(text));
    if rights.is_some_and(|rights| target.at > rights.reach()) {
        // The policy names the settings that can lift this refusal, including any inherited bounds.
        let document = Target::new(target.at, Is::Thing { started: false, taken_over: false });
        return Err(match decide(caller.asker(&Given(model)), CommandName::DocSave, &document) {
            Verdict::Refuse(why) => why,
            _ => Refusal::new(ErrorCode::GivenLess, "This job is outside the projects the agent can reach."),
        });
    }
    if rights.is_some_and(|rights| rights.level() == Level::Free) || matches!(target.is, Is::JobText { beyond_author: false }) {
        return Ok(folders);
    }
    Err(Refusal::new(
        ErrorCode::UserOnly,
        "This job has a script, `script_env` or `access: full`, so its note isn't saved like any file. Use job.save, job.set_enabled or job.set_owner: the user is asked then.",
    ))
}
/// Whether something in this news can have changed a note.
pub(super) fn heard(cx: &mut Cx<'_>, news: &crate::model::News) {
    let Some(folder) = cx.model[Jobs].folder.get(&()) else { return };
    let is_saved = matches!(news.of(), Some(docs::News::Saved { real, .. }) if folder.contains_note(real));
    let is_near = matches!(news.of(), Some(workspace::News::OnDisk(places)) if places.contains(&folder.named) || folder.real.as_ref().is_some_and(|real| places.contains(real)));
    if is_saved || is_near {
        look::changed_outside(cx);
    }
}
