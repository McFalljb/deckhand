//! Scheduled work: cron, steps, limits, the watchdog.
//!
//! A job is its note, and here is what one means and how it is changed. All of it works on texts: `Note` reads one, `set`, `save`,
//! `Form` and `Places` write another, and `judge` says what a change gives it, whoever writes it and by which way. No text of a
//! note, and of what its scripts say, leaves the core but through `Secrets`.
//!
//! When one runs is `clock`'s to say and whether it may is `admit`'s, right after a `look` at all notes. What is stored of that is in
//! `state`: one row for each run, which is there before anything of it is started.

mod admit;
mod agent;
mod clock;
mod command;
mod edit;
mod form;
mod handoff;
mod history;
pub use history::{History, brings_history, stored_history};
pub use script::step_key;
pub use state::{
    End, HANDOFF_ITEMS_MAX, HandoffItemState, HandoffReservation, Job, Limits, NEEDS_YOU_MAX, Next, OpenedRecord, Pause, Phase, Recent, Rules, Run, ScriptBaseline, Skip, Spent, StepRecord,
};
mod look;
mod note;
mod owner;
mod report;
mod run;
mod script;
mod state;
#[cfg(test)]
mod tests;
mod view;

use std::{collections::BTreeSet, fmt, ops::Range};

use deckhand_files::secrets;
use deckhand_protocol::{
    caller::Caller,
    command::automation::JobText,
    id::{JobId, RunId},
    text::{Line, Sha256, Text, unseen},
};
use sha2::Digest as _;

pub use self::{
    admit::{charge, ends, may_go_on},
    command::InNotes,
    edit::{Grew, Judged, judge, save, set, with_runs},
    form::{Form, Listed, create, file_name},
    look::notes_are_in,
    note::{Cron, Note, Schedule, Step, Told},
    owner::{Places, Project, Unknown, Whose},
    view::{in_attention, in_settings, jobs},
};
use crate::{
    activity,
    engine::{Cx, Now, command::stubs, links},
    launch,
    model::{self, Domain, Model, place::Place, rows::state},
    terminal,
};
use deckhand_holder_wire::Moment;

state! {
    pub struct Jobs {
        jobs: Kept<JobId, state::Job> = "jobs",
        runs: Kept<RunId, state::Run> = "job_runs",
        /// What a run cost, also when that run, its note or its job are gone.
        spending: Kept<RunId, state::Spent> = "job_spending",
        rules: Kept<(), state::Rules> = "job_rules",

        /// Told: where the notes are. Seen: what a look at that says of all of them.
        folder: Live<(), state::Folder>,
        /// Seen: each note, by its file.
        notes: Live<Place, state::Seen>,
        /// Active per-run runtime buffers and monotonic watchdog deadlines.
        live_steps: Live<RunId, state::LiveStep>,
    }
}
#[derive(Debug)]
pub enum News {}
impl Domain for Jobs {
    fn start(cx: &mut Cx<'_>) {
        admit::starts(cx);
    }
    fn hear(cx: &mut Cx<'_>, news: &model::News) {
        command::heard(cx, news);
        if let Some(n) = news.of::<terminal::News>() {
            run::heard_terminal(cx, n);
        }
        if let Some(n) = news.of::<launch::News>() {
            run::heard_launch(cx, n);
        }
        if let Some(n) = news.of::<activity::News>() {
            handoff::heard_activity(cx, n);
        }
        if let Some(links::News::JobCommand { agent, command, refusal, reply }) = news.of::<links::News>() {
            run::heard_job_command(cx, *agent, *command, refusal, reply);
        }
    }
    fn next(model: &Model, now: Now) -> Option<Moment> {
        admit::next(model, now)
    }
    fn due(cx: &mut Cx<'_>) {
        if let Some(folder) = cx.model[Jobs].folder.get(&()).filter(|f| !f.is_looking) {
            let can_tell = folder.zone.is_some() && state::rules(cx.model).is_some() && !cx.model[Jobs].runs.has_unread();
            let due_at = cx.model[Jobs].jobs.iter().filter(|(id, _)| can_tell && state::waiting(cx.model, id).is_none()).filter_map(|(_, job)| job.next.as_ref()).map(|next| next.at).min();
            let look_at = due_at.map_or(folder.next, |due| state::when(cx.now(), due).min(folder.next)).max(folder.not_before);
            if look_at <= cx.now().mono {
                look::begins(cx);
            }
        }
        run::tick(cx);
        report::tick(cx);
    }
    fn keeps_awake(model: &Model, _: Now) -> bool {
        admit::keeps_awake(model)
    }
    fn check(model: &Model) {
        state::check(model);
    }
}

