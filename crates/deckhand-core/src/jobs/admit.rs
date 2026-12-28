//! Whether a job runs now: by its time or by hand, with a place or in the queue, and what the end of a run means for the next one.
//!
//! **A time is used up in the very unit that decides about it,** and a run has its row, its name and its place in that unit, too, before
//! anybody is told to start it. Waiting for a place uses up nothing. All of that is on the drive before anybody hears of it: a power cut
//! brings back no time that is used up, and loses none that was ahead.

use std::{collections::BTreeSet, time::Duration};

use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    command::automation::RunStatus,
    error::{ErrorCode, Refusal},
    id::{JobId, RunId},
    text::{Line, Wall},
};
use jiff::{Timestamp, tz::TimeZone};

use super::{
    Jobs, Schedule, Secrets, clock, edit, look, report, run, secrets_of,
    state::{self, Despite, End, Job, Limits, Next, Owed, Pause, Phase, Rules, Run, Seen, Skip, Spent, current, seen, shape, stamp, waiting},
};
use crate::{
    engine::{Cx, Now, on},
    launch,
    model::Model,
};

/// So long a job waits for the environment of the user's shell after the start.
const ENVIRONMENT_WAIT: Duration = Duration::from_secs(10);
/// Clocks are set back a little all the time, and then no time comes twice. By more than this it was wrong before.
const SET_BACK_MAX: Duration = Duration::from_secs(86_400);
/// Beyond every period: keep a multi-month cushion so a brief forward clock jump corrected back doesn't discard current-month spending.
const SPENDING_KEPT: i64 = 62 * 86_400_000;

fn environment_ready(model: &Model, now: Now, since: Moment) -> bool {
    launch::users_have(model, "PATH").is_some() || now.mono.since(since) >= ENVIRONMENT_WAIT
}

// ---- woken

pub(super) fn next(model: &Model, now: Now) -> Option<Moment> {
    let jobs = &model[Jobs];
    let look_next = jobs.folder.get(&()).filter(|folder| !folder.is_looking).map(|folder| {
        let can_tell = folder.zone.is_some() && state::rules(model).is_some() && !jobs.runs.has_unread();
        let due = jobs.jobs.iter().filter(|(id, _)| can_tell && waiting(model, id).is_none()).filter_map(|(_, job)| job.next.as_ref()).map(|next| next.at).min();
        due.map_or(folder.next, |due| state::when(now, due).min(folder.next)).max(folder.not_before)
    });
    let run_next = run::next_deadline(model, now.mono);
    let report_next = report::next_deadline(model);
    [look_next, run_next, report_next].into_iter().flatten().min()
}
pub(super) fn keeps_awake(model: &Model) -> bool {
    let jobs = &model[Jobs];
    jobs.folder.get(&()).is_some() && jobs.jobs.iter().any(|(_, job)| job.next.is_some()) || jobs.runs.iter().any(|(_, run)| run.runs() || run.owes.contains(&Owed::Report))
}
/// What the core before this one left. Whatever waited is still due. What had a place, and nobody was told to start, isn't started now:
/// nobody can tell whether the user still wants it, and its time is used up.
pub(super) fn starts(cx: &mut Cx<'_>) {
    run::reconcile_startup(cx);
    report::tick(cx);
}

// ---- after each look

