//! The import from v1's data. `tests/import-v1/make.py` makes the data, whole and broken in every way it knows, and says what is
//! right: it works that out from a description, and never from the files.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use deckhand_os::places::Folders;
use deckhand_serve::import_v1::Places;
use deckhand_serve::import_v1::read::jobs::{Outcome, State};
use deckhand_serve::import_v1::read::library::Account;
use deckhand_serve::import_v1::read::stores::{FILES, LinkMode, Resource, TemplateLink};
use deckhand_serve::import_v1::read::workspace::{Agent, Aside, Pane, Panes, Settings, TabKind, Tabs, Workspace};
use deckhand_serve::import_v1::read::{Entry, Found, Not, V1, read};
use proptest::prelude::*;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

// ---- the fixture

struct Fixture {
    /// Goes with the last one in it.
    _folder: Arc<tempfile::TempDir>,
    path: PathBuf,
    /// What make.py says of it.
    says: Value,
}

fn make(arguments: &[&str]) -> Vec<u8> {
    let program = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/import-v1/make.py");
    let made = Command::new("python3").arg(program).args(arguments).output().unwrap();
    assert!(made.status.success(), "{arguments:?}: {}", String::from_utf8_lossy(&made.stderr));
    made.stdout
}

impl Fixture {
    fn new(variant: &str) -> Self {
        let folder = tempfile::tempdir().unwrap();
        make(&[folder.path().to_str().unwrap(), "--variant", variant]);
        let path = folder.path().to_owned();
        Self::at(path, Arc::new(folder))
    }
    /// Each of these: one start of Python for all of them.
    fn each(variants: &[&str]) -> Vec<Self> {
        let all = Arc::new(tempfile::tempdir().unwrap());
        make(&[&[all.path().to_str().unwrap(), "--each"], variants].concat());
        variants.iter().map(|name| Self::at(all.path().join(name), all.clone())).collect()
    }
    fn at(path: PathBuf, folder: Arc<tempfile::TempDir>) -> Self {
        let says = serde_json::from_slice(&fs::read(path.join("expected.json")).unwrap()).unwrap();
        // what one that was killed leaves: with a log of another database, that would be taken for this one's
        fs::create_dir_all(path.join("copies/v1-database")).unwrap();
        for end in ["", "-wal", "-shm", "-journal"] {
            fs::write(path.join(format!("copies/v1-database/db{end}")), "of another").unwrap();
        }
        Self { _folder: folder, path, says }
    }
    fn path(&self) -> &Path {
        &self.path
    }
    fn read(&self) -> V1 {
        let data = self.path().join("data");
        read(&Places::new(&self.path().join("home"), Folders { run: data.join("run"), data }, vec![], &self.path().join("copies")))
    }
}

/// (a file in mode 000 can be removed all the same)
type Tree = BTreeMap<PathBuf, (u32, u64, i64, i64, u64, Vec<u8>)>;

/// All that is there: names, modes, times, sizes, and with `bytes` what is in the files and links.
fn tree(top: &Path, bytes: bool) -> Tree {
    let mut found = Tree::new();
    let mut folders = vec![top.to_owned()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(&folder).unwrap() {
            let path = entry.unwrap().path();
            let about = path.symlink_metadata().unwrap();
            let holds = if about.is_symlink() {
                fs::read_link(&path).unwrap().into_os_string().into_encoded_bytes()
            } else if bytes && about.is_file() {
                fs::read(&path).unwrap_or_default()
            } else {
                vec![]
            };
            found.insert(path.clone(), (about.mode(), about.len(), about.mtime(), about.mtime_nsec(), about.ino(), holds));
            if about.is_dir() {
                folders.push(path);
            }
        }
    }
    found
}

// ---- what was read, in the words of expected.json

/// Without what is empty, which the one side leaves out, and with one kind of number.
fn filled(value: Value) -> Value {
    match value {
        Value::Object(map) => {
            map.into_iter().map(|(key, value)| (key, filled(value))).filter(|(_, value)| ![json!(""), json!([]), json!({}), json!(null)].contains(value)).collect::<Map<_, _>>().into()
        }
        Value::Array(list) => list.into_iter().map(filled).collect(),
        Value::Number(number) => json!(number.as_f64()),
        value => value,
    }
}

fn name_of(agent: Agent) -> &'static str {
    match agent {
        Agent::Pi => "pi",
        Agent::Claude => "claude",
        Agent::Codex => "codex",
        Agent::Antigravity => "agy",
        Agent::Copilot => "copilot",
    }
}

fn panes(panes: &Option<Panes>) -> Value {
    fn of(pane: &Pane) -> Value {
        match pane {
            Pane::Leaf(number) => json!(number),
            Pane::Split { is_down, ratio, halves } => json!({"split": if *is_down { "down" } else { "right" }, "ratio": ratio, "a": of(&halves[0]), "b": of(&halves[1])}),
        }
    }
    panes.as_ref().map_or(Value::Null, |panes| of(&panes.tree))
}

fn tabs(tabs: &Tabs, only_files: bool) -> Value {
    let one = |tab: &deckhand_serve::import_v1::read::workspace::Tab| {
        let number = tab.pane.unwrap_or(0);
        let mut pane = if only_files { json!(format!("file {number}")) } else { json!(number) };
        let what = match &tab.kind {
            TabKind::Agent { agent, id, cwd, account, args } => json!({"kind": name_of(*agent), "id": id, "cwd": cwd, "account": account, "args": args}),
            TabKind::Shell { title, cwd } => json!({"kind": "shell", "title": title, "cwd": cwd}),
            TabKind::Editor { path } => {
                pane = json!(format!("file {number}"));
                json!({"kind": "editor", "path": path})
            }
            TabKind::Markdown { path, .. } => json!({"kind": "markdown", "path": path}),
            TabKind::Browser { url, title, .. } => json!({"kind": "browser", "url": url, "title": title}),
            TabKind::AtlasView { view } => json!({"kind": "atlas_view", "view": view}),
        };
        let mut what = filled(what);
        what["pane"] = pane;
        what
    };
    tabs.tabs.iter().map(one).collect()
}

/// Each of the settings that the fixture has, or `None` where the workspace names it as one that can't be read.
fn settings(it: &Settings) -> Value {
    macro_rules! fields { ($of:expr; $($key:ident)*) => { json!({$(stringify!($key): $of.$key),*}) } }
    let mut found = fields!(it; theme appearance text_size terminal_text_size reduce_motion agent_name atlas_learns memory_fts_retention_days claude_account_default home_dir confirm confirm_close keep_sessions remote_machines pi_extensions);
    found["memory_project_links"] = it.memory_project_links.iter().map(|link| json!({"a": link.a, "b": link.b})).collect();
    found["folders"] = fields!(it.folders; jobs memory atlas chats);
    found["job_limits"] = fields!(it.job_limits; max_cost day week month timeout stall max_turns concurrency loop_calls fail_pause);
    found["bell"] = json!({"finished": it.bell.finished, "macos": it.bell.macos, "sound": it.bell.sound});
    filled(found)
}

