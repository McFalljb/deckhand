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
        Cx, Outcome, Step, Unasked,
        io::{
            Effect, Outside, Pool, Work,
            files::{Last, Reach},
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

/// Determines whether a finished run should ring the bell (`activity::ring`).
pub fn should_ring(status: RunStatus, notify: JobNotify) -> bool {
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
        r.report_text = Some(summary.clone());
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
        if should_ring(end.status, notify) {
            let job_end = match end.status {
                RunStatus::Ok => JobEnd::Finished,
                RunStatus::NeedsYou => JobEnd::NeedsUser,
                _ => JobEnd::Failed,
            };
            let mut notice = Notice::new(NoticeKind::Job, name.as_str());
            notice.job = Some(run.job.clone());
            notice.ended = Some(job_end);
            if let Some(why) = &end.why {
                notice.summary = Some(Words::new(why.as_str()));
            }
            activity::ring(cx, notice);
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
    let Some(run) = cx.model[Jobs].runs.get(run_id).cloned() else { return };
    if !matches!(run.phase, Phase::Ended(_)) || !run.owes.contains(&Owed::Report) {
        return;
    }
    if cx.is_at_work::<WroteReport>(|step| step.0 == *run_id) || cx.is_queued::<WroteReport>(|step| step.0 == *run_id) {
        return;
    }
    let secrets = seen(cx.model, &run.job).map_or_else(Secrets::default, |(_, s)| secrets_of(cx.model, &s.note));
    let summary = run.report_text.clone().unwrap_or_else(|| format_summary(cx.model, run_id, &run, &secrets));
    let meta = serde_json::to_string_pretty(&run).unwrap_or_else(|_| "{}".into());
    let summary_path = state::report_path(cx.model, &run.job, run_id);
    let meta_path = state::run_dir(cx.model, &run.job, run_id).inside("meta.json").expect("meta.json");
    let work = WriteReport { summary_path, summary, meta_path, meta: secrets.hide(&meta) };
    if cx.begin(on::work(work), WroteReport(run_id.clone())).is_err() {
        schedule_retry(cx, run_id);
    }
}

fn schedule_retry(cx: &mut Cx<'_>, run_id: &RunId) {
    let retry_at = cx.now().mono.after(REPORT_RETRY);
    if let Some(live) = cx.model[Jobs].live_steps.change(run_id) {
        live.report_not_before = Some(retry_at);
    } else {
        let mut live = LiveStep::for_step(0, None, cx.now().mono, None, 0., false);
        live.report_not_before = Some(retry_at);
        cx.model[Jobs].live_steps.insert(run_id.clone(), live);
    }
}

#[derive(Debug, Clone, PartialEq)]
struct WriteReport {
    summary_path: Place,
    summary: String,
    meta_path: Place,
    meta: String,
}
impl Work for WriteReport {
    type Made = ();
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Writes;
    const AT_MOST: Duration = Duration::from_secs(30);
    fn work(self, outside: &mut dyn Outside) -> Result<(), Refusal> {
        let f = outside.files();
        handoff::write_job_file(f, self.summary_path, self.summary.into_bytes())?;
        handoff::write_job_file(f, self.meta_path, self.meta.into_bytes())?;
        Ok(())
    }
}
#[derive(Debug, Clone, PartialEq)]
struct WroteReport(RunId);
impl Unasked for WroteReport {}
impl Step for WroteReport {
    type Came = ();
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<(), Refusal>) -> Outcome<Done> {
        match came {
            Ok(()) => {
                cx.lasts();
                if let Some(run) = cx.model[Jobs].runs.change(&self.0) {
                    run.owes.remove(&Owed::Report);
                }
                cx.model[Jobs].live_steps.remove(&self.0);
                maybe_update_note_recent(cx, &self.0);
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
    if run.note_updated {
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
    if cx.begin(on::work(change), look::Changed).is_ok()
        && let Some(r) = cx.model[Jobs].runs.change(run_id)
    {
        r.note_updated = true;
    }
}

/// Enforces 100 runs / 30 days retention for `job_id` WITHOUT removing rows from `Jobs::spending`.
/// Also deletes run artifact directories (including job agent session files) for pruned runs.
pub fn prune_retention(cx: &mut Cx<'_>, job_id: &JobId) {
    let cutoff_ms = cx.now().wall.ms() - RETENTION_DAYS_MAX * 86_400_000;
    let mut ended: Vec<(RunId, i64, bool)> = cx.model[Jobs]
        .runs
        .iter()
        .filter(|(_, run)| run.job == *job_id)
        .filter_map(|(id, run)| {
            let Phase::Ended(end) = &run.phase else { return None };
            Some((id.clone(), end.at.ms(), run.owes.contains(&Owed::Report)))
        })
        .collect();
    // Sort newest first by end timestamp (tie-break by RunId descending).
    ended.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| b.0.cmp(&a.0)));
    let mut dirs_to_remove = Vec::new();
    for (idx, (id, at_ms, owes_report)) in ended.into_iter().enumerate() {
        if owes_report {
            continue;
        }
        if idx >= RETENTION_RUNS_MAX || at_ms < cutoff_ms {
            let dir = state::run_dir(cx.model, job_id, &id);
            dirs_to_remove.push(dir);
            cx.model[Jobs].runs.remove(&id);
            cx.model[Jobs].live_steps.remove(&id);
            // NOTE: Intentionally do NOT remove `spending.get(&id)` — spending is retained independently across calendar periods!
        }
    }
    if !dirs_to_remove.is_empty() {
        let _ = cx.begin(on::work(RemoveRunDirs(dirs_to_remove)), RemovedRunDirs);
    }
}

#[derive(Debug, Clone, PartialEq)]
struct RemoveRunDirs(Vec<Place>);
impl Work for RemoveRunDirs {
    type Made = ();
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Writes;
    const AT_MOST: Duration = Duration::from_secs(30);
    fn work(self, outside: &mut dyn Outside) -> Result<(), Refusal> {
        let f = outside.files();
        let reach = Reach { entries: 4096, depth: 32, enters: &|_| true };
        for dir in self.0 {
            if f.at(&dir, Last::Itself).is_ok_and(|found| found.is.is_some())
                && let Ok(listed) = f.list(&dir, &reach)
            {
                let _ = f.remove(&listed);
            }
        }
        Ok(())
    }
}
#[derive(Debug, Clone, PartialEq)]
struct RemovedRunDirs;
impl Unasked for RemovedRunDirs {}
impl Step for RemovedRunDirs {
    type Came = ();
    type Reply = Done;
    fn go_on(self, _: &mut Cx<'_>, _: Result<(), Refusal>) -> Outcome<Done> {
        Ok(Done {}.into())
    }
}

/// Reads a run's inline report text (redacted, bounded to `REPORT_INLINE_BYTES_MAX`, returning `(text, truncated)`).
pub fn inline_report(model: &Model, run_id: &RunId, run: &Run) -> (String, bool) {
    let secrets = seen(model, &run.job).map_or_else(Secrets::default, |(_, s)| secrets_of(model, &s.note));
    let full = run.report_text.as_deref().map(|s| secrets.hide(s)).unwrap_or_else(|| format_summary(model, run_id, run, &secrets));
    if full.len() > REPORT_INLINE_BYTES_MAX { (script::cut_utf8(&full, REPORT_INLINE_BYTES_MAX), true) } else { (full, false) }
}
