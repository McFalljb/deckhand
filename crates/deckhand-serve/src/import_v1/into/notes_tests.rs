use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

use deckhand_core::memory::{self, Archived, Note, Owner, Whose};
use deckhand_core::model::place::Place;
use deckhand_os::places::Folders;
use deckhand_protocol::caller::Caller;
use deckhand_protocol::id::{ConversationId, NoteId};
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::notes::*;
use crate::import_v1::{Places, read};

type TreeImage = BTreeMap<PathBuf, (u32, i64, i64, Vec<u8>)>;

fn make_fixture(dir: &Path, variant: Option<&str>) -> Value {
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/import-v1/make.py");
    let mut cmd = Command::new("python3");
    cmd.env("HOME", dir).arg("-B").arg(&script).arg(dir);
    if let Some(v) = variant {
        cmd.arg("--variant").arg(v);
    }
    let out = cmd.output().expect("run make.py");
    assert!(out.status.success(), "make.py failed: {}", String::from_utf8_lossy(&out.stderr));
    let expected = fs::read_to_string(dir.join("expected.json")).expect("read expected.json");
    let parsed: Value = serde_json::from_str(&expected).expect("parse expected.json");
    parsed["expected"].clone()
}

fn places_of(root: &Path) -> Places {
    let scratch = root.join("scratch");
    fs::create_dir_all(&scratch).unwrap();
    let data = root.join("data");
    Places::new(&root.join("home"), Folders { run: data.join("run"), data }, vec![], &scratch)
}

