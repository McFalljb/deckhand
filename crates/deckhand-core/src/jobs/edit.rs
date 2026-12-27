//! Changing a note: only what is meant, and every other byte stays. And what a change gives to a job, by both of its texts.

use std::collections::BTreeMap;

use deckhand_files::parsers::frontmatter::{self, Value};
use deckhand_protocol::{
    command::automation::StepKind,
    error::{ErrorCode, Refusal},
    text::{Line, Sha256},
};

use super::{
    Secrets, hash_of,
    note::{Note, RECENT, Schedule, Step, is_key, parts, sections},
};

pub(super) const NOTE_BYTES_MAX: usize = 256 * 1024;
const RECENT_MARK: &str = "<!-- written by Deckhand; edits here are overwritten -->";

/// What ends the lines of a note, by its first one.
pub(super) fn line_end(note: &str) -> &'static str {
    if note.split_inclusive('\n').next().is_some_and(|line| line.ends_with("\r\n")) { "\r\n" } else { "\n" }
}

/// The note with this value for a key, or without the key. A comment after the value stays. A key that wasn't there comes last.
pub fn set(note: &str, key: &str, value: Option<&Value>) -> Result<String, String> {
    debug_assert!(is_key(key), "no key of a job: {key}");
    let (front, body) = parts(note);
    if front?.get(key) == value {
        return Ok(note.into());
    }
    let header = &note[..note.len() - body.len()];
    let mut lines: Vec<String> = header.split_inclusive('\n').map(String::from).collect();
    let at = lines.iter().position(|line| line.split_once(':').is_some_and(|(it, _)| it == key));
    let said = value.map(|value| format!("{key}: {}", written(key, value)));
    match (at, said) {
        (Some(at), Some(said)) => {
            let bare = lines[at].trim_end_matches(['\r', '\n']);
            lines[at] = [&said, comment(bare), &lines[at][bare.len()..]].concat();
        }
        (Some(at), None) => drop(lines.remove(at)),
        (None, Some(said)) => lines.insert(lines.len() - 1, said + line_end(note)),
        (None, None) => {}
    }
    let changed = lines.concat() + body;
    debug_assert!(parts(&changed).0.is_ok_and(|front| front.get(key) == value), "it doesn't say what was set: {key}");
    Ok(changed)
}
/// The note with its job switched on or off.
pub(super) fn switched(note: &str, on: bool) -> Result<String, String> {
    set(note, "enabled", Some(&Value::Text(on.to_string())))
}
fn written(key: &str, value: &Value) -> String {
    match value {
        // (in quotes it would be a word to whoever else reads the note)
        Value::Text(text) if ["enabled", "worktree"].contains(&key) && ["true", "false"].contains(&&**text) => text.clone(),
        Value::Text(text) => frontmatter::scalar(text),
        Value::List(items) => {
            let item = |item: &String| if item.contains([':', '#']) { frontmatter::quote(item) } else { frontmatter::scalar(item) };
            format!("[{}]", items.iter().map(item).collect::<Vec<_>>().join(", "))
        }
    }
}
/// The comment after a line's value, with the space before it: what can go, and the line still says the same. Any other kind of space
/// belongs to the value.
fn comment(line: &str) -> &str {
    let whole = frontmatter::parse_flat(line);
    let is_comment = |at: &usize| line[..*at].ends_with([' ', '\t']) && frontmatter::parse_flat(&line[..*at]) == whole;
    let at = line.match_indices('#').map(|(at, _)| at).find(is_comment);
    at.map_or("", |at| &line[line[..at].trim_end_matches([' ', '\t']).len()..])
}

/// The note with these as its last runs, the newest first. Only Deckhand writes that section.
pub fn with_runs(note: &str, runs: &[Line]) -> String {
    let end = line_end(note);
    let (_, body) = parts(note);
    let lines: Vec<&str> = body.split_inclusive('\n').collect();
    let found = sections(&lines.iter().map(|line| line.trim_end_matches('\n')).collect::<Vec<_>>());
    let section = [format!("## {RECENT}"), RECENT_MARK.into()].into_iter().chain(runs.iter().map(|run| format!("- {run}"))).map(|line| line + end).collect::<String>();
    let from = found.recent.unwrap_or(lines.len());
    let next = found.steps.iter().map(|step| step.head).find(|head| *head > from).filter(|_| found.recent.is_some());
    let (before, after) = (lines[..from].concat(), next.map_or(String::new(), |next| end.to_owned() + &lines[next..].concat()));
    let ends_before = |line: Option<&&str>| line.is_none_or(|line| line.ends_with('\n'));
    let gap = match found.recent {
        Some(_) => String::new(),
        None if lines.last().is_none_or(|line| line.trim().is_empty() && line.ends_with('\n')) => String::new(),
        None => end.repeat(if ends_before(lines.last()) { 1 } else { 2 }),
    };
    [&note[..note.len() - body.len()], &before, &gap, &section, &after].concat()
}

