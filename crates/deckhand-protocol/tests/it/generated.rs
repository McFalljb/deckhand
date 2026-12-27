//! The committed files are what the types make: whoever changes a type, or a file by hand, hears of it here.

use std::{
    fs,
    path::{Path, PathBuf},
};
#[cfg(unix)]
use std::{os::unix::fs::symlink, process::Command};

use deckhand_protocol::{
    r#gen::{FOLDER, Files, make, stale, write},
    view::ViewName,
};

/// What is committed in this folder. The first test below holds it to what the types make, which takes seconds: so all the others read
/// it from here.
pub fn committed(folder: &str) -> Files {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(folder);
    let (mut files, mut left) = (Files::new(), vec![folder.clone()]);
    while let Some(inside) = left.pop() {
        for path in fs::read_dir(inside).unwrap().map(|entry| entry.unwrap().path()) {
            if path.is_dir() {
                left.push(path);
            } else {
                let name = path.strip_prefix(&folder).unwrap().to_str().unwrap().replace('\\', "/");
                files.insert(name, fs::read_to_string(&path).unwrap());
            }
        }
    }
    files
}
fn files() -> Files {
    committed(FOLDER)
}

/// (So they are the same bytes every time, too: another run made those that are committed.)
#[test]
fn the_committed_files_are_up_to_date() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let found: Vec<_> = make().unwrap().iter().flat_map(|(folder, files)| stale(&root.join(folder), files).unwrap()).collect();
    assert_eq!(found, Vec::<PathBuf>::new(), "run: cargo run -p deckhand-protocol --features export --bin deckhand-gen");
}

/// The core reads only the line of the one command that somebody asks about.
#[test]
fn a_commands_schemas_stand_in_one_line_and_need_no_other() {
    use serde_json::Value;
    fn named<'a>(schema: &'a Value, into: &mut std::collections::BTreeSet<&'a str>) {
        match schema {
            Value::Object(fields) => {
                into.extend(fields.get("$ref").and_then(Value::as_str).map(|to| to.strip_prefix("#/$defs/").unwrap()));
                fields.values().for_each(|it| named(it, into));
            }
            Value::Array(all) => all.iter().for_each(|it| named(it, into)),
            _ => {}
        }
    }
    let files = files();
    let whole: Value = serde_json::from_str(&files["protocol.schema.json"]).unwrap();
    let text = &files["commands.schema.json"];
    let alone: Value = serde_json::from_str(text).unwrap();
    let names = |all: &Value| all.as_object().unwrap().keys().cloned().collect::<Vec<_>>();
    assert_eq!(names(&alone), names(&whole["commands"]));
    for (name, piece) in alone.as_object().unwrap() {
        assert_eq!(text.lines().filter(|line| line.starts_with(&format!("\"{name}\": {{")) && line.trim_end_matches(',').ends_with('}')).count(), 1, "{name}");
        for part in ["arguments", "reply"] {
            let defs = piece[part]["$defs"].as_object().unwrap();
            assert_eq!(piece[part]["$ref"], whole["commands"][name][part]["$ref"]);
            assert!(defs.iter().all(|(of, it)| *it == whole["$defs"][of]), "{name}");
            let mut needed = Default::default();
            named(&piece[part], &mut needed);
            assert!(needed.into_iter().eq(defs.keys().map(String::as_str)), "{name}: {part}");
        }
    }
}