fn of_workspace(it: &Workspace, antigravity: Value) -> Value {
    let accounts =
        |removed: bool, list: &[deckhand_serve::import_v1::read::workspace::Account]| list.iter().filter(|account| account.removed == removed).map(|account| account.dir.clone()).collect::<Vec<_>>();
    let removed = [accounts(true, &it.settings.claude_accounts), accounts(true, &it.settings.codex_accounts)].concat();
    json!({
        "main_folder": it.settings.home_dir,
        "projects": it.projects.iter().map(|project| &project.cwd).collect::<Vec<_>>(),
        "names": it.projects.iter().filter(|project| !project.name.is_empty()).map(|project| (project.cwd.clone(), json!(project.name))).collect::<Map<_, _>>(),
        "pinned": it.sidebar.pinned_projects,
        "hidden": it.sidebar.hidden_projects,
        "sessions": it.sessions.iter().map(|session| {
            let from_job = session.from_job.as_ref().map_or(json!([]), |job| json!(job));
            (session.id.clone(), json!({"agent": name_of(session.agent), "cwd": session.cwd, "project": session.project, "from_job": from_job, "active": session.tabs.active,
                "panes": panes(&session.tabs.panes), "file_panes": panes(&session.tabs.file_panes), "tabs": tabs(&session.tabs, false)}))
        }).collect::<Map<_, _>>(),
        "file_tabs": it.open_files.iter().map(|files| (files.folder.clone(), tabs(&files.tabs, true))).collect::<Map<_, _>>(),
        "atlas": it.atlas.as_ref().map(|atlas| json!({"id": atlas.id, "from": atlas.from, "active": atlas.tabs.active, "tabs": tabs(&atlas.tabs, false)})),
        "history": it.history.iter().map(|past| {
            let about = &past.about;
            (about.id.clone(), json!({"agent": name_of(past.agent), "named": about.is_named, "model": about.model, "account": about.account, "args": about.args, "cwd": about.cwd, "title": about.title, "used": about.used}))
        }).collect::<Map<_, _>>(),
        "accounts": {"claude": accounts(false, &it.settings.claude_accounts), "codex": accounts(false, &it.settings.codex_accounts), "antigravity": antigravity},
        "accounts_removed": removed,
        "jobs_paused_all": it.settings.jobs_paused.unwrap_or(false),
        "settings": settings(&it.settings),
    })
}

fn of_state(it: &State) -> Value {
    json!({"due": it.next_due, "paused": if it.paused { &it.paused_why } else { "" }, "failures": it.failures, "needs_you": it.needs_you, "handled": it.needs_you_handled, "last_end": it.last_end, "last_at": it.last_at,
        "last_run": it.last_run, "last_status": it.last_status, "last_headline": it.last_headline, "recent": it.recent, "skipped": [json!(it.skip_reason), json!(it.skip_count)], "script_sha256": it.script_hash,
        "opened": it.opened.iter().map(|opened| json!({"session": opened.pi_session_id, "cwd": opened.cwd})).collect::<Vec<_>>(), "handoff_open": it.handoff_open})
}

const GONE: &str = "unreadable";

/// It is there, and all of it was read.
fn whole<T>(found: &Found<T>) -> Option<&T> {
    found.as_ref().ok().filter(|here| here.lost.is_empty()).map(|here| &here.it)
}

/// Where the two aren't the same, each without what is empty.
fn differ(place: &str, found: &Value, want: &Value, is_whole: bool, wrong: &mut Vec<String>) {
    if let (Value::Object(_) | Value::Null, Value::Object(all)) = (found, want) {
        let more = found.as_object().into_iter().flat_map(Map::keys).filter(|key| !all.contains_key(*key));
        all.keys().chain(more).for_each(|key| differ(&format!("{place}.{key}"), found.get(key).unwrap_or(&Value::Null), &want[key], is_whole, wrong));
    } else if found != want && (want != GONE || is_whole) {
        wrong.push(format!("{place} is {found}, and has to be {want}"));
    }
}

