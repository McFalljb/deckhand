//! v1's rules that the made-up data folder (`tests/import-v1`) has no case for.

use std::fs;
use std::path::Path;

use deckhand_files::read::Links;
use serde_json::{Value, json};

use super::jobs::State;
use super::recovery::Unsaved;
use super::workspace::{Agent, TabKind, Tabs, Workspace};
use super::{Found, Here, MIB, Not, Unread, bytes_while, each, recovery, workspace};

fn read(saved: Value) -> Found<Workspace> {
    let folder = tempfile::tempdir().unwrap();
    let mut saved = saved;
    saved["v"] = json!(1);
    fs::write(folder.path().join(workspace::FILE), saved.to_string()).unwrap();
    workspace::read(&folder.path().join(workspace::FILE), Path::new("/home/ada"))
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
}

#[test]
fn what_an_older_v1_wrote_means_what_it_means_to_the_last_one() {
    // `notes_dir` without `chats_dir`: chats were in ~/Chats, and stay there
    let old = whole(json!({"settings": {"notes_dir": "/main", "learning_paused": true, "atlas_learns": true, "bell": {"finished": false, "sound": {"finished": "pop"}}}})).settings;
    assert_eq!((&*old.home_dir, &*old.folders.chats, old.atlas_learns), ("/main", "/home/ada/Chats", Some(false)));
    // a group that was off had no banner, and the sound that somebody chose
    assert_eq!((json!(old.bell.macos), json!(old.bell.sound)), (json!({"finished": "never"}), json!({"finished": "pop"})));

    let bell = whole(json!({"settings": {"bell": {"os": false, "jobs": false, "macos": {"waiting": "always"}}}})).settings.bell;
    assert_eq!((json!(bell.macos), bell.sound.len()), (json!({"finished": "never", "waiting": "never", "errors": "never", "jobs": "never"}), 0));

    let of = |settings: Value| whole(json!({"settings": settings})).settings.folders.chats;
    assert!(of(json!({"home_dir": "/main/", "chats_dir": "/main/chats"})).is_empty(), "it is where chats are anyway");
    assert_eq!(of(json!({"home_dir": "/main", "chats_dir": "/old", "folders": {"chats": "/new"}})), "/new");
}

#[test]
fn a_tab_that_cant_be_read_moves_no_other() {
    let saved = json!({"open_sessions": [7, {
        "agent": "claude", "claude_session_id": "a", "cwd": "/work", "project": "/work", "active_tab": 3,
        "tabs": [{"kind": "codex", "claude_session_id": "a", "account": "/second"}, "none", {"kind": "a later one"}, {"kind": "shell", "cwd": "/work"}, {"kind": "editor", "path": "/work/x"}, {"kind": "markdown", "path": "/work/y"}, {"kind": "markdown", "path": "/work/z", "ide": true}],
        "panes": {"tree": {"split": "right", "ratio": 0.001, "a": {"pane": 1}, "b": {"pane": 0}}, "tab_pane": [0, 0, 1, 1, 1, 9, 0], "active": [0, 3], "focused": 8},
        "ide_panes": {"tree": {"pane": 0}, "tab_pane": [0, 0, 0, 0, 0, 0, 0], "active": [6]}
    }], "current_session": 1});
    let found = read(saved);
    assert_eq!(lost(&found), ["open_sessions[0]", "open_sessions[1].tabs[1]", "open_sessions[1].tabs[2]"]);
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
}

#[test]
fn a_key_that_is_there_twice_is_an_error_and_one_that_nobody_knows_has_a_name() {
    let folder = tempfile::tempdir().unwrap();
    let of = |text: &str| {
        fs::write(folder.path().join(workspace::FILE), text).unwrap();
        workspace::read(&folder.path().join(workspace::FILE), Path::new("/home/ada"))
    };
    assert!(matches!(of(r#"{"v":1,"projects":[{"cwd":"/a"}],"projects":[]}"#), Err(Not::Readable(why)) if why.contains("twice")));
    assert_eq!(of(r#"{"v":1,"projects":[{"cwd":"/a","cwt":"/b"}],"x":{"y":1}}"#).unwrap().left, ["projects[0].cwt", "x"]);
    assert!(matches!(of(r#"{"projects":[]}"#), Err(Not::Readable(why)) if why.contains("version")));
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
    // without a whole text there is nothing to change
    assert_eq!(text(&of(&[json!({"rev": 2, "ops": [[0, 0, "x"]]})])), None);
    assert_eq!(text(&of(&[])), None);
}

#[test]
fn an_item_that_was_handed_on_is_known_by_its_key_in_small_letters() {
    let folder = tempfile::tempdir().unwrap();
    fs::create_dir_all(folder.path().join("jobs/a")).unwrap();
    fs::write(folder.path().join("jobs/a/state.json"), r#"{"handoff_open":{"CVE-1":"x","cve-1":"y","Cve-2":"z"},"last_at":5,"failures":"3"}"#).unwrap();
    let jobs = super::jobs::read(folder.path()).unwrap().it;
    let state: &Found<State> = &jobs[0].holds.as_ref().unwrap().it.state;
    assert_eq!(lost(state), ["failures", "handoff_open.cve-1"]);
    let state = &state.as_ref().unwrap().it;
    assert_eq!((state.last_at, state.handoff_open.keys().map(String::as_str).collect::<Vec<_>>()), (5, vec!["cve-1", "cve-2"]));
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
    super::jobs::read(folder.path()).unread("jobs", &mut unread);
    recovery::read(folder.path()).unread("recovery", &mut unread);
    assert_eq!(unread.iter().map(|lost| &*lost.what).collect::<Vec<_>>(), ["jobs/a/runs/1", "jobs/b", "recovery"]);
}
