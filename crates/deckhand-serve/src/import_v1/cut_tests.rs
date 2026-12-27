//! The public switch steps against a throwaway pair of data folders.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, symlink};
use std::path::{Path, PathBuf};

use super::look::{self, Identity, Process, Processes, Role};
use super::*;

struct Home {
    _temp: tempfile::TempDir,
    places: [Places; 2],
    data: PathBuf,
    old: PathBuf,
}

impl Home {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let [home, scratch, data, old] = ["home", "scratch", "Deckhand", "pi-desk"].map(|name| root.join(name));
        for path in [&home, &scratch, &data, &root.join("run")] { fs::DirBuilder::new().mode(0o700).create(path).unwrap(); }
        let places = [(&data, "run"), (&old, "old-run")].map(|(folder, run)| Places::new(&home, Folders { data: folder.clone(), run: root.join(run) }, vec![], &scratch));
        fs::write(data.join("workspace.json"), r#"{"v":1,"open_sessions":[{"pi_session_id":"chat","cwd":"/a","tabs":[{"kind":"shell","cwd":"/a"},{"kind":"browser","url":"https://example.invalid/path?hidden#also-hidden"}]}]}"#).unwrap();
        Self { _temp: temp, places, data, old }
    }
}

#[derive(Default)]
struct World {
    live: Vec<Process>,
}

impl Processes for World {
    fn user(&self) -> u32 { 42 }
    fn list(&mut self, folders: &Folders) -> io::Result<Vec<Process>> {
        Ok(if folders.data.join("workspace.json").exists() { self.live.clone() } else { vec![] })
    }
    fn answers(&mut self, socket: &Path) -> io::Result<bool> { deckhand_os::sock::is_answered(socket) }
}

fn process(pid: i32, role: Role) -> Process {
    Process { who: Identity { pid, birth: 1, user: 42, program: format!("program-{pid}") }, group: pid, conversation: None, role }
}

type Image = BTreeMap<PathBuf, (u32, u64, i64, i64, Vec<u8>)>;
fn image(root: &Path) -> Image {
    let mut all = Image::new();
    let mut todo = vec![root.to_owned()];
    while let Some(path) = todo.pop() {
        let m = path.symlink_metadata().unwrap();
        if m.is_dir() { todo.extend(look::names(&path).unwrap()); }
        let contents = if m.is_file() { fs::read(&path).unwrap() } else { vec![] };
        all.insert(path, (m.mode(), m.ino(), m.mtime(), m.mtime_nsec(), contents));
    }
    all
}

#[test]
fn checking_is_read_only_and_finds_a_lone_holder() {
    let h = Home::new();
    let mut world = World::default();
    let lock = File::create(h.data.join("instance.lock")).unwrap();
    lock.lock_shared().unwrap();
    fs::write(h.data.join("workspace.json.tmp"), "leave it").unwrap();
    let before = (image(&h.data), image(&h.places[0].folders.run));
    for _ in 0..3 {
        let report = look::check(&h.places, &mut world).unwrap();
        assert!(report.running);
        assert_eq!(report.list.sessions.len(), 1);
        let text = serde_json::to_string(&report).unwrap();
        assert!(text.contains("example.invalid/path") && !text.contains("hidden"));
        assert_eq!((image(&h.data), image(&h.places[0].folders.run)), before);
    }
    drop(lock);
    assert!(!look::check(&h.places, &mut world).unwrap().running);
    let socket = h.places[0].folders.run.join("holder-12345678.sock");
    let _listener = deckhand_os::sock::listen(&socket).unwrap();
    let before = (image(&h.data), image(&h.places[0].folders.run));
    assert!(look::check(&h.places, &mut world).unwrap().running);
    assert_eq!((image(&h.data), image(&h.places[0].folders.run)), before);
}

#[test]
fn two_data_folders_require_one_unambiguous_source() {
    let h = Home::new();
    let check = || look::check(&h.places, &mut World::default());
    symlink(&h.data, &h.old).unwrap();
    assert_eq!(check().unwrap().data, h.data);
    fs::remove_file(&h.old).unwrap();
    fs::create_dir(&h.old).unwrap();
    fs::write(h.old.join("workspace.json"), r#"{"v":1}"#).unwrap();
    let why = check().unwrap_err().to_string();
    assert!(why.contains("Deckhand") && why.contains("pi-desk"));
    fs::remove_file(h.data.join("workspace.json")).unwrap();
    assert_eq!(check().unwrap().data, h.old);
}
