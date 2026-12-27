//! What this program has to do with the machine it runs on: the files, the folder and the input that a command line names, and
//! the only two ways out of it, [`print`] and [`complain`].
//!
//! **What is printed counts as read only once all of it was taken.** So [`print`] says whether it was, down to the last byte,
//! and whoever has to tell the core that something was seen does that after it.

use std::{
    collections::BTreeMap,
    env,
    fs::{self, File},
    io::{self, ErrorKind, Read, Write},
    os::fd::{AsFd, BorrowedFd},
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use base64::{Engine as _, prelude::BASE64_STANDARD};
use deckhand_os::poll;
use deckhand_protocol::{
    catalogue::{given::Edge, names::Reader},
    command::agents::ImageData,
    image::ImageKind,
    limits::CLIENT_BYTES_MAX,
    text::{FileArg, FileKind, Line},
};

use crate::show::data::Hidden;

/// All of it stands on the standard output now, or on whatever that leads to. An error: somebody has a part of it, or nothing.
pub fn print(text: &str) -> io::Result<()> {
    write(io::stdout().as_fd(), cleaned(text).as_bytes())
}
/// For people, and beside the answer. If nobody hears it, there is nobody to tell.
pub fn complain(text: &str) {
    let _ = write(io::stderr().as_fd(), cleaned(text).as_bytes());
}
/// As it is: whoever has a text goes by [`print`].
pub fn write(to: BorrowedFd<'_>, bytes: &[u8]) -> io::Result<()> {
    // (the standard library's own handle takes a closed output for one that has it all)
    let mut to = File::from(to.try_clone_to_owned()?);
    to.write_all(bytes)?;
    to.flush()
}
/// As it is, too, and it takes no longer than that. Whether all of it was taken by then.
pub fn print_until(text: &str, until: Instant) -> bool {
    let out = io::stdout();
    let mut done = 0;
    // (so much a pipe takes at once, when it says that it takes something)
    const PIECE: usize = 512;
    while done < text.len() {
        let bytes = text.as_bytes();
        match by(out.as_fd(), Wish::Write, until).and_then(|mut to| to.write(&bytes[done..bytes.len().min(done + PIECE)])) {
            Ok(0) => return false,
            Ok(taken) => done += taken,
            Err(why) if is_nothing(&why) => {}
            Err(_) => return false,
        }
    }
    true
}
/// All of the input, if it has ended by then. What is too much is taken as well, and is none.
pub fn input_until(until: Instant) -> Option<Vec<u8>> {
    let input = io::stdin();
    let (mut all, mut piece) = (vec![], vec![0; 64 << 10]);
    loop {
        match by(input.as_fd(), Wish::Read, until).and_then(|mut from| from.read(&mut piece)) {
            Ok(0) => return Some(all).filter(|all| all.len() as u64 <= MOST),
            Ok(more) if all.len() as u64 <= MOST => all.extend(&piece[..more]),
            Ok(_) => {}
            Err(why) if is_nothing(&why) => {}
            Err(_) => return None,
        }
    }
}
#[derive(PartialEq)]
enum Wish {
    Read,
    Write,
}
/// Once it can be read or written without a wait. An error if it can't by then.
fn by(fd: BorrowedFd<'_>, wish: Wish, until: Instant) -> io::Result<File> {
    loop {
        let left = until.checked_duration_since(Instant::now()).ok_or(ErrorKind::TimedOut)?;
        let want = poll::Want { name: (), fd, read: wish == Wish::Read, write: wish == Wish::Write };
        if !poll::wait(&[want], Some(left))?.is_empty() {
            return Ok(File::from(fd.try_clone_to_owned()?));
        }
    }
}
/// Nothing went wrong: whoever wanted something asks once more.
fn is_nothing(why: &io::Error) -> bool {
    matches!(why.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted)
}
/// Without the token. What is shown of an answer has lost it before (`show::data::Hidden`); this is for whatever else says it.
fn cleaned(text: &str) -> String {
    Hidden { token: token(), typed: None }.out_of(text.into())
}
/// Of this program, if it was given one that is text.
pub fn token() -> Option<String> {
    env::var_os(deckhand_client::TOKEN).and_then(|token| token.into_string().ok()).filter(|token| !token.is_empty())
}
/// How long something here is waited for: so long, or in a build with assertions so many times less as a test says.
pub fn patience(released: Duration) -> Duration {
    let hurry = if cfg!(debug_assertions) { env::var("DECKHAND_TEST_HURRY").ok().and_then(|times| times.parse().ok()) } else { None };
    released / hurry.unwrap_or(1)
}
/// Whether Deckhand started this, or something above it: it says to both who they are and where it is.
pub fn is_in_deckhand() -> bool {
    token().is_some() && env::var_os(deckhand_client::SOCKET).is_some_and(|socket| !socket.is_empty())
}
/// Whether this can be said again. Not if the token is in it, also written as JSON can write it. Nobody has a reason to type
/// that, and a line that has it is refused before anything else is done with it: so no mistake, no shortened name and no next
/// command has a part of it.
pub fn may_say(typed: &str) -> Result<(), String> {
    let mut parts = typed.split("\\u");
    let mut plain = parts.next().unwrap_or_default().to_string();
    for part in parts {
        let letter = part.get(..4).and_then(|digits| char::from_u32(u32::from_str_radix(digits, 16).ok()?));
        plain.extend(letter);
        plain += if letter.is_some() { &part[4..] } else { part };
    }
    match token() {
        Some(token) if typed.contains(&token) || plain.contains(&token) => {
            Err(format!("The value of {} is in what was typed. Leave it out: Deckhand takes it from the environment by itself, and others can see what is typed.", deckhand_client::TOKEN))
        }
        _ => Ok(()),
    }
}

pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |since| since.as_millis() as i64)
}

/// What a line names, seen from the folder that it is typed in.
pub struct Here;

/// More never goes to the core in one message.
const MOST: u64 = CLIENT_BYTES_MAX as u64;
/// A plugin's folder has a few. One with a `node_modules` in it isn't meant. Whatever lies in it counts, also what isn't sent.
const FILES_MAX: usize = 1000;

impl Edge for Here {
    fn reader(&self) -> Reader<'_> {
        Reader::Line
    }
    fn whole(&self, path: &str) -> Result<String, String> {
        // (`@` and 32 digits is what another machine calls a checkout of its own)
        let is_handle = || FileArg::new(path).is_ok_and(|path| matches!(path.kind(), FileKind::Handle { .. }));
        if path.starts_with('/') || path == "~" || path.starts_with("~/") || is_handle() {
            return Ok(path.into());
        }
        let folder = env::current_dir().map_err(|why| format!("that can't be found: {why}. Give the whole path."))?;
        folder.join(path).into_os_string().into_string().map_err(|_| "its own path isn't text in UTF-8. Go elsewhere, and give the whole path.".into())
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
        let too_many = || format!("{path} has more than {FILES_MAX} files and folders, or {MOST} bytes. Name the folder that has only what is meant.");
        let (mut folders, mut bytes, mut seen) = (vec![root.clone()], 0, 0);
        while let Some(folder) = folders.pop() {
            let unread = |why: io::Error| format!("{} can't be read: {why}.", folder.display());
            for entry in fs::read_dir(&folder).map_err(unread)? {
                let entry = entry.map_err(unread)?;
                seen += 1;
                if seen > FILES_MAX {
                    return Err(too_many());
                }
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
                if bytes > MOST {
                    return Err(too_many());
                }
            }
        }
        Ok(files)
    }
    fn may_say(&self, json: &str) -> Result<(), String> {
        may_say(json)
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
