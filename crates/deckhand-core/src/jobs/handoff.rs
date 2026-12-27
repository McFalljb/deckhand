//! Handoff step: parsing & validation, secret rejection/redaction, exclusive clone publication,
//! reservation before opening, single delivery to idle connected tabs, and untouched provisional cleanup.

use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    activity::ActivityState,
    agent::{MailNews, NewsItem, Sender},
    command::automation::{HandoffStatus, RunStatus, StepKind},
    command::files::{DiskHas, OnDisk},
    error::{ErrorCode, Refusal},
    id::{JobId, RunId},
    text::{HarnessId, Line, Text},
};
use serde_json::Value;

use super::{
    Jobs, Secrets, admit,
    note::{Note, Step},
    owner, script, secrets_of,
    state::{self, HANDOFF_ITEMS_MAX, HANDOFF_SESSIONS_DEFAULT, HANDOFF_SESSIONS_MAX, HandoffItemState, HandoffReservation, LiveStep, OpenedRecord, Owed, Phase, Run, seen},
};
use crate::{
    activity::{self, Voice},
    engine::{
        Cx, Outcome, Step as EngineStep, Unasked,
        io::{
            Effect, Outside, Pool, Run as ProgramRun, Save, Work,
            files::{self, Files, Kind, Last, New, NewFile, Over, Reach, Saved},
        },
        on,
    },
    launch::{self, Env, For, Program, ToRun},
    model::{Model, place::Place},
    sessions::{self, Sessions},
    workspace,
};

/// Maximum size of handoff JSON input (8 MiB).
pub const HANDOFF_INPUT_BYTES_MAX: usize = 8 * 1024 * 1024;
/// Maximum serialized JSON size per handoff item (1 MiB).
pub const HANDOFF_ITEM_BYTES_MAX: usize = 1024 * 1024;
/// Separate budget for failed clone attempts so they don't burn the opened-session cap.
pub const CLONE_FAILURES_MAX: u32 = 10;
/// Timeout waiting for a provisional handoff session to become ready and accept its prompt (120 s).
pub const DELIVERY_TIMEOUT: Duration = Duration::from_secs(120);
/// Timeout for a git clone before cancelling and cleaning its private sibling temp dir (10 min).
pub const CLONE_TIMEOUT: Duration = Duration::from_secs(600);

/// Folds a handoff item key for `(job, folded_key, conversation)` deduplication.
pub fn fold_key(key: &str) -> String {
    key.trim().to_ascii_lowercase()
}

/// Returns `true` if `raw` contains a secret (either a `script_env` value or a pattern caught by `secrets::hidden`).
pub fn contains_secret(secrets: &Secrets, raw: &str) -> bool {
    secrets.hide(raw) != raw
}

/// Effective maximum number of sessions this handoff step may open (5 default, 20 hard max).
pub fn max_sessions(note: &Note) -> usize {
    note.sessions.map(|s| s as usize).unwrap_or(HANDOFF_SESSIONS_DEFAULT).clamp(1, HANDOFF_SESSIONS_MAX)
}

/// Parsed raw handoff item before folder/clone resolution.
#[derive(Debug, Clone)]
pub struct ParsedItem {
    pub key: String,
    pub folder: String,
    pub title: Option<String>,
    pub clone_url: Option<String>,
    pub redacted_json: String,
}

/// Result of parsing a handoff JSON array.
#[derive(Debug)]
pub enum ParseOutcome {
    /// Empty list `[]`: quiet if after a Script, ok preserving answer if after a Prompt/FollowUp.
    Empty,
    Items(Vec<ParsedItem>),
    Invalid(String),
}

/// Parses and validates handoff JSON input (8 MiB max, 100 items max, 1 MiB/item max).
/// Never falls back to prose answer text.
pub fn parse_input(raw: &str, secrets: &Secrets) -> ParseOutcome {
    if raw.len() > HANDOFF_INPUT_BYTES_MAX {
        return ParseOutcome::Invalid("Handoff JSON exceeds the 8 MiB limit.".into());
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return ParseOutcome::Invalid("Handoff input is empty (expected a JSON array).".into());
    }
    let val: Value = match serde_json::from_str(trimmed) {
        Ok(v) => v,
        Err(err) => return ParseOutcome::Invalid(format!("Handoff input is not valid JSON: {}", secrets.line(&err.to_string()))),
    };
    let Some(arr) = val.as_array() else {
        return ParseOutcome::Invalid("Handoff input must be a JSON array.".into());
    };
    if arr.is_empty() {
        return ParseOutcome::Empty;
    }
    if arr.len() > HANDOFF_ITEMS_MAX {
        return ParseOutcome::Invalid(format!("Handoff input has {} items (maximum is {HANDOFF_ITEMS_MAX}).", arr.len()));
    }
    let mut items = Vec::with_capacity(arr.len());
    for (idx, item) in arr.iter().enumerate() {
        let Some(obj) = item.as_object() else {
            return ParseOutcome::Invalid(format!("Handoff item {} must be a JSON object.", idx + 1));
        };
        let serialized = serde_json::to_string_pretty(item).unwrap_or_default();
        if serialized.len() > HANDOFF_ITEM_BYTES_MAX {
            return ParseOutcome::Invalid(format!("Handoff item {} exceeds the 1 MiB limit.", idx + 1));
        }
        let key = obj.get("key").and_then(Value::as_str).unwrap_or("").trim().to_owned();
        if key.is_empty() {
            return ParseOutcome::Invalid(format!("Handoff item {} is missing a non-empty `key`.", idx + 1));
        }
        let folder = obj.get("folder").and_then(Value::as_str).unwrap_or("").trim().to_owned();
        let title = obj.get("title").and_then(Value::as_str).map(|s| secrets.hide(s.trim())).filter(|s| !s.is_empty());
        let clone_url = obj.get("clone_url").and_then(Value::as_str).map(|s| s.trim().to_owned()).filter(|s| !s.is_empty());
        let redacted_json = secrets.hide(&serialized);
        items.push(ParsedItem { key, folder, title, clone_url, redacted_json });
    }
    ParseOutcome::Items(items)
}

