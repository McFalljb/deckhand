//! Jobs: their notes, and for each what `jobs/<id>/` says of it: when it is due, what its runs came to, what they handed on.
//!
//! The core can have ended between any two of these files. So each is told as it is, and none is made to fit another.

use std::collections::BTreeMap;
use std::path::Path;

use deckhand_files::parsers::frontmatter::{self, BlankFirst, Split, Value};
use deckhand_files::read::Links;

use super::fields::{At, stored};
use super::{Entry, Folder, Found, Kind, Lost, MIB, Not, Unread, bytes, each, each_folder, folder_names, here, in_folder, json_at};

const KIND: Kind = Kind { links: Links::Follow, most: MIB, version: ("v", None) };

/// A Markdown file in the folder of jobs. v2 uses it where it is.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Note {
    /// It names the job. The file's name doesn't.
    pub id: String,
    pub is_enabled: bool,
    pub text: String,
}

/// `folder`: the one that the workspace names.
pub fn notes(folder: &Path) -> Found<Folder<Note>> {
    in_folder(folder, each(folder, |name| name.ends_with(".md") && !name.starts_with('.'), note))
}

fn note(file: &Path, at: &mut At) -> Result<Note, Not> {
    let text = String::from_utf8(bytes(file, Links::Refuse, 256 << 10)?).map_err(|_| Not::Readable("it isn't text".into()))?;
    let front = if let Split::Closed { front, .. } = frontmatter::split(&text, BlankFirst::Block) {
        frontmatter::parse_flat(front).map_err(|why| format!("line {} of its frontmatter isn't one that v1 reads", why.line + 1))
    } else {
        Err("it has no frontmatter".into())
    };
    let mut fields: BTreeMap<_, _> = front.unwrap_or_else(|why| (at.lose(why), vec![]).1).into_iter().collect();
    let mut word = |key| fields.remove(key).map_or(Some(String::new()), |value| if let Value::Text(word) = value { Some(word) } else { None });
    let (id, enabled) = (word("id").unwrap_or_default(), word("enabled"));
    if id.is_empty() {
        at.lose("it names no id");
    }
    if !matches!(enabled.as_deref(), Some("" | "true" | "false")) {
        at.lose("enabled isn't true or false");
    }
    Ok(Note { id, is_enabled: enabled.is_some_and(|word| word == "true"), text })
}

/// What v1 knows of a job. Its note may be gone.
#[derive(Clone, Debug, PartialEq)]
pub struct Job {
    pub state: Found<State>,
    pub runs: Found<Vec<Entry<Run>>>,
}

stored! {
    struct State {
        /// In seconds since 1970, as every time here. 0: none.
        next_due: i64,
        last_end: i64,
        /// When a job that runs once was due. That time is used up, also if it was skipped.
        last_at: i64,
        failures: i64,
        paused: bool,
        paused_why: String,
        last_status: String,
        last_headline: String,
        last_run: String,
        skip_reason: String,
        skip_count: i64,
        /// SHA-256 of what its script said last.
        script_hash: String,
        recent: Vec<String>,
        needs_you: Vec<String>,
        needs_you_handled: bool,
        opened: Vec<Opened>,
        /// The conversation of Pi's that has each item that was handed on, by the item's key in small letters.
        handoff_open: BTreeMap<String, String>,
    }
    struct Opened {
        kind: String,
        pi_session_id: String,
        cwd: String,
    }
    /// `meta.json`, which a run gets when it has ended.
    struct Outcome {
        job: String,
        status: String,
        scheduled_at: i64,
        started: i64,
        ended: Option<i64>,
        exit: i64,
        /// In dollars. `None`, as for `ended`: nobody can tell.
        cost: Option<f64>,
        turns: i64,
        tokens: i64,
        no_summary: bool,
        delivered: bool,
        /// (v1 counts one that doesn't say it as read, and so does [`run`])
        read: Option<bool>,
        headline: String,
        needs_you: Vec<String>,
        blocked: Vec<Blocked>,
        opened: Vec<Opened>,
        handoff: Vec<Handed>,
        steps: Vec<Step>,
    }
    struct Blocked {
        tool: String,
        command: String,
        cwd: String,
        sha256: String,
    }
    struct Handed {
        key: String,
        status: String,
        folder: String,
        reason: String,
        detail: String,
        pi_session_id: String,
    }
    struct Step {
        kind: String,
        name: String,
        status: String,
        seconds: i64,
    }
}

/// A folder in `runs/`.
#[derive(Clone, Debug, PartialEq)]
pub struct Run {
    /// Missing: it hadn't ended when Deckhand did. Nobody can tell what it did or cost.
    pub outcome: Found<Outcome>,
    /// The files in it, which say how far it came.
    pub files: Vec<String>,
    /// The items for which it wrote a file to hand on.
    pub handed: Found<Vec<String>>,
}

/// Every folder in `jobs/`, by its name, which is the job's id.
pub fn read(data: &Path) -> Found<Vec<Entry<Job>>> {
    let jobs = data.join("jobs");
    each(
        &jobs,
        |name| valid_id(name) && (super::is_real(&jobs.join(name)) || jobs.join(name).metadata().map_or(true, |m| m.is_dir())),
        |folder, at| {
            folder_names(folder, at)?; // (one that can't be listed isn't a job without anything)
            Ok(Job { state: state(&folder.join("state.json")), runs: each_folder(&folder.join("runs"), run) })
        },
    )
}

pub(crate) fn valid_id(id: &str) -> bool {
    (1..=64).contains(&id.len()) && !id.starts_with(['-', '_']) && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_'))
}

fn state(file: &Path) -> Found<State> {
    here(|at| {
        let mut state: State = json_at(file, KIND, at)?;
        let mut open = BTreeMap::new();
        for (key, session) in std::mem::take(&mut state.handoff_open) {
            if open.insert(key.to_ascii_lowercase(), session).is_some() {
                at.within(format_args!(".handoff_open.{key}"), |at| at.lose("it is there twice"));
            }
        }
        state.handoff_open = open;
        Ok(state)
    })
}

fn run(folder: &Path, at: &mut At) -> Result<Run, Not> {
    let outcome = here(|at| {
        let mut it: Outcome = json_at(&folder.join("meta.json"), KIND, at)?;
        it.read.get_or_insert(true);
        for (key, is_there) in [("cost", it.cost.is_some()), ("ended", it.ended.is_some())] {
            if !is_there && at.lost.iter().all(|lost| lost.what != key) {
                at.within(key, |at| at.lose("it isn't there"));
            }
        }
        Ok(it)
    });
    Ok(Run { outcome, files: folder_names(folder, at)?, handed: here(|at| folder_names(&folder.join("handoff"), at)) })
}

impl Unread for Note {}
impl Unread for State {}
impl Unread for Outcome {}
impl Unread for Vec<String> {}
impl Unread for Job {
    fn unread(&self, name: &str, to: &mut Vec<Lost>) {
        self.state.unread(&format!("{name}/state.json"), to);
        self.runs.unread(&format!("{name}/runs"), to);
    }
}
impl Unread for Run {
    fn unread(&self, name: &str, to: &mut Vec<Lost>) {
        self.outcome.unread(&format!("{name}/meta.json"), to);
        self.handed.unread(&format!("{name}/handoff"), to);
        if self.outcome == Err(Not::Missing) {
            to.push(Lost { what: name.into(), why: "it hadn't ended when Deckhand did, so nobody knows what it did or cost".into() });
        }
    }
}