fn snapshot_tree(root: &Path) -> TreeImage {
    fn walk(dir: &Path, out: &mut TreeImage) {
        let Ok(entries) = fs::read_dir(dir) else { return };
        let mut paths: Vec<_> = entries.flatten().map(|e| e.path()).collect();
        paths.sort();
        for p in paths {
            let meta = match p.symlink_metadata() {
                Ok(m) => m,
                Err(_) => continue,
            };
            if meta.is_symlink() {
                let target = fs::read_link(&p).map(|t| t.to_string_lossy().into_owned().into_bytes()).unwrap_or_default();
                out.insert(p, (meta.mode(), meta.mtime(), meta.mtime_nsec(), target));
            } else if meta.is_dir() {
                out.insert(p.clone(), (meta.mode(), meta.mtime(), meta.mtime_nsec(), vec![]));
                walk(&p, out);
            } else if meta.is_file() {
                let bytes = fs::read(&p).unwrap_or_default();
                out.insert(p, (meta.mode(), meta.mtime(), meta.mtime_nsec(), bytes));
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, &mut out);
    out
}

fn assert_tree_untouched(before: &TreeImage, after: &TreeImage, label: &str) {
    assert_eq!(before.len(), after.len(), "{label}: file count changed");
    for (path, was) in before {
        assert_eq!(after.get(path), Some(was), "{label}: {} changed (bytes, mode, or mtime)", path.display());
    }
}

fn owner_to_expected(owner: &Owner) -> String {
    match owner {
        Owner::Everyone => "everyone".into(),
        Owner::Unknown => "unknown".into(),
        Owner::Project(p) | Owner::Folder(p) => p.path().to_string_lossy().into_owned(),
    }
}

fn open_stage_notes(places: &Places, stage: &Path) -> (BTreeMap<NoteId, Note>, BTreeMap<NoteId, Archived>, usize) {
    let core = open_offline(places, stage.join("core.db")).unwrap();
    let sees = memory::unasked(core.model(), &Caller::UserHere {});
    let notes = memory::notes(core.model(), &sees).unwrap().map(|(id, n)| (id.clone(), n.clone())).collect();
    let history = memory::history(core.model(), &sees).unwrap().map(|(id, h)| (id.clone(), h.clone())).collect();
    let forgotten = memory::forgotten(core.model()).unwrap().count();
    (notes, history, forgotten)
}

/// Helper to fix permissions before TempDir drops when a variant chmods files to 000.
struct ChmodRestore(Vec<(PathBuf, u32)>);
impl Drop for ChmodRestore {
    fn drop(&mut self) {
        for (p, mode) in &self.0 {
            let _ = fs::set_permissions(p, fs::Permissions::from_mode(*mode));
        }
    }
}

#[test]
fn whole_fixture_imports_notes_history_timelines_with_hashes_and_leaves_v1_untouched() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let expected = make_fixture(&root, None);
    let places = places_of(&root);

    let before_home = snapshot_tree(&root.join("home"));
    let before_data = snapshot_tree(&root.join("data"));

    let v1 = read::read(&places);
    let stage = root.join("stage");
    let report = import_into_stage(&places, &v1, &stage, None).unwrap();

    // v1 files must remain byte-for-byte, mode, mtime, and name untouched.
    assert_tree_untouched(&before_home, &snapshot_tree(&root.join("home")), "home");
    assert_tree_untouched(&before_data, &snapshot_tree(&root.join("data")), "data");

    // Notes go into SQLite rows ONLY — never markdown files in stage.
    let stage_files: Vec<_> = fs::read_dir(&stage).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    assert!(!stage_files.iter().any(|f| f.ends_with(".md")), "no markdown files may be written: {stage_files:?}");
    assert!(stage.join("core.db").exists());

    // Verify exact active notes against expected.json.
    let exp_notes = expected["notes"].as_object().unwrap();
    assert_eq!(report.notes_imported, exp_notes.len());
    assert_eq!(report.note_hashes.len(), exp_notes.len());
    assert!(report.held.is_empty(), "nothing should be held: {:?}", report.held);
    assert!(report.notes_refused.is_empty(), "no valid fixture note should be refused: {:?}", report.notes_refused);

    let (disk_notes, disk_history, forgotten_count) = open_stage_notes(&places, &stage);
    assert_eq!(forgotten_count, 2, "FORGOTTEN.md has 2 entries in the whole fixture");
    assert_eq!(disk_notes.len(), exp_notes.len());
    for (v1_id, exp) in exp_notes {
        let id = v1_note_id(v1_id).unwrap();
        let got = disk_notes.get(&id).unwrap_or_else(|| panic!("missing note {id} ({v1_id})"));
        assert_eq!(owner_to_expected(&got.owner), exp["owner"].as_str().unwrap(), "owner mismatch for {v1_id}");
        assert_eq!(got.pinned, exp["pinned"].as_bool().unwrap(), "pinned mismatch for {v1_id}");
        assert_eq!(got.locked, exp["locked"].as_bool().unwrap(), "locked mismatch for {v1_id}");
        let exp_text = exp["text"].as_str().unwrap();
        assert!(got.text.starts_with(exp_text), "text mismatch for {v1_id}: got {:?}", got.text);
        let exp_err = exp["error"].as_str().unwrap();
        assert_eq!(got.error.as_deref().unwrap_or(""), exp_err, "error mismatch for {v1_id}");
        assert_eq!(report.note_hashes.get(&id), Some(&hash_note(&id, got)));
    }

    // Verify archived history: only the 2 non-forgotten ARCHIVE.md entries, NEVER the 2 forgotten ones
    // (including "The ferry has no lights." which says `(archived ...)` in ARCHIVE.md yet is in FORGOTTEN.md!).
    let exp_archived = expected["notes_archived"].as_object().unwrap();
    assert_eq!(report.history_imported, exp_archived.len());
    assert_eq!(disk_history.len(), exp_archived.len());
    for (v1_id, exp_text) in exp_archived {
        let id = v1_note_id(v1_id).unwrap();
        let got = disk_history.get(&id).unwrap_or_else(|| panic!("missing archived note {id}"));
        assert_eq!(got.text, exp_text.as_str().unwrap());
        assert_eq!(report.history_hashes.get(&id), Some(&hash_archived(&id, got)));
    }
    let exp_forgotten_only = expected["notes_in_the_backup_only"].as_object().unwrap();
    for v1_id in exp_forgotten_only.keys() {
        let id = v1_note_id(v1_id).unwrap();
        assert!(!disk_notes.contains_key(&id) && !disk_history.contains_key(&id), "forgotten note {v1_id} must not be in notes or history");
    }

    // Verify every timeline scope: exact entry/summary/waiting counts and hash_before == hash_after!
    let exp_timelines = expected["timelines"].as_object().unwrap();
    assert_eq!(report.timelines.len(), exp_timelines.len());
    assert!(report.damaged_timelines.is_empty());
    for (scope, exp_tl) in exp_timelines {
        let got = report.timelines.get(scope).unwrap_or_else(|| panic!("missing timeline {scope}"));
        assert!(got.whole, "timeline {scope} should be whole");
        assert_eq!(got.entries, exp_tl["entries"].as_object().unwrap().len(), "{scope} entries");
        assert_eq!(got.summaries, exp_tl["summaries"].as_object().unwrap().len(), "{scope} summaries");
        assert_eq!(got.waiting, exp_tl["waiting"].as_object().unwrap().len(), "{scope} waiting");
        assert!(!got.hash_before.is_empty() && got.hash_before == got.hash_after, "{scope} hash mismatch");
    }

    // Verify closed-project timeline stays owned by that folder (Whose::Of(Owner::Project(closed_path))).
    let closed_scope = exp_timelines.keys().find(|s| s.ends_with("/closed")).unwrap();
    let core = open_offline(&places, stage.join("core.db")).unwrap();
    let sees = memory::unasked(core.model(), &Caller::UserHere {});
    let tl_map: BTreeMap<_, _> = memory::timelines(core.model(), &sees).unwrap().map(|(id, t)| (id.clone(), t.owner.clone())).collect();
    assert_eq!(tl_map.get(&timeline_id("atlas")), Some(&Whose::Atlas));
    assert_eq!(tl_map.get(&timeline_id(closed_scope)), Some(&Whose::Of(Owner::Project(Place::new(closed_scope).unwrap()))));
}

#[test]
fn forgotten_locked_holds_notes_and_timelines_and_imports_nothing() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let _ = make_fixture(&root, Some("forgotten-locked"));
    let forgotten_path = root.join("home/deckhand/memory/FORGOTTEN.md");
    let _restore = ChmodRestore(vec![(forgotten_path.clone(), 0o600)]);
    let places = places_of(&root);

    let v1 = read::read(&places);
    let stage = root.join("stage");
    let report = import_into_stage(&places, &v1, &stage, None).unwrap();

    assert_eq!(report.notes_imported, 0);
    assert_eq!(report.history_imported, 0);
    assert!(report.timelines.is_empty());
    assert!(report.held.contains_key("notes") && report.held.contains_key("timelines"));
    assert!(report.names.iter().any(|n| n.ends_with("FORGOTTEN.md")), "names: {:?}", report.names);
}

