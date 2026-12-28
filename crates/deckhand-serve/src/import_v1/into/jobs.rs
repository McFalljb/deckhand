//! Reconcile each note with durable evidence of dispatch before scheduling is possible.
use super::{settings::SettingsImportReport, workspace::push_unique};
use crate::import_v1::{
    look::digest,
    read::{Not, Unread, V1, jobs as old},
};
use deckhand_core::{
    engine::Cx,
    jobs::{self, History, Job, Note, Schedule, Skip},
    model::place::Place,
};
use deckhand_protocol::{
    activity::Exit,
    command::automation::{BlockedAction, HandoffStatus, RunStatus, StepKind},
    error::Refusal,
    id::{ConversationId, JobId, RunId},
    text::{Line, Text, Wall},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Report {
    pub jobs: usize,
    pub retired: usize,
    pub runs: usize,
    pub charges: usize,
    pub unknown: usize,
    pub held: BTreeMap<String, String>,
    pub names: Vec<String>,
    pub paused: bool,
}
impl Report {
    pub(super) fn verify(&self, rows: &History) -> io::Result<()> {
        if (self.jobs, self.retired, self.runs, self.charges, self.unknown, self.paused)
            != (rows.jobs.len(), rows.rules.retired.len(), rows.runs.len(), rows.spending.len(), rows.spending.values().filter(|s| s.usd.is_none()).count(), rows.rules.paused)
            || self.held.keys().any(|id| JobId::named(id).ok().and_then(|id| rows.jobs.get(&id)).is_none_or(|j| j.paused.is_none()))
        {
            return Err(io::Error::other("job accounting or pause mismatch"));
        }
        Ok(())
    }
}
fn wall(seconds: i64) -> Option<Wall> {
    (seconds > 0).then(|| jiff::Timestamp::from_second(seconds).ok().map(|t| Wall::at(t.as_millisecond()))).flatten()
}
fn line(s: &str) -> Line {
    jobs::Secrets::default().line(s)
}
fn run_id(job: &str, name: &str) -> RunId {
    // Folder names are local to a job. Two different jobs often ran in the same second.
    RunId::named(&digest(format!("{job}\0{name}").as_bytes())).expect("hex")
}
const CURATOR: &str = "atlas-weekly-curator";
const NAP: &str = "memory-nap-drainer";
fn generated(id: &str, text: &str, main: &str, state: Option<&old::State>) -> bool {
    let mut text = text.to_owned();
    if let Some(state) = state.filter(|s| !s.recent.is_empty() && s.recent.iter().all(|l| l.starts_with("- ") && !l.contains(['\n', '\r']))) {
        let suffix = state.recent.join("\n") + "\n";
        if let Some(base) = text.strip_suffix(&suffix).filter(|b| b.ends_with("<!-- written by Deckhand; edits here are overwritten -->\n")) {
            text = base.to_owned();
        }
    }
    if id == NAP {
        return digest(text.as_bytes()) == "13aa6c993e1d9e1f9db7a4a6ac2b25d7ff06339480ff4d7001262c735255ea57";
    }
    if id != CURATOR || main.is_empty() || text.contains("MAIN") || text.matches(main).count() != 3 {
        return false;
    }
    let Some(day) = text.lines().find_map(|l| l.strip_prefix("date: ")) else { return false };
    if day.len() != 10 || jiff::civil::Date::strptime("%Y-%m-%d", day).is_err() {
        return false;
    }
    digest(text.replacen(&format!("date: {day}"), "date: DAY", 1).replace(main, "MAIN").as_bytes()) == "21eb4ea43a403c86a3664d7b7ffb8f478439a5af5a8b2f60e14059c898bd8155"
}

pub(super) fn stage(cx: &mut Cx<'_>, v1: &V1, settings: &mut SettingsImportReport, report: &mut Report) -> Result<(), Refusal> {
    let mut rows = History::default();
    let st = &v1.workspace.as_ref().expect("workspace gate").it.settings;
    let l = &st.job_limits;
    let money = |x: Option<f64>| x.unwrap_or_default().max(0.);
    let n = |x: Option<f64>, default| x.filter(|x| *x > 0.).map_or(default, |x| x.max(1.) as u32);
    rows.rules.limits = jobs::Limits {
        run_usd: money(l.max_cost),
        day_usd: money(l.day),
        week_usd: money(l.week),
        month_usd: money(l.month),
        run_seconds: n(l.timeout, 0),
        run_turns: n(l.max_turns, 0),
        at_once: n(l.concurrency, 0),
        same_call: n(l.loop_calls, 5).max(2),
        silent_seconds: n(l.stall, 600),
        failures: n(l.fail_pause, 3),
    };
    let limited = [l.max_cost, l.day, l.week, l.month].into_iter().any(|x| money(x) > 0.);
    let mut lost = vec![];
    v1.jobs.unread("jobs", &mut lost);
    v1.job_notes.unread("jobs folder", &mut lost);
    v1.library.done_once.unread("metrics", &mut lost);
    let mut gap = None;
    for item in lost {
        let file = item.what.split_once(": ").map_or(&*item.what, |(file, _)| file).to_owned();
        if (file == "jobs" || file.starts_with("jobs/")) && !file.ends_with("/state.json") {
            gap.get_or_insert(file.clone());
        }
        push_unique(&mut report.names, file);
    }
    for (id, markers) in [(CURATOR, &["curator-job-seeded", "curator-job-retired"][..]), (NAP, &["nap-drainer-job-seeded"][..])] {
        if v1.library.done_once.as_ref().map_or(true, |m| !m.lost.is_empty() || m.it.iter().any(|s| markers.contains(&s.as_str()))) {
            rows.rules.offered.insert(JobId::named(id).expect("fixed id"));
        }
    }
    let mut folders = BTreeMap::new();
    for entry in v1.jobs.iter().flat_map(|f| &f.it) {
        let Ok(folder) = &entry.holds else { continue };
        folders.insert(entry.name.as_str(), &folder.it);
        for run in folder.it.runs.iter().flat_map(|f| &f.it) {
            let outcome = run.holds.as_ref().ok().and_then(|r| r.it.outcome.as_ref().ok());
            let ended = outcome.and_then(|m| wall(m.it.ended?));
            let usd = outcome
                .filter(|m| m.lost.is_empty() && m.it.job == entry.name && m.it.started > 0 && wall(m.it.started) <= ended)
                .and_then(|m| m.it.cost)
                .filter(|c| c.is_finite() && *c >= 0. && ended.is_some());
            if usd.is_none() {
                let path = format!("jobs/{}/runs/{}/meta.json", entry.name, run.name);
                gap.get_or_insert(path.clone());
                push_unique(&mut report.names, path);
                report.unknown += 1;
            }
            rows.spending.insert(run_id(&entry.name, &run.name), jobs::Spent { at: ended.unwrap_or_else(|| cx.now().wall), usd });
        }
    }
    if limited && let Some(file) = gap {
        settings.held.entry("jobs".into()).or_insert(file);
    }
    if matches!(v1.jobs, Err(Not::Readable(_) | Not::Unchanged)) || v1.jobs.as_ref().is_ok_and(|j| !j.lost.is_empty()) || matches!(v1.job_notes, Err(Not::Readable(_) | Not::Unchanged)) {
        settings.held.insert("jobs".into(), "jobs".into());
    }
    rows.rules.paused = st.jobs_paused.unwrap_or(false) || settings.held.contains_key("jobs");
    let mut seen = BTreeSet::new();
    if let Ok(notes) = &v1.job_notes {
        for file in &notes.it.files {
            let name = notes.it.path.join(&file.name).to_string_lossy().into_owned();
            let Ok(source) = &file.holds else {
                // An unreadable definition may be the first of two with the same id.
                rows.rules.paused = true;
                settings.held.entry("jobs".into()).or_insert(name);
                continue;
            };
            let text = &source.it.text;
            let note = Note::read(text, file.name.trim_end_matches(".md"));
            let Some(id) = note.id.as_ref().filter(|id| old::valid_id(id.local.as_str()) && seen.insert((*id).clone())) else {
                push_unique(&mut report.names, name);
                continue;
            };
            let key = id.local.as_str();
            let folder = folders.get(key).copied();
            let state = folder.and_then(|f| f.state.as_ref().ok());
            if generated(key, text, &st.home_dir, state.map(|s| &s.it)) {
                rows.rules.retired.insert(id.clone(), jobs::hash_of(text));
                report.retired += 1;
                continue;
            }
            let mut bad = if note.is_broken() || matches!(key, CURATOR | NAP) { Some(name) } else { None };
            let path = format!("jobs/{key}/state.json");
            if state.is_none_or(|s| !s.lost.is_empty()) {
                bad.get_or_insert(path.clone());
            }
            let empty = old::State::default();
            let s = state.map_or(&empty, |s| &s.it);
            let mut job = convert_state(&note, s, cx.now().wall);
            if let Some(folder) = folder
                && !reconcile(&mut rows, &mut job, id, &note, text, s, folder)
            {
                bad.get_or_insert(path);
            }
            if let Some(file) = bad {
                push_unique(&mut report.names, file.clone());
                report.held.insert(key.into(), file);
                job.paused = Some(jobs::Pause { why: line("Review the note and run history before resuming."), by_itself: true });
                job.next = None;
            }
            rows.jobs.insert(id.clone(), job);
            report.jobs += 1;
        }
    }
    report.paused = rows.rules.paused;
    report.runs = rows.runs.len();
    report.charges = rows.spending.len();
    jobs::brings_history(cx, rows)
}

fn opened(items: &[old::Opened]) -> Vec<jobs::OpenedRecord> {
    items.iter().map(|o| jobs::OpenedRecord { folder: super::workspace::valid_place(&o.cwd).ok(), project: None, session: None, conversation: ConversationId::named(&o.pi_session_id).ok() }).collect()
}
fn convert_state(note: &Note, s: &old::State, now: Wall) -> Job {
    let mut job = Job {
        ended: wall(s.last_end),
        failures: s.failures.max(0).try_into().unwrap_or(u32::MAX),
        paused: s.paused.then(|| jobs::Pause { why: line(&s.paused_why), by_itself: false }),
        last_opened: opened(&s.opened),
        ..Job::default()
    };
    let skipped = [Skip::Paused, Skip::Closed, Skip::Asleep, Skip::OutsideHours, Skip::LimitReached, Skip::CostUnknown, Skip::StillGoing].into_iter().find(|v| v.words() == s.skip_reason);
    for (idx, text) in s.recent.iter().enumerate().rev() {
        job.did(line(text), skipped.filter(|_| idx == 0));
    }
    if let Some(first) = job.recent.first_mut().filter(|r| r.skipped.is_some()) {
        first.times = s.skip_count.max(1).try_into().unwrap_or(u32::MAX);
    }
    if let Ok(hash) = s.script_hash.parse()
        && let Some((idx, step)) = note.steps.iter().enumerate().find(|(_, step)| step.kind == StepKind::Script)
    {
        job.script_baselines.insert(jobs::step_key(idx, step), jobs::ScriptBaseline { hash, multiset_hash: None, text: String::new(), run: None });
    }
    if let Some(Schedule::At(minute)) = &note.schedule
        && s.last_at > 0
    {
        job.used = Some(minute.to_string());
    }
    if job.used.is_none()
        && let Some(at) = wall(s.next_due)
    {
        job.next = Some(jobs::Next { at, of: note.when(None), from: now });
    }
    job
}
fn reconcile(rows: &mut History, job: &mut Job, id: &JobId, note: &Note, text: &str, s: &old::State, folder: &old::Job) -> bool {
    let mut fits = matches!(&folder.runs, Err(Not::Missing)) || folder.runs.as_ref().is_ok_and(|r| r.lost.is_empty());
    fits &= s.failures >= 0 && s.last_at >= 0 && s.next_due >= 0 && s.last_end >= 0 && (s.script_hash.is_empty() || !job.script_baselines.is_empty());
    let mut latest = None;
    let mut reserved = BTreeMap::new();
    for entry in folder.runs.iter().flat_map(|r| &r.it) {
        let key = run_id(id.local.as_str(), &entry.name);
        let Ok(run) = &entry.holds else {
            fits = false;
            continue;
        };
        let Ok(meta) = &run.it.outcome else {
            fits = false;
            continue;
        };
        let m = &meta.it;
        let Some((since, at)) = wall(m.started).zip(m.ended.and_then(wall)).filter(|(a, b)| a <= b) else {
            fits = false;
            continue;
        };
        fits &= run.lost.is_empty()
            && meta.lost.is_empty()
            && rows.spending[&key].usd.is_some()
            && m.job == id.local.as_str()
            && (s.next_due == 0 || m.scheduled_at < s.next_due && m.started < s.next_due && m.ended.is_some_and(|e| e < s.next_due));
        let status = status(&m.status);
        fits &= status != RunStatus::Unknown;
        let mut row = jobs::Run::finished(id, text, note, jobs::End { at, since, status, why: None });
        row.due = wall(m.scheduled_at);
        row.read = m.read.unwrap_or(true);
        row.tokens = m.tokens.try_into().unwrap_or_default();
        row.turns = m.turns.try_into().unwrap_or_default();
        row.exit = i32::try_from(m.exit).ok().map(Exit::Code);
        row.headline = Some(line(&m.headline));
        row.opened = opened(&m.opened);
        let last = entry.name == s.last_run;
        if last {
            job.last = Some(key.clone());
            row.handled = s.needs_you_handled;
            fits &= (s.last_status.is_empty() || s.last_status == m.status) && (s.last_headline.is_empty() || s.last_headline == m.headline);
        }
        if let Some(Schedule::At(minute)) = &note.schedule
            && m.scheduled_at > 0
        {
            job.used = Some(minute.to_string());
            job.next = None;
        }
        let needs = if last && !s.needs_you.is_empty() { &s.needs_you } else { &m.needs_you };
        fits &= needs.len() <= jobs::NEEDS_YOU_MAX && m.handoff.len() <= jobs::HANDOFF_ITEMS_MAX;
        row.needs_you = needs.iter().take(jobs::NEEDS_YOU_MAX).map(|v| line(v)).collect();
        row.steps = m
            .steps
            .iter()
            .filter_map(|step| {
                Some(jobs::StepRecord {
                    kind: match step.kind.as_str() {
                        "prompt" => StepKind::Prompt,
                        "follow-up" | "follow_up" => StepKind::FollowUp,
                        "script" => StepKind::Script,
                        "handoff" => StepKind::Handoff,
                        _ => return None,
                    },
                    name: line(&step.name).as_str().into(),
                    seconds: step.seconds.try_into().ok()?,
                    status: Some(self::status(&step.status)),
                    output_file: None,
                    output_text: None,
                    conversation: None,
                })
            })
            .collect();
        row.blocked = m
            .blocked
            .iter()
            .filter_map(|b| {
                Some(BlockedAction {
                    tool: line(&b.tool),
                    command: Text::new(jobs::Secrets::default().hide(&b.command)).ok()?,
                    sha256: b.sha256.parse().ok()?,
                    folder: Place::new(&b.cwd).ok().map(|p| p.told()),
                })
            })
            .collect();
        fits &= m.steps.len() == row.steps.len() && m.blocked.len() == row.blocked.len();
        for item in m.handoff.iter().take(jobs::HANDOFF_ITEMS_MAX) {
            let Some(receipt) = handoff(item) else {
                fits = false;
                continue;
            };
            if matches!(receipt.status, HandoffStatus::Opened | HandoffStatus::StillOpen) {
                if let Some(conv) = &receipt.conversation {
                    reserved.insert((receipt.folded_key.clone(), conv.clone()), (key.clone(), at));
                } else {
                    fits = false;
                }
            }
            row.handoff.push(receipt);
        }
        fits &= match &run.it.handed {
            Ok(files) => files.lost.is_empty() && files.it.iter().all(|file| file.strip_suffix(".md").is_some_and(|name| row.handoff.iter().any(|h| h.folded_key.eq_ignore_ascii_case(name)))),
            Err(Not::Missing) => true,
            _ => false,
        } && (!run.it.files.iter().any(|f| f == "handoff.json") || !row.handoff.is_empty());
        if latest.as_ref().is_none_or(|(time, _)| *time < at) {
            latest = Some((at, key.clone()));
        }
        rows.runs.insert(key, row);
    }
    for (name, conversation) in &s.handoff_open {
        let Ok(conv) = ConversationId::named(conversation) else {
            fits = false;
            continue;
        };
        let folded = name.trim().to_ascii_lowercase();
        let Some((run, at)) = reserved.remove(&(folded.clone(), conv.clone())) else {
            fits = false;
            continue;
        };
        let key = line(name);
        if key.as_str() != name || job.handoff_open.insert(folded, jobs::HandoffReservation { key, session: None, conversation: Some(conv), run, at }).is_some() {
            fits = false;
        }
    }
    if !job.handoff_open.is_empty() {
        // Never replay a delivery while a corresponding session may still be alive.
        fits = false;
    }
    if let Some(next) = &mut job.next {
        next.of = note.when(job.last.as_ref());
    }
    fits && reserved.is_empty() && (s.last_run.is_empty() == job.last.is_none()) && latest.as_ref().map(|(_, id)| id) == job.last.as_ref()
}
fn handoff(item: &old::Handed) -> Option<jobs::HandoffItemState> {
    let key = line(&item.key);
    if key.as_str() != item.key || item.key.trim().is_empty() {
        return None;
    }
    let status = match item.status.as_str() {
        "opened" => HandoffStatus::Opened,
        "still_open" => HandoffStatus::StillOpen,
        "over_limit" => HandoffStatus::OverLimit,
        "failed" => HandoffStatus::Failed,
        _ => return None,
    };
    Some(jobs::HandoffItemState {
        key,
        folded_key: item.key.trim().to_ascii_lowercase(),
        status,
        folder: line(&item.folder),
        real_folder: None,
        clone_url: None,
        title: None,
        reason: (!item.reason.is_empty()).then(|| line(&item.reason)),
        detail: (!item.detail.is_empty()).then(|| jobs::Secrets::default().hide(&item.detail)),
        session: None,
        tab: None,
        agent: None,
        conversation: ConversationId::named(&item.pi_session_id).ok(),
        prompt_text: None,
        item_file: None,
        mail: None,
        provisional: false,
        delivered: matches!(status, HandoffStatus::Opened | HandoffStatus::StillOpen),
        retryable: false,
        clone_tmp: None,
        pending: false,
    })
}
fn status(s: &str) -> RunStatus {
    match s {
        "ok" => RunStatus::Ok,
        "needs_you" => RunStatus::NeedsYou,
        "failed" => RunStatus::Failed,
        "stopped" => RunStatus::Stopped,
        "over_limit" => RunStatus::OverLimit,
        "timeout" => RunStatus::Timeout,
        "looping" => RunStatus::Looping,
        "stalled" => RunStatus::Stalled,
        "folder_missing" => RunStatus::FolderMissing,
        "quiet" => RunStatus::Quiet,
        "unchanged" => RunStatus::Unchanged,
        "check_failed" => RunStatus::CheckFailed,
        _ => RunStatus::Unknown,
    }
}
