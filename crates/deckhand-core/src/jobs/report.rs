//! Run report formatting & persistence, `job.finished` event + bell notifications,
//! note `## Recent runs` updates, baseline commits, `last_opened` preservation, and 100-run / 30-day retention.

use std::time::Duration;

use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    caller::Caller,
    command::{
        automation::{JobNotify, RunStatus},
        desk::{Done, NoticeKind},
    },
    error::Refusal,
    id::{JobId, RunId},
    message::{Happened, JobFinished},
    text::Line,
    view::JobEnd,
};

use super::{
    Jobs, Secrets, edit, handoff, look, script, secrets_of,
    state::{self, LiveStep, Owed, Phase, RETENTION_DAYS_MAX, RETENTION_RUNS_MAX, Run, seen},
    view,
};
use crate::{
    activity::{self, Notice},
    engine::{
        Cx, GivenUp, Outcome, Step, Unasked,
        io::{
            Effect, Outside, Pool, Work,
            files::{self, Id, Kind, Last, New, NewFolder},
        },
        on,
    },
    model::{
        Model,
        place::{Place, Words},
    },
    views::See,
};

/// Maximum report text returned inline by `JobReport` before truncation (256 KiB).
pub const REPORT_INLINE_BYTES_MAX: usize = 256 * 1024;
/// Retry delay when a report disk write fails (e.g., disk full).
const REPORT_RETRY: Duration = Duration::from_secs(15);

/// Determines whether a finished run should start as unread (`!read`).
pub fn starts_unread(status: RunStatus, notify: JobNotify) -> bool {
    if notify == JobNotify::Never {
        return false;
    }
    !matches!(status, RunStatus::Quiet | RunStatus::Unchanged | RunStatus::StoppedByPause)
}

/// Only a banner depends on whether the result calls for attention.
fn banner(status: RunStatus, notify: JobNotify) -> bool {
    match notify {
        JobNotify::Never => false,
        JobNotify::Always => !matches!(status, RunStatus::Quiet | RunStatus::Unchanged | RunStatus::StoppedByPause),
        JobNotify::Attention => matches!(
            status,
            RunStatus::NeedsYou | RunStatus::Failed | RunStatus::Timeout | RunStatus::Looping | RunStatus::Stalled | RunStatus::CheckFailed | RunStatus::FolderMissing | RunStatus::OverLimit
        ),
    }
}

/// Formats a fully redacted markdown summary for an ended run.
pub fn format_summary(model: &Model, run_id: &RunId, run: &Run, secrets: &Secrets) -> String {
    let Phase::Ended(end) = &run.phase else { return String::new() };
    let title = seen(model, &run.job).map(|(_, s)| s.note.told(secrets).name.to_string()).unwrap_or_else(|| run.job.to_string());
    let mut out = String::new();
    out.push_str(&format!("# {title}\n\n"));
    out.push_str(&format!("- **Run:** `{run_id}`\n"));
    let status_word = serde_json::to_string(&end.status).unwrap_or_default().trim_matches('"').replace('_', " ");
    out.push_str(&format!("- **Status:** {status_word}\n"));
    if let Some(cost) = model[Jobs].spending.get(run_id).and_then(|s| s.usd).filter(|c| *c > 0.) {
        out.push_str(&format!("- **Cost:** ${cost:.4}\n"));
    }
    if run.turns > 0 {
        out.push_str(&format!("- **Turns:** {}\n", run.turns));
    }
    if let Some(why) = &end.why {
        out.push_str(&format!("- **Headline:** {}\n", secrets.hide(why.as_str())));
    }
    if !run.needs_you.is_empty() {
        out.push_str("\n## Needs you\n");
        for item in &run.needs_you {
            out.push_str(&format!("- {}\n", secrets.hide(item.as_str())));
        }
    }
    if !run.handoff.is_empty() {
        out.push_str("\n## Handoff\n");
        for item in &run.handoff {
            let st = serde_json::to_string(&item.status).unwrap_or_default().trim_matches('"').replace('_', " ");
            let reason = item.reason.as_ref().map(|r| format!(" — {}", secrets.hide(r.as_str()))).unwrap_or_default();
            out.push_str(&format!("- `{}` ({st}){reason}\n", secrets.hide(item.key.as_str())));
        }
    }
    if let Some(answer) = &run.answer
        && !answer.trim().is_empty()
    {
        out.push_str("\n## Output\n\n");
        out.push_str(&secrets.hide(answer));
        out.push('\n');
    }
    if !run.blocked.is_empty() {
        out.push_str("\n## Blocked\n");
        for b in &run.blocked {
            out.push_str(&format!("- `{}`: {}\n", secrets.hide(b.tool.as_str()), secrets.hide(b.command.as_str())));
        }
    }
    secrets.hide(&out)
}

