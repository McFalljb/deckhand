//! A file or folder gets another name or place (`rename_path`) by a panel. Text that is not saved cannot go
//! along: the core knows an open document by the file it was opened from, and gives its text up only with
//! it, so a save after the move would write the old name again and leave the new one as it was. So a rename
//! is refused while there is such text, as `{ok: false, error, unsaved: [the files]}`, and `save_and_rename`
//! ([`deckhand_shell::SAVE_AND_RENAME`]) saves them first.

use std::{
    collections::HashSet,
    path::{Component, Path},
    time::Duration,
};

use deckhand_editor::doc_sync::{OpEnd, SyncEvent};
use deckhand_find::real_path;
use gpui_kit::{App, AppContext as _, AsyncApp, Entity, FutureExt as _};
use serde_json::{Value, json};

use crate::surfaces::Surfaces;

/// The core has this long to save a file.
const ANSWERS: Duration = Duration::from_secs(10);

/// Whether any file has text that is not saved: else there is nothing to wait for.
pub fn may_wait(surfaces: &Entity<Surfaces>, cx: &mut App) -> bool {
    if let Some(window) = surfaces.read(cx).window() {
        let _ = window.update(cx, |_, window, cx| surfaces.update(cx, |s, cx| s.absorb_typed(window, cx)));
    }
    !surfaces.read(cx).unsaved_files(cx).is_empty()
}

/// Nothing at `from` has unsaved text any more; or else the answer to who asked.
pub async fn ready(surfaces: &Entity<Surfaces>, from: String, save: bool, cx: &mut AsyncApp) -> Result<(), Value> {
    let refused = |why: String, files: &[String]| Err(json!({ "ok": false, "error": why, "unsaved": files }));
    // (the core has the folder it starts from, and its own way with `..`)
    if !Path::new(&from).is_absolute() || Path::new(&from).components().any(|part| part == Component::ParentDir) {
        return Err(json!({ "ok": false, "error": "Not renamed: say the whole path while a file has unsaved changes" }));
    }
    let mut tried = HashSet::new();
    loop {
        let files = unsaved_at(surfaces, from.clone(), cx).await;
        let Some(file) = files.first() else { return Ok(()) };
        let name = file.rsplit('/').next().unwrap_or(file);
        if !save {
            let more = if files.len() > 1 { format!(" and {} more", files.len() - 1) } else { String::new() };
            return refused(format!("Not renamed: {name}{more} has unsaved changes. Save first."), &files);
        }
        let saved = if tried.insert(file.clone()) { save_file(surfaces, file, cx).await } else { Err("it has unsaved changes again".into()) };
        if let Err(why) = saved {
            return refused(format!("Not renamed: {name} could not be saved: {why}"), &files);
        }
    }
}

/// The files with unsaved text that are at `from`, or in it. The disk says so: not on the window's thread.
async fn unsaved_at(surfaces: &Entity<Surfaces>, from: String, cx: &mut AsyncApp) -> Vec<String> {
    let files = cx.read_entity(surfaces, |s, cx| s.unsaved_files(cx));
    let find = async move {
        let in_folder = |path: &Path| Some(real_path(path.parent()?)?.join(path.file_name()?));
        let real = |path: &Path| real_path(path).or_else(|| in_folder(path)).unwrap_or_else(|| path.into());
        // (a link goes, and what it leads to stays)
        let from = Path::new(&from);
        let from = if from.is_symlink() { in_folder(from).unwrap_or_else(|| from.into()) } else { real(from) };
        // (one that is open here is told of twice, by the name it has here and the core's)
        let mut seen = HashSet::new();
        files.into_iter().filter(|file| Some(real(Path::new(file))).is_some_and(|file| file.starts_with(&from) && seen.insert(file))).collect()
    };
    cx.background_executor().spawn(find).await
}

async fn save_file(surfaces: &Entity<Surfaces>, file: &str, cx: &mut AsyncApp) -> Result<(), String> {
    // (one that only the core has open is opened for that while)
    let (doc, ours) = cx.update(|cx| {
        let known = surfaces.read(cx).docs().read(cx).get(file, cx);
        let ours = known.is_none();
        (known.unwrap_or_else(|| surfaces.update(cx, |s, cx| s.document(file, 0, cx))), ours)
    });
    let (tell, heard) = async_channel::unbounded();
    let _events = cx.update(|cx| cx.subscribe(&doc, move |_, event: &SyncEvent, _| drop(tell.try_send(event.clone()))));
    let save = cx.update(|cx| doc.update(cx, |d, cx| d.act(cx, |s| if s.conflict() { None } else { s.save_op() })));
    let ended = async {
        let Some(save) = save else { return Err("it changed on disk".to_owned()) };
        loop {
            match heard.recv().with_timeout(ANSWERS, cx.background_executor()).await.ok().and_then(Result::ok) {
                Some(SyncEvent::OpOver { op, end }) if op == save => {
                    return match end {
                        OpEnd::Done(_) => Ok(()),
                        OpEnd::Conflict => Err("it changed on disk".into()),
                        OpEnd::Failed(why) => Err(why),
                    };
                }
                Some(SyncEvent::Refused(why)) => return Err(why),
                Some(_) => {}
                None => return Err("Deckhand's background core does not answer".into()),
            }
        }
    }
    .await;
    if ours {
        cx.update(|cx| doc.update(cx, |d, cx| d.act(cx, |s| s.close_tab(0, false))));
    }
    ended
}