#[test]
fn note_changed_stands_beside_and_forgotten_carries_forward_and_keep_v2() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let _ = make_fixture(&root, None);
    let places = places_of(&root);

    // First import: v1 -> v2_a.
    let v1_first = read::read(&places);
    let stage_a = root.join("stage-a");
    let first = import_into_stage(&places, &v1_first, &stage_a, None).unwrap();
    assert!(first.notes_beside.is_empty());

    // In v2_a, forget a brand-new phrase (so only its fingerprint exists in v2_a, no plaintext anywhere!).
    {
        let mut core = open_offline(&places, stage_a.join("core.db")).unwrap();
        core.try_unit(|cx| {
            cx.lasts();
            memory::brings_forgotten(cx, "v2 only forgotten secret phrase", None);
            Ok(())
        })
        .unwrap()
        .unwrap();
        core.check();
    }

    // Mutate v1's recall/fact.md: change one note's text under the SAME id, and add a note containing v2's forgotten phrase.
    let fact_path = root.join("home/deckhand/memory/recall/fact.md");
    let orig = fs::read_to_string(&fact_path).unwrap();
    let updated = orig.replace("v:3 src:user] The harbour build needs a barometer.", "v:4 src:user] The harbour build needs a barometer and a wind vane.")
        + "- [kind:fact v:1 src:user] Remember: v2 only forgotten secret phrase. <!-- ^mem_deadbeef -->\n";
    fs::write(&fact_path, updated).unwrap();

    // Second import: v1 -> v2_b with previous_v2 = Some(stage_a).
    let v1_second = read::read(&places);
    let stage_b = root.join("stage-b");
    let second = import_into_stage(&places, &v1_second, &stage_b, Some(&stage_a)).unwrap();

    // 1. Changed note came in BESIDE the older one with a deterministic id and is listed in the report.
    assert_eq!(second.notes_beside.len(), 1);
    let changed = &second.notes_beside[0];
    assert_eq!(changed.beside_id, memory::changed_note_id(&changed.original_id, "The harbour build needs a barometer and a wind vane."));
    assert!(second.names.contains(&changed.v1_id));

    // 2. Both the older note and the changed copy are present, while v2's forgotten phrase was blocked!
    let (notes_b, _, _) = open_stage_notes(&places, &stage_b);
    assert_eq!(notes_b.get(&changed.original_id).unwrap().text, "The harbour build needs a barometer.");
    assert_eq!(notes_b.get(&changed.beside_id).unwrap().text, "The harbour build needs a barometer and a wind vane.");
    assert!(!notes_b.contains_key(&v1_note_id("mem_deadbeef").unwrap()), "v2's forgotten print must block re-import without plaintext");

    // 3. Re-importing again into stage_c with previous_v2 = Some(stage_b) is idempotent (no third copy!).
    let stage_c = root.join("stage-c");
    let third = import_into_stage(&places, &v1_second, &stage_c, Some(&stage_b)).unwrap();
    assert!(third.notes_beside.is_empty(), "third import must be idempotent");
    assert_eq!(third.notes_imported, second.notes_imported);

    // 4. Decided #8 ("Keep v2"): v1 adds a new entry to FORGOTTEN.md targeting the original changed note id -> carry_forgotten
    // adds it to stage_b and removes BOTH original_id and its derived beside_id!
    let forgotten_path = root.join("home/deckhand/memory/FORGOTTEN.md");
    let mut f_text = fs::read_to_string(&forgotten_path).unwrap();
    f_text.push_str(&format!("- the harbour build needs a barometer. (2026-12-27, ^{})\n", changed.v1_id));
    fs::write(&forgotten_path, f_text).unwrap();

    let v1_third = read::read(&places);
    let carried = carry_forgotten(&places, &v1_third, &stage_b.join("core.db")).unwrap();
    assert!(carried.added >= 1 && carried.held.is_none());
    let (notes_after, _, _) = open_stage_notes(&places, &stage_b);
    assert!(!notes_after.contains_key(&changed.original_id) && !notes_after.contains_key(&changed.beside_id), "forgetting original id must remove derived copy too");
}