pub(super) fn settle(cx: &mut Cx<'_>) {
    let Some(folder) = cx.model[Jobs].folder.get(&()) else { return };
    let (Some(zone), (since, since_wall)) = (folder.zone.clone(), folder.since) else { return };
    let Some(rules) = state::rules(cx.model) else { return };
    if cx.model[Jobs].runs.has_unread() {
        return;
    }
    let now = cx.now();
    let ready = environment_ready(cx.model, now, since);
    let first = ready && !folder.settled;
    turns_off(cx);
    gates(cx);
    let jobs = &cx.model[Jobs];
    let ids: BTreeSet<JobId> = jobs.jobs.iter().map(|(id, _)| id).chain(jobs.notes.iter().filter_map(|(_, seen)| seen.id())).cloned().collect();
    for id in &ids {
        times(cx, &zone, id, first);
        report::after_scan(cx, id);
    }
    if ready {
        leave_the_queue(cx, &zone, &rules);
        let mut due: Vec<_> = ids.iter().filter_map(|id| Some((cx.model[Jobs].jobs.get(id)?.next.as_ref()?.at, id))).filter(|(at, _)| *at <= now.wall).collect();
        due.sort();
        for (_, id) in due {
            is_due(cx, &zone, &rules, since_wall, id);
        }
    }
    let oldest = clock::periods(&zone, now.wall).into_iter().min().expect("three").ms() - SPENDING_KEPT;
    let running: BTreeSet<_> = cx.model[Jobs].runs.iter().filter(|(_, run)| run.runs()).map(|(id, _)| id.clone()).collect();
    cx.model[Jobs].spending.remove_each(|id, spent| spent.at.ms() < oldest && !running.contains(id));
    let limit = state::limit(cx.model, &rules.limits, &zone, now.wall);
    let folder = cx.model[Jobs].folder.change(&()).expect("just seen");
    folder.limit = limit;
    folder.settled |= ready;
}

/// Its next time, by what its note says now. Whoever waits for another one doesn't wait any more.
fn times(cx: &mut Cx<'_>, zone: &TimeZone, id: &JobId, first: bool) {
    let Ok(job) = cx.model[Jobs].jobs.find(id).transpose() else { return };
    let job = job.cloned().unwrap_or_default();
    let active = seen(cx.model, id).map(|(_, seen)| seen).filter(|seen| seen.note.enabled && !seen.note.is_broken());
    let schedule = active.and_then(|seen| Some((seen.note.schedule.as_ref()?, seen.note.when(job.last.as_ref()))));
    let now = cx.now().wall;
    let next = schedule.and_then(|(schedule, of)| {
        let stays = job.next.clone().filter(|next| next.of == of && clock::between(now, next.from) <= SET_BACK_MAX && schedule.has(zone, next.at));
        let anew = || schedule.next(zone, now, job.ended).filter(|_| !is_used_up(&job, schedule)).map(|at| Next { at, of, from: now });
        stays.or_else(anew)
    });
    if let Some((run_id, run)) = waiting(cx.model, id) {
        let same_note = active.is_some_and(|seen| seen.hash() == run.note && shape(&seen.note) == run.shape);
        let same_schedule = schedule.is_some_and(|(_, of)| job.next.as_ref().is_some_and(|next| next.of == of));
        // Only after checking the queued revision can a new folder or core reconsider its time (including grace).
        if first || !same_note || next != job.next {
            let run_id = run_id.clone();
            cx.lasts();
            cx.model[Jobs].runs.remove(&run_id);
            if !same_note && same_schedule {
                uses_up(cx, zone, id);
                return;
            }
        }
    }
    if next != job.next {
        let job = Job { next, ..job };
        cx.lasts();
        cx.model[Jobs].jobs.insert(id.clone(), job);
    }
}
pub(super) fn is_used_up(job: &Job, schedule: &Schedule) -> bool {
    matches!(schedule, Schedule::At(minute) if job.used.as_ref().is_some_and(|used| minute.to_string() <= *used))
}
/// The time that it is due is over, whatever became of it.
fn uses_up(cx: &mut Cx<'_>, zone: &TimeZone, id: &JobId) {
    let now = cx.now().wall;
    let (_, seen) = seen(cx.model, id).expect("only a job with a note is due");
    let schedule = seen.note.schedule.clone().expect("only one with a schedule is due");
    let of = seen.note.when(cx.model[Jobs].jobs.get(id).and_then(|job| job.last.as_ref()));
    cx.lasts();
    let job = cx.model[Jobs].jobs.change(id).expect("what is due has a row");
    // (`every`: from the end of the run, once that is known)
    job.next = schedule.next(zone, now, Some(now)).map(|at| Next { at, of, from: now });
    if let Schedule::At(minute) = schedule {
        (job.used, job.next) = (Some(minute.to_string()), None);
        turns_off(cx);
    }
}
/// A job whose only time is over is switched off in its note, too. It wouldn't run again without that.
fn turns_off(cx: &mut Cx<'_>) {
    let is_over = |seen: &Seen| {
        let job = seen.id().and_then(|id| cx.model[Jobs].jobs.get(id));
        seen.note.enabled && !seen.note.is_broken() && job.zip(seen.note.schedule.as_ref()).is_some_and(|(job, schedule)| is_used_up(job, schedule))
    };
    let over = cx.model[Jobs].notes.iter().filter(|(_, seen)| is_over(seen));
    let all: Vec<_> =
        over.filter_map(|(file, seen)| Some(look::Change::Text { file: file.clone(), is: seen.hash(), text: edit::switched(&seen.text, false).ok()?.into(), folders: Default::default() })).collect();
    for change in all {
        // (without room for it now, the next look tries again)
        _ = cx.begin(on::work(change), look::Changed(None));
    }
}

