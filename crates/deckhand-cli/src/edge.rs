//! What this program has to do with the machine it runs on: the files, the folder and the input that a command line names, and
//! the only two ways out of it, [`print`] and [`complain`].
//!
//! **What is printed counts as read only once all of it was taken.** So [`print`] says whether it was, down to the last byte,
//! and whoever has to tell the core that something was seen does that after it.

use std::{
    collections::BTreeMap,
    env,
    fs::{self, File},
    io::{self, Read, Write},
    os::fd::{AsFd, BorrowedFd},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use base64::{Engine as _, prelude::BASE64_STANDARD};
use deckhand_protocol::{
    catalogue::{given::Edge, names::Reader},
    command::agents::ImageData,
    image::ImageKind,
    limits::CLIENT_BYTES_MAX,
    text::{FileArg, FileKind, Line},
};

/// All of it stands on the standard output now, or on whatever that leads to. An error: somebody has a part of it, or nothing.
pub fn print(text: &str) -> io::Result<()> {
    write(io::stdout().as_fd(), text)
}
/// For people, and beside the answer. If nobody hears it, there is nobody to tell.
pub fn complain(text: &str) {
    let _ = write(io::stderr().as_fd(), text);
}
fn write(to: BorrowedFd<'_>, text: &str) -> io::Result<()> {
    // (the standard library's own handle takes a closed output for one that has it all)
    let mut to = File::from(to.try_clone_to_owned()?);
    to.write_all(cleaned(text, env::var_os(deckhand_client::TOKEN).and_then(|token| token.into_string().ok()).as_deref()).as_bytes())?;
    to.flush()
}
/// Without the token, wherever it came from: an error's text, a page that was made to show it.
fn cleaned(text: &str, token: Option<&str>) -> String {
    token.filter(|token| !token.is_empty()).map_or_else(|| text.into(), |token| text.replace(token, "<secret>"))
}

pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.as_millis() as i64)
}

/// What a line names, seen from the folder that it is typed in.
pub struct Here;

/// More never goes to the core in one message.
const MOST: u64 = CLIENT_BYTES_MAX as u64;
/// A plugin's folder has a few. One with a `node_modules` in it isn't meant.
const FILES_MAX: usize = 1000;

impl Edge for Here {
    fn reader(&self) -> Reader<'_> {
        Reader::Line
    }
    fn whole(&self, path: &str) -> String {
        // (`@` and 32 digits is what another machine calls a checkout of its own)
        let is_handle = || FileArg::new(path).is_ok_and(|path| matches!(path.kind(), FileKind::Handle { .. }));
        if path.starts_with('/') || path == "~" || path.starts_with("~/") || is_handle() {
            return path.into();
        }
        // (if the folder is gone, the core says what is wrong with the path as it is)
        env::current_dir().ok().and_then(|folder| folder.join(path).into_os_string().into_string().ok()).unwrap_or_else(|| path.into())
    }
    fn input(&self) -> Result<String, String> {
        text(io::stdin().lock()).map_err(|why| format!("The standard input {why}."))
    }
    fn picture(&self, path: &str) -> Result<ImageData, String> {
        let bytes = file(&at(path)?).and_then(all).map_err(|why| format!("{path} {why}."))?;
        let kind = ImageKind::of(&bytes).ok_or_else(|| format!("{path} isn't a picture. There can be PNG, JPEG, GIF, BMP and WebP."))?;
        Ok(ImageData { mime: Line::new(kind.mime()).expect("one line"), data: BASE64_STANDARD.encode(bytes) })
    }
    fn folder(&self, path: &str) -> Result<BTreeMap<String, String>, String> {
        let root = at(path)?;
        let mut files = BTreeMap::new();
        let (mut folders, mut bytes) = (vec![root.clone()], 0);
        while let Some(folder) = folders.pop() {
            let entries = fs::read_dir(&folder).and_then(Iterator::collect::<io::Result<Vec<_>>>).map_err(|why| format!("{} can't be read: {why}.", folder.display()))?;
            for entry in entries {
                let there = entry.path();
                let bad = |why: &dyn std::fmt::Display| format!("{} {why}.", there.display());
                let kind = entry.file_type().map_err(|why| bad(&format!("can't be read: {why}")))?;
                if entry.file_name().as_encoded_bytes().starts_with(b".") {
                    continue;
                }
                if kind.is_dir() {
                    folders.push(there);
                    continue;
                }
                // (a link could lead to anything, and what it leads to would be sent)
                if !kind.is_file() {
                    return Err(bad(&"isn't a plain file"));
                }
                let name = there.strip_prefix(&root).expect("it is in there").to_str().ok_or_else(|| bad(&"has a name that isn't text"))?.to_string();
                let text = file(&there).and_then(text).map_err(|why| bad(&why))?;
                bytes += text.len() as u64;
                files.insert(name, text);
                if files.len() > FILES_MAX || bytes > MOST {
                    return Err(format!("{path} has more than {FILES_MAX} files or {MOST} bytes. Name the folder that has only what is meant."));
                }
            }
        }
        Ok(files)
    }
}

/// A path as this program finds it. (A shell has put in the home folder already, unless the path was in quotes.)
fn at(path: &str) -> Result<PathBuf, String> {
    match path.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => {
            let home = deckhand_os::places::account().ok_or("This user has no home folder.")?.home;
            Ok(home.join(rest.trim_start_matches('/')))
        }
        _ => Ok(Path::new(path).into()),
    }
}
/// A plain file, to read. (A pipe would be waited for, and a device never ends.)
fn file(path: &Path) -> Result<File, String> {
    let unread = |why| format!("can't be read: {why}");
    if fs::metadata(path).map_err(unread)?.is_file() { File::open(path).map_err(unread) } else { Err("isn't a plain file".into()) }
}
fn all(from: impl Read) -> Result<Vec<u8>, String> {
    let mut bytes = vec![];
    from.take(MOST + 1).read_to_end(&mut bytes).map_err(|why| format!("can't be read: {why}"))?;
    if bytes.len() as u64 > MOST { Err(format!("has more than {MOST} bytes")) } else { Ok(bytes) }
}
fn text(from: impl Read) -> Result<String, String> {
    String::from_utf8(all(from)?).map_err(|_| "isn't text in UTF-8".into())
}