#[test]
fn project_tag_ambiguity_and_owner_rules_route_ambiguous_notes_to_unknown() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let _ = make_fixture(&root, None);
    let places = places_of(&root);

    // Add two colliding projects ("My App" and "MyApp") into workspace.json, plus a note using project:MyApp.
    let ws_path = root.join("data/workspace.json");
    let mut ws: Value = serde_json::from_str(&fs::read_to_string(&ws_path).unwrap()).unwrap();
    let p1 = root.join("home/work/my-app-1");
    let p2 = root.join("home/work/my-app-2");
    fs::create_dir_all(&p1).unwrap();
    fs::create_dir_all(&p2).unwrap();
    ws["projects"].as_array_mut().unwrap().push(serde_json::json!({"cwd": p1.to_string_lossy(), "name": "My App", "added": true}));
    ws["projects"].as_array_mut().unwrap().push(serde_json::json!({"cwd": p2.to_string_lossy(), "name": "MyApp", "added": true}));
    fs::write(&ws_path, serde_json::to_string_pretty(&ws).unwrap()).unwrap();

    assert_eq!(sanitize_project_tag("My App"), "MyApp");
    assert_eq!(sanitize_project_tag("MyApp"), "MyApp");
    assert_eq!(sanitize_project_tag("møte--🌊"), "mte--");

    let fact_path = root.join("home/deckhand/memory/recall/fact.md");
    let mut fact = fs::read_to_string(&fact_path).unwrap();
    fact.push_str("- [kind:fact v:1 src:agent project:MyApp] Ambiguous tag note. <!-- ^mem_11223344 -->\n");
    fs::write(&fact_path, fact).unwrap();

    let v1 = read::read(&places);
    let stage = root.join("stage");
    import_into_stage(&places, &v1, &stage, None).unwrap();

    let (notes, _, _) = open_stage_notes(&places, &stage);
    let id = v1_note_id("mem_11223344").unwrap();
    assert_eq!(notes.get(&id).unwrap().owner, Owner::Unknown, "colliding project tags must become Owner::Unknown");

    // Verify Owner::Unknown note is visible ONLY to UserHere, NOT to browsers or non-Atlas agents!
    let core = open_offline(&places, stage.join("core.db")).unwrap();
    let user_sees = memory::unasked(core.model(), &Caller::UserHere {});
    let browser_sees = memory::unasked(core.model(), &Caller::UserInBrowser { device: "dev_b1".parse().unwrap() });
    assert!(memory::notes(core.model(), &user_sees).unwrap().any(|(k, _)| *k == id));
    assert!(!memory::notes(core.model(), &browser_sees).unwrap().any(|(k, _)| *k == id));
}