/// In the folders of the folder, too, which is where the agents' files are.
#[test]
fn a_hand_edit_a_missing_file_and_a_strange_one_are_found() {
    let (folder, files) = (tempfile::tempdir().unwrap(), files());
    let folder = folder.path();
    let left = || stale(folder, &files).unwrap().iter().map(|path| path.strip_prefix(folder).unwrap().to_str().unwrap().replace('\\', "/")).collect::<Vec<_>>();
    assert_eq!(left().len(), files.len());
    write(folder, &files).unwrap();
    assert_eq!(left(), [""; 0]);

    for name in ["deckhand.d.ts", "agent/mcp/claude.json"] {
        let edited = fs::read_to_string(folder.join(name)).unwrap().replacen("string", "number", 1);
        fs::write(folder.join(name), edited).unwrap();
    }
    for gone in ["protocol.gen.ts", "agent/pi.gen.ts"] {
        fs::remove_file(folder.join(gone)).unwrap();
    }
    // (an empty folder, too)
    fs::create_dir(folder.join("agent/skills")).unwrap();
    for strange in ["old.gen.ts", "agent/mcp/cursor.json"] {
        fs::write(folder.join(strange), "").unwrap();
    }
    let all = ["agent/mcp/claude.json", "agent/mcp/cursor.json", "agent/pi.gen.ts", "agent/skills", "deckhand.d.ts", "old.gen.ts", "protocol.gen.ts"];
    assert_eq!(left(), all);
    // Written anew only the strange ones are left. They are somebody's to delete.
    write(folder, &files).unwrap();
    assert_eq!(left(), ["agent/mcp/cursor.json", "agent/skills", "old.gen.ts"]);
}

/// A link is replaced and never followed, a pipe is named without being opened, and where something is in the way nothing
/// is written at all.
#[cfg(unix)]
#[test]
fn only_plain_files_are_read_and_written() {
    let (there, elsewhere, files) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap(), files());
    let folder = there.path();
    let left = || stale(folder, &files).unwrap().iter().map(|path| path.strip_prefix(folder).unwrap().to_str().unwrap().replace('\\', "/")).collect::<Vec<_>>();
    write(folder, &files).unwrap();
    let (theirs, linked) = (elsewhere.path().join("theirs"), folder.join("agent/mcp/claude.json"));
    // (with the same text, so only what it is can give it away)
    fs::rename(&linked, &theirs).unwrap();
    symlink(&theirs, &linked).unwrap();
    symlink(&theirs, folder.join("agent/mcp/claude.json.new")).unwrap();
    fs::write(folder.join("agent/commands.md.new"), "by hand").unwrap();
    let pipe = folder.join("protocol.gen.ts");
    fs::remove_file(&pipe).unwrap();
    assert!(Command::new("mkfifo").arg(&pipe).status().unwrap().success());
    assert_eq!(left(), ["agent/commands.md.new", "agent/mcp/claude.json", "agent/mcp/claude.json.new", "protocol.gen.ts"]);
    fs::write(&theirs, "theirs").unwrap();
    write(folder, &files).unwrap();
    // (what somebody else left beside a file is theirs, whatever it is called)
    let not_ours = ["agent/commands.md.new", "agent/mcp/claude.json.new"];
    assert_eq!((left(), &*fs::read_to_string(&theirs).unwrap()), (not_ours.map(Into::into).into(), "theirs"));
    assert_eq!(fs::read_to_string(folder.join(not_ours[0])).unwrap(), "by hand");
    not_ours.iter().for_each(|name| fs::remove_file(folder.join(name)).unwrap());

    // In the way: a folder where a file belongs, and a link where a folder does.
    let edited = folder.join("agent/commands.md");
    for (at, link) in [("protocol.schema.json", false), ("agent/mcp", true)] {
        let at = folder.join(at);
        fs::write(&edited, "edited").unwrap();
        fs::rename(&at, elsewhere.path().join("before")).unwrap();
        if link {
            symlink(elsewhere.path(), &at).unwrap()
        } else {
            fs::create_dir(&at).unwrap()
        }
        assert!(stale(folder, &files).unwrap().contains(&at), "{}", at.display());
        assert!(write(folder, &files).unwrap_err().to_string().ends_with("is in the way"));
        assert_eq!(fs::read_to_string(&edited).unwrap(), "edited");
        if link {
            fs::remove_file(&at).unwrap()
        } else {
            fs::remove_dir(&at).unwrap()
        }
        fs::rename(elsewhere.path().join("before"), &at).unwrap();
    }
    write(folder, &files).unwrap();
    assert_eq!(left(), [""; 0]);
}

