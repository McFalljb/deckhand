//! v1's rules that the made-up data folder (`tests/import-v1`) has no case for.

use std::fs;
use std::path::Path;

use deckhand_files::read::Links;
use serde_json::{Value, json};

use super::database::{COPY, Database};
use super::fields::Told;
use super::jobs::{Run, State};
use super::ledger::{self, Member, Phase, Undo};
use super::library::{self, Approvals, Status};
use super::recovery::Unsaved;
use super::stores::{self, Mode, Stores};
use super::workspace::{Agent, Removed, TabKind, Tabs, Workspace};
use super::{Found, Here, MIB, Not, Unread, bytes_while, each, here, jobs, notes, recovery, timelines, workspace};

fn read(saved: Value) -> Found<Workspace> {
    let folder = tempfile::tempdir().unwrap();
    let mut saved = saved;
    saved["v"] = json!(1);
    fs::write(folder.path().join(workspace::FILE), saved.to_string()).unwrap();
    here(|at| workspace::read(&folder.path().join(workspace::FILE), Path::new("/home/ada"), at))
}
fn whole(saved: Value) -> Workspace {
    let Here { it, lost, left } = read(saved).unwrap();
    assert!(lost.is_empty() && left.is_empty(), "{lost:?} {left:?}");
    it
}
fn lost<T>(found: &Found<T>) -> Vec<&str> {
    found.as_ref().unwrap_or_else(|why| panic!("{why:?}")).lost.iter().map(|lost| &*lost.what).collect()
}
fn places(tabs: &Tabs) -> Vec<(usize, Option<usize>, bool)> {
    tabs.tabs.iter().map(|tab| (tab.place, tab.pane, tab.is_shown)).collect()
}