#[test]
fn broken_memory_variants_report_names_lines_and_ignore_decoy_folder() {
    // 1. note-file-locked
    {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let exp = make_fixture(&root, Some("note-file-locked"));
        let locked = root.join("home/deckhand/memory/recall/fact.md");
        let _restore = ChmodRestore(vec![(locked, 0o600)]);
        let places = places_of(&root);
        let report = import_into_stage(&places, &read::read(&places), &root.join("stage"), None).unwrap();
        assert_eq!(report.notes_imported, exp["notes"].as_object().unwrap().len());
        assert_eq!(report.notes_unreadable.get("recall/fact.md"), Some(&UnreadableFile::All));
        assert!(report.names.iter().any(|n| n.ends_with("recall/fact.md")));
    }

    // 2. note-line-bad
    {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let exp = make_fixture(&root, Some("note-line-bad"));
        let places = places_of(&root);
        let report = import_into_stage(&places, &read::read(&places), &root.join("stage"), None).unwrap();
        assert_eq!(report.notes_imported, exp["notes"].as_object().unwrap().len());
        assert_eq!(report.notes_unreadable.get("recall/lesson.md"), Some(&UnreadableFile::Lines(vec![2])));
        assert!(report.names.iter().any(|n| n.ends_with("recall/lesson.md")) && report.names.iter().any(|n| n == "2"));
    }

    // 3. memory-folder-set (decoy note in home/elsewhere/memory/USER.md must NOT be imported)
    {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let exp = make_fixture(&root, Some("memory-folder-set"));
        let places = places_of(&root);
        let stage = root.join("stage");
        let report = import_into_stage(&places, &read::read(&places), &stage, None).unwrap();
        assert_eq!(report.notes_imported, exp["notes"].as_object().unwrap().len());
        let (notes, _, _) = open_stage_notes(&places, &stage);
        assert!(!notes.contains_key(&v1_note_id("mem_000000ff").unwrap()), "decoy folder note must not be imported");
    }

    // 4. main-folder-none (no home_dir -> 0 notes, but timelines STILL import with verified hashes!)
    {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let exp = make_fixture(&root, Some("main-folder-none"));
        let places = places_of(&root);
        let report = import_into_stage(&places, &read::read(&places), &root.join("stage"), None).unwrap();
        assert_eq!(report.notes_imported, 0);
        assert!(report.held.is_empty());
        assert_eq!(report.timelines.len(), exp["timelines"].as_object().unwrap().len());
        for tl in report.timelines.values() {
            assert_eq!(tl.hash_before, tl.hash_after);
        }
    }
}

