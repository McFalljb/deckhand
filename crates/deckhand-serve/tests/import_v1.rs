//! The import from v1's data. `tests/import-v1/make.py` makes the data, whole and broken in every way it knows, and says what is
//! right: it works that out from a description, and never from the files.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use deckhand_os::places::Folders;
use deckhand_serve::import_v1::Places;
use deckhand_serve::import_v1::read::jobs::{Outcome, State};
use deckhand_serve::import_v1::read::workspace::{Agent, Pane, Panes, Settings, TabKind, Tabs, Workspace};
use deckhand_serve::import_v1::read::{Entry, Found, Not, V1, read};
use proptest::prelude::*;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

// ---- the fixture

struct Fixture {
    folder: tempfile::TempDir,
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
        let says = serde_json::from_slice(&fs::read(folder.path().join("expected.json")).unwrap()).unwrap();
        fs::create_dir(folder.path().join("copies")).unwrap();
        Self { folder, says }
    }
    fn path(&self) -> &Path {
        self.folder.path()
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

fn of_workspace(it: &Workspace) -> Value {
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

/// The faults in what was read of one variant.
fn wrong(v1: &V1, says: &Value, root: &Path) -> Vec<String> {
    let want = &says["expected"];
    let mut wrong = vec![];
    // what is wanted under each key of `found`, and `unreadable` only of what isn't whole
    let same = |what: &str, found: &Value, want: &Value, is_whole: bool| {
        let mut wrong = vec![];
        for (key, found) in found.as_object().unwrap() {
            let want = &want[key];
            let has_gone = want == GONE || want.as_object().is_some_and(|want| want.values().any(|want| want == GONE));
            let is_right = if has_gone { !is_whole } else { filled(found.clone()) == filled(want.clone()) || (found.is_null() && want.is_null()) };
            if !is_right {
                wrong.push(format!("{what} {key} is {found}, and has to be {want}"));
            }
        }
        wrong
    };
    let unread = v1.unread();
    if want["import"] == "goes on" {
        match &v1.workspace {
            Ok(here) => wrong.extend(same("the workspace's", &of_workspace(&here.it), want, here.lost.is_empty())),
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
        entries(&v1.jobs).into_iter().flat_map(|job| job.holds.unwrap().it.runs.map(|here| here.it).unwrap_or_default()).map(|run| whole(&run.holds.unwrap().it.outcome).map(|it| it.cost)).collect();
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
    let without: Vec<_> = entries(&v1.jobs).into_iter().map(|job| job.name).filter(|id| !ids.contains(id) && *id != "memory-nap-drainer").collect();
    for (what, found, want) in
        [("what jobs cost", spent, &want["spent"]), ("the jobs with a note", json!(ids), &json!(known)), ("the job without one", json!(without), &json!([want["job_without_note"]]))]
    {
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
                let now = fs::read(&here.it.of.path).map(|now| Sha256::digest(now).iter().map(|byte| format!("{byte:02x}")).collect::<String>());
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
    if says["variant"].is_null() && !unread.is_empty() {
        wrong.push(format!("everything can be read, and it says {unread:?}"));
    }
    wrong.extend(named(v1, says, root));
    wrong
}

/// What a report has to name, of the stores that are read so far.
fn named(v1: &V1, says: &Value, _: &Path) -> Vec<String> {
    const STORES: [&str; 3] = ["workspace.json", "recovery/", "jobs/"];
    let unread = v1.unread();
    let aside = v1.workspaces_aside.iter().flat_map(|here| here.it.iter().map(|aside| aside.file.name.clone())).collect::<Vec<_>>();
    let names = says["report_names"].as_array().map(|names| names.iter().filter_map(Value::as_str)).into_iter().flatten();
    names
        .filter(|name| STORES.iter().any(|store| name.starts_with(store)) && !unread.iter().any(|lost| lost.what.starts_with(name)) && !aside.iter().any(|aside| aside == name))
        .map(|name| format!("nobody names {name}, only {unread:?}"))
        .collect()
}

#[test]
fn every_variant_says_what_it_is_and_reading_changes_nothing() {
    let list = String::from_utf8(make(&["--list"])).unwrap();
    let mut variants: Vec<_> = list.lines().filter(|line| !line.starts_with(' ')).map(|line| line.split_once(':').unwrap().0).collect();
    assert!(variants.len() > 180);
    variants.push(""); // the whole one
    let (next, faults) = (AtomicUsize::new(0), Mutex::new(vec![]));
    std::thread::scope(|threads| {
        for _ in 0..4 {
            threads.spawn(|| {
                while let Some(variant) = variants.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let fixture = Fixture::new(variant);
                    let before = tree(fixture.path(), true);
                    let v1 = fixture.read();
                    let mut wrong = wrong(&v1, &fixture.says, fixture.path());
                    let after = tree(fixture.path(), true);
                    wrong.extend(before.keys().chain(after.keys()).filter(|path| before.get(*path) != after.get(*path)).map(|path| format!("{} was changed", path.display())));
                    faults.lock().unwrap().extend(wrong.into_iter().map(|wrong| format!("{variant}: {wrong}")));
                }
            });
        }
    });
    let faults = faults.into_inner().unwrap();
    assert!(faults.is_empty(), "{}", faults.join("\n"));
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
    BTreeMap::from([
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
    left.extend(v1.recovery.iter().flat_map(|here| here.it.iter().flat_map(|entry| entry.holds.iter().flat_map(|here| here.left.clone()))));
    left
}

fn damaged_at_random(cases: u32) {
    let fixture = Fixture::new("");
    let whole = fixture.read();
    let (all, known) = (count(&whole), left(&whole));
    // the files of the stores that are read
    let is_read = |path: &Path| {
        let path = path.strip_prefix(fixture.path()).unwrap().to_str().unwrap();
        path == "data/workspace.json"
            || path.starts_with("data/recovery/")
            || path.starts_with("home/elsewhere/jobs/")
            || path.starts_with("data/jobs/") && path.ends_with(".json") && !path.ends_with("handoff.json")
    };
    let files: Vec<_> = tree(fixture.path(), false).into_iter().filter(|(path, about)| about.0 & 0o170000 == 0o100000 && is_read(path)).map(|(path, _)| path).collect();
    assert!(files.len() > 25, "{files:?}");
    let aside = fixture.path().join("aside");
    // (the test itself changes the times of folders)
    let files_in = |top: &Path| tree(top, false).into_iter().filter(|(_, about)| about.0 & 0o170000 != 0o040000).collect::<Tree>();
    let before = files_in(fixture.path());
    // (half of them on the one file that has the most)
    let file = prop_oneof![Just(None), any::<prop::sample::Index>().prop_map(Some)];
    let config = ProptestConfig { cases, failure_persistence: None, ..ProptestConfig::default() };
    proptest!(config, |(file in file, damage in damage(), looks_over_all in prop::bool::weighted(0.1))| {
        let path = file.map_or(fixture.path().join("data/workspace.json"), |file| file.get(&files).clone());
        let bytes = fs::read(&path).unwrap();
        fs::rename(&path, &aside).unwrap(); // (so its times and its number stay)
        let is_same = match &damage {
            Damage::Byte(at, new) if !bytes.is_empty() => {
                let mut changed = bytes.clone();
                *at.get_mut(&mut changed) = *new;
                fs::write(&path, &changed).unwrap();
                changed == bytes
            }
            Damage::Byte(..) => { fs::write(&path, &bytes).unwrap(); true }
            Damage::Cut(at) => { fs::write(&path, &bytes[..at.index(bytes.len() + 1)]).unwrap(); false }
            Damage::Gone => false,
            Damage::Link { leads_nowhere } => { symlink(if *leads_nowhere { Path::new("/nowhere/at/all") } else { &aside }, &path).unwrap(); false }
            Damage::Locked => { fs::write(&path, &bytes).unwrap(); fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap(); false }
        };
        let v1 = std::panic::catch_unwind(|| fixture.read());
        let after = looks_over_all.then(|| files_in(fixture.path())); // (it takes longer than all the rest)
        let _ = fs::remove_file(&path);
        fs::rename(&aside, &path).unwrap();
        let v1 = v1.expect("whatever is in a file, reading it ends with an answer");
        if let Some(after) = after {
            let is_same = after.iter().all(|(there, about)| before.get(there) == Some(about) || *there == path || *there == aside);
            prop_assert!(is_same && after.len() + usize::from(!after.contains_key(&path)) == before.len() + 1, "reading has changed something");
        }
        let now = count(&v1);
        let fewer: Vec<_> = all.iter().filter(|(what, count)| now[*what] < **count).collect();
        // (nobody can tell that a file is gone, or that whole lines are missing at the end of a journal)
        let is_untold = match &damage {
            Damage::Gone => true,
            Damage::Cut(at) if path.extension().is_some_and(|end| end == "djr") => {
                let (kept, gone) = bytes.split_at(at.index(bytes.len() + 1));
                kept.ends_with(b"\n") || gone.starts_with(b"\n")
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
fn whatever_is_damaged_nothing_is_missing_in_silence() {
    damaged_at_random(2_000);
}

#[test]
#[ignore = "a minute or more"]
fn whatever_is_damaged_nothing_is_missing_in_silence_at_length() {
    damaged_at_random(50_000);
}