/// Begins executing a `StepKind::Handoff` step for `run_id`.
pub fn begin(cx: &mut Cx<'_>, run_id: &RunId, note: &Note, step: &Step, prev_kind: StepKind, raw_input: Option<&str>) {
    let secrets = secrets_of(cx.model, note);
    let raw = match raw_input {
        Some(text) => text,
        None => {
            admit::ends(cx, run_id, RunStatus::Failed, "Handoff step had no JSON input from the previous step");
            return;
        }
    };
    let parsed = match parse_input(raw, &secrets) {
        ParseOutcome::Empty => {
            if prev_kind == StepKind::Script {
                admit::ends(cx, run_id, RunStatus::Quiet, "");
            } else {
                // Empty agent handoff list preserves the agent's answer.
                admit::ends(cx, run_id, RunStatus::Ok, "");
            }
            return;
        }
        ParseOutcome::Invalid(why) => {
            admit::ends(cx, run_id, RunStatus::Failed, &why);
            return;
        }
        ParseOutcome::Items(items) => items,
    };

    let home = cx.model.engine.setup().home.clone();
    let default_folder = owner::place(&home, &note.folder);
    let limit = max_sessions(note);
    let job_id = cx.model[Jobs].runs.get(run_id).expect("run exists").job.clone();
    let job = cx.model[Jobs].jobs.get(&job_id).cloned().unwrap_or_default();
    let run_dir = state::run_dir(cx.model, &job_id, run_id);
    let now_wall = cx.now().wall;

    let mut items_state = Vec::with_capacity(parsed.len());
    let mut batch_seen = BTreeSet::new();
    let mut opened_budget = 0usize;
    let mut reservations_to_add: Vec<(String, HandoffReservation)> = Vec::new();
    let mut item_files_to_write: Vec<(Place, String)> = Vec::new();

    for (idx, item) in parsed.into_iter().enumerate() {
        let folded = fold_key(&item.key);
        let safe_key = secrets.line(&item.key);
        let safe_folder = secrets.line(if item.folder.is_empty() { &note.folder } else { &item.folder });

        // Reject secrets in key, folder, or clone_url!
        if contains_secret(&secrets, &item.key) || (!item.folder.is_empty() && contains_secret(&secrets, &item.folder)) || item.clone_url.as_deref().is_some_and(|u| contains_secret(&secrets, u)) {
            items_state.push(failed_item(safe_key, safe_folder, "contains a secret in key, folder, or clone_url", false));
            continue;
        }

        let resolved_folder = if item.folder.is_empty() { default_folder.clone() } else { owner::place(&home, &item.folder) };
        let Some(real_folder) = resolved_folder else {
            items_state.push(failed_item(safe_key, safe_folder, "folder must be an absolute path or start with ~/", false));
            continue;
        };

        // Check existing reservation `(job, folded_key, conversation)` and in-batch duplicates.
        let already_open =
            batch_seen.contains(&folded) || job.handoff_open.get(&folded).is_some_and(|res| sessions::has_open_session_or_conversation(cx.model, res.session, res.conversation.as_ref()));
        if already_open {
            let prev = job.handoff_open.get(&folded);
            items_state.push(HandoffItemState {
                key: safe_key,
                folded_key: folded,
                status: HandoffStatus::StillOpen,
                folder: safe_folder,
                real_folder: Some(real_folder),
                clone_url: None,
                title: item.title.map(|t| Line::cleaned(&t)),
                reason: Some(Line::cleaned("session is still open")),
                detail: None,
                session: prev.and_then(|r| r.session),
                tab: None,
                agent: None,
                conversation: prev.and_then(|r| r.conversation.clone()),
                prompt_text: None,
                item_file: None,
                mail: None,
                provisional: false,
                delivered: false,
                retryable: false,
                clone_tmp: None,
                pending: false,
            });
            continue;
        }

        if opened_budget >= limit {
            items_state.push(HandoffItemState {
                key: safe_key,
                folded_key: folded,
                status: HandoffStatus::OverLimit,
                folder: safe_folder,
                real_folder: Some(real_folder),
                clone_url: None,
                title: item.title.map(|t| Line::cleaned(&t)),
                reason: Some(Line::cleaned(&format!("max_sessions ({limit}) reached"))),
                detail: None,
                session: None,
                tab: None,
                agent: None,
                conversation: None,
                prompt_text: None,
                item_file: None,
                mail: None,
                provisional: false,
                delivered: false,
                retryable: true,
                clone_tmp: None,
                pending: false,
            });
            continue;
        }

        batch_seen.insert(folded.clone());
        opened_budget += 1;

        let item_file = run_dir.inside(&format!("handoff-{}.json", idx + 1)).expect("valid item file");
        item_files_to_write.push((item_file.clone(), item.redacted_json));

        let title_str = item.title.clone().unwrap_or_else(|| format!("{} ({})", safe_key, note.id.as_ref().map_or_else(|| "job".to_owned(), ToString::to_string)));
        let title_clean = secrets.line(&title_str);

        let mut vars = BTreeMap::new();
        vars.insert("key".into(), safe_key.to_string());
        vars.insert("folder".into(), real_folder.path().to_string_lossy().into_owned());
        vars.insert("title".into(), title_clean.to_string());
        vars.insert("item_file".into(), item_file.path().to_string_lossy().into_owned());
        let prompt_text = secrets.hide(&script::substitute_once(&step.text, &vars));

        // Reserve `(job, folded_key, conversation)` BEFORE opening or cloning!
        reservations_to_add.push((folded.clone(), HandoffReservation { key: safe_key.clone(), session: None, conversation: None, run: run_id.clone(), at: now_wall }));

        items_state.push(HandoffItemState {
            key: safe_key,
            folded_key: folded,
            status: HandoffStatus::Opened,
            folder: safe_folder,
            real_folder: Some(real_folder),
            clone_url: item.clone_url,
            title: Some(title_clean),
            reason: None,
            detail: None,
            session: None,
            tab: None,
            agent: None,
            conversation: None,
            prompt_text: Some(prompt_text),
            item_file: Some(item_file),
            mail: None,
            provisional: false,
            delivered: false,
            retryable: false,
            clone_tmp: None,
            pending: true,
        });
    }

    cx.lasts();
    if !reservations_to_add.is_empty() {
        let mut job = cx.model[Jobs].jobs.get(&job_id).cloned().unwrap_or_default();
        for (k, res) in reservations_to_add {
            job.handoff_open.insert(k, res);
        }
        cx.model[Jobs].jobs.insert(job_id.clone(), job);
    }
    if let Some(run) = cx.model[Jobs].runs.change(run_id) {
        run.handoff = items_state;
        run.owes.remove(&Owed::Start);
        run.owes.remove(&Owed::NextStep);
        run.owes.insert(Owed::Handoff);
        run.progress = Some(Line::cleaned("Handoff: preparing sessions"));
    }
    let now_mono = cx.now().mono;
    let prev_live = cx.model[Jobs].live_steps.get(run_id).cloned();
    let (cost, unknown, step_idx) = prev_live.as_ref().map_or((0., false, 0), |l| (l.cost_usd, l.cost_unknown, l.step_index));
    cx.model[Jobs].live_steps.insert(run_id.clone(), LiveStep::for_step(step_idx, None, now_mono, None, cost, unknown));

    if !item_files_to_write.is_empty() {
        _ = cx.begin(on::work(WriteItemFiles { files: item_files_to_write }), WroteItemFiles(run_id.clone()));
    } else {
        advance(cx, run_id);
    }
}

