//! The committed files are what the types make: whoever changes a type, or a file by hand, hears of it here.

use std::{
    fs,
    os::unix::fs::symlink,
    path::{Path, PathBuf},
    process::Command,
};

use deckhand_protocol::{
    r#gen::{FOLDER, Files, make, stale, write},
    view::ViewName,
};

/// What is in `schema/v2`.
fn files() -> Files {
    make().unwrap().into_iter().find(|(folder, _)| *folder == FOLDER).unwrap().1
}

#[test]
fn the_committed_files_are_up_to_date() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let found: Vec<_> = make().unwrap().iter().flat_map(|(folder, files)| stale(&root.join(folder), files).unwrap()).collect();
    assert_eq!(found, Vec::<PathBuf>::new(), "run: cargo run -p deckhand-protocol --features export --bin deckhand-gen");
}

#[test]
fn the_same_bytes_every_time() {
    assert_eq!(make().unwrap(), make().unwrap());
}

/// In the folders of the folder, too, which is where the agents' files are.
#[test]
fn a_hand_edit_a_missing_file_and_a_strange_one_are_found() {
    let (folder, files) = (tempfile::tempdir().unwrap(), files());
    let folder = folder.path();
    let left = || stale(folder, &files).unwrap().iter().map(|path| path.strip_prefix(folder).unwrap().to_str().unwrap().to_string()).collect::<Vec<_>>();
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
#[test]
fn only_plain_files_are_read_and_written() {
    let (there, elsewhere, files) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap(), files());
    let folder = there.path();
    let left = || stale(folder, &files).unwrap().iter().map(|path| path.strip_prefix(folder).unwrap().to_str().unwrap().to_string()).collect::<Vec<_>>();
    write(folder, &files).unwrap();
    let (theirs, linked) = (elsewhere.path().join("theirs"), folder.join("agent/mcp/claude.json"));
    // (with the same text, so only what it is can give it away)
    fs::rename(&linked, &theirs).unwrap();
    symlink(&theirs, &linked).unwrap();
    symlink(&theirs, folder.join("agent/mcp/claude.json.new")).unwrap();
    let pipe = folder.join("protocol.gen.ts");
    fs::remove_file(&pipe).unwrap();
    assert!(Command::new("mkfifo").arg(&pipe).status().unwrap().success());
    assert_eq!(left(), ["agent/mcp/claude.json", "agent/mcp/claude.json.new", "protocol.gen.ts"]);
    fs::write(&theirs, "theirs").unwrap();
    write(folder, &files).unwrap();
    assert_eq!((left(), &*fs::read_to_string(&theirs).unwrap()), (vec![], "theirs"));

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