fn is_due(cx: &mut Cx<'_>, zone: &TimeZone, rules: &Rules, since: Wall, id: &JobId) {
    let now = cx.now().wall;
    let model = &*cx.model;
    let job = model[Jobs].jobs.get(id).expect("what is due has a row");
    let due = job.next.as_ref().expect("it is due").at;
    if waiting(model, id).is_some() {
        return;
    }
    let (_, seen) = seen(model, id).expect("`times` has looked");
    let schedule = seen.note.schedule.as_ref().expect("the same");
    let run = Run { due: Some(due), despite: Despite { paused: false, off: matches!(schedule, Schedule::At(_)) }, ..Run::new(id, seen) };
    // (the first of these is what the user is told)
    let skipped = if rules.paused || job.paused.is_some() {
        Some(Skip::Paused)
    } else if clock::between(due, now) > schedule.grace(zone, due) {
        Some(if due < since { Skip::Closed } else { Skip::Asleep })
    } else if !clock::is_in(seen.note.hours, clock::local(zone, now)) {
        Some(Skip::OutsideHours)
    } else {
        state::limit(model, &rules.limits, zone, now).or(state::may_be_running(model, id).then_some(Skip::StillGoing))
    };
    if let Some(why) = skipped {
        skips(cx, zone, id, due, why);
    } else if state::has_place(model, &rules.limits) {
        uses_up(cx, zone, id);
        let run_id = new_run(cx);
        gets_a_place(cx, &rules.limits, run_id, run);
    } else {
        cx.lasts();
        let run_id = new_run(cx);
        cx.model[Jobs].runs.insert(run_id, run);
    }
}
fn skips(cx: &mut Cx<'_>, zone: &TimeZone, id: &JobId, due: Wall, why: Skip) {
    uses_up(cx, zone, id);
    let line = Line::cleaned(&format!("{} skipped ({})", stamp(zone, due), why.words()));
    cx.model[Jobs].jobs.change(id).expect("just seen").did(line, Some(why));
}
/// In the order in which they were due. Before a waiting run gets a place, revalidate pause, existence, enabled,
/// and original occurrence (`times` already removed deleted/disabled/superseded waits). Per v1 & W4-F §2,
/// admitted queued work does NOT recheck hours or period spending on dequeue.
fn leave_the_queue(cx: &mut Cx<'_>, zone: &TimeZone, rules: &Rules) {
    while state::has_place(cx.model, &rules.limits) {
        let jobs = &cx.model[Jobs];
        let free = jobs.runs.iter().filter(|(_, run)| run.waits() && jobs.jobs.get(&run.job).is_some() && !state::may_be_running(cx.model, &run.job));
        let Some((run_id, run)) = free.min_by_key(|(id, run)| (run.due, *id)).map(|(id, run)| (id.clone(), run.clone())) else { return };
        let due = run.due.expect("only a time waits");
        let valid_note = seen(cx.model, &run.job).is_some_and(|(_, seen)| seen.note.enabled && !seen.note.is_broken() && seen.hash() == run.note && shape(&seen.note) == run.shape);
        if !valid_note {
            cx.lasts();
            cx.model[Jobs].runs.remove(&run_id);
            continue;
        }
        let paused = rules.paused || jobs.jobs.get(&run.job).is_some_and(|job| job.paused.is_some());
        if paused {
            cx.model[Jobs].runs.remove(&run_id);
            skips(cx, zone, &run.job, due, Skip::Paused);
        } else {
            uses_up(cx, zone, &run.job);
            gets_a_place(cx, &rules.limits, run_id, run);
        }
    }
}