#[test]
fn timeline_variants_wal_hot_journal_corrupt_and_damaged_scopes() {
    // 1. WAL, torn WAL, repacked, and hot-journal all import cleanly without touching v1's files!
    for variant in ["timelines-log", "timelines-log-torn", "timelines-repacked", "timelines-hot-journal"] {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let exp = make_fixture(&root, Some(variant));
        let places = places_of(&root);
        let before = snapshot_tree(&root.join("data"));
        let report = import_into_stage(&places, &read::read(&places), &root.join("stage"), None).unwrap();
        assert_tree_untouched(&before, &snapshot_tree(&root.join("data")), variant);
        let exp_tl = exp["timelines"].as_object().unwrap();
        assert_eq!(report.timelines.len(), exp_tl.len(), "{variant}");
        for (scope, want) in exp_tl {
            let got = report.timelines.get(scope).unwrap();
            assert_eq!(got.entries, want["entries"].as_object().unwrap().len(), "{variant} {scope}");
            assert_eq!(got.hash_before, got.hash_after, "{variant} {scope}");
        }
    }

    // 2. Unreadable / corrupt / empty / locked / linked database holds timelines & names file.
    for variant in ["timelines-cut", "timelines-corrupt", "timelines-empty", "timelines-locked", "timelines-linked"] {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let _ = make_fixture(&root, Some(variant));
        let db = root.join("data/memory-timelines.db");
        let _restore = ChmodRestore(vec![(db, 0o600)]);
        let places = places_of(&root);
        let report = import_into_stage(&places, &read::read(&places), &root.join("stage"), None).unwrap();
        assert!(report.timelines.is_empty(), "{variant}");
        assert_eq!(report.held.get("timelines").map(String::as_str), Some("memory-timelines.db"), "{variant}");
        assert!(report.names.iter().any(|n| n == "memory-timelines.db"), "{variant}");
    }

    // 3. Block-only damage (`timelines-block-gone`, `timelines-child-waits`): other scopes whole; damaged scope repaired & named.
    for variant in ["timelines-block-gone", "timelines-child-waits"] {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let exp = make_fixture(&root, Some(variant));
        let places = places_of(&root);
        let report = import_into_stage(&places, &read::read(&places), &root.join("stage"), None).unwrap();
        assert_eq!(report.timelines.len(), exp["timelines"].as_object().unwrap().len(), "{variant}");
        assert_eq!(report.damaged_timelines.len(), 1, "{variant}");
        assert!(report.names.iter().any(|n| n == "memory-timelines.db"), "{variant}");
        let dmg = &report.damaged_timelines[0];
        assert!(dmg.scope.ends_with("/harbor") && !dmg.missing.is_empty(), "{variant}: {dmg:?}");
        assert!(report.names.contains(&dmg.scope), "{variant}");
        let tl = report.timelines.get(&dmg.scope).unwrap();
        assert!(!tl.whole && tl.entries == 9 && tl.hash_before == tl.hash_after, "{variant}");
    }

    // 4. Entry gap (`timelines-gap`): other 4 scopes import whole; harbor's 8 readable entries preserved in history, zero fake entries invented!
    {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let _ = make_fixture(&root, Some("timelines-gap"));
        let places = places_of(&root);
        let report = import_into_stage(&places, &read::read(&places), &root.join("stage"), None).unwrap();
        assert_eq!(report.timelines.len(), 4, "4 whole scopes should still import");
        assert_eq!(report.damaged_timelines.len(), 1);
        let dmg = &report.damaged_timelines[0];
        assert!(dmg.scope.ends_with("/harbor"));
        assert!(dmg.missing.iter().any(|m| m == "entry 4"), "missing: {:?}", dmg.missing);
        assert_eq!(dmg.preserved_in_history, 8, "all 8 readable entries must be preserved in history");
    }
}

