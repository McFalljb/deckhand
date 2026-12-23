//! `editor.json`, in Deckhand's data folder: how the user wants the editors ([`EditorSettings`]).
//!
//! It is an object, one key to a setting ([`KEYS`]). A key that is not there is as shipped, and one this
//! window does not know stays as it is: a newer version, or another part of the window, has its own. It is
//! written whole, beside itself, and then put in its place, if it still is what was read; else nothing is
//! written, and the user is told to try again. (What another program writes between that last look and the change
//! of names is lost: the system has no way to say "only if".) A file that is no JSON object is said to be wrong
//! and is never written: the settings stay as they were until it is right again.
//!
//! It may be a link to where the user keeps it: that file is read and written, through the guard
//! ([`deckhand_find::Guard::open_linked`]), and the link stays one.
//!
//! It is not in `ui/`, where agents and mods write. Panels hear of it as `ui.editor` ([`EditorFile::view`])
//! and change it with [`deckhand_shell::SET_EDITOR`], which only the user's own press can send.

use std::fs::{self, File, TryLockError};
use std::io::{ErrorKind, Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use deckhand_editor::settings::{Autosave, EditorSettings, TAB_SIZES};
use serde_json::{Map, Value, json};

use crate::look;

pub const NAME: &str = "editor.json";
const SIZE_MAX: u64 = 1 << 20;
/// Another Deckhand that writes it is not waited for longer.
const LOCK_WAIT: Duration = Duration::from_millis(300);
const BUSY: &str = "another program is writing it. Try again";
const AUTOSAVE: [(&str, Autosave); 3] = [("off", Autosave::Off), ("pause", Autosave::Pause), ("leave", Autosave::Leave)];

/// A setting's key: takes its value into the settings (false: it is no value of it), what it may be, and what it is.
type Key = (&'static str, fn(&mut EditorSettings, &Value) -> bool, &'static str, fn(&EditorSettings) -> Value);

macro_rules! switch {
    ($name:ident) => {
        (stringify!($name), |s, v| v.as_bool().map(|on| s.$name = on).is_some(), "true or false", |s| s.$name.into())
    };
}

const KEYS: [Key; 9] = [
    (
        "autosave",
        |s, v| AUTOSAVE.iter().find(|(name, _)| v == name).map(|(_, own)| s.autosave = *own).is_some(),
        "\"off\", \"pause\" or \"leave\"",
        |s| AUTOSAVE.iter().find(|(_, own)| s.autosave == *own).map(|(name, _)| *name).into(),
    ),
    switch!(trim_spaces),
    switch!(final_newline),
    switch!(wrap_code),
    switch!(wrap_markdown),
    switch!(line_numbers),
    switch!(indent_guides),
    ("tab_size", |s, v| v.as_u64().map(|n| n as usize).filter(|n| TAB_SIZES.contains(n)).map(|n| s.tab_size = n).is_some(), "a number from 1 to 16", |s| s.tab_size.into()),
    switch!(hard_tabs),
];

/// The settings a file's text has, and what is wrong with one of them ("": nothing). `Err`: it is no file of settings.
fn read(text: &str) -> Result<(EditorSettings, String), String> {
    let said = object(text)?;
    let (mut settings, mut wrong) = (EditorSettings::default(), String::new());
    for (key, take, may_be, _) in KEYS {
        if let Some(value) = said.get(key)
            && !take(&mut settings, value)
        {
            wrong = format!("{NAME}: \"{key}\" must be {may_be}. It is as shipped until then.");
        }
    }
    Ok((settings, wrong))
}

fn object(text: &str) -> Result<Map<String, Value>, String> {
    match serde_json::from_str(text) {
        Ok(Value::Object(said)) => Ok(said),
        Ok(_) => Err("it is not an object, { … }".into()),
        Err(why) => Err(why.to_string()),
    }
}

/// The file's text and where it is, which is elsewhere than `path` if that is a link. None: there is none.
type Found = Option<(String, PathBuf)>;

fn find(path: &Path) -> Result<Found, String> {
    if fs::symlink_metadata(path).is_err_and(|why| why.kind() == ErrorKind::NotFound) {
        return Ok(None);
    }
    let (mut file, real) = look::guard().open_linked(path, SIZE_MAX).ok_or("it is not a file that Deckhand may read, or leads to none")?;
    let mut text = String::new();
    file.read_to_string(&mut text).map_err(|why| why.to_string())?;
    Ok(Some((text, real)))
}

fn not_written(why: &dyn std::fmt::Display) -> String {
    format!("{NAME} was not written: {why}")
}

fn broken(why: &str) -> String {
    format!("{NAME} cannot be read, and is left as it is: {why}. Correct it, or remove it to start again.")
}

#[derive(Clone, Default, PartialEq)]
pub struct EditorFile {
    /// None: there is no data folder.
    path: Option<PathBuf>,
    /// Where it leads, if that is elsewhere: as it was read last.
    real: Option<PathBuf>,
    settings: EditorSettings,
    problem: String,
}

impl EditorFile {
    pub fn open(folder: Option<&Path>) -> Self {
        let mut this = Self { path: folder.map(|folder| folder.join(NAME)), ..Self::default() };
        this.read_again();
        this
    }

    pub fn settings(&self) -> &EditorSettings {
        &self.settings
    }

    /// The file by its name in the data folder, and by the one a link there leads to.
    pub fn places(&self) -> Vec<PathBuf> {
        self.path.iter().chain(&self.real).cloned().collect()
    }

    /// Whether it is one of these files, by whatever name. (It looks at the disk.)
    pub fn is_among(&self, files: &[String]) -> bool {
        let is_it = |file: &Path| self.places().iter().any(|place| place == file || place.canonicalize().is_ok_and(|real| file.canonicalize().is_ok_and(|file| file == real)));
        files.iter().any(|file| is_it(Path::new(file)))
    }

    /// What is wrong with the file; "": nothing.
    pub fn problem(&self) -> &str {
        &self.problem
    }

    /// What panels are told of it: [`KEYS`], as [`Self::change`] takes them, and more.
    pub fn view(&self) -> Map<String, Value> {
        let mut view: Map<String, Value> = KEYS.iter().map(|(key, _, _, is)| ((*key).into(), is(&self.settings))).collect();
        view.insert("problem".into(), self.problem.clone().into());
        view.insert("path".into(), json!(self.path));
        view
    }

    /// Whether it is another than when it was read last.
    pub fn read_again(&mut self) -> bool {
        let Some(path) = &self.path else { return false };
        let found = find(path);
        if let Ok(found) = &found {
            self.real = found.as_ref().map(|(_, real)| real.clone()).filter(|real| path.is_symlink() && real != path);
        }
        let read = found.and_then(|found| found.map_or_else(|| Ok(Default::default()), |(text, _)| read(&text)));
        let (settings, problem) = read.unwrap_or_else(|why| (self.settings.clone(), broken(&why)));
        let other = (&settings, &problem) != (&self.settings, &self.problem);
        (self.settings, self.problem) = (settings, problem);
        other
    }

    /// No other Deckhand writes it while this is kept. One that does so now is waited for, but not for long: not
    /// on the window's thread.
    pub fn hold(&self) -> Result<File, String> {
        if cfg!(not(unix)) {
            return Err(not_written(&"editor settings cannot be changed on this system yet")); // (nor could it be read again: `find`)
        }
        let folder = self.path.as_deref().and_then(Path::parent).ok_or("Deckhand has no folder to keep it in")?;
        let held = fs::create_dir_all(folder).and_then(|()| File::open(folder)).map_err(|why| not_written(&why))?;
        let until = Instant::now() + LOCK_WAIT;
        loop {
            match held.try_lock() {
                Ok(()) => return Ok(held),
                Err(TryLockError::WouldBlock) if Instant::now() < until => std::thread::sleep(LOCK_WAIT / 30),
                Err(TryLockError::WouldBlock) => return Err(not_written(&BUSY)),
                Err(TryLockError::Error(why)) => return Err(not_written(&why)),
            }
        }
    }

    /// Sets some of [`KEYS`], while it is held ([`Self::hold`]). `Err`, and nothing is written: one of them cannot
    /// be that, the file is broken, or another program wrote it just now. (`read`: called between the two.)
    pub fn change(&mut self, _held: &File, changes: &Map<String, Value>, read: impl FnOnce()) -> Result<(), String> {
        for (name, value) in changes {
            let (key, take, may_be, _) = KEYS.iter().find(|(key, ..)| key == name).ok_or_else(|| format!("there is no editor setting `{name}`"))?;
            if !take(&mut EditorSettings::default(), value) {
                return Err(format!("{key} must be {may_be}"));
            }
        }
        let path = self.path.clone().ok_or("Deckhand has no folder to keep it in")?;
        let found = find(&path);
        let said = found.as_ref().map_err(String::clone).and_then(|found| found.as_ref().map_or_else(|| Ok(Map::new()), |(text, _)| object(text)));
        let mut said = said.map_err(|why| {
            self.read_again();
            broken(&why)
        })?;
        read();
        said.extend(changes.clone());
        let to = found.as_ref().ok().and_then(Option::as_ref).map_or(&path, |(_, real)| real);
        write(to, &format!("{:#}\n", Value::Object(said)), || find(&path) == found).map_err(|why| not_written(&why))?;
        self.read_again();
        Ok(())
    }
}

/// The file is the old one or the new one, never a part. Nothing is done if it is no more what was read
/// (`is_as_read`, asked last).
fn write(path: &Path, text: &str, is_as_read: impl Fn() -> bool) -> std::io::Result<()> {
    let beside = path.with_file_name(format!(".{NAME}.{}", std::process::id()));
    let written = File::create(&beside).and_then(|mut file| {
        file.write_all(text.as_bytes())?;
        if let Ok(was) = fs::metadata(path) {
            file.set_permissions(was.permissions())?;
        }
        file.sync_all()?;
        if is_as_read() { fs::rename(&beside, path) } else { Err(std::io::Error::other(BUSY)) }
    });
    if written.is_err() {
        drop(fs::remove_file(&beside));
    }
    written
}

#[cfg(test)]
mod tests {
    use super::*;

    impl EditorFile {
        fn set(&mut self, changes: &Map<String, Value>) -> Result<(), String> {
            self.set_after(changes, || ())
        }

        fn set_after(&mut self, changes: &Map<String, Value>, read: impl FnOnce()) -> Result<(), String> {
            let held = self.hold()?;
            self.change(&held, changes, read)
        }
    }

    fn changes(value: Value) -> Map<String, Value> {
        value.as_object().unwrap().clone()
    }

    #[cfg(not(unix))]
    #[test]
    fn where_it_cannot_be_held_nothing_is_written() {
        let dir = tempfile::tempdir().unwrap();
        let refused = EditorFile::open(Some(dir.path())).set(&changes(json!({ "tab_size": 2 }))).unwrap_err();
        assert!(refused.contains("cannot be changed on this system"), "{refused}");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[cfg(unix)] // (elsewhere the settings cannot be changed)
    #[test]
    fn every_setting_goes_round_and_what_is_not_known_stays() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(NAME);
        let mut file = EditorFile::open(Some(dir.path()));
        assert_eq!((file.settings(), file.problem()), (&EditorSettings::default(), ""), "no file: as shipped");
        assert!(!path.exists(), "and none is made for that");

        fs::write(&path, r#"{"language_servers": {"rust": {"on": true}}, "tab_size": 3}"#).unwrap();
        assert!(file.read_again() && !file.read_again());
        let all = json!({ "autosave": "leave", "trim_spaces": true, "final_newline": true, "wrap_code": true, "wrap_markdown": false, "line_numbers": false, "indent_guides": false, "tab_size": 8, "hard_tabs": true });
        for (key, value) in changes(all.clone()) {
            assert_ne!(file.view()[&key], value, "{key}: a value of its own");
            file.set(&changes(json!({ key.clone(): value }))).unwrap();
            assert_eq!(file.view()[&key], value);
        }
        assert_eq!(all.as_object().unwrap().len(), KEYS.len());
        assert_eq!(EditorFile::open(Some(dir.path())).settings(), file.settings());
        let written: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(written["language_servers"], json!({ "rust": { "on": true } }));
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1, "nothing is left beside it");
    }

    #[cfg(unix)] // (elsewhere the settings cannot be changed)
    #[test]
    fn a_broken_file_is_said_and_left_as_it_is() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(NAME);
        let mut file = EditorFile::open(Some(dir.path()));
        file.set(&changes(json!({ "tab_size": 2 }))).unwrap();
        for text in ["{\"tab_size\": 8,", "", "[8]", "{} {}"] {
            fs::write(&path, text).unwrap();
            // (whether or not it was heard of yet)
            assert!(file.set(&changes(json!({ "tab_size": 4 }))).unwrap_err().contains("left as it is"), "{text}");
            assert!(file.problem().contains("cannot be read"));
            assert_eq!((file.settings().tab_size, fs::read_to_string(&path).unwrap().as_str()), (2, text), "the settings stay, and so does the file");
        }
        // one wrong value: the others count, and choosing another puts it right
        fs::write(&path, r#"{"tab_size": 99, "wrap_code": true}"#).unwrap();
        file.read_again();
        assert!(file.problem().contains("tab_size") && file.settings().wrap_code);
        assert_eq!(file.settings().tab_size, 4);
        for wrong in [json!({ "tab_size": 0 }), json!({ "autosave": "often" }), json!({ "wrap_code": 1 }), json!({ "language_servers": {} }), json!({ "tab_size": 2, "nothing": 1 })] {
            assert!(file.set(&changes(wrong)).is_err());
        }
        assert_eq!(fs::read_to_string(&path).unwrap(), r#"{"tab_size": 99, "wrap_code": true}"#);
        file.set(&changes(json!({ "tab_size": 8 }))).unwrap();
        assert_eq!((file.problem(), file.settings().tab_size), ("", 8));
        fs::remove_file(&path).unwrap();
        assert!(file.read_again() && *file.settings() == EditorSettings::default());
        assert!(EditorFile::open(None).set(&changes(json!({ "tab_size": 8 }))).is_err());
    }

    #[cfg(unix)] // (elsewhere the settings cannot be changed)
    #[test]
    fn two_writers_keep_each_others_settings() {
        let dir = tempfile::tempdir().unwrap();
        let write = |key: &'static str, other: &'static str| {
            let mut file = EditorFile::open(Some(dir.path()));
            // (one that finds it taken for too long is told so, and tries again)
            let mut set = move |i| match file.set(&changes(json!({ key: i % 2 == 0, other: i % 2 == 1 }))) {
                Err(why) if why.contains(BUSY) => false,
                done => done.is_ok() || panic!("{done:?}"),
            };
            move || (0..60).for_each(|i| while !set(i) {})
        };
        std::thread::scope(|all| {
            all.spawn(write("wrap_code", "trim_spaces"));
            all.spawn(write("hard_tabs", "final_newline"));
            // whoever reads meanwhile sees a whole file
            all.spawn(|| (0..200).for_each(|_| assert_eq!(EditorFile::open(Some(dir.path())).problem(), "")));
        });
        let file = EditorFile::open(Some(dir.path()));
        let s = file.settings();
        assert_eq!((s.wrap_code, s.trim_spaces, s.hard_tabs, s.final_newline), (false, true, false, true));
    }

    #[cfg(unix)]
    #[test]
    fn a_link_to_the_users_own_place_stays_one() {
        let (dir, own) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let theirs = own.path().join("mine.json");
        fs::write(&theirs, "{}").unwrap();
        std::os::unix::fs::symlink(&theirs, dir.path().join(NAME)).unwrap();
        let mut file = EditorFile::open(Some(dir.path()));
        file.set(&changes(json!({ "tab_size": 2 }))).unwrap();
        assert!(fs::read_to_string(&theirs).unwrap().contains("\"tab_size\": 2"));
        assert!(dir.path().join(NAME).is_symlink());
        assert_eq!(file.places(), [dir.path().join(NAME), theirs.canonicalize().unwrap()]);
        // one that leads nowhere is not made a file of its own
        fs::remove_file(&theirs).unwrap();
        assert!(file.set(&changes(json!({ "tab_size": 8 }))).is_err());
        assert!(dir.path().join(NAME).is_symlink() && !theirs.exists());
        assert_eq!(file.settings().tab_size, 2);
    }

    /// Neither read nor written, by whatever name.
    #[cfg(unix)]
    #[test]
    fn a_link_to_a_file_that_is_guarded_is_not_followed() {
        let (dir, own) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let secret = own.path().join(".env");
        fs::write(&secret, r#"{"tab_size": 2}"#).unwrap();
        std::os::unix::fs::symlink(&secret, dir.path().join(NAME)).unwrap();
        let mut file = EditorFile::open(Some(dir.path()));
        assert_eq!((file.settings(), file.problem().contains("may read")), (&EditorSettings::default(), true));
        assert!(file.set(&changes(json!({ "tab_size": 8 }))).is_err());
        assert_eq!(fs::read_to_string(&secret).unwrap(), r#"{"tab_size": 2}"#);
    }

    /// What another program, which knows of no lock, writes between the reading and the writing stays.
    #[cfg(unix)] // (elsewhere the settings cannot be changed)
    #[test]
    fn what_is_written_meanwhile_is_not_written_over() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(NAME);
        let mut file = EditorFile::open(Some(dir.path()));
        for before in [None, Some(r#"{"tab_size": 3}"#)] {
            for theirs in [r#"{"hard_tabs": true, "mine": 1}"#, "{"] {
                fs::remove_file(&path).ok();
                before.into_iter().for_each(|text| fs::write(&path, text).unwrap());
                let refused = file.set_after(&changes(json!({ "wrap_code": true })), || fs::write(&path, theirs).unwrap()).unwrap_err();
                assert!(refused.contains("Try again"), "{refused}");
                assert_eq!((fs::read_to_string(&path).unwrap().as_str(), fs::read_dir(dir.path()).unwrap().count()), (theirs, 1));
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn with_no_lock_nothing_is_written() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let mut file = EditorFile::open(Some(dir.path()));
        // a folder that can be written in, but not opened
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o300)).unwrap();
        let refused = file.set(&changes(json!({ "tab_size": 2 })));
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
        assert!(refused.unwrap_err().contains("was not written"));
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }
}