/// Runs immediately when a run transitions to `Phase::Ended` (`admit::ends`):
/// sets unread/report text, commits baseline (if allowed), preserves `last_opened`, emits `job.finished` + bell ONCE,
/// prunes retention (100 runs / 30 days) without touching `spending`, and dispatches disk write of `summary.md` & `meta.json`.
pub fn on_ended(cx: &mut Cx<'_>, run_id: &RunId) {
    let Some(run) = cx.model[Jobs].runs.get(run_id).cloned() else { return };
    let Phase::Ended(end) = &run.phase else { return };
    let note_seen = seen(cx.model, &run.job).map(|(p, s)| (p.clone(), s.clone()));
    let secrets = note_seen.as_ref().map_or_else(Secrets::default, |(_, s)| secrets_of(cx.model, &s.note));
    let notify = note_seen.as_ref().map_or(JobNotify::Always, |(_, s)| s.note.notify);
    let summary = format_summary(cx.model, run_id, &run, &secrets);
    let unread = starts_unread(end.status, notify);
    let should_notify = !run.notified;

    cx.lasts();
    if let Some(r) = cx.model[Jobs].runs.change(run_id) {
        r.read = !unread;
        r.report_text = Some(summary);
        if r.steps.last().is_some_and(|s| s.kind == deckhand_protocol::command::automation::StepKind::Script) || r.answer.as_ref().is_some_and(|s| s.len() > 4096) {
            r.answer = None;
        }
        for step in &mut r.steps {
            step.output_text = None;
        }
        r.baseline_pending = None;
        r.notified = true;
    }

    // Update job's `last_opened` (keep previous links when nothing new opened!) and script baseline (only on clean delivery).
    let can_advance_baseline = handoff::may_advance_baseline(&run) && !matches!(end.status, RunStatus::Quiet | RunStatus::Unchanged);
    if cx.model[Jobs].jobs.find(&run.job).is_none_or(|res| res.is_ok()) {
        let mut job = cx.model[Jobs].jobs.get(&run.job).cloned().unwrap_or_default();
        if !run.opened.is_empty() {
            job.last_opened = run.opened.clone();
        }
        if can_advance_baseline && let Some((step_key, mut baseline)) = run.baseline_pending.clone() {
            baseline.run = Some(run_id.clone());
            job.script_baselines.insert(step_key, baseline);
        }
        cx.model[Jobs].jobs.insert(run.job.clone(), job);
    }

    // Emit `job.finished` event and bell notice ONCE (never repeated on report write retry!).
    if should_notify {
        let see = See { model: cx.model, who: &Caller::Core {}, client: None };
        let name = note_seen.as_ref().map(|(_, s)| s.note.told(&secrets).name).unwrap_or_else(|| Line::cleaned(&run.job.to_string()));
        if let Some(row) = view::run_row(&see, run_id, cx.model[Jobs].runs.get(run_id).expect("run")) {
            cx.happened(Happened::JobFinished(JobFinished { job: run.job.clone(), name: name.clone(), run: row }));
        }
        if notify != JobNotify::Never {
            let job_end = match end.status {
                RunStatus::Ok | RunStatus::Quiet | RunStatus::Unchanged | RunStatus::StoppedByPause => JobEnd::Finished,
                RunStatus::NeedsYou => JobEnd::NeedsUser,
                _ => JobEnd::Failed,
            };
            let mut notice = Notice::new(NoticeKind::Job, name.as_str());
            notice.job = Some(run.job.clone());
            notice.ended = Some(job_end);
            if let Some(why) = &end.why {
                notice.summary = Some(Words::new(why.as_str()));
            }
            activity::ring_with_banner(cx, notice, banner(end.status, notify));
        }
    }

    // Update the job note's `## Recent runs` section once (non-blocking).
    maybe_update_note_recent(cx, run_id);

    // Retention: prune old ended runs (>100 per job or >30 days) WITHOUT touching `spending`!
    prune_retention(cx, &run.job);

    // Dispatch disk write of `summary.md` & `meta.json` (retries via `Owed::Report` if disk is full).
    dispatch_write(cx, run_id);
}