/// The faults in what was read of one variant.
fn wrong(v1: &V1, says: &Value, root: &Path) -> Vec<String> {
    let want = &says["expected"];
    let mut wrong = vec![];
    // what is wanted under each key of `found`, both ways. Only what is `unreadable` itself is excused, if a loss was named
    let same = |what: &str, found: &Value, want: &Value, is_whole: bool| {
        let mut wrong = vec![];
        for key in found.as_object().unwrap().keys() {
            differ(&format!("{what} {key}"), &filled(found[key].clone()), &filled(want[key].clone()), is_whole, &mut wrong);
        }
        wrong
    };
    let unread = v1.unread();
    if want["import"] == "goes on" {
        match &v1.workspace {
            Ok(here) => {
                // (one of v1's own profiles goes by its name)
                let own = root.join("data/antigravity/profiles");
                let name = |account: &Account| account.dir.clone().unwrap().0.map_or(json!(GONE), |dir| json!(Path::new(&dir).strip_prefix(&own).map_or(&*dir, |name| name.to_str().unwrap())));
                let accounts = whole(&v1.library.antigravity).map_or(json!(GONE), |it| it.accounts.iter().map(name).collect());
                wrong.extend(same("the workspace's", &of_workspace(&here.it, accounts), want, here.lost.is_empty() && whole(&v1.library.antigravity).is_some()));
            }
            Err(why) => wrong.push(format!("the workspace: {why:?}")),
        }
    } else {
        // (the ones beside it say why, or it does)
        assert!(whole(&v1.workspace).is_none() || !v1.workspaces_aside.as_ref().unwrap().it.is_empty(), "nothing says why to stop");
        return named(v1, says, root);
    }

    let entries = |list: &Found<Vec<Entry<_>>>| list.as_ref().unwrap().it.clone();
    for Entry { name, holds: job } in entries(&v1.jobs) {
        let job = job.unwrap().it;
        let want = &want["jobs"][&name];
        if want.is_null() {
            continue; // Deckhand's own, and the one whose note is gone
        }
        let nothing = Ok(Default::default());
        let state = if job.state == Err(Not::Missing) { &nothing } else { &job.state };
        wrong.extend(same(&format!("{name}'s"), &of_state(&state.as_ref().map(|here| here.it.clone()).unwrap_or_default()), want, whole(state).is_some()));
        let runs = job.runs.as_ref().map(|here| here.it.clone()).unwrap_or_default();
        let ended: Map<_, _> = runs
            .iter()
            .filter(|run| run.holds.as_ref().unwrap().it.outcome != Err(Not::Missing))
            .map(|run| {
                let of = |it: &Outcome| json!({"status": it.status, "cost": it.cost, "read": it.read, "delivered": it.delivered});
                (run.name.clone(), whole(&run.holds.as_ref().unwrap().it.outcome).map_or(json!(GONE), of))
            })
            .collect();
        if json!(ended) != want["runs"] {
            wrong.push(format!("{name}'s runs are {ended:?}"));
        }
        let open: Vec<_> = runs.iter().filter(|run| !ended.contains_key(&run.name)).map(|run| &run.name).collect();
        if json!(open) != want["unfinished_runs"] {
            wrong.push(format!("{name}'s runs that never ended are {open:?}"));
        }
    }
    let costs: Vec<_> =
        entries(&v1.jobs).into_iter().flat_map(|job| job.holds.unwrap().it.runs.map(|here| here.it).unwrap_or_default()).map(|run| whole(&run.holds.unwrap().it.outcome)?.cost).collect();
    let spent = costs.into_iter().sum::<Option<f64>>().map_or(json!(GONE), |spent| json!((spent * 1e6).round() / 1e6));
    let notes = v1.job_notes.as_ref().map(|here| here.it.files.clone()).unwrap_or_default();
    let ids: BTreeSet<_> = notes.iter().map(|note| note.holds.as_ref().unwrap().it.id.clone()).collect();
    let known: BTreeSet<_> = want["jobs"]
        .as_object()
        .unwrap()
        .keys()
        .chain(want["jobs_skipped"].as_array().unwrap().iter().map(|id| match id {
            Value::String(id) => id,
            _ => unreachable!(),
        }))
        .cloned()
        .collect();
    let folders: BTreeSet<_> = entries(&v1.jobs).into_iter().map(|job| job.name).collect();
    let all: BTreeSet<_> = known.iter().cloned().chain(["memory-nap-drainer", want["job_without_note"].as_str().unwrap()].map(Into::into)).collect();
    for (what, found, want) in [("what jobs cost", spent, &want["spent"]), ("the jobs with a note", json!(ids), &json!(known)), ("the jobs with a folder", json!(folders), &json!(all))] {
        if found != *want {
            wrong.push(format!("{what}: {found}, and has to be {want}"));
        }
    }
    for note in notes {
        let note = note.holds.unwrap().it;
        if want["jobs"][&note.id]["enabled"].as_bool().is_some_and(|is_enabled| is_enabled != note.is_enabled) {
            wrong.push(format!("{} is on: {}", note.id, note.is_enabled));
        }
    }

    let mut unsaved = Map::new();
    for Entry { name, holds } in v1.recovery.as_ref().unwrap().it.clone() {
        unsaved.insert(
            format!("recovery/{name}"),
            holds.map_or(json!(GONE), |here| {
                let now = fs::read(&here.it.of.path).map(|now| sha256(&now));
                let state = match now {
                    Ok(now) if now == here.it.of.base_sha256 => "same",
                    Ok(_) => "diverged",
                    Err(_) => "missing",
                };
                json!({"path": here.it.of.path, "text": here.it.text, "state": state})
            }),
        );
    }
    if json!(unsaved) != want["recovery"] {
        wrong.push(format!("what wasn't saved is {unsaved:?}"));
    }
    wrong.extend(wrong_notes(v1, want));
    wrong.extend(wrong_timelines(v1, want));
    wrong.extend(wrong_ledger(v1, want));
    wrong.extend(wrong_stores(v1, want));
    if says["variant"].is_null() && !unread.is_empty() {
        wrong.push(format!("everything can be read, and it says {unread:?}"));
    }
    wrong.extend(named(v1, says, root));
    wrong
}

fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|byte| format!("{byte:02x}")).collect()
}

fn is(what: &str, found: Value, want: &Value) -> Option<String> {
    (filled(found.clone()) != filled(want.clone())).then(|| format!("{what}: {found}, and has to be {want}"))
}

fn wrong_notes(v1: &V1, want: &Value) -> Vec<String> {
    let main = want["main_folder"].as_str().unwrap();
    let Ok(notes) = &v1.notes else {
        let is_right = main.is_empty() && v1.notes == Err(Not::Missing) && want["notes"] == json!({});
        return if is_right { vec![] } else { vec![format!("the notes are {:?}", v1.notes)] };
    };
    let notes = &notes.it;
    let files = [("USER.md".to_owned(), &notes.user)].into_iter().chain(notes.recall.as_ref().unwrap().it.iter().map(|file| (format!("recall/{}", file.name), &file.holds)));
    let (mut found, mut tags, mut unreadable, mut forgotten) = (Map::new(), Map::new(), Map::new(), vec![]);
    for (name, file) in files {
        let (all, lost) = file.as_ref().map_or((vec![], json!("all")), |here| {
            let number = |lost: &deckhand_serve::import_v1::read::Lost| lost.what.strip_prefix("line ").unwrap().parse::<i64>().unwrap();
            (here.it.clone(), here.lost.iter().map(number).collect())
        });
        if lost != json!([]) {
            unreadable.insert(name.clone(), lost);
        }
        for note in all {
            // (whose it is, isn't decided here: its project and its text say it)
            let mut about = want["notes"][&note.id].clone();
            about["text"] = json!(note.text);
            about["pinned"] = json!(name == "USER.md");
            about["v"] = json!(note.version);
            about["src"] = json!(note.source);
            about["locked"] = json!(note.is_locked);
            about["error"] = json!(note.trigger);
            about["refs"] = json!(note.refs);
            tags.insert(note.id.clone(), json!([note.kind, note.project]));
            forgotten.push(v1.is_forgotten(&note.text, Some(&note.id)));
            found.insert(note.id, about);
        }
    }
    let tags_of: Map<_, _> = found.keys().map(|id| (id.clone(), want["note_tags"][id].clone())).collect();
    let mut wrong: Vec<_> =
        [is("the notes", found.into(), &want["notes"]), is("their kinds and projects", tags.into(), &tags_of.into()), is("what isn't one", unreadable.into(), &want["notes_unreadable"])]
            .into_iter()
            .flatten()
            .collect();
    let archive = &notes.archive.as_ref().unwrap().it;
    let is_known = want["notes_archived"] != GONE;
    if is_known {
        let (gone, kept): (Vec<_>, Vec<_>) = archive.iter().partition(|note| v1.is_forgotten(&note.text, Some(&note.id)).unwrap());
        let texts = |notes: Vec<&deckhand_serve::import_v1::read::notes::Note>| notes.into_iter().map(|note| (note.id.clone(), json!(note.text))).collect::<Map<_, _>>().into();
        wrong.extend(is("what was archived", texts(kept), &want["notes_archived"]));
        wrong.extend(is("what was forgotten", texts(gone), &want["notes_in_the_backup_only"]));
        let ended = |start: &str| archive.iter().filter(|note| note.end.starts_with(start)).count();
        assert_eq!((ended("(archived "), ended("(superseded by ^mem_"), ended("(forgotten ")), (2, 1, 1));
    }
    let entries = v1.timelines.iter().flat_map(|here| here.it.values().flat_map(|timeline| timeline.entries.values()));
    let all = forgotten.into_iter().chain(archive.iter().map(|note| v1.is_forgotten(&note.text, None))).chain(entries.map(|entry| v1.is_forgotten(&entry.text, None)));
    if all.into_iter().any(|is_it| is_it.is_ok() != is_known) {
        wrong.push(format!("whether anything was forgotten can be told: {}", !is_known));
    }
    wrong
}

