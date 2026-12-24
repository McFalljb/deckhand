//! The committed files are what the types make: whoever changes a type, or a file by hand, hears of it here.

use std::{
    fs,
    path::{Path, PathBuf},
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
    fs::create_dir(folder.join("agent/skills")).unwrap();
    for strange in ["old.gen.ts", "agent/mcp/cursor.json", "agent/skills/old.md"] {
        fs::write(folder.join(strange), "").unwrap();
    }
    let all = ["agent/mcp/claude.json", "agent/mcp/cursor.json", "agent/pi.gen.ts", "agent/skills/old.md", "deckhand.d.ts", "old.gen.ts", "protocol.gen.ts"];
    assert_eq!(left(), all);
    // Written anew only the strange ones are left. They are somebody's to delete.
    write(folder, &files).unwrap();
    assert_eq!(left(), ["agent/mcp/cursor.json", "agent/skills/old.md", "old.gen.ts"]);
    // And a folder where a file belongs is no file.
    fs::remove_file(folder.join("agent/pi.gen.ts")).unwrap();
    fs::create_dir(folder.join("agent/pi.gen.ts")).unwrap();
    assert!(stale(folder, &files).is_err() || left().contains(&"agent/pi.gen.ts".into()));
    assert!(write(folder, &files).is_err());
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