/// Retries any ended runs that still have `Owed::Report` (e.g., after a transient disk-full error or restart)
/// without charging or notifying twice.
pub fn tick(cx: &mut Cx<'_>) {
    let now = cx.now().mono;
    let owed: Vec<RunId> = cx.model[Jobs]
        .runs
        .iter()
        .filter(|(id, run)| {
            matches!(run.phase, Phase::Ended(_))
                && run.owes.contains(&Owed::Report)
                && !cx.is_at_work::<WroteReport>(|step| step.0 == **id)
                && !cx.is_queued::<WroteReport>(|step| step.0 == **id)
                && cx.model[Jobs].live_steps.get(id).and_then(|l| l.report_not_before).is_none_or(|at| at <= now)
        })
        .map(|(id, _)| id.clone())
        .collect();
    for run_id in owed {
        dispatch_write(cx, &run_id);
    }
}

/// Earliest monotonic retry deadline for pending report writes.
pub fn next_deadline(model: &Model) -> Option<Moment> {
    model[Jobs]
        .runs
        .iter()
        .filter(|(_, run)| matches!(run.phase, Phase::Ended(_)) && run.owes.contains(&Owed::Report))
        .filter_map(|(id, _)| model[Jobs].live_steps.get(id).and_then(|l| l.report_not_before))
        .min()
}

fn dispatch_write(cx: &mut Cx<'_>, run_id: &RunId) {
    let Some(mut run) = cx.model[Jobs].runs.get(run_id).cloned() else { return };
    if !matches!(run.phase, Phase::Ended(_)) || !run.owes.contains(&Owed::Report) {
        return;
    }
    if cx.is_at_work::<WroteReport>(|step| step.0 == *run_id) || cx.is_queued::<WroteReport>(|step| step.0 == *run_id) {
        return;
    }
    let secrets = seen(cx.model, &run.job).map_or_else(Secrets::default, |(_, s)| secrets_of(cx.model, &s.note));
    let summary = run.report_text.take().unwrap_or_else(|| format_summary(cx.model, run_id, &run, &secrets));
    let mut meta = serde_json::to_value(&run).expect("stored run");
    secrets.clean_json(&mut meta);
    let meta = serde_json::to_string_pretty(&meta).expect("json");
    let summary_path = state::report_path(cx.model, &run.job, run_id);
    let meta_path = state::run_dir(cx.model, &run.job, run_id).inside("meta.json").expect("meta.json");
    let work = WriteReport { summary_path, summary, meta_path, meta, directory: run.directory };
    if let Some(live) = cx.model[Jobs].live_steps.change(run_id) {
        live.report_not_before = None;
    }
    if cx.begin(on::work(work), WroteReport(run_id.clone())).is_err() {
        schedule_retry(cx, run_id);
    }
}

fn schedule_retry(cx: &mut Cx<'_>, run_id: &RunId) {
    let retry_at = cx.now().mono.after(REPORT_RETRY);
    if let Some(live) = cx.model[Jobs].live_steps.change(run_id) {
        live.report_not_before = Some(retry_at);
    } else {
        let live = LiveStep { report_not_before: Some(retry_at), ..Default::default() };
        cx.model[Jobs].live_steps.insert(run_id.clone(), live);
    }
}