fn wrong_timelines(v1: &V1, want: &Value) -> Vec<String> {
    let want = &want["timelines"];
    if want == GONE {
        return if whole(&v1.timelines).is_none() { vec![] } else { vec!["the timelines count as whole".into()] };
    }
    let here = v1.timelines.as_ref().unwrap();
    let mut found = Map::new();
    for (scope, timeline) in &here.it {
        let missing = here.lost.iter().filter(|lost| lost.what == *scope).filter_map(|lost| lost.why.strip_suffix(" is missing"));
        let missing = missing.map(|lost| lost.strip_prefix("entry ").map_or_else(|| json!(lost.strip_prefix("the block ").unwrap()), |number| json!(number.parse::<i64>().unwrap())));
        let blocks = |waits: bool| timeline.blocks.iter().filter(move |(_, block)| block.summary.is_none() == waits).map(|((first, width), block)| (format!("{first}+{width}"), block));
        let of = json!({
            "owner": want[scope]["owner"], "whole": !here.lost.iter().any(|lost| lost.what == *scope), "missing": missing.collect::<Vec<_>>(),
            "entries": timeline.entries.iter().map(|(number, it)| (number.to_string(), json!({"at": it.at, "actor": it.actor, "source": it.source, "text": it.text}))).collect::<Map<_, _>>(),
            "summaries": blocks(false).map(|(place, block)| (place, json!({"rev": block.revision, "text": block.summary}))).collect::<Map<_, _>>(),
            "waiting": blocks(true).map(|(place, block)| (place, json!(block.revision))).collect::<Map<_, _>>(),
        });
        found.insert(scope.clone(), of);
    }
    is("the timelines", found.into(), want).into_iter().collect()
}