fn failed_item(key: Line, folder: Line, reason: &str, retryable: bool) -> HandoffItemState {
    let folded_key = fold_key(key.as_str());
    HandoffItemState {
        key,
        folded_key,
        status: HandoffStatus::Failed,
        folder,
        real_folder: None,
        clone_url: None,
        title: None,
        reason: Some(Line::cleaned(reason)),
        detail: None,
        session: None,
        tab: None,
        agent: None,
        conversation: None,
        prompt_text: None,
        item_file: None,
        mail: None,
        provisional: false,
        delivered: false,
        retryable,
        clone_tmp: None,
        pending: false,
    }
}

/// Writes redacted `{item_file}` JSON files to disk in a `Pool::Files` worker.
#[derive(Debug, Clone, PartialEq)]
struct WriteItemFiles {
    files: Vec<(Place, String)>,
}
impl Work for WriteItemFiles {
    type Made = ();
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Writes;
    const AT_MOST: Duration = Duration::from_secs(30);
    fn work(self, outside: &mut dyn Outside) -> Result<(), Refusal> {
        let f = outside.files();
        for (path, content) in self.files {
            write_job_file(f, path, content.into_bytes())?;
        }
        Ok(())
    }
}
#[derive(Debug, Clone, PartialEq)]
struct WroteItemFiles(RunId);
impl Unasked for WroteItemFiles {}
impl EngineStep for WroteItemFiles {
    type Came = ();
    type Reply = deckhand_protocol::command::desk::Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<(), Refusal>) -> Outcome<Self::Reply> {
        if let Err(why) = came {
            if let Some(run) = cx.model[Jobs].runs.change(&self.0) {
                for item in &mut run.handoff {
                    if item.pending {
                        item.pending = false;
                        item.status = HandoffStatus::Failed;
                        item.reason = Some(Line::cleaned(&format!("failed to write item file: {}", why.message())));
                        item.retryable = true;
                    }
                }
            }
            finish_if_done(cx, &self.0);
        } else {
            advance(cx, &self.0);
        }
        Ok(deckhand_protocol::command::desk::Done {}.into())
    }
}

/// Writes or overwrites a Deckhand-owned job file (creating parent directories if needed).
pub fn write_job_file(f: &mut dyn Files, path: Place, bytes: Vec<u8>) -> Result<(), Refusal> {
    let text: std::sync::Arc<[u8]> = bytes.into();
    files::folders_above(f, &path).1.map_err(|why| Refusal::new(ErrorCode::NoAccess, format!("could not create folder: {:?}", why.why)))?;
    let existing = f.at(&path, Last::Followed)?.is.is_some();
    if !existing {
        let new = New::File(NewFile { text: text.clone(), mode: 0o600 });
        match f.make_kept(&path, &new) {
            Ok((_, Ok(()))) => return Ok(()),
            Ok((_, Err(why))) => return Err(Refusal::new(ErrorCode::NoAccess, format!("drive could not keep file: {why:?}"))),
            Err(why) if why.why == files::Hitch::Taken => {}
            Err(why) => return Err(Refusal::new(ErrorCode::NoAccess, format!("could not write file: {:?}", why.why))),
        }
    }
    let current = f.read(&path, HANDOFF_INPUT_BYTES_MAX, Over::Refuse)?;
    let hash = super::hash_of_bytes(&current.bytes);
    match f.save(&Save { to: path, text, instead_of: OnDisk::File(DiskHas { hash }), within: None }) {
        Saved::Saved(_) => Ok(()),
        Saved::NotKept(_, why) => Err(Refusal::new(ErrorCode::NoAccess, format!("drive could not keep file: {why}"))),
        Saved::Untouched(why) => Err(Refusal::new(ErrorCode::NoAccess, format!("could not save file: {why:?}"))),
        Saved::KeptBeside(..) => Err(Refusal::new(ErrorCode::Conflict, "concurrent file write conflict")),
    }
}