#[test]
fn sess_source_refs_resolve_to_conv_count_dropped_turns_and_keep_unresolved_as_plain_words() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let _ = make_fixture(&root, None);
    let places = places_of(&root);

    // Create a real Pi transcript in the test's fake home with one oversized line (which v1 skipped) before turn 1.
    let pi_dir = root.join("home/.pi/agent/sessions/proj-a");
    fs::create_dir_all(&pi_dir).unwrap();
    let conv_uuid = "11111111-2222-3333-4444-555555555555";
    let pi_file = pi_dir.join(format!("2026-12-26T00-00-00Z_{conv_uuid}.jsonl"));
    let huge = "x".repeat(70 * 1024);
    let pi_lines = format!(
        "{{\"type\":\"session\",\"id\":\"{conv_uuid}\",\"timestamp\":\"2026-12-26T00:00:00Z\",\"cwd\":\"/tmp\"}}\n\
         {{\"type\":\"message\",\"id\":\"m1\",\"timestamp\":\"2026-12-26T00:00:01Z\",\"message\":{{\"role\":\"user\",\"content\":[{{\"type\":\"text\",\"text\":\"{huge}\"}}]}}}}\n\
         {{\"type\":\"message\",\"id\":\"m2\",\"timestamp\":\"2026-12-26T00:00:02Z\",\"message\":{{\"role\":\"user\",\"content\":[{{\"type\":\"text\",\"text\":\"Second user message\"}}]}}}}\n"
    );
    fs::write(&pi_file, pi_lines).unwrap();

    // Compute v1's exact sess_<16hex> hash for `pi_file`.
    let hash_hex: String = Sha256::digest(pi_file.to_string_lossy().as_bytes())[..8].iter().map(|b| format!("{b:02x}")).collect();
    let sess_ref = format!("sess_{hash_hex}");
    let missing_ref = "sess_0000000000000000#9";

    let fact_path = root.join("home/deckhand/memory/recall/fact.md");
    let mut fact = fs::read_to_string(&fact_path).unwrap();
    // Note with resolved tag ref (carrying #1) + inline ref (#1 -> turn 2 in v2 because v1 skipped huge line 1!) + unresolved tag ref.
    fact.push_str(&format!("- [kind:fact v:1 src:agent refs:{sess_ref}#1,{missing_ref}] Confirmed in {sess_ref}#1 today. <!-- ^mem_778899aa -->\n"));
    fs::write(&fact_path, fact).unwrap();

    let stage = root.join("stage");
    let report = import_into_stage(&places, &read::read(&places), &stage, None).unwrap();
    let (notes, _, _) = open_stage_notes(&places, &stage);
    let note = notes.get(&v1_note_id("mem_778899aa").unwrap()).unwrap();

    // Tag ref resolved to v2's conv_<uuid>, turn #1 dropped in Note.chats and counted in dropped_turn_refs.
    assert_eq!(note.chats.len(), 1);
    assert_eq!(note.chats[0].conversation, ConversationId::named(conv_uuid).unwrap());
    assert_eq!(report.dropped_turn_refs, 1);
    // Inline ref rewritten to v2's `conv_<uuid>#2` (v1 turn 1 == v2 turn 2 after skipped 70 KiB line!).
    assert!(note.text.contains(&format!("conv_{conv_uuid}#2")), "inline ref not rewritten: {}", note.text);
    // Unresolved ref preserved as plain words and named in report.unresolved_refs.
    assert!(note.text.contains(missing_ref), "unresolved ref missing from text: {}", note.text);
    assert!(report.unresolved_refs.iter().any(|(id, r)| id == "mem_778899aa" && r == missing_ref));
}

#[test]
fn private_boundary_refuses_destination_inside_v1_search_roots() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let _ = make_fixture(&root, None);
    let places = places_of(&root);
    let v1 = read::read(&places);

    // 1. Direct child of <main>/memory must be refused before creating core.db.
    let bad_stage = root.join("home/deckhand/memory/nested-stage");
    let err = import_into_stage(&places, &v1, &bad_stage, None).unwrap_err();
    assert!(err.to_string().contains("v1 searches a private destination"), "{err}");
    assert!(!bad_stage.join("core.db").exists());

    // 2. Symlink pointing into <main>/atlas must also be refused.
    let link_stage = root.join("stage-link");
    std::os::unix::fs::symlink(root.join("home/deckhand/atlas"), &link_stage).unwrap();
    let err2 = import_into_stage(&places, &v1, &link_stage, None).unwrap_err();
    assert!(err2.to_string().contains("v1 searches a private destination"), "{err2}");
}