#[derive(Debug, Clone, PartialEq)]
struct WriteReport {
    directory: Option<Id>,
    summary_path: Place,
    summary: String,
    meta_path: Place,
    meta: String,
}
impl Work for WriteReport {
    type Made = Id;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Writes;
    const AT_MOST: Duration = Duration::from_secs(30);
    fn work(self, outside: &mut dyn Outside) -> Result<Id, Refusal> {
        let f = outside.files();
        let dir = self.summary_path.folder().expect("run directory");
        let mut expected = self.directory;
        if expected.is_none() {
            files::folders_above(f, &dir).1.map_err(|e| files::not_made("run", &e))?;
            match f.make(&dir, &New::Folder(NewFolder { mode: 0o700, files: vec![] })) {
                Ok(made) => expected = Some(made.is.id),
                // An earlier attempt may have made this run's directory but failed to write its files.
                Err(e) if e.why == files::Hitch::Taken => {}
                Err(e) => return Err(files::not_made("run", &e)),
            }
        }
        let found = f.at(&dir, Last::Itself)?;
        let Some(folder) = found.is.filter(|t| found.real == dir && t.kind == Kind::Folder && !t.is_mount && expected.is_none_or(|id| t.id == id)) else {
            return Err(Refusal::new(deckhand_protocol::error::ErrorCode::Stale, "The run directory was changed"));
        };
        handoff::write_job_file(f, self.summary_path, self.summary.into_bytes())?;
        handoff::write_job_file(f, self.meta_path, self.meta.into_bytes())?;
        Ok(folder.id)
    }
}
#[derive(Debug, Clone, PartialEq)]
struct WroteReport(RunId);
impl Unasked for WroteReport {}
impl Step for WroteReport {
    fn given_up(self, cx: &mut Cx<'_>, _: GivenUp, _: &Refusal) {
        if cx.model[Jobs].runs.get(&self.0).is_some() {
            schedule_retry(cx, &self.0);
        }
    }
    type Came = Id;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Id, Refusal>) -> Outcome<Done> {
        if cx.model[Jobs].runs.get(&self.0).is_none() {
            return Ok(Done {}.into());
        }
        match came {
            Ok(id) => {
                cx.lasts();
                if let Some(run) = cx.model[Jobs].runs.change(&self.0) {
                    run.directory = Some(id);
                    if let Some(text) = &mut run.report_text
                        && text.len() > REPORT_INLINE_BYTES_MAX
                    {
                        run.report_truncated = true;
                        *text = script::cut_utf8(text, REPORT_INLINE_BYTES_MAX);
                    }
                    run.owes.remove(&Owed::Report);
                }
                cx.model[Jobs].live_steps.remove(&self.0);
            }
            Err(_) => {
                // Disk full or transient I/O error: keep `Owed::Report` and retry later without double-charging or double-notifying!
                schedule_retry(cx, &self.0);
            }
        }
        Ok(Done {}.into())
    }
}

/// Updates the job note's `## Recent runs` section once per run (if the note exists).
fn maybe_update_note_recent(cx: &mut Cx<'_>, run_id: &RunId) {
    let Some(run) = cx.model[Jobs].runs.get(run_id).cloned() else { return };
    if run.note_updated || look::is_writing(cx) {
        return;
    }
    let Some((file, note_seen)) = seen(cx.model, &run.job).map(|(p, s)| (p.clone(), s.clone())) else { return };
    let Some(job) = cx.model[Jobs].jobs.get(&run.job) else { return };
    if job.recent.is_empty() {
        return;
    }
    let lines: Vec<Line> = job.recent.iter().map(|it| if it.times > 1 { Line::cleaned(&format!("{} ×{}", it.line, it.times)) } else { it.line.clone() }).collect();
    let updated = edit::with_runs(&note_seen.text, &lines);
    if updated == *note_seen.text {
        if let Some(r) = cx.model[Jobs].runs.change(run_id) {
            r.note_updated = true;
        }
        return;
    }
    let change = look::Change::Text { file, is: note_seen.hash(), text: updated.into(), folders: Default::default() };
    // A refusal leaves note_updated false: retry from a fresh scan, never an old file hash.
    let _ = cx.begin(on::work(change), look::Changed(Some(run_id.clone())));
}

pub(super) fn after_scan(cx: &mut Cx<'_>, job: &JobId) {
    if let Some(last) = cx.model[Jobs].jobs.get(job).and_then(|j| j.last.clone()) {
        maybe_update_note_recent(cx, &last);
    }
    remove_pending(cx, job);
}