/// Exclusive git clone into a private sibling directory, published atomically via `move_to`.
/// Cleans up ONLY its own private sibling temp directory on error or cancellation.
#[derive(Debug, Clone, PartialEq)]
struct CloneRepo {
    run: RunId,
    item_idx: usize,
    dest: Place,
    private_sibling: Place,
    clone_url: String,
    git_run: Option<ProgramRun>,
}
impl Work for CloneRepo {
    type Made = Place;
    const POOL: Pool = Pool::Git;
    const EFFECT: Effect = Effect::Acts;
    const AT_MOST: Duration = CLONE_TIMEOUT;
    fn work(self, outside: &mut dyn Outside) -> Result<Place, Refusal> {
        // Check if destination already exists BEFORE cloning.
        if let Some(existing) = outside.files().at(&self.dest, Last::Itself)?.is {
            if existing.kind == Kind::Folder {
                return Ok(self.dest);
            }
            return Err(Refusal::new(ErrorCode::WrongKind, "Handoff target path already exists and is not a folder."));
        }
        if outside.cancelled() {
            return Err(Refusal::new(ErrorCode::Cancelled, "Clone was cancelled."));
        }
        files::folders_above(outside.files(), &self.private_sibling).1.map_err(|why| Refusal::new(ErrorCode::NoAccess, format!("could not create parent folder: {:?}", why.why)))?;
        let Some(git_run) = self.git_run else {
            return Err(Refusal::new(ErrorCode::NotNow, "Git environment is not ready for cloning."));
        };
        let ran = outside.run(&git_run);
        let clone_ok = match ran {
            Ok(ans) if ans.end == deckhand_files::program::End::Code(0) => Ok(()),
            Ok(ans) => {
                let err_txt = String::from_utf8_lossy(&ans.said);
                Err(Refusal::new(ErrorCode::NotNow, format!("git clone failed: {}", err_txt.trim())))
            }
            Err(why) => Err(Refusal::new(ErrorCode::NotNow, format!("git clone error: {}", why.message()))),
        };
        if let Err(why) = clone_ok {
            cleanup_private_sibling(outside.files(), &self.private_sibling);
            return Err(why);
        }
        if outside.cancelled() {
            cleanup_private_sibling(outside.files(), &self.private_sibling);
            return Err(Refusal::new(ErrorCode::Cancelled, "Clone was cancelled before publication."));
        }
        // Exclusive publication: `move_to` fails if destination appeared in the meantime (even an empty dir!).
        let found = outside.files().at(&self.private_sibling, Last::Itself)?;
        let Some(thing) = found.is else {
            return Err(Refusal::new(ErrorCode::NotFound, "Clone directory disappeared before publication."));
        };
        let item = files::Item { at: self.private_sibling.clone(), is: thing };
        match outside.files().move_to(&item, &self.dest) {
            Ok(_) => Ok(self.dest),
            Err(other) if other.why == files::Hitch::Taken => {
                cleanup_private_sibling(outside.files(), &self.private_sibling);
                Err(Refusal::new(ErrorCode::AlreadyExists, "Destination appeared before clone publication."))
            }
            Err(other) => {
                cleanup_private_sibling(outside.files(), &self.private_sibling);
                Err(Refusal::new(ErrorCode::NoAccess, format!("Clone publication failed: {:?}", other.why)))
            }
        }
    }
}

/// Removes ONLY the private sibling temp directory created by this clone.
fn cleanup_private_sibling(f: &mut dyn Files, sibling: &Place) {
    let reach = Reach { entries: 16_384, depth: 64, enters: &|_| true };
    if let Ok(listed) = f.list(sibling, &reach) {
        let _ = f.remove(&listed);
    }
}

#[derive(Debug, Clone, PartialEq)]
struct ClonedRepo {
    run: RunId,
    item_idx: usize,
}
impl Unasked for ClonedRepo {}
impl EngineStep for ClonedRepo {
    type Came = Place;
    type Reply = deckhand_protocol::command::desk::Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Place, Refusal>) -> Outcome<Self::Reply> {
        let Some(run_snap) = cx.model[Jobs].runs.get(&self.run).cloned() else {
            return Ok(deckhand_protocol::command::desk::Done {}.into());
        };
        if !run_snap.runs() {
            return Ok(deckhand_protocol::command::desk::Done {}.into());
        }
        let secrets = seen(cx.model, &run_snap.job).map_or_else(Secrets::default, |(_, s)| secrets_of(cx.model, &s.note));

        // Recheck run gate BEFORE opening anything after a clone!
        if let Err((status, why)) = admit::may_go_on(cx.model, &self.run) {
            cleanup_provisional(cx, &self.run);
            admit::ends(cx, &self.run, status, why);
            return Ok(deckhand_protocol::command::desk::Done {}.into());
        }
        if let Some(live) = cx.model[Jobs].live_steps.change(&self.run) {
            live.clone_deadline = None;
        }
        match came {
            Ok(folder) => {
                if let Some(run) = cx.model[Jobs].runs.change(&self.run)
                    && let Some(item) = run.handoff.get_mut(self.item_idx)
                {
                    item.real_folder = Some(folder);
                    item.clone_url = None;
                    item.clone_tmp = None;
                }
                open_one_session(cx, &self.run, self.item_idx);
            }
            Err(why) => {
                let reason = secrets.line(why.message());
                let folded_to_release = cx.model[Jobs].runs.change(&self.run).and_then(|run| {
                    run.clone_failures = run.clone_failures.saturating_add(1);
                    let item = run.handoff.get_mut(self.item_idx)?;
                    item.pending = false;
                    item.clone_tmp = None;
                    item.status = HandoffStatus::Failed;
                    item.reason = Some(reason);
                    item.retryable = true;
                    Some(item.folded_key.clone())
                });
                if let Some(folded) = folded_to_release {
                    release_reservation(cx, &run_snap.job, &folded, &self.run);
                }
            }
        }
        advance(cx, &self.run);
        Ok(deckhand_protocol::command::desk::Done {}.into())
    }
}

