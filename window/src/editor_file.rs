//! `editor.json`, in Deckhand's data folder: how the user wants the editors ([`EditorSettings`]).
//!
//! It is an object, one key to a setting ([`KEYS`]). A key that is not there is as shipped, and one this
//! window does not know stays as it is: a newer version, or another part of the window, has its own. It is
//! written whole, beside itself, and then put in its place; what another program wrote meanwhile stays,
//! but for the keys that were changed here. A file that is no JSON object is said to be wrong and is never
//! written: the settings stay as they were until it is right again.
//!
//! It is not in `ui/`, where agents and mods write. Panels hear of it as `ui.editor` ([`EditorFile::view`])
//! and change it with [`deckhand_shell::SET_EDITOR`], which only the user's own press can send.

use std::fs::{self, File};
use std::io::{ErrorKind, Write as _};
use std::path::{Path, PathBuf};

use deckhand_editor::settings::{Autosave, EditorSettings, TAB_SIZES};
use serde_json::{Map, Value, json};

pub const NAME: &str = "editor.json";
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

/// None: there is no such file.
fn text_of(path: &Path) -> Result<Option<String>, String> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(why) if why.kind() == ErrorKind::NotFound => Ok(None),
        Err(why) => Err(why.to_string()),
    }
}

fn broken(why: &str) -> String {
    format!("{NAME} cannot be read, and is left as it is: {why}. Correct it, or remove it to start again.")
}

#[derive(Default)]
pub struct EditorFile {
    /// None: there is no data folder.
    path: Option<PathBuf>,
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

    /// What is wrong with the file; "": nothing.
    pub fn problem(&self) -> &str {
        &self.problem
    }

    /// What panels are told of it.
    pub fn view(&self) -> Value {
        let mut view: Map<String, Value> = KEYS.iter().map(|(key, _, _, is)| ((*key).into(), is(&self.settings))).collect();
        view.insert("problem".into(), self.problem.clone().into());
        view.insert("path".into(), json!(self.path));
        view.into()
    }

    /// Whether it is another than when it was read last.
    pub fn read_again(&mut self) -> bool {
        let Some(path) = &self.path else { return false };
        let read = text_of(path).and_then(|text| text.map_or_else(|| Ok(Default::default()), |text| read(&text)));
        let (settings, problem) = read.unwrap_or_else(|why| (self.settings.clone(), broken(&why)));
        let other = (&settings, &problem) != (&self.settings, &self.problem);
        (self.settings, self.problem) = (settings, problem);
        other
    }

    /// Sets some of [`KEYS`]. `Err`, and nothing is written: one of them cannot be that, or the file is broken.
    pub fn change(&mut self, changes: &Map<String, Value>) -> Result<(), String> {
        let mut tried = EditorSettings::default();
        for (name, value) in changes {
            let (key, take, may_be, _) = KEYS.iter().find(|(key, ..)| key == name).ok_or_else(|| format!("there is no editor setting `{name}`"))?;
            if !take(&mut tried, value) {
                return Err(format!("{key} must be {may_be}"));
            }
        }
        let path = self.path.as_ref().ok_or("Deckhand has no folder to keep it in")?;
        // (a link to where the user keeps it stays one)
        let path = path.canonicalize().unwrap_or_else(|_| path.clone());
        let folder = path.parent().ok_or("Deckhand has no folder to keep it in")?;
        fs::create_dir_all(folder).map_err(|why| why.to_string())?;
        // another Deckhand waits here until this one is done, and then reads what it wrote
        let _held = File::open(folder).and_then(|folder| folder.lock().map(|()| folder));
        let mut said = match text_of(&path).and_then(|text| text.as_deref().map_or_else(|| Ok(Map::new()), object)) {
            Ok(said) => said,
            Err(why) => {
                self.read_again();
                return Err(broken(&why));
            }
        };
        said.extend(changes.clone());
        write(&path, &format!("{:#}\n", Value::Object(said))).map_err(|why| format!("{NAME} was not written: {why}"))?;
        self.read_again();
        Ok(())
    }
}

/// The file is the old one or the new one, never a part.
fn write(path: &Path, text: &str) -> std::io::Result<()> {
    let beside = path.with_file_name(format!(".{NAME}.{}", std::process::id()));
    let written = File::create(&beside).and_then(|mut file| {
        file.write_all(text.as_bytes())?;
        if let Ok(was) = fs::metadata(path) {
            file.set_permissions(was.permissions())?;
        }
        file.sync_all()
    });
    written.and_then(|()| fs::rename(&beside, path)).inspect_err(|_| drop(fs::remove_file(&beside)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn changes(value: Value) -> Map<String, Value> {
        value.as_object().unwrap().clone()
    }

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
            file.change(&changes(json!({ key.clone(): value }))).unwrap();
            assert_eq!(file.view()[&key], value);
        }
        assert_eq!(all.as_object().unwrap().len(), KEYS.len());
        assert_eq!(EditorFile::open(Some(dir.path())).settings(), file.settings());
        let written: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(written["language_servers"], json!({ "rust": { "on": true } }));
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1, "nothing is left beside it");
    }

    #[test]
    fn a_broken_file_is_said_and_left_as_it_is() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(NAME);
        let mut file = EditorFile::open(Some(dir.path()));
        file.change(&changes(json!({ "tab_size": 2 }))).unwrap();
        for text in ["{\"tab_size\": 8,", "", "[8]", "{} {}"] {
            fs::write(&path, text).unwrap();
            // (whether or not it was heard of yet)
            assert!(file.change(&changes(json!({ "tab_size": 4 }))).unwrap_err().contains("left as it is"), "{text}");
            assert!(file.problem().contains("cannot be read"));
            assert_eq!((file.settings().tab_size, fs::read_to_string(&path).unwrap().as_str()), (2, text), "the settings stay, and so does the file");
        }
        // one wrong value: the others count, and choosing another puts it right
        fs::write(&path, r#"{"tab_size": 99, "wrap_code": true}"#).unwrap();
        file.read_again();
        assert!(file.problem().contains("tab_size") && file.settings().wrap_code);
        assert_eq!(file.settings().tab_size, 4);
        for wrong in [json!({ "tab_size": 0 }), json!({ "autosave": "often" }), json!({ "wrap_code": 1 }), json!({ "language_servers": {} }), json!({ "tab_size": 2, "nothing": 1 })] {
            assert!(file.change(&changes(wrong)).is_err());
        }
        assert_eq!(fs::read_to_string(&path).unwrap(), r#"{"tab_size": 99, "wrap_code": true}"#);
        file.change(&changes(json!({ "tab_size": 8 }))).unwrap();
        assert_eq!((file.problem(), file.settings().tab_size), ("", 8));
        fs::remove_file(&path).unwrap();
        assert!(file.read_again() && *file.settings() == EditorSettings::default());
        assert!(EditorFile::open(None).change(&changes(json!({ "tab_size": 8 }))).is_err());
    }

    #[test]
    fn two_writers_keep_each_others_settings() {
        let dir = tempfile::tempdir().unwrap();
        let write = |key: &'static str, other: &'static str| {
            let mut file = EditorFile::open(Some(dir.path()));
            move || (0..60).for_each(|i| file.change(&changes(json!({ key: i % 2 == 0, other: i % 2 == 1 }))).unwrap())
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
        EditorFile::open(Some(dir.path())).change(&changes(json!({ "tab_size": 2 }))).unwrap();
        assert!(fs::read_to_string(&theirs).unwrap().contains("\"tab_size\": 2"));
        assert!(dir.path().join(NAME).is_symlink());
    }
}