/// What `job.save` writes: `new`, if it can run and was made from what the note says now. Without `old` it is a new note, and is
/// switched on; one that was made from a note is none.
pub fn save(old: Option<&str>, new: &str, made_from: Option<Sha256>, secrets: &Secrets) -> Result<String, Refusal> {
    if made_from != old.map(hash_of) {
        return Err(Refusal::new(ErrorCode::Stale, "The note was changed or deleted since it was opened."));
    }
    let new = if old.is_none() { switched(new, true).map_err(|why| cant_be(&why, secrets))? } else { new.into() };
    let new = that_fits(new)?;
    let note = Note::read(&new, "");
    if let Some(why) = note.why_broken() {
        return Err(cant_be(why, secrets));
    }
    let had = old.and_then(|old| Note::read(old, "").id);
    if had.is_some() && had != note.id {
        return Err(cant_be("it has to keep its `id`, by which what the job did so far is found", secrets));
    }
    Ok(new)
}

/// The note as it is written, with all that came into it by itself.
pub(super) fn that_fits(note: String) -> Result<String, Refusal> {
    if note.len() > NOTE_BYTES_MAX { Err(Refusal::new(ErrorCode::TooLarge, "A job's note has at most 256 KiB.")) } else { Ok(note) }
}
/// Such a note isn't written.
pub(super) fn cant_be(why: &str, secrets: &Secrets) -> Refusal {
    Refusal::new(ErrorCode::BadArguments, format!("The job can't be saved like this: {}", secrets.line(why)))
}

// ---- what a change gives

/// What a job can do or cost more of than before.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Grew {
    /// Another command runs, or the same ones in another order.
    Script,
    /// Its scripts get more of Deckhand's environment.
    Variables,
    Access,
    Enabled,
    /// It starts at other times, or its agent runs also when its script found nothing new.
    When,
    Where,
    /// It may take longer, cost more, or open more sessions.
    Limits,
    /// Its agents are told something else.
    Steps,
    Model,
}
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Judged {
    /// It can do more than an agent that wrote it could, before the change or after it. What `Is::JobText` asks for.
    pub beyond_author: bool,
    pub grew: Vec<Grew>,
}

/// What it means that a note says `new` from now on, whichever way that is written: a command about jobs, or any write to its file.
/// What can't be read counts as what could do the most. A job that is only switched off gets nothing.
pub fn judge(old: Option<&str>, new: &str) -> Judged {
    let is_only_off = |old: &str| old == new || switched(old, false).is_ok_and(|off| off == new);
    if old.is_some_and(is_only_off) {
        return Judged::default();
    }
    let now = Note::read(new, "");
    // (one that is broken does nothing, so all of what comes after it is new)
    let was = old.map(|old| Note::read(old, "")).filter(|was| !was.is_broken()).unwrap_or_else(|| Note::read("", ""));
    let scripts = |note: &Note| note.steps.iter().filter(|step| step.kind == StepKind::Script).map(|step| step.text.clone()).collect::<Vec<_>>();
    let is_more = |was: Option<u32>, now: Option<u32>| was != now && !was.zip(now).is_some_and(|(was, now)| now < was);
    let usd = was.run_usd != now.run_usd && !was.run_usd.zip(now.run_usd).is_some_and(|(was, now)| now < was);
    let limits = [(was.run_seconds, now.run_seconds), (was.run_turns, now.run_turns), (was.script_seconds, now.script_seconds), (was.sessions, now.sessions)];
    let starts = |note: &Note| (note.schedule.clone(), note.hours, note.runs_unchanged);
    let grew = [
        (Grew::Script, !is_in(&scripts(&now), &scripts(&was))),
        (Grew::Variables, now.script_env.iter().any(|name| !was.script_env.contains(name))),
        (Grew::Access, now.access > was.access),
        (Grew::Enabled, now.enabled && !was.enabled),
        (Grew::When, now.runs_unchanged && !was.runs_unchanged || now.schedule != Some(Schedule::Manual) && starts(&now) != starts(&was)),
        (Grew::Where, now.folder != was.folder),
        (Grew::Limits, usd || limits.into_iter().any(|(was, now)| is_more(was, now))),
        (Grew::Steps, !is_in::<Step>(&now.steps, &was.steps)),
        (Grew::Model, (&now.model, &now.handoff_model) != (&was.model, &was.handoff_model)),
    ];
    Judged { beyond_author: old.is_some_and(is_beyond) || is_beyond(new), grew: grew.into_iter().filter(|(_, is)| *is).map(|(what, _)| what).collect() }
}
/// All of `these` are among `those`, in the same order.
fn is_in<T: PartialEq>(these: &[T], those: &[T]) -> bool {
    let mut those = those.iter();
    these.iter().all(|it| those.any(|that| that == it))
}
fn is_beyond(note: &str) -> bool {
    let (front, body) = parts(note);
    let is_unset = |front: &BTreeMap<String, Value>, key: &str| match front.get(key) {
        None => true,
        Some(Value::Text(text)) => text.is_empty() || key == "access" && text == "read",
        Some(Value::List(all)) => all.is_empty(),
    };
    let has_script = sections(&body.split('\n').collect::<Vec<_>>()).steps.iter().any(|step| step.kind == StepKind::Script);
    has_script || !front.is_ok_and(|front| is_unset(&front, "access") && is_unset(&front, "script_env"))
}