/// Advances pending handoff items (cloning when needed, opening provisional sessions, delivering prompts, or finishing).
pub fn advance(cx: &mut Cx<'_>, run_id: &RunId) {
    let Some(run) = cx.model[Jobs].runs.get(run_id).cloned() else { return };
    if !run.runs() || !run.owes.contains(&Owed::Handoff) {
        return;
    }
    if run.stop.is_some() {
        cleanup_provisional(cx, run_id);
        let status = run.stop.unwrap_or(RunStatus::Stopped);
        admit::ends(cx, run_id, status, "");
        return;
    }

    // 1. Start next pending item that needs cloning or opening.
    for idx in 0..run.handoff.len() {
        let Some(item) = cx.model[Jobs].runs.get(run_id).and_then(|r| r.handoff.get(idx)).cloned() else { break };
        if !item.pending {
            continue;
        }
        if item.clone_tmp.is_some() {
            // Clone already in flight.
            return;
        }
        if let Some(clone_url) = item.clone_url.clone() {
            let clone_failures = cx.model[Jobs].runs.get(run_id).map_or(0, |r| r.clone_failures);
            if clone_failures >= CLONE_FAILURES_MAX {
                let folded = item.folded_key.clone();
                if let Some(r) = cx.model[Jobs].runs.change(run_id)
                    && let Some(it) = r.handoff.get_mut(idx)
                {
                    it.pending = false;
                    it.status = HandoffStatus::Failed;
                    it.reason = Some(Line::cleaned("clone failure budget exhausted"));
                    it.retryable = true;
                }
                release_reservation(cx, &run.job, &folded, run_id);
                continue;
            }
            let Some(dest) = item.real_folder.clone() else { continue };
            let Some(parent) = dest.folder() else {
                let folded = item.folded_key.clone();
                if let Some(r) = cx.model[Jobs].runs.change(run_id)
                    && let Some(it) = r.handoff.get_mut(idx)
                {
                    it.pending = false;
                    it.status = HandoffStatus::Failed;
                    it.reason = Some(Line::cleaned("invalid clone destination"));
                }
                release_reservation(cx, &run.job, &folded, run_id);
                continue;
            };
            let sibling_name = format!(".dh-clone-{}", cx.nonce());
            let private_sibling = parent.inside(&sibling_name).expect("valid sibling");
            let git_run = build_clone_run(cx, &parent, &clone_url, &private_sibling);
            if let Some(r) = cx.model[Jobs].runs.change(run_id)
                && let Some(it) = r.handoff.get_mut(idx)
            {
                it.clone_tmp = Some(private_sibling.clone());
            }
            let clone_deadline = cx.now().mono.after(CLONE_TIMEOUT);
            if let Some(live) = cx.model[Jobs].live_steps.change(run_id) {
                live.clone_deadline = Some(clone_deadline);
            }
            let work = CloneRepo { run: run_id.clone(), item_idx: idx, dest, private_sibling, clone_url, git_run };
            let _ = cx.begin(on::work(work), ClonedRepo { run: run_id.clone(), item_idx: idx });
            return;
        }
        // No clone needed: open session now!
        open_one_session(cx, run_id, idx);
    }

    // 2. Try to deliver prompts to any provisional sessions whose agent is idle + linked + not waiting.
    try_deliver_all(cx, run_id);

    // 3. Check if all items are settled.
    finish_if_done(cx, run_id);
}

fn build_clone_run(cx: &Cx<'_>, parent: &Place, clone_url: &str, sibling: &Place) -> Option<ProgramRun> {
    let mut sets = BTreeMap::new();
    sets.insert("GIT_TERMINAL_PROMPT".into(), Some("0".into()));
    sets.insert("GIT_ASKPASS".into(), Some("/usr/bin/false".into()));
    sets.insert("SSH_ASKPASS".into(), Some("/usr/bin/false".into()));
    sets.insert("SSH_ASKPASS_REQUIRE".into(), Some("force".into()));
    sets.insert("GIT_ALLOW_PROTOCOL".into(), Some("http:https:ssh:git".into()));
    sets.insert("GIT_CONFIG_COUNT".into(), Some("0".into()));
    sets.insert("GIT_CONFIG_PARAMETERS".into(), Some(String::new()));
    let to_run = ToRun {
        program: Program::Named("git".into()),
        args: vec!["clone".into(), "--".into(), clone_url.into(), sibling.path().to_string_lossy().into_owned()],
        folder: parent.clone(),
        env: Env { is_for: For::Nobody { path: None, passes: Vec::new() }, sets },
        within: CLONE_TIMEOUT,
    };
    launch::run(cx, to_run).ok()
}

