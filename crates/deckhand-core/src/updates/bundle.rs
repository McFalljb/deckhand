//! An app that came from elsewhere: what is looked at before anybody trusts it, in the archive, once it is unpacked, beside the app that
//! runs, and right before the exchange. Always all of it.

use std::{
    collections::BTreeMap,
    io::Read,
    path::{Component, Path, PathBuf},
    time::Duration,
};

use deckhand_protocol::{
    error::{ErrorCode, Refusal},
    version::Release,
};
use deckhand_release::CdHash;

use super::{
    app::{program, ran, text_of},
    fetch::GOES_OVER,
    refuse,
    release::dotted,
};
use crate::{
    engine::{
        Cx,
        io::{
            Outside, Run,
            files::{Inside, Item, Kind, Last, Listed, Reach, Thing},
        },
    },
    model::place::{Place, Way},
};

/// What a release's zip holds, and nothing beside it.
pub(super) const APP: &str = "Deckhand.app";
const ID: &str = "dev.deckhand.app";
pub(super) const ENTRIES_MAX: usize = 200_000;
/// Folders in folders, below the app.
const DEPTH_MAX: usize = 64;
/// The same for whoever throws one away that was more than allowed.
pub(super) const DEEP: usize = 256;
/// Links that lead to links.
const HOPS_MAX: u8 = 32;

// ---- in the archive

/// Something to read that one can go to a place in.
pub(super) trait Seeks: Read {
    fn to(&mut self, at: u64);
}
/// The list of what is in a zip is at its end, and behind it is where it begins.
const END: [u8; 4] = *b"PK\x05\x06";
const END_BYTES: u64 = 22;
/// A comment can stand behind that. (None does.)
const COMMENT_MAX: u64 = 0xffff;
const ENTRY: [u8; 4] = *b"PK\x01\x02";
const ENTRY_BYTES: usize = 46;
const LIST_MAX: u64 = 64 << 20;

/// Whether every name in a zip leads into the app. An error says why not.
pub(super) fn check_names(zip: &mut dyn Seeks, size: u64) -> Result<(), String> {
    let mut read = |at: u64, bytes: u64| -> Result<Vec<u8>, String> {
        zip.to(at);
        let mut part = vec![];
        zip.take(bytes).read_to_end(&mut part).map_err(|why| why.to_string())?;
        if part.len() as u64 == bytes { Ok(part) } else { Err("The archive ends too early".into()) }
    };
    let broken = || "The archive has no list of what is in it".to_owned();
    let last = size.min(END_BYTES + COMMENT_MAX);
    let tail = read(size - last, last)?;
    let is_end = |at: usize| tail[at..].starts_with(&END) && tail.len() - at - END_BYTES as usize == short(&tail, at + 20);
    let end = (0..=tail.len().saturating_sub(END_BYTES as usize)).rev().find(|at| tail.len() >= END_BYTES as usize && is_end(*at)).ok_or_else(broken)?;
    let (count, bytes, begins) = (short(&tail, end + 10), long(&tail, end + 12), long(&tail, end + 16));
    // (so nothing is between the list and its end, and nobody finds another list than this one)
    if bytes > LIST_MAX || begins + bytes != size - last + end as u64 {
        return Err(broken());
    }
    let list = read(begins, bytes)?;
    let (mut rest, mut seen) = (&list[..], 0_usize);
    while !rest.is_empty() {
        if !rest.starts_with(&ENTRY) || rest.len() < ENTRY_BYTES {
            return Err(broken());
        }
        let [name, more, comment] = [28, 30, 32].map(|at| short(rest, at));
        let name = rest.get(ENTRY_BYTES..ENTRY_BYTES + name).ok_or_else(broken)?;
        rest = rest.get(ENTRY_BYTES + name.len() + more + comment..).ok_or_else(broken)?;
        seen += 1;
        if seen > ENTRIES_MAX {
            return Err("The archive holds too many files".into());
        }
        let name = str::from_utf8(name).ok().filter(|name| !name.contains(char::is_control)).ok_or("The archive has a name that isn't text")?;
        let inside = name.strip_prefix(APP).and_then(|rest| rest.strip_prefix('/')).ok_or_else(|| format!("The archive holds something else than {APP}: {name}"))?;
        if inside.split('/').any(|part| part == "..") {
            return Err(format!("The archive has a name that leads out of it: {name}"));
        }
    }
    // (more of them than 65,535 are counted from 0 again)
    if seen == 0 || seen & 0xffff != count { Err(broken()) } else { Ok(()) }
}
fn short(bytes: &[u8], at: usize) -> usize {
    usize::from(u16::from_le_bytes([bytes[at], bytes[at + 1]]))
}
fn long(bytes: &[u8], at: usize) -> u64 {
    u64::from(u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]))
}