/// Keep the newest 100 for at most 30 days, including those with a failed report. The spending ledger is independent.
pub fn prune_retention(cx: &mut Cx<'_>, job_id: &JobId) {
    let cutoff = cx.now().wall.ms() - RETENTION_DAYS_MAX * 86_400_000;
    let mut ended: Vec<_> = state::runs(cx.model, job_id)
        .filter_map(|(id, run)| {
            let Phase::Ended(end) = &run.phase else { return None };
            Some((end.at, id.clone(), run.directory))
        })
        .collect();
    ended.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    for (idx, (at, id, dir)) in ended.into_iter().enumerate() {
        if idx < RETENTION_RUNS_MAX && at.ms() >= cutoff {
            continue;
        }
        if let Some(dir) = dir
            && let Some(job) = cx.model[Jobs].jobs.change(job_id)
        {
            job.removing.insert(id.clone(), dir);
        }
        cx.model[Jobs].runs.remove(&id);
        cx.model[Jobs].live_steps.remove(&id);
    }
    remove_pending(cx, job_id);
}

pub(super) fn remove_pending(cx: &mut Cx<'_>, job_id: &JobId) {
    if cx.is_queued::<RemovedRunDirs>(|s| s.0 == *job_id) || cx.is_at_work::<RemovedRunDirs>(|s| s.0 == *job_id) {
        return;
    }
    let Some(job) = cx.model[Jobs].jobs.get(job_id) else { return };
    let mut dirs: Vec<_> = job.removing.iter().map(|(id, owned)| (Removed::Run(id.clone()), state::run_dir(cx.model, job_id, id), *owned)).collect();
    for (path, owned) in &job.removing_clones {
        if !handoff::cloning(cx, path) {
            dirs.push((Removed::Clone(path.clone()), path.clone(), *owned));
        }
    }
    if !dirs.is_empty() {
        // Not admitted or abandoned? The identity is still owed and the next scan retries it.
        let _ = cx.begin(on::work(RemoveRunDirs(dirs)), RemovedRunDirs(job_id.clone()));
    }
}
#[derive(Debug, Clone, PartialEq)]
enum Removed {
    Run(RunId),
    Clone(Place),
}
#[derive(Debug, Clone, PartialEq)]
struct RemoveRunDirs(Vec<(Removed, Place, Id)>);
impl Work for RemoveRunDirs {
    type Made = Vec<Removed>;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Writes;
    const AT_MOST: Duration = Duration::from_secs(30);
    fn work(self, outside: &mut dyn Outside) -> Result<Self::Made, Refusal> {
        Ok(self.0.into_iter().filter_map(|(id, dir, owned)| handoff::remove_owned(outside.files(), &dir, owned).ok().map(|()| id)).collect())
    }
}
#[derive(Debug, Clone, PartialEq)]
struct RemovedRunDirs(JobId);
impl Unasked for RemovedRunDirs {}
impl Step for RemovedRunDirs {
    type Came = Vec<Removed>;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Self::Came, Refusal>) -> Outcome<Done> {
        if let Some(job) = cx.model[Jobs].jobs.change(&self.0) {
            for removed in came? {
                match removed {
                    Removed::Run(id) => job.removing.remove(&id),
                    Removed::Clone(path) => job.removing_clones.remove(&path),
                };
            }
        }
        Ok(Done {}.into())
    }
    fn given_up(self, cx: &mut Cx<'_>, _: GivenUp, _: &Refusal) {
        look::soon(cx);
    }
}

/// Reads a run's inline report text (redacted, bounded to `REPORT_INLINE_BYTES_MAX`, returning `(text, truncated)`).
pub fn inline_report(model: &Model, run_id: &RunId, run: &Run) -> (String, bool) {
    let secrets = seen(model, &run.job).map_or_else(Secrets::default, |(_, s)| secrets_of(model, &s.note));
    let full = run.report_text.as_deref().map(|s| secrets.hide(s)).unwrap_or_else(|| format_summary(model, run_id, run, &secrets));
    if full.len() > REPORT_INLINE_BYTES_MAX { (script::cut_utf8(&full, REPORT_INLINE_BYTES_MAX), true) } else { (full, run.report_truncated) }
}