/// Opens one non-focused provisional session for item `idx`, auto-adding its project without changing selection.
fn open_one_session(cx: &mut Cx<'_>, run_id: &RunId, idx: usize) {
    let Some(run) = cx.model[Jobs].runs.get(run_id).cloned() else { return };
    let Some(item) = run.handoff.get(idx).cloned() else { return };
    if !item.pending || item.session.is_some() {
        return;
    }
    let Some(real_folder) = item.real_folder.clone() else { return };
    let note = seen(cx.model, &run.job).map(|(_, s)| s.note.clone());
    let handoff_model = note.as_ref().filter(|n| !n.handoff_model.is_empty()).map(|n| Line::cleaned(&n.handoff_model));
    let secrets = note.as_ref().map_or_else(Secrets::default, |n| secrets_of(cx.model, n));

    // Auto-add missing project WITHOUT changing the user's selected project!
    let project = workspace::ensure_listed(cx, &real_folder).ok();
    let title = item.title.as_ref().map(|t| t.as_str()).unwrap_or(item.key.as_str());
    let pi_id = HarnessId::new("pi").expect("pi harness id");
    #[cfg(not(test))]
    let opened = sessions::open_handoff(cx, project, real_folder.clone(), pi_id, title, handoff_model, Some(item.key.clone()));
    #[cfg(test)]
    let opened = match sessions::open_handoff(cx, project, real_folder.clone(), pi_id, title, handoff_model.clone(), Some(item.key.clone())) {
        Err(why) if why.code() == ErrorCode::Unsupported => {
            sessions::open_handoff(cx, project, real_folder.clone(), HarnessId::new("scripted").expect("scripted harness id"), title, handoff_model, Some(item.key.clone()))
        }
        other => other,
    };

    match opened {
        Ok(opened) => {
            cx.lasts();
            let conv = sessions::session_conversation(cx.model, opened.agent);
            if let Some(job) = cx.model[Jobs].jobs.change(&run.job)
                && let Some(res) = job.handoff_open.get_mut(&item.folded_key)
            {
                res.session = Some(opened.session);
                res.conversation = conv.clone();
            }
            if let Some(r) = cx.model[Jobs].runs.change(run_id) {
                r.opened.push(OpenedRecord { folder: Some(real_folder), project, session: Some(opened.session), conversation: conv.clone() });
                if let Some(it) = r.handoff.get_mut(idx) {
                    it.pending = false;
                    it.session = Some(opened.session);
                    it.tab = Some(opened.tab);
                    it.agent = Some(opened.agent);
                    it.conversation = conv;
                    it.provisional = true;
                }
            }
            let deadline = cx.now().mono.after(DELIVERY_TIMEOUT);
            if let Some(live) = cx.model[Jobs].live_steps.change(run_id) {
                live.handoff_deadlines.insert(idx, deadline);
            }
        }
        Err(why) => {
            let reason = secrets.line(why.message());
            let folded = item.folded_key.clone();
            if let Some(r) = cx.model[Jobs].runs.change(run_id)
                && let Some(it) = r.handoff.get_mut(idx)
            {
                it.pending = false;
                it.status = HandoffStatus::Failed;
                it.reason = Some(reason);
                it.retryable = true;
            }
            release_reservation(cx, &run.job, &folded, run_id);
        }
    }
}

/// Delivers queued handoff prompts ONCE to tabs whose agent is still idle, connected, and not waiting.
pub fn try_deliver_all(cx: &mut Cx<'_>, run_id: &RunId) {
    try_deliver_all_with(cx, run_id, None);
}

fn try_deliver_all_with(cx: &mut Cx<'_>, run_id: &RunId, just_saw: Option<deckhand_protocol::id::AgentId>) {
    let Some(run) = cx.model[Jobs].runs.get(run_id).cloned() else { return };
    if !run.runs() || !run.owes.contains(&Owed::Handoff) {
        return;
    }
    for idx in 0..run.handoff.len() {
        let Some(item) = cx.model[Jobs].runs.get(run_id).and_then(|r| r.handoff.get(idx)).cloned() else { break };
        if !item.provisional || item.delivered || item.mail.is_some() {
            continue;
        }
        let (Some(session), Some(tab), Some(agent)) = (item.session, item.tab, item.agent) else { continue };
        // If session vanished before delivery, fail cleanly.
        if cx.model[Sessions].session(session).is_err() {
            mark_delivery_failed(cx, run_id, idx, "session closed before handoff prompt could be delivered");
            continue;
        }
        // Check if user took over or focused it — never overwrite/close, record conversation and mark settled!
        if sessions::is_handoff_touched(cx.model, session, tab, agent) {
            if let Some(r) = cx.model[Jobs].runs.change(run_id)
                && let Some(it) = r.handoff.get_mut(idx)
            {
                it.provisional = false;
            }
            if let Some(live) = cx.model[Jobs].live_steps.change(run_id) {
                live.handoff_deadlines.remove(&idx);
            }
            continue;
        }
        // Update conversation id if known now.
        if let Some(conv) = sessions::session_conversation(cx.model, agent) {
            if let Some(job) = cx.model[Jobs].jobs.change(&run.job)
                && let Some(res) = job.handoff_open.get_mut(&item.folded_key)
            {
                res.conversation = Some(conv.clone());
            }
            if let Some(r) = cx.model[Jobs].runs.change(run_id)
                && let Some(it) = r.handoff.get_mut(idx)
            {
                it.conversation = Some(conv);
            }
        }
        // Deliver ONLY to an idle, connected (`is_linked`), non-waiting tab!
        // Under `#[cfg(test)]`, the `"scripted"` test harness reports via `Reporter::Hooks` (which never sets `doing.link`),
        // so an explicit `activity::News::Saw` report from that agent serves as its readiness signal.
        let state = activity::does(cx.model, agent).map(|(s, _)| s);
        let linked = activity::is_linked(cx.model, agent) || (cfg!(test) && just_saw == Some(agent) && crate::harness::started(cx.model, agent).is_some_and(|s| s.harness.as_str() == "scripted"));
        if matches!(state, Some(ActivityState::Idle(_))) && linked {
            let prompt = item.prompt_text.clone().unwrap_or_default();
            let text = Text::new(&prompt).unwrap_or_else(|_| Text::new(script::cut_utf8(&prompt, 64 * 1024)).expect("text"));
            let mail = cx.new_id();
            let sender = Sender { agent: run.agent.unwrap_or(agent), harness: HarnessId::new("pi").expect("pi"), title: Line::cleaned(&format!("Job {}", run.job)), tab: None, conversation: None };
            activity::tell(cx, agent, NewsItem::Mail(MailNews { mail, from: sender, text, expects_reply: false, images: None }), Voice::Wakes);
            if let Some(r) = cx.model[Jobs].runs.change(run_id)
                && let Some(it) = r.handoff.get_mut(idx)
            {
                it.mail = Some(mail);
            }
        } else if matches!(state, Some(ActivityState::Exited(_))) {
            mark_delivery_failed(cx, run_id, idx, "agent exited before handoff prompt was delivered");
        }
    }
}