#[test]
fn pinned_budget_overflow_unpins_excess_without_dropping_notes() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let _ = make_fixture(&root, None);
    let places = places_of(&root);

    // Write 12 USER.md notes of ~300 chars each (~3,960 chars > PINNED_CHARS_MAX = 2,600).
    let user_path = root.join("home/deckhand/memory/USER.md");
    let mut user = String::new();
    for i in 0..12 {
        let body = format!("Pinned preference {i:02}: {}", "a".repeat(280));
        user.push_str(&format!("- [kind:preference v:1 src:user] {body} <!-- ^mem_aa{i:06x} -->\n"));
    }
    fs::write(&user_path, user).unwrap();

    let stage = root.join("stage");
    let report = import_into_stage(&places, &read::read(&places), &stage, None).unwrap();
    assert!(!report.notes_unpinned_for_budget.is_empty(), "expected overflow notes to be unpinned");
    assert!(report.notes_refused.is_empty(), "overflow pinned notes should be unpinned, not refused: {:?}", report.notes_refused);
    let (notes, _, _) = open_stage_notes(&places, &stage);
    for i in 0..12 {
        let id = v1_note_id(&format!("mem_aa{i:06x}")).unwrap();
        assert!(notes.contains_key(&id), "note {id} must be preserved");
    }
}

#[test]
fn bulk_import_ten_thousand_notes_scales_cleanly_with_verified_hashes() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let data = root.join("data");
    let home = root.join("home");
    let main = home.join("deckhand");
    let mem = main.join("memory");
    fs::create_dir_all(data.join("run")).unwrap();
    fs::create_dir_all(mem.join("recall")).unwrap();

    // 5 distinct projects -> 2,000 notes each = 10,000 notes (exact NOTES_MAX and NOTES_OF_ONE_MAX!).
    let mut projects = vec![];
    for p in 0..5 {
        let cwd = home.join(format!("work/proj{p}"));
        fs::create_dir_all(&cwd).unwrap();
        projects.push(serde_json::json!({"cwd": cwd.to_string_lossy(), "name": format!("Proj{p}"), "added": true}));
    }
    let ws = serde_json::json!({
        "v": 1,
        "projects": projects,
        "open_sessions": [],
        "settings": {"home_dir": main.to_string_lossy(), "folders": {}}
    });
    fs::write(data.join("workspace.json"), serde_json::to_string(&ws).unwrap()).unwrap();
    fs::write(mem.join("FORGOTTEN.md"), "- forbidden bulk phrase (2026-12-26, ^mem_ff000001)\n").unwrap();

    // Write 10,000 valid notes + 2 forgotten notes across recall/bulk.md.
    let mut bulk = String::with_capacity(1_100_000);
    bulk.push_str("- [kind:fact v:1 src:agent project:Proj0] Should be blocked by id. <!-- ^mem_ff000001 -->\n");
    bulk.push_str("- [kind:fact v:1 src:agent project:Proj1] Note repeats forbidden bulk phrase here. <!-- ^mem_ff000002 -->\n");
    for n in 0..10_000usize {
        let p = n % 5;
        bulk.push_str(&format!("- [kind:fact v:1 src:agent project:Proj{p}] Bulk note entry #{n} for project {p}. <!-- ^mem_{n:08x} -->\n"));
    }
    fs::write(mem.join("recall/bulk.md"), &bulk).unwrap();

    let places = places_of(&root);
    let v1 = read::read(&places);
    let stage = root.join("stage");

    let start = Instant::now();
    let report = import_into_stage(&places, &v1, &stage, None).unwrap();
    let elapsed = start.elapsed();

    assert_eq!(report.notes_imported, 10_000);
    assert_eq!(report.note_hashes.len(), 10_000);
    assert_eq!(report.notes_skipped_forgotten, 2);
    assert!(report.notes_refused.is_empty(), "refused: {:?}", report.notes_refused);
    assert!(elapsed.as_secs() < 30, "10,000-note bulk import took too long: {elapsed:?}");
}

#[test]
#[should_panic(expected = "outside its temporary folders")]
fn refuses_stage_outside_temp_in_tests() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let places = places_of(&root);
    let v1 = read::read(&places);
    let _ = import_into_stage(&places, &v1, Path::new("/home/not-a-fixture/stage"), None);
}