#[test]
fn a_file_that_changes_meanwhile_is_neither_the_old_nor_the_new_one() {
    let folder = tempfile::tempdir().unwrap();
    let (file, other) = (folder.path().join("a.json"), folder.path().join("b.json"));
    let read = |meanwhile: &dyn Fn()| {
        fs::write(&file, "{}").unwrap();
        fs::write(&other, "{}").unwrap();
        bytes_while(&file, Links::Follow, MIB, meanwhile)
    };
    assert_eq!(read(&|| {}), Ok(b"{}".to_vec()));
    assert_eq!(read(&|| fs::write(&file, r#"{"a":1}"#).unwrap()), Err(Not::Unchanged));
    // (as v1 saves: the open one stays as it was)
    assert_eq!(read(&|| fs::rename(&other, &file).unwrap()), Err(Not::Unchanged));
    assert_eq!(read(&|| fs::remove_file(&file).unwrap()), Err(Not::Unchanged));
    fs::remove_file(&other).unwrap();
    assert_eq!(bytes_while(&other, Links::Follow, MIB, || {}), Err(Not::Missing));
    // one that has grown too large has changed, and isn't one that always was
    fs::write(&file, "{}").unwrap();
    assert_eq!(bytes_while(&file, Links::Follow, 2, || fs::write(&file, "{ }").unwrap()), Err(Not::Unchanged));
    assert!(matches!(bytes_while(&file, Links::Follow, 2, || {}), Err(Not::Readable(_))));
    // the time of a spare is that of the file behind a link
    fs::File::open(&file).unwrap().set_modified(std::time::UNIX_EPOCH).unwrap();
    std::os::unix::fs::symlink(&file, folder.path().join("workspace.json.bad-2")).unwrap();
    assert_eq!(workspace::aside(folder.path(), folder.path()).unwrap().it[0].written, Some(std::time::UNIX_EPOCH));
    // nor has a folder anything of its own while its files come and go. Those that nobody asked for may
    let list = |meanwhile: &dyn Fn()| {
        fs::write(&other, "{}").unwrap();
        each(folder.path(), |name| name.ends_with(".json"), |file, _| bytes_while(file, Links::Follow, MIB, meanwhile)).map(|here| here.it.len())
    };
    assert_eq!((list(&|| fs::write(folder.path().join("c.new"), "").unwrap()), list(&|| fs::remove_file(&other).unwrap_or(()))), (Ok(2), Err(Not::Unchanged)));
    assert_eq!(list(&|| fs::write(folder.path().join("c.json"), "").unwrap()), Err(Not::Unchanged));
}

#[test]
fn what_an_older_v1_wrote_means_what_it_means_to_the_last_one() {
    // `notes_dir` without `chats_dir`: chats were in ~/Chats, and stay there
    let old = whole(json!({"settings": {"notes_dir": "/main", "learning_paused": true, "atlas_learns": true, "bell": {"finished": false, "sound": {"finished": "pop"}}}})).settings;
    assert_eq!((&*old.home_dir, &*old.folders.chats, old.atlas_learns), ("/main", "/home/ada/Chats", Some(false)));
    // a group that was off had no banner, and the sound that somebody chose
    assert_eq!((json!(old.bell.macos), json!(old.bell.sound)), (json!({"finished": "never"}), json!({"finished": "pop"})));

    let bell = whole(json!({"settings": {"bell": {"os": false, "jobs": false, "macos": {"waiting": "always"}}}})).settings.bell;
    assert_eq!((json!(bell.macos), bell.sound.len()), (json!({"finished": "never", "waiting": "always", "errors": "never", "jobs": "never"}), 0));
    let gone = read(json!({"settings": {"forgotten_projects": ["/old", {"cwd": "/new", "name": " New ", "added": true}, "old", {"cwd": "/old", "name": "Again"}]}}));
    assert_eq!(lost(&gone), ["settings.forgotten_projects<2>"]);
    let gone: Vec<_> = gone.unwrap().it.settings.forgotten_projects.into_iter().map(|Removed(it)| (it.cwd, it.name, it.by_hand)).collect();
    assert_eq!(gone, [("/old".into(), String::new(), false), ("/new".into(), "New".into(), true)]);

    let of = |settings: Value| whole(json!({"settings": settings})).settings.folders.chats;
    assert!(of(json!({"home_dir": "/main/", "chats_dir": "/main/chats"})).is_empty(), "it is where chats are anyway");
    assert_eq!(of(json!({"home_dir": "/main", "chats_dir": "/old", "folders": {"chats": "/new"}})), "/new");
}

#[test]
fn a_tab_that_cant_be_read_moves_no_other() {
    let saved = json!({"open_sessions": [null, {
        "agent": "claude", "claude_session_id": "a", "cwd": "/work", "project": "/work", "active_tab": 3,
        "tabs": [{"kind": "codex", "claude_session_id": "a", "account": "/second"}, null, {"kind": "a later one"}, {"kind": "shell", "cwd": "/work"}, {"kind": "editor", "path": "/work/x"}, {"kind": "markdown", "path": "/work/y"}, {"kind": "markdown", "path": "/work/z", "ide": true}],
        "panes": {"tree": {"split": "right", "ratio": 0.001, "a": {"pane": 1}, "b": {"pane": 0}}, "tab_pane": [0, 0, 1, 1, 1, 9, 0], "active": [0, 3], "focused": 8},
        "ide_panes": {"tree": {"pane": 0}, "tab_pane": [0, 0, 0, 0, 0, 0, 0], "active": [6]}
    }], "current_session": 1, "settings": {"jobs_paused": null, "job_limits": {"day": null, "week": "a lot"}}});
    let found = read(saved);
    assert_eq!(lost(&found), ["open_sessions[0]", "open_sessions[1].tabs[1]", "settings.jobs_paused", "settings.job_limits.day", "settings.job_limits.week", "open_sessions[1].tabs[2]"]);
    let it = found.unwrap().it;
    let session = &it.sessions[0];
    assert_eq!((session.agent, it.current.as_deref(), session.tabs.active), (Agent::Codex, Some("a"), 3), "`claude` stands for every agent but Pi");
    // files are in the panes of the files, but for a preview that wasn't opened there
    assert_eq!(places(&session.tabs), [(0, Some(0), true), (3, Some(1), true), (4, Some(0), false), (5, None, false), (6, Some(0), true)]);
    let panes = session.tabs.panes.as_ref().unwrap();
    assert_eq!((panes.focused, format!("{:?}", panes.tree).contains("0.05")), (1, true), "the first pane, as nobody has the one that is named");
}

#[test]
fn panes_that_are_none_are_one() {
    let leaf = |pane: u32| json!({"pane": pane});
    let split = |a: Value, b: Value| json!({"split": "down", "ratio": 0.5, "a": a, "b": b});
    let nine = (1..9).fold(leaf(0), |tree, pane| split(tree, leaf(pane)));
    for tree in [json!(1), leaf(1), split(leaf(0), leaf(0)), split(leaf(0), leaf(2)), json!({"split": "left", "ratio": 0.5, "a": leaf(0), "b": leaf(1)}), nine] {
        let found = read(json!({"home": {"pi_session_id": "h", "tabs": [{"kind": "pi"}, {"kind": "editor", "path": "/x"}], "panes": {"tree": tree, "tab_pane": [0, 0], "active": [1]}}}));
        assert_eq!(lost(&found), ["home.panes"]);
        let atlas = found.unwrap().it.atlas.unwrap();
        assert_eq!((atlas.tabs.panes, atlas.tabs.tabs.len()), (None, 2));
    }
    // before files had panes of their own, they were in those of the session
    let old = whole(
        json!({"open_sessions": [{"pi_session_id": "a", "cwd": "/w", "tabs": [{"kind": "pi"}, {"kind": "editor", "path": "/x"}], "panes": {"tree": split(leaf(0), leaf(1)), "tab_pane": [0, 1], "active": [0, 1]}}]}),
    );
    assert_eq!((places(&old.sessions[0].tabs), &old.sessions[0].tabs.file_panes), (vec![(0, Some(0), true), (1, Some(1), true)], &None));
}

#[test]
fn a_project_folder_that_is_open_alone_and_atlas_being_moved_are_kept() {
    let it = whole(json!({
        "files_sessions": [{"project": "/p", "current": true, "tabs": [{"kind": "editor", "path": "/p/a"}, {"kind": "editor", "path": "/p/b"}], "active_tab": 1,
            "ide_panes": {"tree": {"split": "right", "ratio": 0.5, "a": {"pane": 0}, "b": {"pane": 1}}, "tab_pane": [0, 1], "active": [0, 1], "focused": 1}}],
        "files": {"folder_sessions": [{"folder": "/away", "tabs": [{"kind": "markdown", "path": "/away/x"}]}], "recent_folders": ["/away"]},
        "home": {"pi_session_id": "", "fork_from": "/data/home/old.jsonl", "held": 7}
    }));
    let [project, folder] = &it.open_files[..] else { panic!("{:?}", it.open_files) };
    assert_eq!((project.is_project, project.is_current, places(&project.tabs)), (true, true, vec![(0, Some(0), true), (1, Some(1), true)]));
    assert_eq!((&*folder.folder, folder.is_project, &folder.tabs.tabs[0].kind), ("/away", false, &TabKind::Markdown { path: "/away/x".into(), is_in_ide: false }));
    let atlas = it.atlas.unwrap();
    assert_eq!(atlas.from.as_deref(), Some("/data/home/old.jsonl"), "the only copy of that conversation");
    assert_eq!(atlas.tabs.tabs.iter().map(|tab| tab.held).collect::<Vec<_>>(), [Some(7)], "its terminal may still run, also if it is its only tab");
    // if Atlas's own tab can't be read, no other gets its terminal
    let tabs = read(json!({"home": {"pi_session_id": "h", "held": 7, "tabs": [{"kind": "a later one"}, {"kind": "shell"}]}})).unwrap().it.atlas.unwrap().tabs.tabs;
    assert_eq!(tabs.iter().map(|tab| (tab.held, matches!(tab.kind, TabKind::Agent { agent: Agent::Pi, .. }))).collect::<Vec<_>>(), [(Some(7), true), (None, false)]);
}

#[test]
fn a_key_that_is_there_twice_is_an_error_and_one_that_nobody_knows_has_a_name() {
    let folder = tempfile::tempdir().unwrap();
    let of = |text: &str| {
        fs::write(folder.path().join(workspace::FILE), text).unwrap();
        here(|at| workspace::read(&folder.path().join(workspace::FILE), Path::new("/home/ada"), at))
    };
    assert!(matches!(of(r#"{"v":1,"projects":[{"cwd":"/a"}],"projects":[]}"#), Err(Not::Readable(why)) if why.contains("twice")));
    assert_eq!(of(r#"{"v":1,"projects":[{"cwd":"/a","cwt":"/b"}],"x":{"y":1}}"#).unwrap().left, ["projects[0].cwt", "x"]);
    assert!(matches!(of(r#"{"projects":[]}"#), Err(Not::Readable(why)) if why.contains("version")));
    assert!(matches!(of(r#"{"version":1,"projects":[]}"#), Err(Not::Readable(why)) if why.contains("version")));
    assert_eq!(of(r#"{"v":1,"version":1}"#).unwrap().left, ["version"]);
    assert!(matches!(of("[]"), Err(Not::Readable(_))));
}

fn journal(records: &[Value]) -> Vec<u8> {
    let mut text = json!({"v": 1, "path": "/x", "base_sha256": "0"}).to_string() + "\n";
    for record in records {
        let record = record.to_string();
        let body = record.strip_suffix('}').unwrap();
        // (another program's sum of the same bytes: gzip ends with it)
        let mut sum = std::process::Command::new("python3").args(["-c", "import sys,zlib;print(zlib.crc32(sys.argv[1].encode()))", body]).output().unwrap().stdout;
        sum.pop();
        text += &format!("{body},\"crc\":{}}}\n", String::from_utf8(sum).unwrap());
    }
    text.into()
}

#[test]
fn unsaved_text_has_every_change_that_was_written_down_whole() {
    let folder = tempfile::tempdir().unwrap();
    fs::create_dir(folder.path().join("recovery")).unwrap();
    let of = |records: &[Value]| -> Found<Unsaved> {
        fs::write(folder.path().join("recovery/a.djr"), journal(records)).unwrap();
        recovery::read(folder.path()).unwrap().it.remove(0).holds
    };
    let text = |found: &Found<Unsaved>| found.as_ref().map(|here| (here.it.text.clone(), here.it.revision, here.lost.len())).ok();
    let snap = json!({"rev": 1, "snap": "0123456789"});
    // all places are in the text before the change
    assert_eq!(text(&of(&[snap.clone(), json!({"rev": 2, "ops": [[1, 2, "ab c"], [3, 0, "-"], [8, 2, ""]]})])), Some(("0ab c-34567".into(), 2, 0)));
    // a change that can't be made ends it, and what was before it stays
    for bad in [json!([[5, 1, ""], [2, 1, ""]]), json!([[1, 3, ""], [2, 1, ""]]), json!([[9, 2, ""]]), json!([[-1, 0, "x"]]), json!([[1, 0]]), json!([[u64::MAX, 2, ""]]), json!(["x"])] {
        assert_eq!(text(&of(&[snap.clone(), json!({"rev": 2, "ops": bad}), json!({"rev": 3, "ops": []})])), Some(("0123456789".into(), 1, 1)), "{bad}");
    }
    assert_eq!(text(&of(&[json!({"rev": 1, "snap": "ø"}), json!({"rev": 2, "ops": [[1, 0, "x"]]})])), Some(("ø".into(), 1, 1)), "in the middle of a letter");
    // one that is whole, but for its sum: neither it nor the right one behind it counts
    let file = journal(&[snap.clone(), json!({"rev": 2, "ops": [[0, 0, "whole"]]}), json!({"rev": 3, "ops": [[0, 0, "later"]]})]);
    fs::write(folder.path().join("recovery/a.djr"), String::from_utf8(file).unwrap().replace("whole", "Whole")).unwrap();
    assert_eq!(text(&recovery::read(folder.path()).unwrap().it.remove(0).holds), Some(("0123456789".into(), 1, 1)));
    // without a whole text there is nothing to change
    assert_eq!(text(&of(&[json!({"rev": 2, "ops": [[0, 0, "x"]]})])), None);
    assert_eq!(text(&of(&[])), None);
}

#[test]
fn an_item_that_was_handed_on_is_known_by_its_key_in_small_letters() {
    let folder = tempfile::tempdir().unwrap();
    fs::create_dir_all(folder.path().join("jobs/a")).unwrap();
    fs::write(folder.path().join("jobs/a/state.json"), r#"{"handoff_open":{"CVE-1":"x","cve-1":"y","Cve-2":"z"},"last_at":5,"failures":"3"}"#).unwrap();
    let all = jobs::read(folder.path()).unwrap().it;
    let state: &Found<State> = &all[0].holds.as_ref().unwrap().it.state;
    assert_eq!(lost(state), ["failures", "handoff_open.cve-1"]);
    let state = &state.as_ref().unwrap().it;
    assert_eq!((state.last_at, state.handoff_open.keys().map(String::as_str).collect::<Vec<_>>()), (5, vec!["cve-1", "cve-2"]));
}

#[test]
fn a_run_says_what_nobody_knows_of_it_and_keeps_the_rest() {
    let folder = tempfile::tempdir().unwrap();
    let run = folder.path().join("jobs/a/runs/1");
    fs::create_dir_all(&run).unwrap();
    fs::write(run.join("handoff"), "no folder").unwrap();
    let of = |meta: Value| {
        fs::write(run.join("meta.json"), meta.to_string()).unwrap();
        let mut unread = vec![];
        let found = jobs::read(folder.path());
        found.unread("", &mut unread);
        let Run { outcome, files, .. } = found.unwrap().it.remove(0).holds.unwrap().it.runs.unwrap().it.remove(0).holds.unwrap().it;
        (outcome.map(|here| (here.it.cost, here.it.ended, here.it.read)), files.len(), unread.into_iter().map(|lost| lost.what.replace("/a/runs/1/", "")).collect::<Vec<_>>())
    };
    assert_eq!(of(json!({"v": 1, "cost": 0.0, "ended": 42, "read": false})), (Ok((Some(0.0), Some(42), Some(false))), 2, vec!["handoff".into()]));
    assert_eq!(of(json!({"ended": 42})), (Ok((None, Some(42), Some(true))), 2, vec!["meta.json: cost".into(), "handoff".into()]), "it isn't free, and v1 counts it as read");
    assert_eq!(of(json!({"cost": "1", "ended": null})), (Ok((None, None, Some(true))), 2, vec!["meta.json: ended".into(), "meta.json: cost".into(), "handoff".into()]));
}

#[test]
fn what_is_said_of_a_loss_has_nothing_of_the_users_in_it() {
    let (folder, secret) = (tempfile::tempdir().unwrap(), ["made", "up"].concat());
    let put = |name: &str, text: String| fs::write(folder.path().join(name), text).unwrap();
    fs::create_dir_all(folder.path().join("jobs/a")).unwrap();
    put(workspace::FILE, json!({"v": secret}).to_string());
    put("jobs/a/state.json", json!({"handoff_open": {"ITEM": secret, "item": secret}}).to_string());
    put("a.md", format!("---\n{secret} it is: x\n---\n"));
    put("b.md", "---\nid: [a]\nenabled: [true]\n---\n".into());
    put("USER.md", format!("- [{secret}:/ x] y <!-- ^mem_0a1b2c3d -->"));
    let mut unread = vec![];
    here(|at| workspace::read(&folder.path().join(workspace::FILE), folder.path(), at)).unread("", &mut unread);
    jobs::read(folder.path()).unread("", &mut unread);
    let job_notes = jobs::notes(folder.path()).unwrap().it.files;
    assert_eq!(lost(&job_notes[2].holds).len(), 2, "a list is no id, nor is it on or off");
    job_notes.unread("", &mut unread);
    notes::read(folder.path()).unread("", &mut unread);
    let main = read(json!({"settings": {"home_dir": format!("/{secret}")}}));
    unread.extend(super::part_of_main_folder(&main, "memory", None).err().map(|why| super::Lost { what: String::new(), why: format!("{why:?}") }));
    assert!(unread.len() > 9 && unread.iter().all(|lost| !lost.why.contains(&secret)), "{unread:?}");
}

#[test]
fn a_folder_that_cant_be_listed_isnt_empty() {
    use std::os::unix::fs::PermissionsExt;
    let folder = tempfile::tempdir().unwrap();
    let inner = folder.path().join("runs");
    let list = || each(&inner, |_| true, |_, _| Ok(()));
    assert_eq!(list(), Err(Not::Missing));
    fs::create_dir(&inner).unwrap();
    assert_eq!(list().unwrap().it, []);
    fs::set_permissions(&inner, fs::Permissions::from_mode(0o000)).unwrap();
    assert!(matches!(list(), Err(Not::Readable(_))));
    fs::set_permissions(&inner, fs::Permissions::from_mode(0o700)).unwrap();

    // a job, a run and a whole folder on a disk that is away, beside a file that is no job
    let nowhere = |at: &str| std::os::unix::fs::symlink("/nowhere/at/all", folder.path().join(at)).unwrap();
    fs::create_dir_all(folder.path().join("jobs/a/runs")).unwrap();
    fs::write(folder.path().join("jobs/a file"), "").unwrap();
    ["jobs/b", "jobs/a/runs/1", "recovery"].into_iter().for_each(nowhere);
    let mut unread = vec![];
    jobs::read(folder.path()).unread("jobs", &mut unread);
    recovery::read(folder.path()).unread("recovery", &mut unread);
    assert_eq!(unread.iter().map(|lost| &*lost.what).collect::<Vec<_>>(), ["jobs/a/runs/1", "jobs/b", "recovery"]);
}

#[test]
fn a_folder_that_is_a_link_is_none_of_v1s_and_what_lies_there_has_a_name() {
    let folder = tempfile::tempdir().unwrap();
    let main = folder.path().join("main");
    let link = |to: &str, at: &str| std::os::unix::fs::symlink(folder.path().join(to), folder.path().join(at)).unwrap();
    fs::create_dir_all(main.join("memory/recall/older.md")).unwrap();
    for name in ["FACT.MD", "notes.txt", "older.md/fact.md"] {
        fs::write(main.join("memory/recall").join(name), "").unwrap();
    }
    link("main", "main link");
    // (the main folder may be one)
    let recall = notes::read(&folder.path().join("main link/memory")).unwrap().it.recall.unwrap();
    assert_eq!((recall.it.iter().map(|file| &*file.name).collect::<Vec<_>>(), recall.left), (vec!["FACT.MD"], vec!["notes.txt".into(), "older.md".into()]));
    fs::create_dir_all(folder.path().join("second/memory")).unwrap();
    link("main/memory/recall", "second/memory/recall");
    let notes = notes::read(&folder.path().join("second/memory")).unwrap().it;
    assert!(matches!(notes.recall, Err(Not::Readable(_))), "{notes:?}");
    link("main/memory", "memory");
    assert!(matches!(notes::read(&folder.path().join("memory")), Err(Not::Readable(_))), "neither no notes nor nothing that was forgotten");

    // the setting for this one names a second folder, and doesn't say where the notes are
    let workspace = read(json!({"settings": {"home_dir": main, "folders": {"memory": 7, "jobs": 7}}}));
    assert_eq!(lost(&workspace).len(), 2);
    assert_eq!(super::part_of_main_folder(&workspace, "memory", None), Ok(main.join("memory")));
    assert!(super::part_of_main_folder(&workspace, "jobs", Some(|folders| &folders.jobs)).is_err());

    // one whose name isn't text, and that came meanwhile (a Mac makes none)
    use std::os::unix::ffi::OsStrExt;
    let odd = main.join(std::ffi::OsStr::from_bytes(b"\xff.md"));
    let mut can_be = false;
    let found = here(|at| super::unchanged(&main, |_| true, at, |_| can_be = fs::write(&odd, "").is_ok()));
    assert_eq!(found.is_err(), can_be);
}

/// What v1 would say of a text, or nobody can tell, with this in `FORGOTTEN.md`.
fn is_forgotten(file: &[u8], text: &str, id: Option<&str>) -> Option<bool> {
    let folder = tempfile::tempdir().unwrap();
    fs::write(folder.path().join("FORGOTTEN.md"), file).unwrap();
    notes::read(folder.path()).unwrap().it.is_forgotten(text, id).ok()
}

#[test]
fn what_is_forgotten_is_known_as_v1_knows_it() {
    const ID: &str = "mem_0a1b2c3d";
    let line = "- the well is dry. (2026-12-26, ^mem_0a1b2c3d)\n";
    let is = |file: &str, text: &str| is_forgotten(file.as_bytes(), text, None);
    // the bullet, white space, letters and the date make no difference, and it counts inside a longer text
    for text in ["The well is dry.", "- The  WELL\tis\u{a0}dry. ", "Ada says the well is dry. Since May."] {
        assert_eq!(is(line, text), Some(true), "{text}");
    }
    assert_eq!(is(line, "The well is deep."), Some(false));
    assert_eq!(is_forgotten(line.as_bytes(), "another text by now", Some(ID)), Some(true), "and the note is known by its id");
    // what the user wrote there: no date, another thing in brackets, and one too short to be looked for inside others
    assert_eq!(is("The well (the old one)\n", "the WELL (the old one)"), Some(true));
    assert_eq!((is("- a well\n", "a well"), is("- a well\n", "there is a well"), is("- ab\n", "ab")), (Some(true), Some(false), Some(false)));
    assert_eq!((is("- a wells\n", "there are a wells"), is("- the well\n", "in the wells")), (Some(false), Some(true)), "seven bytes and eight");
    // it can name another note. Only a whole end in the middle is one of two lines
    let named = "- as ^mem_0a1b2c3e (see there) says, the well is dry. (2026-12-26, ^mem_0a1b2c3d)\n";
    assert_eq!((is(named, "The door is open."), is(named, "As ^mem_0a1b2c3e (see there) says, the well is dry.")), (Some(false), Some(true)));
    assert_eq!(is(&["- the well (the old one) (2026-12-26, ^mem_0a1b2c3e) ", line].concat(), "The door is open."), None);
    assert_eq!(is("# What isn't to be saved\n\n- the well\n", "what isn't to be saved"), Some(false));

    // whatever isn't whole: nobody can tell, unless another line says it. It is never `false`
    let two = [line, line].concat();
    for (place, byte) in [(46, b' '), (20, b'\n'), (0, b'#'), (45, b']'), (34, b'x'), (24, 0xff)] {
        let mut file = two.clone().into_bytes();
        file[place] = byte;
        assert_eq!((is_forgotten(&file, "The well is dry.", Some(ID)), is_forgotten(&file, "The door is open.", None)), (Some(true), None), "{place}");
        assert_ne!(is_forgotten(&file[..line.len()], "The well is dry.", Some(ID)), Some(false), "{place}");
    }
    assert_eq!((is(&line[..30], "The door is open."), is("", "The door is open.")), (None, None));

    let folder = tempfile::tempdir().unwrap();
    let read = || notes::read(folder.path()).unwrap().it.is_forgotten("The well is dry.", None).ok();
    assert_eq!(read(), Some(false), "without a file there is nothing that was forgotten");
    std::os::unix::fs::symlink("/nowhere/at/all", folder.path().join("FORGOTTEN.md")).unwrap();
    assert_eq!(read(), None);
}

#[test]
fn a_line_that_is_no_note_is_named_and_costs_no_other() {
    let folder = tempfile::tempdir().unwrap();
    let good = "- [kind:fact v:2 src:user locked project:x refs:sess_0a,sess_0b#1-2] A [1] text. <!-- ^mem_0a1b2c3d --> (superseded by ^mem_0a1b2c3e on 2026-12-26)";
    let file = [
        good,
        "",
        "- by hand",
        &format!("{good}{good}"),
        &good.replace("mem_0a", "mem_0A"),
        &good.replace("v:2", "v:0"),
        &good.replace("locked", "locket"),
        &good.replace("user locked", "use] locked"),
        &good.replace("user locked project", "user,locked,project"),
        &good.replace(",sess", "xsess"),
        &good.replace("kind:fact", "kind:fac"),
        &good.replace("src:user", "src:usr"),
        &good.replace("project:x", "trigger:err_sig"),
        &good.replace("project:x", "trigger:sig=x"),
        &good.replace("A [1] text.", ""),
        &good.replace("project:x", "trigger:op_class=x refs:sess_0c"),
    ]
    .join("\r\n");
    fs::write(folder.path().join("USER.md"), file).unwrap();
    let found = notes::read(folder.path()).unwrap().it.user;
    assert_eq!(lost(&found), ["line 3", "line 4", "line 5", "line 6", "line 7", "line 8", "line 8", "line 9", "line 10", "line 11", "line 12", "line 13", "line 14", "line 15"]);
    let all = found.unwrap().it;
    assert_eq!(
        all.iter().map(|note| (note.line, note.version, note.is_locked)).collect::<Vec<_>>(),
        [(1, 2, true), (6, 1, true), (7, 2, false), (8, 2, false), (9, 2, false), (10, 2, true), (11, 2, true), (12, 2, true), (13, 2, true), (14, 2, true), (15, 2, true), (16, 2, true)]
    );
    assert_eq!((&*all[0].text, &*all[0].end, all[0].refs.len()), ("A [1] text.", "(superseded by ^mem_0a1b2c3e on 2026-12-26)", 2));
    assert_eq!((&*all[11].trigger, all[11].refs.join(" ")), ("op_class=x", "sess_0c sess_0a sess_0b#1-2".into()));
}

#[test]
fn a_timeline_says_what_it_lacks_whatever_its_numbers_are() {
    let folder = tempfile::tempdir().unwrap();
    let [data, scratch] = ["data", "scratch"].map(|name| folder.path().join(name));
    [&data, &scratch].into_iter().for_each(|folder| fs::create_dir(folder).unwrap());
    let read = |rows: &str| {
        let _ = fs::remove_file(data.join(timelines::FILE));
        let database = rusqlite::Connection::open(data.join(timelines::FILE)).unwrap();
        database.execute_batch(&format!("CREATE TABLE entries (scope, seq, at, actor, source, text); CREATE TABLE blocks (scope, lo, width, rev, summary); {rows}")).unwrap();
        let found = timelines::read(&data, &scratch);
        assert!(!scratch.join(COPY).exists());
        found.unwrap()
    };
    let entry = |number: i64| format!("INSERT INTO entries VALUES ('/p', {number}, 1, 'user', 'user', 'x');");
    let whole = read(&[entry(0), entry(1), "INSERT INTO blocks VALUES ('/p', 0, 2, 0, NULL);".into()].concat());
    assert_eq!((whole.lost, whole.it["/p"].entries.len()), (vec![], 2));
    let far = read(&[entry(0), entry(i64::MAX)].concat());
    assert_eq!((far.lost.len(), far.it["/p"].entries.len()), (101, 2), "it doesn't count up to there");
    let below = read(&[entry(i64::MIN), "INSERT INTO blocks VALUES ('/q', 0, -9223372036854775808, 0, NULL), ('/r', 0, 0, -1, NULL);".into()].concat());
    assert_eq!(below.lost.iter().map(|lost| &*lost.what).collect::<Vec<_>>(), ["/p", "/q", "/r", "/r"]);
    let odd =
        read(&[&entry(0), "INSERT INTO entries VALUES ('/p', 1, 1, 'user', 'user', x'ff'); INSERT INTO blocks VALUES ('/q', 0, 2, 0, 'y'), ('/p', 1, 0, 0, NULL), ('/p', -4, 2, 0, NULL);"].concat());
    assert_eq!(odd.lost.iter().map(|lost| &*lost.what).collect::<Vec<_>>(), ["entries<1>", "/p", "/p", "/q"]);
    assert_eq!(odd.it["/q"].blocks.len(), 1, "it is there all the same");

    // what is only in the log is in no other file
    let database = data.join(timelines::FILE);
    fs::rename(&database, data.join("away")).unwrap();
    assert_eq!(timelines::read(&data, &scratch), Err(Not::Missing));
    for end in ["-wal", "-journal"] {
        let beside = deckhand_files::sqlite::beside(&database, end);
        fs::write(&beside, "x").unwrap();
        assert!(matches!(timelines::read(&data, &scratch), Err(Not::Readable(_))), "{end}");
        fs::remove_file(beside).unwrap();
    }
    fs::rename(data.join("away"), &database).unwrap();

    // two at once would take each other's copy away
    let first = Database::of(&data.join(timelines::FILE), &scratch).ok().unwrap();
    assert!(matches!(timelines::read(&data, &scratch), Err(Not::Readable(_))));
    drop(first);
    assert!(timelines::read(&data, &scratch).is_ok());
    assert!(matches!(timelines::read(&data, &folder.path().join("none")), Err(Not::Readable(_))), "no place for a copy isn't no database");
}

#[test]
fn what_can_be_undone_is_told_only_by_a_register_that_is_whole() {
    let folder = tempfile::tempdir().unwrap();
    let hash = ledger::hash("x");
    let thing = |id: &str, number: i64, names: &str| {
        format!(
            r#"{{"id":"{id}","kind":"skill","path":"/a \"b\"\u007f","hash":"{hash}","status":"out_of_band","who":"user","why":"ä\n","diff_summary":"","prev_hash":"",{names},"last_oob":"missing","pre_oob_status":"pending","ts":5,"change_id":{number}}}"#
        )
    };
    let names = r#""prev_snapshot_path":"1-a.bak","snapshot_path":"2-b.bak""#;
    let read = |phase: &str, things: &[String], tamper: &dyn Fn(String) -> String| {
        let rows = format!("{hash}{phase},1:0:0:1-a.bak:2-b.bak,2:3:1:1-a.bak:2-b.bak");
        let register = tamper(ledger::hash(&rows) + &rows);
        fs::write(folder.path().join(ledger::FILE), format!(r#"{{"v":1,"next_change_id":2,"entries":[{}],"changes":[],"undo_v1":"{register}"}}"#, things.join(","))).unwrap();
        ledger::read(folder.path()).unwrap().it.undos.map(|here| here.it)
    };
    let one = |phase: &str, things: &[String]| {
        let undos = read(phase, things, &|register| register).unwrap();
        let [Undo { phase, is_blocked, members }] = &undos[..] else { panic!("{undos:?}") };
        (*phase, *is_blocked, undos[0].is_unfinished(), members.iter().map(|member| member.id.clone()).collect::<Vec<_>>().join(" "))
    };
    let (open, busy) = ([thing("skill:a", 1, names), thing("skill:b", 2, names)], [thing("skill:a", 1, r#""prev_snapshot_path":"""#), thing("skill:b", 2, r#""prev_snapshot_path":"""#)]);
    let both = || "skill:a skill:b".to_owned();
    assert_eq!(one("A", &open), (Phase::Available, false, false, both()));
    assert_eq!(one("R", &busy), (Phase::Restoring, false, true, both()));
    assert_eq!(one("H7", &busy), (Phase::Held, false, true, both()));
    assert_eq!(one("W7", &busy), (Phase::Held, false, true, both()));
    // one that seems to be available isn't, if a thing of it is gone from the ledger or says other backups
    assert_eq!(one("A", &open[..1]), (Phase::Available, true, true, "skill:a ".into()));
    assert_eq!(one("A", &[open[0].clone(), open[1].replace("2-b.bak", "3-b.bak")]), (Phase::Available, true, true, both()));
    assert_eq!(one("R", &open), (Phase::Restoring, true, true, both()));
    assert_eq!(one("D", &open[..1]), (Phase::Denied, false, false, "skill:a ".into()));

    // v1 refuses a ledger that lacks one of these, and one with a change of two things. (0 is from before changes had numbers)
    let of = |holds: Value| {
        fs::write(folder.path().join(ledger::FILE), holds.to_string()).unwrap();
        ledger::read(folder.path())
    };
    let things = |numbers: [i64; 2]| ["a", "b"].iter().zip(numbers).map(|(id, number)| serde_json::from_str(&thing(id, number, names)).unwrap()).collect::<Vec<Value>>();
    assert_eq!(lost(&of(json!({"v": 1}))), ["next_change_id", "entries", "changes"]);
    assert_eq!(lost(&of(json!({"v": 1, "next_change_id": "2", "entries": 7, "changes": null}))).len(), 3);
    assert_eq!(lost(&of(json!({"v": 1, "next_change_id": 2, "entries": things([2, 2]), "changes": []}))), ["entries<1>"]);
    assert_eq!(lost(&of(json!({"v": 1, "next_change_id": 2, "entries": things([0, 0]), "changes": []}))), [""; 0]);
    // whose change it was, only the list of changes can still say
    let rows = format!("{hash}D,2:0:0:1-a.bak:2-b.bak");
    let change = json!({"change_id": 2, "entry_id": "skill:gone", "kind": "skill", "action": "recorded", "ts": 5, "undoable": true});
    let found = of(json!({"v": 1, "next_change_id": 2, "entries": [], "changes": [change], "undo_v1": ledger::hash(&rows) + &rows})).unwrap().it;
    assert_eq!(found.undos.unwrap().it[0].members, [Member { change_id: 2, id: "skill:gone".into() }]);

    let is_told = |phase: &str, tamper: &dyn Fn(String) -> String| read(phase, &open, tamper).is_ok();
    assert!(is_told("A", &|register| register));
    assert!(!is_told("A", &|register| register.replace("A,1", "D,1")) && !is_told("A", &|register| register[..register.len() - 1].into()) && !is_told("A", &|_| String::new()));
    assert!(!is_told("H", &|register| register) && !is_told("H0", &|register| register) && !is_told("A1", &|register| register) && !is_told("X", &|register| register));
    // whoever opens a backup must stay in its folder
    let away = r#""prev_snapshot_path":"../a.bak","snapshot_path":"a/b.bak""#;
    fs::write(folder.path().join(ledger::FILE), format!(r#"{{"v":1,"next_change_id":2,"entries":[{}],"changes":[],"undo_v1":7}}"#, thing("skill:a", 1, away))).unwrap();
    let found = ledger::read(folder.path());
    assert_eq!(lost(&found), ["undo_v1", "entries<0>", "entries<0>"]);
    let ledger = found.unwrap().it;
    assert_eq!((&*ledger.things[0].prev_snapshot_path, &*ledger.things[0].snapshot_path), ("", ""));
    assert!(matches!(ledger.undos, Err(Not::Readable(_))));
}

/// What is read of one of the stores that are one file.
fn stores(file: &str, holds: &Value) -> Stores {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join(file);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, holds.to_string()).unwrap();
    stores::read(folder.path())
}
fn unread(stores: &Stores) -> Vec<String> {
    let mut to = vec![];
    stores.unread(&mut to);
    to.into_iter().map(|lost| lost.what).collect()
}

#[test]
fn a_right_that_is_missing_or_damaged_says_so_and_is_none() {
    let choice = json!({"id": "t", "mode": "on", "origin": "user"});
    let tool =
        json!({"id": "t", "project": "", "harnesses": [], "projects": ["/x"], "models": [], "review_required": false, "review": "approved", "locked": false, "default_on": true, "invalid": false});
    let row = json!({"scope_projects": "", "scope_harnesses": "", "scope_models": ""});
    for (file, holds, rights) in [
        (
            "project-harnesses.json",
            json!({"v": 1, "choices": [{"workspace": "/x", "harness": "pi", "account": "", "model": "", "thinking": "", "flags": "--verbose"}]}),
            "choices/0: workspace harness account model thinking flags",
        ),
        ("harness-overlays.json", json!({"v": 1, "overlays": [{"status": "active", "expanded_install_cmd": "a", "expanded_update_cmd": "b"}]}), "overlays/0: status"),
        ("tool-catalog.json", json!({"v": 1, "managed_only": false, "defs": [tool]}), "defs/0: project harnesses projects models review_required review locked default_on invalid"),
        ("tool-catalog.json", json!({"v": 1, "managed_only": false}), ": managed_only"),
        ("tool-catalog.json", json!({"v": 1, "managed_only": true, "globals": [choice]}), "globals/0: id mode"),
        ("tool-catalog.json", json!({"v": 1, "managed_only": true, "workspaces": [{"key": "/x", "managed_only": "", "tools": [choice]}]}), "workspaces/0: key managed_only"),
        ("tool-catalog.json", json!({"v": 1, "managed_only": true, "workspaces": [{"key": "/x", "managed_only": "", "tools": [choice]}]}), "workspaces/0/tools/0: id mode"),
        ("setup-templates.json", json!({"v": 1, "templates": [{"selections": [choice]}]}), "templates/0/selections/0: id mode"),
        // (what a pinned link needs)
        ("setup-templates.json", json!({"v": 1, "templates": [{"history": [{"rev": 1, "selections": [choice]}]}]}), "templates/0/history/0/selections/0: id mode"),
        ("setup-templates.json", json!({"v": 1, "links": [{"project_id": "/x", "template_id": "t", "mode": "pinned"}]}), "links/0: project_id template_id mode"),
        ("mod-state.json", json!({"v": 1, "mods": {"m": {"approved_hash": "", "hold": "none", "archived": false}}}), "mods/m: approved_hash hold archived"),
        ("skill-asset-manifests.json", json!({"s": {"manifest_sha256": "0"}}), "s: manifest_sha256"),
        ("metrics/pending-proposals.json", json!({"proposals": [row]}), "proposals/0: scope_projects scope_harnesses scope_models"),
    ] {
        let file_is_in = tempfile::tempdir().unwrap();
        fs::create_dir(file_is_in.path().join("metrics")).unwrap();
        let read = |holds: &Value| {
            fs::write(file_is_in.path().join(file), holds.to_string()).unwrap();
            let stores = stores::read(file_is_in.path());
            (format!("{stores:?}").matches("Told(Some(").count(), unread(&stores))
        };
        let (told, unread) = read(&holds);
        assert_eq!(unread, [""; 0], "{file}");
        let (place, keys) = rights.split_once(": ").unwrap();
        for key in keys.split(' ') {
            // (one entry of a list is enough: without it the list could mean all)
            for damage in [None, Some(json!(7)), Some(json!([7])), Some(json!(null))] {
                let mut holds = holds.clone();
                let map = holds.pointer_mut(&if place.is_empty() { String::new() } else { format!("/{place}") }).unwrap().as_object_mut().unwrap();
                map.remove(key);
                map.extend(damage.map(|damage| (key.to_owned(), damage)));
                let (now, unread) = read(&holds);
                assert_eq!(now, told - 1, "{file} {rights} {key}: {holds}");
                assert!(!unread.is_empty() && unread.iter().all(|what| what.contains(key)), "{key}: {unread:?}");
            }
        }
    }
}

#[test]
fn a_choice_that_cant_be_read_leaves_a_hole() {
    let stores =
        stores("tool-catalog.json", &json!({"v": 1, "managed_only": true, "workspaces": [{"key": "/x", "managed_only": "off", "tools": [7, {"id": "t", "mode": "off", "origin": "user"}]}, []]}));
    let [Some(of), None] = &stores.tools.as_ref().unwrap().it.workspaces[..] else { panic!("{stores:?}") };
    assert!(matches!(&of.tools[..], [None, Some(choice)] if choice.mode == Told(Some(Mode::Off))), "{of:?}");
    // an approved command is never the one from before the approval in its stead
    let stores = self::stores("harness-overlays.json", &json!({"v": 1, "overlays": [{"status": "active", "install_cmd": "a", "expanded_install_cmd": 7}]}));
    let overlay = &stores.overlays.as_ref().unwrap().it.overlays[0];
    assert_eq!((&overlay.expanded_install_cmd, &overlay.expanded_update_cmd), (&Some(Told(None)), &None));
}

#[test]
fn updates_are_looked_for_only_if_nothing_says_otherwise() {
    let checks = |holds: Value| {
        let stores = stores("update.json", &holds);
        (stores.update.as_ref().unwrap().it.checks.clone(), unread(&stores).len())
    };
    assert_eq!(checks(json!({})), (None, 0));
    assert_eq!(checks(json!({"checks": false})), (Some(Told(Some(false))), 0));
    assert_eq!(checks(json!({"checks": "false"})), (Some(Told(None)), 1));
}

#[test]
fn a_service_is_the_one_that_was_approved_or_none() {
    let hash = ledger::hash("deckhand-service-v1\0\u{37}:name=1\n\0argv0\0/bin/a");
    let one = |change: &dyn Fn(&mut Value)| {
        let mut one = json!({"id": "u/a", "hash": hash, "argv0": "/bin/a", "stopped_by_user": true, "toml": "name=1\n"});
        change(&mut one);
        one
    };
    let all =
        [one(&|_| {}), one(&|one| one["toml"] = json!("name=2\n")), one(&|one| one["argv0"] = json!("/bin/b")), one(&|one| one["hash"] = json!("")), one(&|one| one["stopped_by_user"] = json!("no"))];
    let stores = stores("services.json", &json!({"services": all}));
    let services = &stores.services.as_ref().unwrap().it.services;
    assert_eq!(services.iter().map(|service| service.stopped_by_user.clone()).collect::<Vec<_>>(), [Told(Some(true)), Told(None)]);
    assert_eq!(unread(&stores), ["services[4].stopped_by_user", "services<1>", "services<2>", "services<3>"].map(|what| format!("services.json: {what}")));
}

#[test]
fn what_a_view_of_v2_shows_is_read() {
    let plugin = json!({"approved_hash": "", "hold": "none", "archived": false, "last_error": "7", "use_count": 7, "error_count_total": 7, "total_ms": 7, "first_seen_ts": 7, "last_used_ts": 7,
        "baseline_metric": 7.0, "current_metric": 7.0});
    for (file, holds, shown) in [
        ("setup-templates.json", json!({"v": 1, "templates": [{"provenance": {"created_from": "7"}}], "links": [{"project_id": "/x", "template_id": "t", "mode": "live", "applied_rev": 7}]}), 2),
        ("dry_docks.json", json!({"v": 1, "docks": [{"created_at": 7, "last_opened_at": 7}]}), 2),
        ("harness-overlays.json", json!({"v": 1, "overlays": [{"status": "active", "created_ts": 7}]}), 1),
        ("instruction-plans/evidence.json", json!({"v": 1, "targets": [{"error": "7", "ts": 7}]}), 2),
        ("services.json", json!({"services": [{"hash": ledger::hash("deckhand-service-v1\0\u{30}:\0argv0\0"), "stopped_by_user": false, "last_exit": {"code": 7, "signal": 7}}]}), 2),
        ("mod-state.json", json!({"v": 1, "mods": {"m": plugin}}), 8),
        ("metrics/pending-proposals.json", json!({"proposals": [{"scope_projects": "", "scope_harnesses": "", "scope_models": "", "seen_sessions": 7, "similar_to": "7", "conflict_note": "7"}]}), 3),
    ] {
        let stores = stores(file, &holds);
        assert_eq!((unread(&stores), stores.left()), (vec![], vec![]), "{file}");
        let read = format!("{stores:?}");
        assert_eq!(read.matches(": 7").count() + read.matches(": \"7\"").count(), shown, "{file}: {read}");
    }
}

#[test]
fn a_skill_or_plugin_with_a_link_or_a_key_in_it_was_never_approved() {
    let folder = tempfile::tempdir().unwrap();
    let [data, main] = ["data", "main"].map(|name| folder.path().join(name));
    let put = |file: &Path, text: &str| {
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, text).unwrap();
    };
    let read = || library::read(&data, Ok(main.join("skills")), &stores::read(&data));
    let skill = |front: &str, more: &str| {
        put(&main.join("skills/a/SKILL.md"), &format!("---\n{front}\n---\n"));
        let skills = read().skills.unwrap().it.files;
        let here = skills[0].holds.clone().unwrap();
        assert_eq!(here.lost.iter().map(|lost| &*lost.what).collect::<Vec<_>>().join(" "), more, "{front}");
        (here.it.status.0, here.it.version, here.it.is_trusted)
    };
    assert_eq!(skill("description: |\n  status: draft\nversion: v:3 # x\nSTATUS: draft\nstatus: \"Stale\"", ""), (Some(Status::Stale), 3, None));
    assert_eq!(skill("name: a", ""), (Some(Status::Active), 1, None), "without a word it is on");
    assert_eq!(skill("status: activ\nversion: 0", "status version"), (None, 1, None), "and with one that says nothing it isn't");
    // what v1 never approved, whatever its list says
    let beside = main.join("skills/a/more");
    for name in [".env", "server.key"] {
        put(&beside.join(name), "x");
        put(&data.join("skill-asset-manifests.json"), &json!({"a": {"manifest_sha256": ledger::hash(format!("more/{name}\0{}\0{}\n", 0, ledger::hash("x")))}}).to_string());
        assert_eq!(skill("name: a", "").2, Some(false), "{name}");
        fs::remove_file(beside.join(name)).unwrap();
    }
    std::os::unix::fs::symlink(folder.path(), beside.join("away")).unwrap();
    assert_eq!(skill("name: a", "").2, Some(false));
    std::os::unix::fs::symlink(main.join("skills/a"), main.join("skills/b")).unwrap();
    put(&main.join("skills/Read me.md"), "");
    let skills = read().skills.unwrap();
    assert_eq!((&skills.it.files[1].holds.is_err(), &*skills.left), (&true, &["Read me.md".to_owned()][..]));

    // v1's own hash of a plugin: its scripts in the order of their whole paths
    for (script, text) in [("ui/a/b.js", "1"), ("a/b.js", "22"), ("a-b.js", "333"), (".x.js", "4"), ("a/x.ts", "5")] {
        put(&data.join("mods/e/ui").join(script), text);
    }
    put(&data.join("mods/e/mod.toml"), "id = \"e\"\n");
    let hash = ledger::hash("deckhand-mod-v1\0\u{39}:id = \"e\"\n\0\u{30}:\0ui\0\u{36}:a-b.js3:3336:a/b.js2:229:ui/a/b.js1:1");
    put(&data.join("mod-state.json"), &json!({"v": 1, "mods": {"e": {"approved_hash": hash}}}).to_string());
    assert!(read().plugins.unwrap().it[0].holds.as_ref().unwrap().it.is_approved);

    put(&data.join("mods/a/mod.toml"), "id = \"a\"\n");
    std::os::unix::fs::symlink("mod.toml", data.join("mods/a/other")).unwrap();
    std::os::unix::fs::symlink("a", data.join("mods/b")).unwrap();
    put(&data.join("mods/c/mod.toml"), "id = \n");
    put(&data.join("mods/d/worker/main.js"), "1");
    let mut unread = vec![];
    read().plugins.unread("mods/*/mod.toml", &mut unread);
    assert_eq!(unread.iter().map(|lost| &lost.what[..15]).collect::<Vec<_>>(), ["mods/a/mod.toml", "mods/b/mod.toml", "mods/c/mod.toml", "mods/d/mod.toml"]);
}

#[test]
fn an_account_that_had_to_ask_never_comes_back_as_one_that_may() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().join("antigravity");
    for profile in ["profiles/work", "profiles/gone", "profiles/Not one"] {
        fs::create_dir_all(root.join(profile)).unwrap();
    }
    let read = |holds: Option<Value>| {
        holds.map_or_else(|| drop(fs::remove_file(root.join("accounts.json"))), |holds| fs::write(root.join("accounts.json"), holds.to_string()).unwrap());
        let found = library::accounts(&root);
        let all = found
            .as_ref()
            .map(|here| here.it.accounts.iter().map(|it| (it.name.clone(), it.dir.clone().unwrap().0.map(|dir| dir.replace(root.to_str().unwrap(), "")), it.approvals.clone())).collect::<Vec<_>>());
        (all.unwrap_or_default(), lost(&found).len())
    };
    let own = |name: &str, approvals| (name.to_owned(), Some(format!("/profiles/{name}")), approvals);
    let ask = || Some(Told(Some(Approvals::Ask)));
    assert_eq!(read(None), (vec![own("default", None), own("gone", None), own("work", None)], 0));
    let removed = json!([root.join("profiles/gone")]);
    assert_eq!(read(Some(json!({"accounts": [{"name": "work", "approvals": "ask"}], "removedDirs": removed}))), (vec![own("work", ask()), own("default", None)], 0));
    // a word that nobody knows, an entry without its name, and a second one of the name: nobody says that they are allowed
    let not_known = || Some(Told(None));
    assert_eq!(read(Some(json!({"accounts": [{"name": "work", "approvals": "aks"}], "removedDirs": removed}))), (vec![own("work", not_known()), own("default", not_known())], 1));
    assert_eq!(read(Some(json!({"accounts": [{"name": 7, "approvals": "ask"}], "removedDirs": removed}))), (vec![own("default", not_known()), own("work", not_known())], 2));
    assert_eq!(
        read(Some(json!({"accounts": [{"name": "work", "approvals": "ask"}, {"name": "work"}, {"name": "x", "dir": "y"}], "removedDirs": removed}))).0,
        [own("work", ask()), ("x".into(), None, None), own("default", not_known())]
    );
}

#[test]
fn what_was_taken_over_can_be_given_back_or_says_that_it_cant() {
    let folder = tempfile::tempdir().unwrap();
    let entry = folder.path().join("adoption-backups/adopt_1");
    fs::create_dir_all(entry.join("payload")).unwrap();
    let read = |of: Value| {
        fs::write(entry.join("manifest.json"), of.to_string()).unwrap();
        let found = library::read(folder.path(), Err(Not::Missing), &stores::read(folder.path())).adoptions.unwrap().it.remove(0).holds;
        (lost(&found).join(" "), found.unwrap().it.backup_rel)
    };
    let of = |backup: &str, archived: bool, restored: bool| read(json!({"id": "adopt_1", "archived": archived, "restored": restored, "backup_rel": backup}));
    assert_eq!(of("payload", true, false), (String::new(), "payload".into()));
    assert_eq!((of("gone", true, true).0, of("", false, false).0), (String::new(), String::new()));
    for backup in ["gone", "", "../adopt_1/payload", "/etc"] {
        assert_eq!(of(backup, true, false), ("backup_rel".into(), String::new()), "{backup}");
    }
    assert_eq!(read(json!({"id": "adopt_1", "backup_rel": "payload"})).0, "archived restored");
    // each use of a skill that v1 has counted: one that isn't known could be counted again
    fs::create_dir(folder.path().join("metrics")).unwrap();
    fs::write(folder.path().join("metrics/codex-skill-seen.txt"), "a\tx\n\nb x\n\ty\ncopilot:c\ty\nd\tx e\ty\nf\tx\0g\ty\nh\tcut").unwrap();
    let seen = library::read(folder.path(), Err(Not::Missing), &stores::read(folder.path())).skill_uses_seen;
    assert_eq!(lost(&seen), ["line 3", "line 4", "line 6", "line 7", "line 8"]);
    assert_eq!(seen.unwrap().it, [("a".into(), "x".into()), ("copilot:c".into(), "y".into())]);
}

#[test]
fn a_key_is_named_by_its_place_and_never_read() {
    let stores = stores("web-devices.json", &json!({"v": 1, "devices": [{"id": "0", "name": "A phone", "hash": "SECRET", "key": "SECRET"}]}));
    assert_eq!(stores.devices.as_ref().unwrap().it.devices[0].name, "A phone");
    assert_eq!(stores.left(), ["hash", "id", "key"].map(|key| format!("web-devices.json: devices[0].{key}")));
    assert!(!format!("{stores:?}").contains("SECRET"));
}