/// Handles `activity::News` for active handoff sessions (idle readiness, prompt acceptance, agent exit).
pub fn heard_activity(cx: &mut Cx<'_>, news: &activity::News) {
    let active: Vec<RunId> = cx.model[Jobs].runs.iter().filter(|(_, r)| r.runs() && r.owes.contains(&Owed::Handoff)).map(|(id, _)| id.clone()).collect();
    if active.is_empty() {
        return;
    }
    match news {
        activity::News::Shown(agent, _) => {
            // Prompt accepted! Record acceptance per item immediately (not at batch end).
            for run_id in &active {
                let mut delivered_indices = Vec::new();
                if let Some(r) = cx.model[Jobs].runs.change(run_id) {
                    for (idx, item) in r.handoff.iter_mut().enumerate() {
                        if item.agent == Some(*agent) && item.mail.is_some() && !item.delivered {
                            item.delivered = true;
                            item.provisional = false;
                            delivered_indices.push(idx);
                        }
                    }
                }
                if !delivered_indices.is_empty() {
                    if let Some(live) = cx.model[Jobs].live_steps.change(run_id) {
                        for idx in delivered_indices {
                            live.handoff_deadlines.remove(&idx);
                        }
                    }
                    cx.lasts();
                    finish_if_done(cx, run_id);
                }
            }
        }
        activity::News::Saw { agent, .. } => {
            // An integration's first `now` report links an already-idle agent without firing `Changed`!
            for run_id in &active {
                let has_agent = cx.model[Jobs].runs.get(run_id).is_some_and(|r| r.handoff.iter().any(|it| it.agent == Some(*agent)));
                if has_agent {
                    try_deliver_all_with(cx, run_id, Some(*agent));
                    finish_if_done(cx, run_id);
                }
            }
        }
        activity::News::Changed { agent, to, .. } => {
            for run_id in &active {
                let has_agent = cx.model[Jobs].runs.get(run_id).is_some_and(|r| r.handoff.iter().any(|it| it.agent == Some(*agent)));
                if !has_agent {
                    continue;
                }
                if matches!(to, ActivityState::Exited(_)) {
                    let indices: Vec<usize> =
                        cx.model[Jobs].runs.get(run_id).map(|r| r.handoff.iter().enumerate().filter(|(_, it)| it.agent == Some(*agent) && !it.delivered).map(|(i, _)| i).collect()).unwrap_or_default();
                    for idx in indices {
                        mark_delivery_failed(cx, run_id, idx, "agent exited before accepting handoff prompt");
                    }
                    finish_if_done(cx, run_id);
                } else if matches!(to, ActivityState::Idle(_)) {
                    try_deliver_all(cx, run_id);
                    finish_if_done(cx, run_id);
                }
            }
        }
        activity::News::Gone(agent) => {
            for run_id in &active {
                let indices: Vec<usize> =
                    cx.model[Jobs].runs.get(run_id).map(|r| r.handoff.iter().enumerate().filter(|(_, it)| it.agent == Some(*agent) && !it.delivered).map(|(i, _)| i).collect()).unwrap_or_default();
                for &idx in &indices {
                    mark_delivery_failed(cx, run_id, idx, "agent closed before accepting handoff prompt");
                }
                if !indices.is_empty() {
                    finish_if_done(cx, run_id);
                }
            }
        }
        _ => {}
    }
}

/// Checks 120 s delivery timeouts for provisional handoff sessions.
pub fn tick(cx: &mut Cx<'_>) {
    let now = cx.now().mono;
    let active: Vec<RunId> = cx.model[Jobs].runs.iter().filter(|(_, r)| r.runs() && r.owes.contains(&Owed::Handoff)).map(|(id, _)| id.clone()).collect();
    for run_id in active {
        try_deliver_all(cx, &run_id);
        let expired: Vec<usize> = cx.model[Jobs].live_steps.get(&run_id).map(|live| live.handoff_deadlines.iter().filter(|(_, at)| **at <= now).map(|(idx, _)| *idx).collect()).unwrap_or_default();
        for idx in expired {
            mark_delivery_failed(cx, &run_id, idx, "handoff prompt was not accepted within 120s");
        }
        finish_if_done(cx, &run_id);
    }
}

/// Earliest monotonic deadline among active handoff delivery/clone timers.
pub fn next_deadline(model: &Model) -> Option<Moment> {
    model[Jobs].live_steps.iter().flat_map(|(_, live)| live.handoff_deadlines.values().copied().chain(live.clone_deadline)).min()
}