#[cfg(all(test, unix))] // (it makes a link to a folder)
mod tests {
    use std::{fs, path::PathBuf};

    use super::*;
    use crate::surfaces::tests::{Desk, Text, file};

    /// What becomes of a rename of `from`, while the core does what it is asked.
    fn ask(desk: &mut Desk, from: &Path, save: bool) -> Result<(), Value> {
        let (surfaces, from) = (desk.surfaces.clone(), from.to_str().unwrap().to_owned());
        let asked = desk.cx.update(|cx| cx.spawn(async move |cx| ready(&surfaces, from, save, cx).await));
        for _ in 0..200 {
            desk.serve();
            if asked.is_ready() {
                return crate::app::ready(asked);
            }
        }
        panic!("the rename is never answered");
    }

    // The file is looked for by where it is, whatever it was opened by; and what is saved is on disk before
    // the core hears of the rename.
    #[test]
    fn unsaved_text_is_never_left_behind() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        fs::create_dir_all(root.join("src/deep")).unwrap();
        for name in ["src/deep/a.txt", "src/b.txt", "src2.txt", "kept.txt"] {
            fs::write(root.join(name), "one\n").unwrap();
        }
        std::os::unix::fs::symlink(root.join("src"), root.join("link")).unwrap();
        let name = |name: &str| root.join(name).to_str().unwrap().to_owned();
        let mut desk = Desk::new();
        desk.state(json!([file(6, &name("link/deep/a.txt"), "file"), file(7, &name("src/b.txt"), "file")]));
        for tab in [6, 7] {
            desk.with(|s, window, cx| s.mount(tab, window, cx));
        }
        desk.serve();
        let waits = |desk: &mut Desk| desk.cx.update(|cx| may_wait(&desk.surfaces, cx));
        assert!(!waits(&mut desk));
        desk.types_in(&name("link/deep/a.txt"));
        // (one that nobody shows any more: its text is in the core alone)
        desk.texts.insert(90, Text::new(&name("kept.txt"), "one\n", Some("two\n")));
        desk.tell_docs();
        assert!(waits(&mut desk));

        for free in ["src/b.txt", "src2.txt", "link"] {
            assert_eq!(ask(&mut desk, &root.join(free), false), Ok(()), "{free}");
        }
        for (from, whose) in [("src/deep/a.txt", "link/deep/a.txt"), ("src", "link/deep/a.txt"), ("src/deep", "link/deep/a.txt"), ("kept.txt", "kept.txt")] {
            let said = ask(&mut desk, &root.join(from), false).unwrap_err();
            assert_eq!(said["unsaved"], json!([name(whose)]), "{from}: once");
            assert!(said["error"].as_str().unwrap().contains("txt has unsaved changes"), "{from}: {said}");
        }
        for unsure in [PathBuf::from("src"), root.join("gone/../src/deep/a.txt")] {
            assert!(ask(&mut desk, &unsure, true).is_err(), "nobody knows here which file the core makes of that: {unsure:?}");
        }
        assert_eq!(fs::read_to_string(root.join("src/deep/a.txt")).unwrap(), "one\n", "nothing is saved unasked");

        for (from, text) in [("src/deep/a.txt", "zero one\n"), ("kept.txt", "two\n")] {
            assert_eq!(ask(&mut desk, &root.join(from), true), Ok(()));
            assert_eq!(fs::read_to_string(root.join(from)).unwrap(), text);
        }
        assert!(!waits(&mut desk));

        // another wrote it meanwhile: it stays, and so does its name
        desk.types_in(&name("src/b.txt"));
        fs::write(root.join("src/b.txt"), "theirs\n").unwrap();
        let said = ask(&mut desk, &root.join("src"), true).unwrap_err();
        assert!(said["error"].as_str().unwrap().contains("b.txt could not be saved: it changed on disk"), "{said}");
        assert_eq!((fs::read_to_string(root.join("src/b.txt")).unwrap(), desk.dirty(&name("src/b.txt"))), ("theirs\n".into(), true));
    }
}
