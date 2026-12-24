//! The committed files are what the types make: whoever changes a type, or a file by hand, hears of it here.

use std::{fs, path::Path};

use deckhand_protocol::{
    r#gen::{FOLDER, differing, files, smt, stale, write},
    view::ViewName,
};

#[test]
fn the_committed_files_are_up_to_date() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let found = [stale(&root.join(FOLDER)).unwrap(), differing(&root.join(smt::FOLDER), &smt::files()).unwrap()].concat();
    assert_eq!(found, Vec::<std::path::PathBuf>::new(), "run: cargo run -p deckhand-protocol --features export --bin deckhand-gen");
}

#[test]
fn the_same_bytes_every_time() {
    assert_eq!(files(), files());
    assert_eq!(smt::files(), smt::files());
}

#[test]
fn a_hand_edit_a_missing_file_and_a_strange_one_are_found() {
    let folder = tempfile::tempdir().unwrap();
    let folder = folder.path();
    let names = |found: Vec<std::path::PathBuf>| found.iter().map(|path| path.file_name().unwrap().to_str().unwrap().to_string()).collect::<Vec<_>>();
    assert_eq!(names(stale(&folder.join("not there")).unwrap()).len(), files().len());
    write(folder).unwrap();
    assert_eq!(names(stale(folder).unwrap()), [""; 0]);

    let edited = folder.join("deckhand.d.ts");
    fs::write(&edited, fs::read_to_string(&edited).unwrap().replacen("string", "number", 1)).unwrap();
    fs::remove_file(folder.join("protocol.gen.ts")).unwrap();
    fs::write(folder.join("old.gen.ts"), "").unwrap();
    fs::create_dir(folder.join("agent")).unwrap(); // the agent surface's own
    assert_eq!(names(stale(folder).unwrap()), ["deckhand.d.ts", "old.gen.ts", "protocol.gen.ts"]);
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