/// Withdraws any undelivered prompt and closes ONLY untouched provisional sessions for a failed/timed-out item.
fn mark_delivery_failed(cx: &mut Cx<'_>, run_id: &RunId, idx: usize, reason: &str) {
    let Some(run) = cx.model[Jobs].runs.get(run_id).cloned() else { return };
    let Some(item) = run.handoff.get(idx).cloned() else { return };
    if item.delivered {
        return;
    }
    if let (Some(agent), Some(mail)) = (item.agent, item.mail) {
        activity::withdraw(cx, agent, |news| matches!(news, NewsItem::Mail(m) if m.mail == mail));
    }
    let touched = item.session.zip(item.tab).zip(item.agent).is_some_and(|((s, t), a)| sessions::is_handoff_touched(cx.model, s, t, a));
    let mut closed = false;
    if item.provisional
        && !touched
        && let Some(session) = item.session
    {
        closed = sessions::close_handoff(cx, session);
    }
    if closed || item.session.is_none() {
        release_reservation(cx, &run.job, &item.folded_key, run_id);
    }
    if let Some(r) = cx.model[Jobs].runs.change(run_id)
        && let Some(it) = r.handoff.get_mut(idx)
    {
        it.provisional = false;
        it.pending = false;
        it.mail = None;
        if !touched {
            it.status = HandoffStatus::Failed;
            it.reason = Some(Line::cleaned(reason));
            it.retryable = true;
            if closed {
                it.session = None;
            }
        }
    }
    if let Some(live) = cx.model[Jobs].live_steps.change(run_id) {
        live.handoff_deadlines.remove(&idx);
    }
}

/// Withdraws outstanding prompts and closes ONLY untouched provisional sessions on stop/exit.
/// NEVER closes delivered or user-taken-over/focused sessions!
pub fn cleanup_provisional(cx: &mut Cx<'_>, run_id: &RunId) {
    let Some(run) = cx.model[Jobs].runs.get(run_id).cloned() else { return };
    for idx in 0..run.handoff.len() {
        let Some(item) = cx.model[Jobs].runs.get(run_id).and_then(|r| r.handoff.get(idx)).cloned() else { break };
        if item.delivered {
            continue;
        }
        if let (Some(agent), Some(mail)) = (item.agent, item.mail) {
            activity::withdraw(cx, agent, |news| matches!(news, NewsItem::Mail(m) if m.mail == mail));
        }
        let touched = item.session.zip(item.tab).zip(item.agent).is_some_and(|((s, t), a)| sessions::is_handoff_touched(cx.model, s, t, a));
        if item.provisional
            && !touched
            && let Some(session) = item.session
        {
            sessions::close_handoff(cx, session);
            release_reservation(cx, &run.job, &item.folded_key, run_id);
            if let Some(r) = cx.model[Jobs].runs.change(run_id)
                && let Some(it) = r.handoff.get_mut(idx)
            {
                it.provisional = false;
                it.session = None;
                it.mail = None;
            }
        } else if item.pending {
            release_reservation(cx, &run.job, &item.folded_key, run_id);
            if let Some(r) = cx.model[Jobs].runs.change(run_id)
                && let Some(it) = r.handoff.get_mut(idx)
            {
                it.pending = false;
            }
        }
    }
    if let Some(live) = cx.model[Jobs].live_steps.change(run_id) {
        live.handoff_deadlines.clear();
        live.clone_deadline = None;
    }
}

fn release_reservation(cx: &mut Cx<'_>, job_id: &JobId, folded_key: &str, run_id: &RunId) {
    if let Some(job) = cx.model[Jobs].jobs.change(job_id)
        && job.handoff_open.get(folded_key).is_some_and(|r| r.run == *run_id)
    {
        job.handoff_open.remove(folded_key);
    }
}

/// Finishes the run once all handoff items have settled (neither `pending` nor `provisional`).
fn finish_if_done(cx: &mut Cx<'_>, run_id: &RunId) {
    let Some(run) = cx.model[Jobs].runs.get(run_id).cloned() else { return };
    if !run.runs() || !run.owes.contains(&Owed::Handoff) || run.handoff.is_empty() {
        return;
    }
    if run.handoff.iter().any(|it| it.pending || it.provisional) {
        return;
    }
    let opened = run.handoff.iter().filter(|it| it.status == HandoffStatus::Opened).count();
    let still_open = run.handoff.iter().filter(|it| it.status == HandoffStatus::StillOpen).count();
    let over_limit = run.handoff.iter().filter(|it| it.status == HandoffStatus::OverLimit).count();
    let failed = run.handoff.iter().filter(|it| it.status == HandoffStatus::Failed).count();
    let any_retryable = run.handoff.iter().any(|it| it.retryable);

    let (status, why) = if failed > 0 && opened == 0 && still_open == 0 && any_retryable {
        // Zero progress on transient failures counts toward failure streak / auto-pause!
        (RunStatus::Failed, format!("handoff failed for all {failed} item(s)"))
    } else if failed > 0 || over_limit > 0 {
        // Partial failure or capped items need attention!
        (RunStatus::NeedsYou, format!("handoff opened {opened}, failed {failed}, capped {over_limit}"))
    } else if opened == 0 && still_open > 0 {
        (RunStatus::Ok, format!("all {still_open} handoff item(s) still open"))
    } else {
        (RunStatus::Ok, format!("handed off {opened} session(s)"))
    };
    admit::ends(cx, run_id, status, &why);
}

/// Whether the first-script baseline may be advanced after this run finishes.
/// Never advance baseline on failed delivery, capped (`OverLimit`), or retryable handoffs!
pub fn may_advance_baseline(run: &Run) -> bool {
    let Phase::Ended(end) = &run.phase else { return false };
    if !matches!(end.status, RunStatus::Ok | RunStatus::NeedsYou) {
        return false;
    }
    !run.handoff.iter().any(|it| it.retryable || matches!(it.status, HandoffStatus::OverLimit | HandoffStatus::Failed) || (it.status == HandoffStatus::Opened && !it.delivered && it.provisional))
}