// ---- a run

impl Run {
    pub(super) fn new(job: &JobId, seen: &Seen) -> Self {
        Self::initial(job, seen.hash(), shape(&seen.note), Phase::Waits)
    }
    /// A closed historical run. It owes no delivery, work or notification.
    pub fn finished(job: &JobId, text: &str, note: &super::Note, end: End) -> Self {
        Self { notified: true, note_updated: true, ..Self::initial(job, super::hash_of(text), shape(note), Phase::Ended(end)) }
    }
    fn initial(job: &JobId, note: deckhand_protocol::text::Sha256, shape: deckhand_protocol::text::Sha256, phase: Phase) -> Self {
        Self {
            job: job.clone(),
            due: None,
            despite: Despite::default(),
            note,
            shape,
            phase,
            active: None,
            directory: None,
            child: None,
            stop: None,
            owes: BTreeSet::new(),
            agent: None,
            step: 0,
            steps: Vec::new(),
            pi_ms: 0,
            turns: 0,
            tokens: 0,
            exit: None,
            headline: None,
            answer: None,
            report_text: None,
            report_truncated: false,
            needs_you: Vec::new(),
            blocked: Vec::new(),
            opened: Vec::new(),
            handoff: Vec::new(),
            read: true,
            handled: false,
            notified: false,
            note_updated: false,
            baseline_pending: None,
            step_started_at: None,
            progress: None,
            live_output: None,
            same_call: None,
            clone_failures: 0,
        }
    }
}
/// It has never been one, and says when it was made. (Its files are in a folder of this name.)
fn new_run(cx: &mut Cx<'_>) -> RunId {
    let at = Timestamp::from_millisecond(cx.now().wall.ms()).unwrap_or_default();
    let stamp = at.strftime("%Y%m%dT%H%M%SZ").to_string();
    loop {
        let id = RunId::named(&format!("{stamp}-{}", cx.nonce())).expect("letters and digits");
        let jobs = &cx.model[Jobs];
        if jobs.runs.find(&id).is_none() && jobs.spending.find(&id).is_none() {
            return id;
        }
    }
}
/// From here on its time is used up, and nobody else has its place. What starts it goes by its row.
fn gets_a_place(cx: &mut Cx<'_>, limits: &Limits, id: RunId, run: Run) {
    assert!(state::has_place(cx.model, limits), "{id} gets a place, and there is none");
    assert!(!state::may_be_running(cx.model, &run.job), "{} runs already", run.job);
    let has_folder = seen(cx.model, &run.job).is_some_and(|(_, seen)| seen.execution.is_some());
    let now = cx.now().wall;
    cx.lasts();
    let jobs = &mut cx.model[Jobs];
    jobs.spending.insert(id.clone(), Spent { at: now, usd: Some(0.) });
    jobs.runs.insert(id.clone(), Run { phase: Phase::Runs { since: now }, owes: [Owed::Start].into(), ..run });
    if !has_folder {
        ends(cx, &id, RunStatus::FolderMissing, "the folder that it runs in isn't there");
    }
}
/// Somebody wants it now. Only the user runs one that is paused or switched off, and nobody passes the pause of all jobs, a limit of money
/// or the number that may run at once. A look came right before this: it runs what its note says now.
pub(super) fn by_hand(cx: &mut Cx<'_>, id: &JobId) -> Result<RunId, Refusal> {
    let not = |code, why: &str| Err(Refusal::new(code, why));
    let newer = || Refusal::new(ErrorCode::CoreOutdated, "A newer Deckhand wrote what is known of this job, so this one doesn't run it.");
    let rules = state::rules(cx.model).ok_or_else(newer)?;
    if cx.model[Jobs].runs.has_unread() {
        return Err(newer());
    }
    let (_, seen) = named(cx.model, id)?;
    let job = cx.model[Jobs].jobs.find(id).transpose().map_err(|_| newer())?.cloned().unwrap_or_default();
    let despite = Despite { paused: job.paused.is_some(), off: !seen.note.enabled };
    if rules.paused {
        return not(ErrorCode::NotNow, "All jobs are paused. Resume them first.");
    }
    if seen.note.is_broken() {
        return Err(cannot_run(cx.model, seen));
    }
    if current(cx.model, id).is_some() {
        return not(ErrorCode::NotNow, "This job runs already.");
    }
    if despite != Despite::default() && !cx.caller.is_user() {
        return not(ErrorCode::UserOnly, if despite.paused { "This job is paused: only the user may run it now." } else { "This job is switched off: only the user may run it now." });
    }
    let folder = cx.model[Jobs].folder.get(&()).expect("a note is in it");
    if !environment_ready(cx.model, cx.now(), folder.since.0) {
        return not(ErrorCode::NotNow, "Deckhand is still reading the environment of the user's shell. Try again in a moment.");
    }
    let Some(zone) = &folder.zone else { return not(ErrorCode::NotNow, "Deckhand doesn't know the local time here, so it can't tell what was spent today.") };
    match state::limit(cx.model, &rules.limits, zone, cx.now().wall) {
        None => {}
        Some(Skip::CostUnknown) => return not(ErrorCode::NotNow, "Nobody can tell what jobs have cost by now, and there is a spending limit."),
        Some(_) => return not(ErrorCode::NotNow, "A spending limit (day, week or month) is reached."),
    }
    if !state::has_place(cx.model, &rules.limits) {
        return not(ErrorCode::QueueFull, "As many jobs run already as may at once.");
    }
    let run = Run { despite, ..Run::new(id, seen) };
    let run_id = new_run(cx);
    gets_a_place(cx, &rules.limits, run_id.clone(), run);
    Ok(run_id)
}
pub(super) fn cannot_run(model: &Model, seen: &Seen) -> Refusal {
    let why = secrets_of(model, &seen.note).line(seen.note.why_broken().unwrap_or("it isn't right"));
    Refusal::new(ErrorCode::NotNow, format!("This job can't run, since its note isn't right: {why}"))
}
pub(super) fn named<'a>(model: &'a Model, id: &JobId) -> Result<(&'a crate::model::place::Place, &'a Seen), Refusal> {
    seen(model, id).ok_or_else(|| Refusal::new(ErrorCode::NotFound, format!("There is no job {id}.")))
}