fn wrong_ledger(v1: &V1, want: &Value) -> Vec<String> {
    if want["ledger"] == GONE {
        return if whole(&v1.ledger).is_none() { vec![] } else { vec!["the ledger counts as whole".into()] };
    }
    let ledger = whole(&v1.ledger).unwrap();
    let undos = ledger.undos.as_ref().map(|here| here.it.clone()).unwrap_or_default();
    let unfinished = undos.iter().filter(|undo| undo.is_unfinished()).map(|undo| {
        let phase = if undo.is_blocked { "blocked".into() } else { format!("{:?}", undo.phase).to_lowercase() };
        json!({"phase": phase, "touched": undo.members.iter().map(|member| &member.id).collect::<Vec<_>>()})
    });
    [
        is("the ledger", ledger.things.iter().map(|thing| &*thing.id).collect(), &want["ledger"]),
        is("its changes", json!(ledger.changes.len()), &want["ledger_changes"]),
        is("what wasn't undone to its end", unfinished.collect(), &want["undo_unfinished"]),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// Those that are one file each.
fn wrong_stores(v1: &V1, want: &Value) -> Vec<String> {
    let mut wrong = vec![];
    // (what another store says of the same thing is taken from what is wanted)
    macro_rules! judge {
        ($store:ident, $key:literal, |$it:ident| $found:expr) => {{
            let nothing = Ok(Default::default());
            let store = if v1.stores.$store == Err(Not::Missing) { &nothing } else { &v1.stores.$store };
            let found = store.as_ref().map_or(json!(GONE), |here| {
                let $it = &here.it;
                json!($found)
            });
            differ($key, &filled(found), &filled(want[$key].clone()), whole(store).is_some(), &mut wrong);
        }};
    }
    /// What is wanted of each, with what was read put in. Of a store that can't be read that is nothing.
    fn with<T>(store: &Found<T>, want: &Value, read: impl Fn(Option<&T>, &str) -> Value) -> Value {
        let put = |(id, about): (&String, &Value)| {
            let mut about = about.clone();
            if let (Some(about), Value::Object(read)) = (about.as_object_mut(), read(store.as_ref().ok().map(|here| &here.it), id)) {
                about.extend(read);
            }
            (id.clone(), about)
        };
        want.as_object().unwrap().iter().map(put).collect::<Map<_, _>>().into()
    }
    fn told(word: Option<impl std::fmt::Debug>) -> String {
        word.map_or(GONE.into(), |word| format!("{word:?}").to_lowercase())
    }
    let resources = |all: &[Resource], is_made: bool| -> Value {
        let one = |it: &Resource| {
            let mut one = json!({"alias": it.alias, "method": it.method, "source": it.source_path, "branch": it.branch});
            if is_made {
                one["made_branch"] = json!(it.made_branch);
            }
            one
        };
        all.iter().map(one).collect()
    };
    let (stores, library) = (&v1.stores, &v1.library);
    judge!(project_harnesses, "project_harnesses", |it| it
        .choices
        .iter()
        .flatten()
        .map(|it| json!({"workspace": it.workspace.0, "harness": it.harness.0, "account": it.account.0, "model": it.model.0, "thinking": it.thinking.0, "flags": it.flags.0}))
        .collect::<Vec<_>>());
    judge!(overlays, "overlays", |it| it.overlays.iter().map(|it| &it.overlay_id).collect::<Vec<_>>());
    judge!(workspace_ids, "workspace_ids", |it| it.entries.iter().map(|it| (it.id.to_string(), &it.path)).collect::<BTreeMap<_, _>>());
    judge!(tools, "tool_choices", |it| it
        .workspaces
        .iter()
        .flatten()
        .flat_map(|of| of.tools.iter().flatten().map(|it| json!({"project": of.key.0, "tool": it.id.0, "mode": told(it.mode.0)})))
        .collect::<Vec<_>>());
    judge!(templates, "templates", |it| it.templates.iter().map(|it| &it.id).collect::<Vec<_>>());
    judge!(templates, "template_links", |it| {
        // (with what the revision that counts has chosen)
        let link = |link: &TemplateLink| {
            let of = it.templates.iter().find(|of| Some(&of.id) == link.template_id.0.as_ref()).unwrap();
            let old = of.history.iter().find(|old| link.mode.0 == Some(LinkMode::Pinned) && old.rev == link.pinned_rev).map_or(&of.selections, |old| &old.selections);
            let chosen: Vec<_> = old.iter().flatten().map(|it| json!([it.id.0, told(it.mode.0)])).collect();
            json!([link.project_id.0, link.template_id.0, told(link.mode.0), chosen])
        };
        it.links.iter().flatten().map(link).collect::<Vec<_>>()
    });
    judge!(docks, "docks", |it| it.docks.iter().map(|it| (it.id.clone(), json!({"name": it.name, "recipe": it.recipe_id, "resources": resources(&it.resources, true)}))).collect::<Map<_, _>>());
    judge!(docks, "recipes", |it| it
        .recipes
        .iter()
        .map(|it| (it.id.clone(), json!({"name": it.name, "tools": it.tool_overrides, "resources": resources(&it.resources, false)})))
        .collect::<Map<_, _>>());
    judge!(instructions_applied, "instruction_plans", |it| {
        it
        .targets
        .iter()
        .enumerate()
        .map(|(number, it)| {
            let sources: Map<_, _> = it.sources.iter().map(|of| (of.path.rsplit('/').next().unwrap().into(), json!(of.digest))).collect();
            json!({"harness": it.harness, "workspace": it.workspace, "status": it.status, "edited": want["instruction_plans"][number]["edited"], "change_id": it.change_id, "destination": it.destination,
                "digest": it.digest, "sources": sources})
        })
        .collect::<Vec<_>>()
    });
    judge!(machines, "machines", |it| it.machines.iter().map(|it| (it.no.to_string(), json!({"name": it.name, "target": it.target, "os": it.os, "arch": it.arch}))).collect::<Map<_, _>>());
    judge!(services, "services", |it| it
        .services
        .iter()
        .map(|it| {
            let mut about = want["services"][&it.id].clone();
            if about.is_object() {
                about["definition"] = library.services.as_ref().unwrap().it.iter().find(|of| of.name == it.id[2..]).and_then(|of| whole(&of.holds)).map_or(json!(GONE), |toml| json!(toml));
                about["stopped_by_user"] = json!(it.stopped_by_user.0);
                about["restarts"] = json!(it.restarts);
                about["processes"] = [&it.instance, &it.previous].into_iter().flatten().map(|process| process.pid).collect();
            }
            (it.id.clone(), about)
        })
        .collect::<Map<_, _>>());
    judge!(proposals, "pending", |it| it.proposals.iter().map(|it| &it.id).collect::<Vec<_>>());
    judge!(rejections, "rejected", |it| it.entries.iter().map(|it| &it.id).collect::<Vec<_>>());
    judge!(update, "update_checks", |it| it.checks.as_ref().map_or(json!(true), |told| json!(told.0)));
    judge!(update, "previous_app", |it| it.backup);
    let plugins = with(&stores.plugins, &want["plugins"], |it, id| {
        let of = it.and_then(|it| it.mods.get(id));
        json!({"hold": told(of.and_then(|of| of.hold.0)), "archived": of.and_then(|of| of.archived.0).map_or(json!(GONE), Value::Bool)})
    });
    differ("plugins", &filled(plugins), &filled(want["plugins"].clone()), whole(&stores.plugins).is_some(), &mut wrong);
    // (nothing of theirs if there is no main folder)
    let skill_folder = library.skills.as_ref().map(|here| here.it.files.clone()).unwrap_or_default();
    let skills: Map<_, _> = skill_folder
        .iter()
        .map(|it| {
            let (skill, uses) = (&it.holds.as_ref().unwrap().it, stores.skill_uses.as_ref().ok().and_then(|here| here.it.get(&it.name)));
            (it.name.clone(), json!({"status": told(skill.status.0), "version": skill.version, "uses": uses.map_or(json!(GONE), |uses| json!(uses.usage_count))}))
        })
        .collect();
    differ("skills", &filled(skills.into()), &filled(want["skills"].clone()), whole(&stores.skill_uses).is_some(), &mut wrong);
    let adoptions: Vec<_> = library.adoptions.iter().flat_map(|here| &here.it).filter_map(|it| Some(&it.holds.as_ref().ok()?.it.id)).collect();
    wrong.extend(is("what was adopted", json!(adoptions), &want["adoptions"]));
    wrong.extend(is("what was done once", json!(library.done_once.as_ref().unwrap().it), &want["done_once"]));
    wrong.extend(is("the uses that were counted", json!(library.skill_uses_seen.as_ref().map_or(0, |here| here.it.len())), &want["skill_uses_seen"]));
    for plugin in library.plugins.iter().flat_map(|here| &here.it) {
        let toml = whole(&plugin.holds).map_or(json!(GONE), |it| json!(sha256(it.as_bytes())));
        let want = &want["plugins"][&plugin.name];
        wrong.extend(is(&format!("the plugin {}", plugin.name), toml, if want == GONE { want } else { &want["files"]["plugin.toml"] }));
    }
    wrong
}

/// What a report has to name, of the stores that are read so far.
fn named(v1: &V1, says: &Value, root: &Path) -> Vec<String> {
    const STORES: [&str; 9] = ["workspace.json", "recovery/", "jobs/", "memory-timelines.db", "ledger.json", "antigravity/", "mods/", "services/", "adoption-backups/"];
    // (in these every name is of something that is read here. Not in `note-changed`, which a first import can't know)
    let variant = says["variant"].as_str().unwrap_or("");
    let all = ["timelines-", "undo-", "note-file", "note-line", "forgotten"].iter().any(|start| variant.starts_with(start));
    let unread = v1.unread();
    let is_right = |aside: &Aside| {
        let written = fs::metadata(root.join("data").join(&aside.file.name)).unwrap().modified().ok();
        aside.file.name.ends_with(&format!("-{}", aside.at)) && aside.written == written && matches!(aside.file.holds, Err(Not::Readable(_))) // (each is cut short)
    };
    let spares = v1.workspaces_aside.iter().flat_map(|here| &here.it).filter(|aside| !is_right(aside)).map(|aside| format!("{aside:?}"));
    let names = says["report_names"].as_array().map(|names| names.iter().filter_map(Value::as_str)).into_iter().flatten();
    names
        .filter(|name| (all || STORES.iter().chain(FILES).any(|store| name.starts_with(store))) && !unread.iter().any(|lost| lost.what.contains(name)))
        .map(|name| format!("nobody names {name}, only {unread:?}"))
        .chain(spares)
        .collect()
}

/// By day the whole one, each way in which a store can be broken for a few of the stores, and some of those that are one of a kind.
#[test]
fn every_variant_says_what_it_is_and_reading_changes_nothing() {
    variants_say_what_they_are(14);
}
#[test]
#[ignore = "the same for long: all of them"]
fn every_variant_says_what_it_is_and_reading_changes_nothing_at_length() {
    variants_say_what_they_are(1);
}
/// `one_in`: of so many variants one. (There are seven or more of each store in a row, one for each way.)
fn variants_say_what_they_are(one_in: usize) {
    let list = String::from_utf8(make(&["--list"])).unwrap();
    let all: Vec<_> = list.lines().filter(|line| !line.starts_with(' ')).map(|line| line.split_once(':').unwrap().0).collect();
    assert!(all.len() > 180);
    let variants: Vec<_> = (0..all.len()).filter(|n| (n + n / one_in).is_multiple_of(one_in)).map(|n| all[n]).collect();
    let (next, faults) = (AtomicUsize::new(0), Mutex::new(vec![]));
    let some: Vec<_> = variants.chunks(5).collect();
    std::thread::scope(|threads| {
        for _ in 0..4 {
            threads.spawn(|| {
                // (the first is the whole one)
                let whole = || (vec![Fixture::new("")], &[""][..]);
                while let Some((fixtures, names)) = match next.fetch_add(1, Ordering::Relaxed) {
                    0 => Some(whole()),
                    n => some.get(n - 1).map(|names| (Fixture::each(names), *names)),
                } {
                    for (fixture, variant) in fixtures.iter().zip(names) {
                        let v1s = || tree(fixture.path(), true).into_iter().filter(|(path, _)| !path.starts_with(fixture.path().join("copies"))).collect::<Tree>();
                        let before = v1s();
                        let v1 = fixture.read();
                        let mut wrong = wrong(&v1, &fixture.says, fixture.path());
                        let after = v1s();
                        if fs::read_dir(fixture.path().join("copies")).unwrap().count() != 0 {
                            wrong.push("a copy is left".into());
                        }
                        wrong.extend(before.keys().chain(after.keys()).filter(|path| before.get(*path) != after.get(*path)).map(|path| format!("{} was changed", path.display())));
                        faults.lock().unwrap().extend(wrong.into_iter().map(|wrong| format!("{variant}: {wrong}")));
                    }
                }
            });
        }
    });
    let faults = faults.into_inner().unwrap();
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

#[test]
fn the_judge_hears_of_what_is_missing_and_of_what_is_beside_a_loss() {
    let mut made = BTreeMap::new();
    let mut is_told = |variant: &'static str, change: &dyn Fn(&mut V1)| {
        // (reading changes nothing: so each is made once)
        let fixture = made.entry(variant).or_insert_with(|| Fixture::new(variant));
        let mut v1 = fixture.read();
        assert_eq!(wrong(&v1, &fixture.says, fixture.path()), [""; 0]);
        change(&mut v1);
        assert!(!wrong(&v1, &fixture.says, fixture.path()).is_empty(), "{variant}");
    };
    is_told("", &|v1| v1.jobs.as_mut().unwrap().it.retain(|job| job.name != "skipped"));
    is_told("", &|v1| v1.workspace.as_mut().unwrap().it.settings.codex_accounts.clear());
    is_told("settings-limits-bad", &|v1| v1.workspace.as_mut().unwrap().it.settings.theme.clear());
    is_told("", &|v1| v1.stores.plugins.as_mut().unwrap().it.mods.get_mut("night-light").unwrap().hold.0 = None);
    is_told("", &|v1| v1.stores.services.as_mut().unwrap().it.services[0].stopped_by_user.0 = Some(false));
    is_told("", &|v1| drop(v1.library.adoptions.as_mut().unwrap().it.pop()));
    is_told("", &|v1| drop(v1.library.skills.as_mut().unwrap().it.files.pop()));
    is_told("", &|v1| drop(v1.library.antigravity.as_mut().unwrap().it.accounts.pop()));
    is_told("mod-state-cut", &|v1| v1.stores.tools = Err(Not::Missing));
    is_told("workspace-set-aside-newer", &|v1| v1.workspaces_aside.as_mut().unwrap().it[0].written = None);
}

#[test]
fn what_nobody_reads_is_known_by_its_name() {
    let fixture = Fixture::new("");
    // (names that are only like those of v1's stores)
    let mine = ["memory-timelines.db.old", "metrics/curator-job-mine", "workspace.json.bak-mine"];
    mine.iter().for_each(|name| fs::write(fixture.path().join("data").join(name), "").unwrap());
    // (what v2 uses where it is, v1's own caches and logs, secrets, and what nobody knows)
    let names = "a-file-v1-does-not-know.json adoption-backups/adopt_0a1b2c3d/payload adoption-backups/adopt_4e5f6071/asset-manifest.json adoption-backups/adopt_4e5f6071/payload antigravity/agy-model-lists.json antigravity/agy-models.json antigravity/agy-seen.json antigravity/profiles apps atlas background-core-noticed browser claude-hints.json codex-sessions.tsv commands.log commands.log.1 commands.log.2 comments core core.lock docks editor.json grant-bases grants.json handover handover.json harness-skills home instance.lock instruction-plans/claude instruction-plans/codex instruction-plans/copilot jobs/approval.key jobs/atlas-weekly-curator/run.lock jobs/harbor-report/run.lock jobs/harbor-report/script.last jobs/harbor-report/sessions jobs/harbor-report/steps jobs/lantern-sweep/run.lock jobs/lantern-sweep/sessions jobs/memory-nap-drainer/run.lock jobs/off/run.lock jobs/one-off/run.lock jobs/one-off/sessions jobs/scheduler.log jobs/skipped/run.lock ledger-backups machine-install machines-reachable.grant memory-index.db memory-metrics.jsonl mod-execs pi-handoff run services/lamp/logs services/lamp/run.lock services/later/logs services/later/run.lock services/tide-server/logs services/tide-server/run.lock session-titles.tsv skill-asset-manifests.json tokens.json ui updates usage-salt web_push_subscriptions.json web_push_vapid.json window-floor";
    let v1 = fixture.read();
    let others: Vec<_> = whole(&v1.library.others).unwrap().iter().map(|name| &**name).filter(|name| !mine.contains(name)).collect();
    assert_eq!((others.join(" "), others.len() + mine.len()), (names.into(), v1.library.others.unwrap().it.len()));
}

// ---- damage of any kind

#[derive(Clone, Debug)]
enum Damage {
    Byte(prop::sample::Index, u8),
    Cut(prop::sample::Index),
    Gone,
    Link { leads_nowhere: bool },
    Locked,
}

fn damage() -> impl Strategy<Value = Damage> {
    prop_oneof![
        8 => (any::<prop::sample::Index>(), any::<u8>()).prop_map(|(at, byte)| Damage::Byte(at, byte)),
        // (one that is likely to say something in JSON)
        8 => (any::<prop::sample::Index>(), prop::sample::select(b"\"\\{}[],:0-ex \n".to_vec())).prop_map(|(at, byte)| Damage::Byte(at, byte)),
        4 => any::<prop::sample::Index>().prop_map(Damage::Cut),
        1 => Just(Damage::Gone),
        1 => any::<bool>().prop_map(|leads_nowhere| Damage::Link { leads_nowhere }),
        1 => Just(Damage::Locked),
    ]
}

fn leaves(value: &Value) -> usize {
    match value {
        Value::Object(map) => map.values().map(leaves).sum(),
        Value::Array(list) => list.iter().map(leaves).sum(),
        _ => 1,
    }
}

/// How many there are of everything that a user could miss.
fn count(v1: &V1) -> BTreeMap<&'static str, usize> {
    let workspace = v1.workspace.as_ref().map(|here| here.it.clone()).unwrap_or_default();
    let all_tabs = workspace.sessions.iter().map(|session| &session.tabs).chain(workspace.open_files.iter().map(|files| &files.tabs)).chain(workspace.atlas.iter().map(|atlas| &atlas.tabs));
    let jobs: Vec<_> = v1.jobs.iter().flat_map(|here| here.it.iter().filter_map(|job| Some(&job.holds.as_ref().ok()?.it))).collect();
    let states = jobs.iter().filter_map(|job| Some(&job.state.as_ref().ok()?.it));
    let outcomes = jobs.iter().flat_map(|job| job.runs.iter().flat_map(|here| here.it.iter().filter_map(|run| Some(&run.holds.as_ref().ok()?.it.outcome.as_ref().ok()?.it))));
    let settings = &workspace.settings;
    let all_notes = v1.notes.iter().flat_map(|here| {
        let notes = &here.it;
        [&notes.user, &notes.archive].into_iter().chain(notes.recall.iter().flat_map(|here| here.it.iter().map(|file| &file.holds))).flatten().flat_map(|here| &here.it)
    });
    // (what a right says is counted, too: none may go in silence)
    let stores = format!("{:?}", v1.stores);
    let entries = |of: &str| stores.matches(of).count();
    let library = format!("{:?}", v1.library);
    BTreeMap::from([
        ("rights", entries("Told(Some(")),
        ("project choices", entries("ProjectHarness {") + entries("ToolChoice {") + entries("Overlay {") + entries("Selection {") + entries("TemplateLink {") + entries("WorkspaceId {")),
        ("docks", entries("Dock {") + entries("Recipe {") + entries("Resource {")),
        ("programs", entries("Service {") + entries("PluginState {") + entries("Process {") + entries("Machine {") + entries("Device {")),
        ("library", entries("Applied {") + entries("Source {") + entries("SkillUses {") + entries("Proposal {") + entries("Rejection {")),
        ("projects", workspace.projects.len()),
        ("sessions", workspace.sessions.len()),
        ("tabs", all_tabs.map(|tabs| tabs.tabs.len()).sum()),
        ("open files", workspace.open_files.len()),
        ("Atlas", workspace.atlas.iter().count()),
        ("history", workspace.history.len()),
        ("accounts", settings.claude_accounts.len() + settings.codex_accounts.len()),
        ("settings", leaves(&self::settings(settings))),
        ("pins", workspace.sidebar.pinned_projects.len() + workspace.sidebar.pinned_sessions.len() + workspace.sidebar.hidden_projects.len()),
        ("states", states.clone().count()),
        ("what needs the user", states.clone().map(|state| state.needs_you.len() + state.opened.len() + state.handoff_open.len() + usize::from(state.paused)).sum()),
        ("runs", outcomes.clone().count()),
        ("what was handed on", outcomes.map(|outcome| outcome.handoff.len() + outcome.opened.len()).sum()),
        ("notes", v1.job_notes.iter().flat_map(|here| here.it.files.iter().filter(|note| note.holds.as_ref().is_ok_and(|here| !here.it.id.is_empty()))).count()),
        ("v1's notes", all_notes.clone().count()),
        ("what notes say of themselves", all_notes.map(|note| usize::from(note.is_locked) + usize::from(!note.project.is_empty()) + usize::from(!note.trigger.is_empty()) + note.refs.len()).sum()),
        ("what was forgotten", v1.notes.iter().flat_map(|here| here.it.forgotten.iter().map(|here| here.it.len())).sum()),
        ("timelines", v1.timelines.iter().map(|here| here.it.len()).sum()),
        ("entries of timelines", v1.timelines.iter().flat_map(|here| here.it.values().map(|timeline| timeline.entries.len() + timeline.blocks.len())).sum()),
        ("the ledger", v1.ledger.iter().map(|here| here.it.things.len() + here.it.changes.len()).sum()),
        // (of one that can't be read, `rights` says it)
        ("skills", v1.library.skills.iter().flat_map(|here| here.it.files.iter().filter(|skill| skill.holds.is_ok())).count()),
        ("plugins and services", [&v1.library.plugins, &v1.library.services].into_iter().flat_map(|of| of.iter().flat_map(|here| here.it.iter().filter(|it| it.holds.is_ok()))).count()),
        ("what was done once", v1.library.done_once.iter().map(|here| here.it.len()).sum()),
        ("adoptions", library.matches("Adoption {").count()),
        ("uses of skills", library.matches("SkillUse {").count() + v1.library.skill_uses_seen.iter().map(|here| here.it.len()).sum::<usize>()),
        ("what Antigravity knows", library.matches("Account {").count() + library.matches("Told(Some(").count()),
        ("undos", v1.ledger.iter().flat_map(|here| here.it.undos.iter().map(|here| here.it.len())).sum()),
        ("unsaved text", v1.recovery.iter().flat_map(|here| here.it.iter().filter(|entry| entry.holds.is_ok())).count()),
        ("unsaved changes", v1.recovery.iter().flat_map(|here| here.it.iter().filter_map(|entry| Some(entry.holds.as_ref().ok()?.it.revision as usize))).sum()),
    ])
}

/// All keys that nobody took up.
fn left(v1: &V1) -> BTreeSet<String> {
    let mut left: BTreeSet<_> = v1.workspace.iter().flat_map(|here| here.left.clone()).collect();
    for job in v1.jobs.iter().flat_map(|here| here.it.iter().filter_map(|job| Some((&job.name, &job.holds.as_ref().ok()?.it)))) {
        let (name, job) = job;
        left.extend(job.state.iter().flat_map(|here| here.left.iter().map(|key| format!("{name} {key}"))));
        for run in job.runs.iter().flat_map(|here| here.it.iter()) {
            left.extend(run.holds.iter().flat_map(|here| here.it.outcome.iter().flat_map(|here| here.left.iter().map(|key| format!("{name} {} {key}", run.name)))));
        }
    }
    left.extend(v1.ledger.iter().flat_map(|here| here.left.clone()));
    left.extend(v1.stores.left());
    let library = &v1.library;
    left.extend(library.antigravity.iter().flat_map(|here| here.left.clone()).chain(library.skill_uses.iter().flat_map(|here| here.left.clone())));
    left.extend(library.adoptions.iter().flat_map(|here| here.it.iter().flat_map(|entry| entry.holds.iter().flat_map(|here| here.left.clone()))));
    left.extend(v1.recovery.iter().flat_map(|here| here.it.iter().flat_map(|entry| entry.holds.iter().flat_map(|here| here.left.clone()))));
    left
}

fn damaged_at_random(cases: u32) {
    let fixture = Fixture::new("");
    let whole = fixture.read();
    assert_eq!(wrong(&whole, &fixture.says, fixture.path()), [""; 0], "so what is counted is what there is");
    let (all, known) = (count(&whole), left(&whole));
    // the files of the stores that are read
    let is_read = |path: &Path| {
        let path = path.strip_prefix(fixture.path()).unwrap().to_str().unwrap();
        ["data/workspace.json", "data/memory-timelines.db", "data/ledger.json"].contains(&path)
            || path.strip_prefix("data/").is_some_and(|path| FILES.contains(&path))
            || path.starts_with("home/deckhand/memory/") && path.ends_with(".md") && !path.contains("/daily/") && !path.ends_with("/MEMORY.md")
            || path.starts_with("data/recovery/")
            || path.starts_with("home/deckhand/skills/")
            || ["data/mods/", "data/services/"].iter().any(|start| path.starts_with(start)) && (path.ends_with(".toml") || path.ends_with(".js"))
            || path.starts_with("data/adoption-backups/") && path.ends_with("/manifest.json")
            || ["data/antigravity/accounts.json", "data/metrics/skill-usage.jsonl", "data/metrics/codex-skill-seen.txt"].contains(&path)
            || path.starts_with("home/elsewhere/jobs/")
            || path.starts_with("data/metrics/") && path.ends_with("-job-seeded")
            || path.starts_with("data/jobs/") && path.ends_with(".json") && !path.ends_with("handoff.json")
    };
    let files: Vec<_> = tree(fixture.path(), false).into_iter().filter(|(path, about)| about.0 & 0o170000 == 0o100000 && is_read(path)).map(|(path, _)| path).collect();
    assert!(files.len() > 25, "{files:?}");
    let aside = fixture.path().join("aside");
    // (the test itself changes the times of folders)
    let all_in = |top: &Path| {
        let mut tree = tree(top, true);
        tree.values_mut().filter(|about| about.0 & 0o170000 == 0o040000).for_each(|about| (about.1, about.2, about.3) = (0, 0, 0));
        tree
    };
    // (all bytes each time take three times as long)
    // (half of them on the one file that has the most)
    let file = prop_oneof![Just(None), any::<prop::sample::Index>().prop_map(Some)];
    let config = ProptestConfig { cases, failure_persistence: None, ..ProptestConfig::default() };
    proptest!(config, |(file in file, damage in damage(), looks_over_all in prop::bool::weighted(0.15))| {
        let path = file.map_or(fixture.path().join("data/workspace.json"), |file| file.get(&files).clone());
        let bytes = fs::read(&path).unwrap();
        fs::rename(&path, &aside).unwrap(); // (so its times and its number stay)
        let put = |bytes: &[u8]| fs::write(&path, bytes).unwrap();
        let is_same = match &damage {
            Damage::Byte(at, new) if !bytes.is_empty() => {
                let mut changed = bytes.clone();
                *at.get_mut(&mut changed) = *new;
                put(&changed);
                changed == bytes
            }
            Damage::Byte(..) => { put(&bytes); true }
            Damage::Cut(at) => { put(&bytes[..at.index(bytes.len() + 1)]); false }
            Damage::Gone => false,
            Damage::Link { leads_nowhere } => { symlink(if *leads_nowhere { Path::new("/nowhere/at/all") } else { &aside }, &path).unwrap(); false }
            Damage::Locked => { fs::write(&path, &bytes).unwrap(); fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap(); false }
        };
        let before = looks_over_all.then(|| all_in(fixture.path()));
        let v1 = std::panic::catch_unwind(|| fixture.read());
        let after = looks_over_all.then(|| all_in(fixture.path()));
        let _ = fs::remove_file(&path);
        fs::rename(&aside, &path).unwrap();
        let v1 = v1.expect("whatever is in a file, reading it ends with an answer");
        prop_assert!(before == after, "reading has changed something");
        let now = count(&v1);
        let fewer: Vec<_> = all.iter().filter(|(what, count)| now[*what] < **count).collect();
        // (nobody can tell that a file is gone, or that whole lines are missing at the end of a journal, of notes or of a list)
        let is_untold = match &damage {
            Damage::Gone => true,
            Damage::Cut(at) if path.extension().is_some_and(|end| ["djr", "md", "txt", "jsonl"].iter().any(|one| end == *one)) => {
                let (kept, gone) = bytes.split_at(at.index(bytes.len() + 1));
                kept.is_empty() || kept.ends_with(b"\n") || gone.starts_with(b"\n")
            }
            _ => false,
        };
        let is_said = !v1.unread().is_empty() || !left(&v1).is_subset(&known) || is_untold;
        prop_assert!(fewer.is_empty() || is_said, "{} has fewer {fewer:?} than before, in silence", path.display());
        if is_same {
            prop_assert_eq!(&v1, &whole);
        }
    });
}

#[test]
fn rewriting_a_source_with_the_same_bytes_reads_the_same_v1() {
    let fixture = Fixture::new("");
    let before = fixture.read();
    let workspace = fixture.path().join("data/workspace.json");
    let bytes = fs::read(&workspace).unwrap();
    fs::remove_file(&workspace).unwrap();
    fs::write(&workspace, &bytes).unwrap();
    assert_eq!(fixture.read(), before);
}

#[test]
fn whatever_is_damaged_nothing_is_missing_in_silence() {
    damaged_at_random(30);
}

#[test]
#[ignore = "the same for long: a hundred times as many"]
fn whatever_is_damaged_nothing_is_missing_in_silence_at_length() {
    damaged_at_random(3000);
}
