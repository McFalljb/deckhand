//! What somebody is shown of the jobs. Nothing of a note gets out of here but through its `Secrets`, and no path to anybody who isn't here.

use deckhand_protocol::{
    caller::{Caller, Placement},
    command::automation::{BrokenNote, CurrentRun, JobOfProject, JobOwner, JobRow, RunRow},
    id::{JobId, RunId},
    number::Count,
    text::{Line, Wall},
    view::{AttentionRow, AttentionView, JobsView, Mark, SettingsView},
};

use super::{
    Jobs, Unknown, admit,
    owner::{Places, Project},
    secrets_of,
    state::{self, End, Phase, Run, Seen, current, waiting},
};
use crate::{
    model::{
        Model,
        place::{Place, Words},
    },
    views::See,
    workspace,
};

pub fn jobs(see: &See<'_>) -> Option<JobsView> {
    let (jobs, broken) = all(see);
    let rules = state::rules(see.model);
    let folder = see.model[Jobs].folder.get(&());
    Some(JobsView {
        unread: unread(&jobs),
        jobs,
        broken,
        // (whoever can't read what the user chose lets none run)
        paused: rules.as_ref().is_none_or(|rules| rules.paused),
        limits: rules.unwrap_or_default().limits.told(),
        no_folder: folder.is_none().then_some(true),
        limit_reached: folder.is_some_and(|folder| folder.limit.is_some()).then_some(true),
    })
}
/// A job that went wrong so that it doesn't go on by itself.
pub fn in_attention(see: &See<'_>, view: &mut AttentionView) {
    for (id, job) in see.model[Jobs].jobs.iter() {
        let Some((_, seen)) = state::seen(see.model, id).filter(|_| job.paused.as_ref().is_some_and(|pause| pause.by_itself)) else { continue };
        let title = seen.note.told(&secrets_of(see.model, &seen.note)).name;
        view.rows.push(AttentionRow {
            mark: Mark::Error,
            unseen: false,
            title: told(see, &title),
            at: job.ended.unwrap_or(Wall::at(0)),
            ask: None,
            session: None,
            tab: None,
            job: Some(id.clone()),
            service: None,
        });
    }
}
pub fn in_settings(see: &See<'_>, view: &mut SettingsView) {
    view.job_pi = state::rules(see.model).and_then(|rules| rules.pi).map(|pi| see.file(&pi));
}