/// Of the variables that its scripts get.
fn secrets_of(model: &Model, note: &Note) -> Secrets {
    Secrets::new(note.script_env.iter().filter_map(|name| launch::users_have(model, name)))
}
/// A note as `job.list` of one job tells it: every byte, secrets that somebody wrote into it included. So it is for the user at
/// this machine's window, who can save it, and for nobody else.
pub fn text_for(caller: &Caller, note: &str) -> Option<JobText> {
    let Caller::UserHere {} = caller else { return None };
    Text::new(note).ok().map(|text| JobText { text, hash: hash_of(note) })
}
/// Which text a note was, line ends included. `job.save` says by it what it was made from.
pub fn hash_of(note: &str) -> Sha256 {
    hash_of_bytes(note.as_bytes())
}
fn hash_of_bytes(bytes: &[u8]) -> Sha256 {
    Sha256(sha2::Sha256::digest(bytes).into())
}

/// What a job's scripts get of Deckhand's environment (`script_env`). A value is hidden whole, and each line of it alone.
#[derive(Clone, Default, PartialEq)]
pub struct Secrets(BTreeSet<String>);
/// A shorter one is in every other word.
const SECRET_BYTES_MIN: usize = 4;

impl Secrets {
    pub fn new<'a>(values: impl IntoIterator<Item = &'a str>) -> Self {
        // (its lines first: of one that is drawn again after a `\r`, only the last is seen)
        let lines = |value: &'a str| std::iter::once(value).chain(value.split(['\r', '\n'])).map(as_seen);
        let parts = values.into_iter().flat_map(lines).flat_map(|line| [line.trim().to_owned(), line]);
        Self(parts.filter(|part| part.len() >= SECRET_BYTES_MIN && !part.trim().is_empty()).collect())
    }
    fn with_escapes(mut self) -> Self {
        // Also protect a partial JSONL record or JSON script output before it can be parsed.
        let escaped: Vec<_> = self
            .0
            .iter()
            .map(|part| {
                let json = serde_json::to_string(part).expect("string");
                json[1..json.len() - 1].to_owned()
            })
            .collect();
        self.0.extend(escaped);
        self
    }
    /// The whole text without them, and without what else looks like a secret. Cut it afterwards, never before.
    pub fn hide(&self, text: &str) -> String {
        let text = as_seen(text);
        secrets::hidden_with_parts(&text, self.0.iter().flat_map(|secret| places(&text, secret)))
    }
    /// Leave an incomplete UTF-8 character or possible secret prefix with the holder for replay.
    fn checkpoint(&self, bytes: &[u8]) -> (String, usize) {
        let valid = match std::str::from_utf8(bytes) {
            Err(e) if e.error_len().is_none() => e.valid_up_to(),
            _ => bytes.len(),
        };
        let text = String::from_utf8_lossy(&bytes[..valid]);
        let suffix = self.0.iter().filter_map(|value| value.char_indices().rev().map(|(n, _)| n).find(|&n| text.ends_with(&value[..n]))).max().unwrap_or(0);
        // Redact complete values first, including one that overlaps a possible suffix.
        let mut clean = self.hide(&text);
        let mut held = bytes.len() - valid;
        if suffix > 0 && clean.ends_with(&text[text.len() - suffix..]) {
            clean.truncate(clean.len() - suffix);
            held += suffix;
        }
        (clean, held)
    }
    fn clean_json(&self, value: &mut serde_json::Value) {
        use serde_json::Value;
        match value {
            Value::String(s) => *s = self.hide(s),
            Value::Object(map) => {
                *map = std::mem::take(map)
                    .into_iter()
                    .map(|(key, mut v)| {
                        self.clean_json(&mut v);
                        (self.hide(&key), v)
                    })
                    .collect()
            }
            Value::Array(items) => items.iter_mut().for_each(|v| self.clean_json(v)),
            _ => {}
        }
    }
    pub fn line(&self, text: &str) -> Line {
        Line::cleaned(&self.hide(text))
    }
}
impl fmt::Debug for Secrets {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Secrets({})", self.0.len())
    }
}
/// Each place where it begins, also within another one.
fn places<'a>(text: &'a str, secret: &'a str) -> impl Iterator<Item = Range<usize>> {
    let first = secret.chars().next().map_or(1, char::len_utf8);
    let mut from = 0;
    std::iter::from_fn(move || {
        let at = from + text[from..].find(secret)?;
        from = at + first;
        Some(at..at + secret.len())
    })
}
/// Without what nobody sees: a secret with such a character in it would be one again as soon as somebody takes that away.
fn as_seen(text: &str) -> String {
    secrets::plain(text).chars().filter(|c| c.is_control() || !unseen(*c)).collect()
}

/// Whether `run` currently owns an active child process (used by the test probe's launch ownership check).
#[cfg(any(test, feature = "sim"))]
pub(crate) fn owns_child(model: &Model, run: &RunId) -> bool {
    model[Jobs].runs.get(run).is_some_and(|r| r.runs())
}

// All Jobs commands are implemented; keep an empty `stubs!` while `Viewer`/`Atlas`/`Settings`/`Ledger`
// on `jobs`'s `domains!` line in `tables.rs` await remaining cross-lane integrations.
stubs! {}
