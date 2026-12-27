//! Deckhand's own files: what is kept when one can't be read, and when one was changed.

use std::{
    fs,
    path::Path,
    time::{Duration, SystemTime},
};

use deckhand_files::{
    json_file::{JsonFile, LoadError, good_entries},
    read::ReadError,
    sealed::{Kind, read_sealed, write_sealed},
    write::{Lasts, WriteError},
};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug, Default)]
struct Machines {
    machines: Vec<serde_json::Value>,
    #[serde(default)]
    note: String,
}

#[derive(Serialize, Deserialize, PartialEq, Debug)]
struct Machine {
    id: u64,
    name: String,
}

const NOW: SystemTime = SystemTime::UNIX_EPOCH;

fn open(path: &Path) -> (JsonFile<Machines>, Result<Option<Machines>, LoadError>) {
    JsonFile::open(path, 1000, Lasts::Crash, NOW)
}

fn names(folder: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(folder).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();
    names.sort();
    names
}

#[test]
fn what_is_saved_is_read_again() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("deep/m.json");
    let (mut file, none) = open(&path);
    assert!(none.unwrap().is_none());
    let value = Machines { machines: vec![], note: "ü \" \n \u{1}".into() };
    file.save(&value, NOW).unwrap();
    assert_eq!(open(&path).1.unwrap().unwrap(), value);
    assert!(fs::read_to_string(&path).unwrap().ends_with("}\n"));
    assert_eq!(names(path.parent().unwrap()), ["m.json"]);
}