/// Every job, and every note that is none, in the order of their files.
pub(super) fn all(see: &See<'_>) -> (Vec<JobRow>, Vec<BrokenNote>) {
    let places = places(see.model);
    let (mut jobs, mut broken) = (vec![], vec![]);
    for (file, seen) in see.model[Jobs].notes.iter() {
        match seen.id() {
            Some(id) => jobs.push(row(see, &places, id, file, seen)),
            None => {
                let secrets = secrets_of(see.model, &seen.note);
                let why = secrets.line(seen.nameless.as_deref().unwrap_or("it has no `id`"));
                broken.push(BrokenNote { note: see.file(file), name: told(see, &seen.note.told(&secrets).name), why: told(see, &why) });
            }
        }
    }
    (jobs, broken)
}
pub(super) fn unread(jobs: &[JobRow]) -> Count {
    jobs.iter().fold(Count::from(0), |all, job| all.plus(job.unread.get()))
}
/// A line that somebody wrote, as this reader may have it.
fn told(see: &See<'_>, line: &Line) -> Line {
    see.line(&Words::new(line.as_str()))
}
fn row(see: &See<'_>, places: &Places, id: &JobId, file: &Place, seen: &Seen) -> JobRow {
    let (model, note) = (see.model, &seen.note);
    let job = model[Jobs].jobs.get(id).cloned().unwrap_or_default();
    let secrets = secrets_of(model, note);
    let mut told_of = note.told(&secrets);
    told_of.note.prompt = told_of.note.prompt.map(|prompt| told(see, &prompt));
    told_of.note.model = told_of.note.model.map(|model| told(see, &model));
    let whose = places.whose(&note.for_project, &note.folder);
    let project = if let Some(JobOwner::Project(JobOfProject { project })) = whose.owner { Some(project) } else { None };
    let named = project.and_then(|project| places.projects.iter().find(|it| it.id == project));
    let owner_name = match &whose.owner {
        Some(JobOwner::Project(_)) => named.map(|it| told(see, &Line::cleaned(&it.name))),
        Some(JobOwner::Atlas(_)) => Some(Line::cleaned("Atlas")),
        Some(JobOwner::Chats(_)) => Some(Line::cleaned("Chats")),
        Some(JobOwner::Nobody(_)) | None => None,
    };
    let mut warnings: Vec<_> = told_of.warnings.iter().map(|warning| told(see, warning)).collect();
    match whose.unknown {
        Some(Unknown::NotListed) => warnings.push(Line::cleaned("Its `for_project` names no project that is listed, so its folder says whose it is.")),
        Some(Unknown::Several) => warnings.push(Line::cleaned("Its `for_project` names several projects, so its folder says whose it is. Name one by its folder.")),
        None => {}
    }
    if note.enabled && note.schedule.as_ref().is_some_and(|schedule| admit::is_used_up(&job, schedule)) {
        warnings.push(Line::cleaned("Its only time is over, so it doesn't run by itself any more."));
    }
    let recent: Vec<_> = job.recent.iter().map(|it| if it.times > 1 { Line::cleaned(&format!("{} ×{}", it.line, it.times)) } else { it.line.clone() }).collect();
    let last = job.last.as_ref().and_then(|id| Some((id, model[Jobs].runs.get(id)?)));
    let schedule = told(see, &told_of.schedule);
    JobRow {
        job: id.clone(),
        name: told(see, &told_of.name),
        schedule_words: note.schedule.as_ref().and_then(|schedule| schedule.words()).map_or_else(|| schedule.clone(), |words| Line::cleaned(&words)),
        schedule,
        enabled: note.enabled,
        paused: job.paused.is_some(),
        queued: waiting(model, id).is_some(),
        // (what is unread, and marking it as read, comes with a run's report)
        unread: Count::from(0),
        placement: Placement::Host,
        owner: whose.owner,
        owner_name,
        owner_folder: named.and_then(|it| see.host(&it.folder)),
        owner_unknown: whose.unknown.map(|_| true),
        next: job.next.map(|next| next.at),
        last: last.and_then(|(id, run)| ended(see, id, run)),
        current: current(model, id).and_then(|(id, run)| runs(id, run)),
        recent: (!recent.is_empty()).then(|| recent.iter().map(|line| told(see, line)).collect()),
        paused_why: job.paused.map(|pause| told(see, &pause.why)),
        broken: told_of.broken.map(|why| told(see, &why)),
        warnings: (!warnings.is_empty()).then_some(warnings),
        path: see.host(file),
        folder: Some(told(see, &secrets.line(&note.folder))),
        project,
        note: (!note.is_broken()).then_some(told_of.note),
    }
}
fn runs(id: &RunId, run: &Run) -> Option<CurrentRun> {
    let Phase::Runs { since } = run.phase else { return None };
    Some(CurrentRun { run: id.clone(), started: since, turns: 0, scheduled: run.due, progress: None, output: None, agent: None })
}
fn ended(see: &See<'_>, id: &RunId, run: &Run) -> Option<RunRow> {
    let Phase::Ended(End { at, since, status, why }) = &run.phase else { return None };
    let cost = see.model[Jobs].spending.get(id).and_then(|spent| spent.usd).filter(|usd| *usd > 0.);
    Some(RunRow {
        run: id.clone(),
        status: *status,
        started: *since,
        read: true,
        scheduled: run.due,
        ended: Some(*at),
        headline: why.as_ref().map(|why| told(see, why)),
        needs_you: None,
        handled: None,
        cost_usd: cost,
        turns: None,
        tokens: None,
        exit: None,
        blocked: None,
        opened: None,
        handoff: None,
        steps: None,
        agent: None,
    })
}

/// Whose a job can be. (Atlas has no folder of its own yet.)
pub(super) fn places(model: &Model) -> Places {
    let listed = workspace::projects(&See { model, who: &Caller::UserHere {}, client: None }).unwrap_or_default().0;
    let others = workspace::mains(model).map(|(id, _)| id).filter(|id| !listed.contains_key(id)).map(|id| (id, None));
    let all = listed.iter().map(|(id, row)| (*id, Some(row.name.to_string()))).chain(others);
    let project = |(id, name): (_, Option<String>)| {
        let folder = workspace::folder_of(model, id).ok()?.clone();
        Some(Project { id, hidden: name.is_none(), name: name.unwrap_or_else(|| folder.name().to_owned()), folder })
    };
    let projects = all.filter_map(project).collect();
    Places { home: model.engine.setup().home.clone(), atlas: None, chats: workspace::chats(model).cloned(), projects }
}