/// Whether a run may go on to its next step, or how it ends instead. **That its note was changed counts first:** it is told also when the
/// job was paused, too. What the user passed by hand at its beginning it passes here.
pub fn may_go_on(model: &Model, id: &RunId) -> Result<(), (RunStatus, &'static str)> {
    let run = model[Jobs].runs.get(id).filter(|run| run.runs()).ok_or((RunStatus::Unknown, "it isn't running"))?;
    let Some((_, seen)) = seen(model, &run.job).filter(|(_, seen)| !seen.note.is_broken() && shape(&seen.note) == run.shape) else {
        return Err((RunStatus::Failed, "its note changed while it ran"));
    };
    let job_row = model[Jobs].jobs.find(&run.job);
    let is_paused = job_row.is_some_and(|job| job.as_ref().map_or(true, |job| job.paused.is_some()));
    let stops = state::rules(model).is_none_or(|rules| rules.paused) || is_paused && !run.despite.paused || !seen.note.enabled && !run.despite.off;
    if stops { Err((RunStatus::StoppedByPause, "it was paused before its next step")) } else { Ok(()) }
}
/// Of those that nobody was told to start yet.
fn gates(cx: &mut Cx<'_>) {
    let runs = cx.model[Jobs].runs.iter().filter(|(_, run)| run.owes.contains(&Owed::Start));
    let runs: Vec<_> = runs.map(|(id, run)| (id.clone(), may_go_on(cx.model, id), seen(cx.model, &run.job).map(|(_, seen)| seen.hash()))).collect();
    for (id, may, now) in runs {
        match (may, now) {
            (Ok(()), Some(now)) if cx.model[Jobs].runs.get(&id).is_some_and(|run| run.note != now) => cx.model[Jobs].runs.change(&id).expect("just seen").note = now,
            (Err((status, why)), _) => ends(cx, &id, status, why),
            _ => {}
        }
    }
}
/// It is to end as this. What has begun ends via `run::stop_run`.
pub(super) fn stops(cx: &mut Cx<'_>, id: &RunId, status: RunStatus) {
    run::stop_run(cx, id, status);
}
/// What this run has cost by now, in all. `None`: nobody can tell, and nothing that a limit is for starts before that period is over.
pub fn charge(cx: &mut Cx<'_>, id: &RunId, usd: Option<f64>) {
    assert!(usd.is_none_or(|usd| usd.is_finite() && usd >= 0.), "that is no money: {usd:?}");
    let at = cx.now().wall;
    if let Some(spent) = cx.model[Jobs].spending.change(id) {
        // (it never gets less, whatever comes late)
        let usd = spent.usd.zip(usd).map(|(was, now)| was.max(now));
        *spent = Spent { at, usd };
    } else {
        return;
    }
    cx.lasts();
}
/// A run is over, once. If it was told to stop, it is as that, however its program ended.
pub fn ends(cx: &mut Cx<'_>, id: &RunId, status: RunStatus, why: &str) {
    let now = cx.now().wall;
    let Some(run) = cx.model[Jobs].runs.get(id).cloned() else { return };
    let Phase::Runs { since } = run.phase else { return };
    run::revoke_step_agent(cx, id);
    let status = run.stop.unwrap_or(status);
    let secrets = seen(cx.model, &run.job).map_or_else(Secrets::default, |(_, seen)| secrets_of(cx.model, &seen.note));
    let why_text = if !why.is_empty() { Some(secrets.line(why)) } else { run.headline.clone() }.filter(|w| !w.as_str().is_empty());
    let zone = cx.model[Jobs].folder.get(&()).and_then(|folder| folder.zone.clone());
    let begun = run.due.unwrap_or(since);
    let begun = zone.map_or_else(|| stamp(&TimeZone::UTC, begun) + " UTC", |zone| stamp(&zone, begun));
    let line = format!("{begun} {} after {}{}", words(status), so_long(clock::between(since, now)), why_text.as_ref().map_or(String::new(), |why| format!(": {why}")));
    let limits = state::rules(cx.model).unwrap_or_default().limits;
    cx.lasts();
    let jobs = &mut cx.model[Jobs];
    let end = End { at: now, since, status, why: why_text.clone() };
    jobs.live_steps.remove(id);
    jobs.runs.insert(
        id.clone(),
        Run { phase: Phase::Ended(end), child: None, agent: None, active: None, same_call: None, live_output: None, headline: why_text, owes: [Owed::Report].into(), ..run.clone() },
    );
    if jobs.jobs.find(&run.job).is_some_and(|job| job.is_err()) {
        return; // (a newer Deckhand's: nothing is written over it, and it doesn't run here)
    }
    let mut job = jobs.jobs.get(&run.job).cloned().unwrap_or_default();
    (job.ended, job.last) = (Some(now), Some(id.clone()));
    job.did(Line::cleaned(&line), None);
    use RunStatus as S;
    let pauses = match status {
        S::Failed | S::Timeout | S::Looping | S::Stalled | S::CheckFailed => {
            job.failures = job.failures.saturating_add(1);
            (job.failures >= limits.failures).then(|| format!("{} failures in a row", job.failures))
        }
        S::FolderMissing => Some("The folder that it runs in isn't there".into()),
        S::Ok | S::NeedsYou | S::Quiet | S::Unchanged => {
            job.failures = 0;
            None
        }
        S::Running | S::Stopped | S::OverLimit | S::Unknown | S::StoppedByPause | S::StoppedByQuit | S::StoppedByUpdate => None,
    };
    if let Some(why) = pauses {
        job.paused.get_or_insert(Pause { why: Line::cleaned(&why), by_itself: true });
    }
    jobs.jobs.insert(run.job, job);
    report::on_ended(cx, id);
    look::soon(cx);
}
fn words(status: RunStatus) -> String {
    serde_json::to_string(&status).expect("a word").trim_matches('"').replace('_', " ")
}
fn so_long(time: Duration) -> String {
    match time.as_secs() {
        seconds @ ..60 => format!("{seconds}s"),
        seconds @ ..3600 => format!("{}m{:02}s", seconds / 60, seconds % 60),
        seconds => format!("{}h{:02}m", seconds / 3600, seconds % 3600 / 60),
    }
}