// ---- on the disk

/// Whether an app is only files, folders, and links that lead to something in it, and nobody else can write to any of it, nor gets more
/// rights by it. An error says why not.
pub(super) fn check_tree(app: &Listed) -> Result<(), String> {
    let rights = |is: &Thing, name: &str| match is.mode {
        mode if mode & 0o7000 != 0 => Err(format!("{name} in the update runs with somebody else's rights, or has another special permission")),
        mode if mode & 0o022 != 0 => Err(format!("{name} in the update can be written to by others")),
        _ => Ok(()),
    };
    let all_of = |inside: Inside, name: &str| match inside {
        Inside::All => Ok(()),
        Inside::More => Err("The update holds too many files".to_owned()),
        Inside::Passed => Err("The folders in the update are too deep in each other".to_owned()),
        Inside::Unreadable => Err(format!("{name} in the update can't be read")),
    };
    if app.item.is.kind != Kind::Folder || app.item.is.is_mount {
        return Err("The update's app isn't a folder".into());
    }
    rights(&app.item.is, APP)?;
    all_of(app.inside, APP)?;
    let all: BTreeMap<&Path, &Thing> = app.entries.iter().map(|entry| (entry.way.path(), &entry.is)).collect();
    for entry in &app.entries {
        let name = entry.way.path().to_string_lossy();
        if entry.is.is_mount {
            return Err(format!("{name} in the update is another disk"));
        }
        rights(&entry.is, &name)?;
        entry.inside.map_or(Ok(()), |inside| all_of(inside, &name))?;
        match entry.is.kind {
            Kind::File | Kind::Folder => {}
            Kind::Link => {
                let to = entry.is.link.as_deref().map(Path::new).filter(|to| !to.as_os_str().is_empty() && stays_in(&entry.way, to));
                let folder = entry.way.path().parent().unwrap_or(Path::new("")).to_path_buf();
                let leads = to.and_then(|to| follow(&all, folder, to, &mut { HOPS_MAX })).filter(|it| !it.as_os_str().is_empty());
                leads.ok_or_else(|| format!("The link {name} in the update leads out of the app, or nowhere"))?;
            }
            Kind::Other => return Err(format!("{name} in the update is neither a file nor a folder nor a link")),
        }
    }
    Ok(())
}
/// By what it says alone: it never climbs above the app, not even to come back.
fn stays_in(link: &Way, to: &Path) -> bool {
    let mut deep = link.path().components().count() - 1;
    for part in to.components() {
        match part {
            Component::Normal(_) => deep += 1,
            Component::CurDir => {}
            Component::ParentDir if deep > 0 => deep -= 1,
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return false,
        }
    }
    deep > 0
}
/// What it leads to, through other links, too: something in the app, or `None`.
fn follow(all: &BTreeMap<&Path, &Thing>, from: PathBuf, to: &Path, hops: &mut u8) -> Option<PathBuf> {
    let mut at = from;
    for part in to.components() {
        let is_in_a_folder = at.as_os_str().is_empty() || all.get(&*at)?.kind == Kind::Folder;
        match part {
            _ if !is_in_a_folder => return None,
            Component::CurDir => {}
            Component::ParentDir if at.pop() => {}
            Component::Normal(name) => {
                let folder = at.clone();
                at.push(name);
                let is = all.get(&*at)?;
                if is.kind == Kind::Link {
                    *hops = hops.checked_sub(1)?;
                    at = follow(all, folder, Path::new(is.link.as_deref()?), hops)?;
                }
            }
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    Some(at)
}

// ---- as macOS sees it

/// Whether the app at one place is Deckhand, of this version, and the one that was signed.
#[derive(Debug, PartialEq)]
pub(super) struct Checks {
    version: Release,
    /// Its id, its version, and the name of its program.
    pub plist: Run,
    pub verifies: Run,
    pub says: Run,
}
impl Checks {
    pub fn of(cx: &Cx<'_>, app: &Place, version: Release) -> Result<Self, Refusal> {
        let (at, root) = (text_of(app), Place::new("/").expect("a place"));
        let plist = format!("{at}/Contents/Info.plist");
        let asks = ["-c", "Print :CFBundleIdentifier", "-c", "Print :CFBundleShortVersionString", "-c", "Print :CFBundleExecutable", &plist];
        Ok(Self {
            version,
            plist: program(cx, "/usr/libexec/PlistBuddy", &asks, &root, Duration::from_secs(10))?,
            verifies: program(cx, "/usr/bin/codesign", &["--verify", "--deep", "--strict", at], &root, GOES_OVER)?,
            says: program(cx, "/usr/bin/codesign", &["-d", "-vvv", at], &root, Duration::from_secs(120))?,
        })
    }
    /// Which one it is. Its place is the real one of what `of` was given.
    pub fn check(&self, outside: &mut dyn Outside, app: &Place, cdhash: &CdHash) -> Result<Item, Refusal> {
        let wrong = |why: String| Refusal::new(ErrorCode::NotReadable, why + ".");
        let found = outside.files().at(app, Last::Itself)?;
        let Some(is) = found.is.filter(|is| is.kind == Kind::Folder && !is.is_mount) else {
            return Err(wrong("The update's app isn't a folder".into()));
        };
        let list = outside.files().list(&found.real, &Reach { entries: ENTRIES_MAX, depth: DEPTH_MAX, enters: &|_| true })?;
        if !is.is_still(&list.item.is) {
            return Err(wrong("The update's app changed while it was being checked".into()));
        }
        check_tree(&list).map_err(wrong)?;
        let plist = ran(outside, &self.plist, "The update doesn't say what it is")?.said;
        let plist = String::from_utf8_lossy(&plist);
        let [id, version, exe] = plist.lines().collect::<Vec<_>>()[..] else { return Err(wrong("The update doesn't say what it is".into())) };
        if id != ID {
            return Err(wrong(format!("The update isn't Deckhand, but {id}")));
        }
        if version != dotted(self.version) {
            return Err(wrong(format!("The update is version {version}, and not {}", dotted(self.version))));
        }
        let is_it = |way: &Path| way.strip_prefix("Contents/MacOS").is_ok_and(|name| name == Path::new(exe) && name.components().count() == 1);
        if !list.entries.iter().any(|it| it.is.kind == Kind::File && it.is.mode & 0o100 != 0 && is_it(it.way.path())) {
            return Err(wrong("The update has no program".into()));
        }
        ran(outside, &self.verifies, "The update's code signature isn't good, or it was changed since")?;
        let says = ran(outside, &self.says, "The update's code signature can't be read")?.said;
        let is = String::from_utf8_lossy(&says).lines().find_map(|line| line.strip_prefix("CDHash=")?.trim().parse::<CdHash>().ok());
        if is.as_ref() != Some(cdhash) {
            return refuse(ErrorCode::NotReadable, "The update isn't the app that was signed.");
        }
        Ok(list.item)
    }
}