/// If one can't be written, all stay as they were, nothing of this run is left, and nothing else is gone.
#[test]
fn all_are_written_or_none() {
    let there = tempfile::tempdir().unwrap();
    let folder = there.path();
    let files = |text: &str, last: &str| Files::from([("a".to_string(), text.to_string()), ("in/b".into(), text.into()), (last.into(), text.into())]);
    let read = || {
        let mut all: Vec<_> = fs::read_dir(folder)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.is_file())
            .map(|path| (path.file_name().unwrap().to_owned(), fs::read_to_string(&path).unwrap()))
            .collect();
        all.sort();
        (all, fs::read_dir(folder.join("in")).unwrap().count(), fs::read_to_string(folder.join("in/b")).unwrap())
    };
    write(folder, &files("before", "z")).unwrap();
    for theirs in ["a.new", "z.new"] {
        fs::write(folder.join(theirs), "theirs").unwrap();
    }
    let before = read();
    assert_eq!((before.0.len(), before.1), (4, 1));
    // (no folder takes a name of that length)
    assert!(write(folder, &files("after", &"z".repeat(300))).is_err());
    assert_eq!(read(), before);
    write(folder, &files("after", "z")).unwrap();
    assert_eq!((read().0.len(), read().2.as_str()), (4, "after"));
}

/// What Z3 proves of an app that is started again is held to the program where it matters: without a shell, and confined.
#[test]
fn the_model_is_held_to_each_answer_about_an_app_that_runs_again() {
    let smt = committed(deckhand_protocol::r#gen::smt::FOLDER);
    let table: serde_json::Value = serde_json::from_str(&smt["authority.json"]).unwrap();
    let there = |confinement: &str, shell: bool, listed: bool| {
        let to = serde_json::json!(["tab_agent", "free", "deckhand", "all_local", "allow", "allow", confinement, "own_session", "allow"]);
        let has = |row: &&serde_json::Value, flag: &str| row[2].as_array().unwrap().iter().any(|it| it == flag);
        let mut rows = table["examples"].as_array().unwrap().iter().filter(|row| row[0] == "app.restart" && row[1] == to);
        rows.find(|row| has(row, "shell") == shell && has(row, "listed") == listed).map(|row| row[3].clone())
    };
    for shell in [false, true] {
        for (confinement, listed, answer) in
            [("none", false, "allow"), ("none", true, "allow"), ("sandboxed", true, "allow"), ("sandboxed", false, "refuse"), ("read_only", true, "refuse"), ("not_known", true, "refuse")]
        {
            assert_eq!(there(confinement, shell, listed), Some(answer.into()), "{confinement}, a shell: {shell}, listed: {listed}");
        }
    }
}

/// The plugin SDK has everything a plugin can meet, and nothing it isn't shown.
#[test]
fn the_plugin_sdk_is_made_of_the_types_themselves() {
    let sdk = &files()["deckhand.d.ts"];
    for there in ["PluginManifest", "PluginCapability", "PluginCall", "StoredValue", "PluginShown", "PluginBar", "Happened", "ServiceSpec", "SessionRow", "LocalApproved", "RemoteUiApproved"] {
        assert!(sdk.contains(&format!("export type {there} =")), "{there}");
    }
    for never in ["Secret", "AskedToConfirm", "PluginView ", "ChatItem", "ConversationRow", "SkillRow", "ClientMessage", "Command "] {
        assert!(!sdk.contains(&format!("export type {never}")), "{never}");
    }
}

/// Named one by one, so that a view which gets another name keeps its answer. v1 had `bundled_only` for the first.
#[test]
fn the_views_that_no_plugin_gets() {
    let hidden: Vec<_> = ViewName::ALL.iter().copied().filter(|view| !view.is_for_plugins()).collect();
    // The conversations of every account; texts nobody saved; what is said to an agent; the tokens of questions; what
    // other plugins store; and the texts agents are instructed by.
    assert_eq!(hidden, [ViewName::History, ViewName::Recoverable, ViewName::Chat, ViewName::Confirmations, ViewName::Plugins, ViewName::Library]);
}