#[test]
fn what_a_newer_version_wrote_is_kept_before_it_is_lost() {
    #[derive(Serialize, Deserialize)]
    struct Known {
        name: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        port: Option<u16>,
        #[serde(default)]
        tags: std::collections::HashSet<String>,
        #[serde(default)]
        kind: Kind,
        #[serde(default)]
        below: Vec<Known>,
    }
    #[derive(Serialize, Deserialize, Default)]
    #[serde(rename_all = "lowercase")]
    enum Kind {
        #[default]
        One,
        #[serde(other)]
        Other,
    }
    let cases = [
        (r#"{"name":"a"}"#, false),
        (r#"{"name":"a","port":null,"below":[{"name":"b"}]}"#, false),
        // a set has no order
        (r#"{"tags":["5","4","3","2","1","6"],"port":1,"name":"a"}"#, false),
        (r#"{"name":"a","new":1}"#, true),
        (r#"{"name":"a","new":{}}"#, true),
        (r#"{"name":"a","below":[{"name":"b"},{"name":"c","new":false}]}"#, true),
        (r#"{"name":"a","tags":["1","1"]}"#, true),
        // a kind that only the newer one has
        (r#"{"name":"a","kind":"two"}"#, true),
    ];
    for (text, is_kept) in cases {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("m.json");
        fs::write(&path, text).unwrap();
        for _ in 0..2 {
            let (mut file, loaded) = JsonFile::<Known>::open(&path, 1000, Lasts::Crash, NOW);
            let value = loaded.unwrap().unwrap();
            file.save(&value, NOW).unwrap();
            file.save(&value, NOW).unwrap();
        }
        // once, and not again for what this version has written
        let copies: Vec<_> = names(dir.path()).into_iter().filter(|name| name != "m.json").collect();
        assert_eq!(copies, if is_kept { vec!["m.json.unreadable-0"] } else { vec![] }, "{text}");
        assert!(copies.iter().all(|name| fs::read_to_string(dir.path().join(name)).unwrap() == text));
    }
}

#[test]
fn a_file_that_cannot_be_read_is_moved_aside_before_it_is_written() {
    let bad: [&[u8]; 6] = [b"{\"machines\":", b"", b"[]", b"{\"machines\":[]} x", b"{\"machines\":[],\"note\":\"\xff\"}", &[b' '; 2000]];
    for text in bad {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("m.json");
        fs::write(&path, text).unwrap();
        fs::write(dir.path().join("m.json.unreadable-7"), "an earlier one").unwrap();
        let (mut file, loaded) = open(&path);
        assert!(loaded.is_err());
        assert_eq!(fs::read(&path).unwrap(), text, "reading changes nothing");
        file.save(&Machines::default(), NOW + Duration::from_secs(7)).unwrap();
        file.save(&Machines::default(), NOW + Duration::from_secs(8)).unwrap();
        assert_eq!(names(dir.path()), ["m.json", "m.json.unreadable-7", "m.json.unreadable-7-2"], "once, and over nothing");
        assert_eq!(fs::read(dir.path().join("m.json.unreadable-7-2")).unwrap(), text);
        assert!(open(&path).1.unwrap().is_some());
    }
}

#[test]
fn one_bad_entry_costs_neither_the_others_nor_itself() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("m.json");
    let text = r#"{"machines":[{"id":1,"name":"a"},{"id":"x"},{"id":2,"name":"b"}]}"#;
    fs::write(&path, text).unwrap();
    let (mut file, loaded) = open(&path);
    let (good, bad) = good_entries::<Machine>(loaded.unwrap().unwrap().machines);
    assert_eq!((good.len(), bad), (2, 1));
    file.keep_a_copy();
    file.save(&Machines::default(), NOW).unwrap();
    assert_eq!(names(dir.path()), ["m.json", "m.json.unreadable-0"]);
    assert_eq!(fs::read_to_string(dir.path().join("m.json.unreadable-0")).unwrap(), text);
    assert_eq!(open(&path).1.unwrap().unwrap(), Machines::default());
}

#[test]
fn a_file_that_is_read_but_of_no_use_is_moved_aside_and_one_that_is_gone_is_not_missed() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("m.json");
    fs::write(&path, r#"{"machines":[]}"#).unwrap();
    let (mut file, _) = open(&path);
    file.move_aside();
    file.save(&Machines::default(), NOW).unwrap();
    assert_eq!(names(dir.path()), ["m.json", "m.json.unreadable-0"]);
    file.move_aside();
    fs::remove_file(&path).unwrap();
    file.save(&Machines::default(), NOW).unwrap();
    assert_eq!(names(dir.path()), ["m.json", "m.json.unreadable-0"]);
}

#[test]
fn what_a_save_left_behind_is_swept_when_the_file_is_opened() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("m.json");
    fs::write(dir.path().join("m.json.tmp-0123456789abcdef"), "half").unwrap();
    let at = |now| drop(JsonFile::<Machines>::open(&path, 1000, Lasts::Crash, now));
    at(SystemTime::now());
    assert_eq!(names(dir.path()).len(), 1);
    at(SystemTime::now() + Duration::from_secs(120));
    assert!(names(dir.path()).is_empty());
}

#[test]
fn a_link_is_neither_read_nor_replaced() {
    let dir = tempfile::tempdir().unwrap();
    let (path, other) = (dir.path().join("m.json"), dir.path().join("other"));
    fs::write(&other, r#"{"machines":[]}"#).unwrap();
    std::os::unix::fs::symlink(&other, &path).unwrap();
    let (mut file, loaded) = open(&path);
    assert!(matches!(loaded, Err(LoadError::Read(ReadError::Link))));
    file.save(&Machines { note: "x".into(), ..Machines::default() }, NOW).unwrap();
    assert_eq!(fs::read_to_string(&other).unwrap(), r#"{"machines":[]}"#);
    assert!(dir.path().join("m.json.unreadable-0").is_symlink());
}

#[test]
fn what_could_not_be_read_again_is_not_written() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("m.json");
    let value = |more: usize| Machines { machines: vec![], note: "x".repeat(1000 - r#"{"machines":[],"note":""}"#.len() - 1 + more) };
    let (mut file, _) = open(&path);
    file.save(&value(0), NOW).unwrap();
    assert_eq!((fs::metadata(&path).unwrap().len(), open(&path).1.unwrap()), (1000, Some(value(0))));
    // and nothing is moved for it
    file.move_aside();
    assert!(matches!(file.save(&value(1), NOW), Err(WriteError::TooLarge)));
    assert_eq!((names(dir.path()), open(&path).1.unwrap()), (vec!["m.json".to_owned()], Some(value(0))));
    // nor is one that is written in more levels than are read
    let deep = |levels: usize| Machines { machines: vec![(0..levels).fold(serde_json::Value::Null, |inner, _| vec![inner].into())], note: String::new() };
    let deepest = (0..200).take_while(|levels| serde_json::from_slice::<Machines>(&serde_json::to_vec(&deep(*levels)).unwrap()).is_ok()).last().unwrap();
    assert!(matches!(file.save(&deep(deepest + 1), NOW), Err(WriteError::Unreadable(_))));
    assert_eq!((names(dir.path()), open(&path).1.unwrap()), (vec!["m.json".to_owned()], Some(value(0))));
    file.save(&deep(deepest), NOW).unwrap();
    assert_eq!(open(&path).1.unwrap(), Some(deep(deepest)));
}

const HANDOVER: Kind = Kind::new("handover");
const KEY: [u8; 32] = [7; 32];

#[test]
fn sealed_state_is_read_only_as_it_was_written() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("h");
    let read = |kind, key: &[u8; 32], most| read_sealed(&path, kind, key, most).unwrap();
    assert!(read(HANDOVER, &KEY, 100).is_none());
    for text in [&b"{\"a\":1}\nand more"[..], b"", b"\n"] {
        write_sealed(&path, HANDOVER, text, &KEY, 100, Lasts::Crash).unwrap();
        assert_eq!(read(HANDOVER, &KEY, 100).unwrap(), text);
        assert!(read(Kind::new("tokens"), &KEY, 100).is_none(), "another kind");
        assert!(read(HANDOVER, &[8; 32], 100).is_none(), "another key");
        // any byte changed, and any cut
        let whole = fs::read(&path).unwrap();
        for at in 0..whole.len() {
            let mut changed = whole.clone();
            changed[at] ^= 1;
            fs::write(&path, &changed).unwrap();
            assert!(read(HANDOVER, &KEY, 100).is_none(), "byte {at}");
            fs::write(&path, &whole[..at]).unwrap();
            assert!(read(HANDOVER, &KEY, 100).is_none(), "cut at {at}");
        }
    }
    assert!(matches!(write_sealed(&path, HANDOVER, &[b'x'; 11], &KEY, 10, Lasts::Crash), Err(WriteError::TooLarge)));
    write_sealed(&path, HANDOVER, &[b'x'; 11], &KEY, 11, Lasts::Crash).unwrap();
    assert!(matches!(read_sealed(&path, HANDOVER, &KEY, 10), Err(ReadError::TooLarge)));
}

/// The seal is HMAC-SHA256 and nothing of our own: the same text sealed by Python's `hmac`.
#[test]
fn the_seal_is_a_plain_hmac() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("h");
    write_sealed(&path, HANDOVER, b"text", &KEY, 100, Lasts::Crash).unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), "deckhand-mac 1 handover 3b45e0783d5a4e3da3751c5c303ab6cde694f8ddc2c76a296c13fc4b9be14743\ntext");
}
