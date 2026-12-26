//! What is in a folder, as a worker saw it: the names there, and which of them git ignores. A listing is a fact about the folder, whoever
//! asked. What of it somebody may be told is for those who tell them.

use std::{
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

use deckhand_protocol::{
    authority::{Is, Target},
    command::files::{EntryKind, FileEntry, FileList, FileListReply, GitState},
    error::{ErrorCode, Refusal},
    number::Count,
};

use super::{Bounds, For, bounds, checkouts::usual_base, git, reach};
use crate::{
    engine::{
        Cx, Handle, Outcome, Step,
        io::{
            Effect, Outside, Pool, Work,
            files::{Files, Inside, Kind, Last, Reach, SignIn},
            git::{Ask, Look},
        },
        on,
    },
    launch::{self, UsersGit},
    model::place::{Place, Way, Words},
};

#[derive(Clone, PartialEq)]
pub struct Listing {
    pub at: Place,
    /// Where that leads. `None`: nobody could tell yet.
    pub real: Option<Place>,
    /// Folders first, and each by its name as a file manager sorts them.
    pub entries: Vec<Entry>,
    /// Why the last look didn't see it, or not all of it. If it saw nothing, `entries` is what was there before, and none if it is gone.
    pub problem: Option<Words>,
}
#[derive(Clone, PartialEq)]
pub struct Entry {
    pub name: Box<str>,
    /// A link that leads to a folder is one. `Link`: it leads to a file, or nowhere.
    pub kind: EntryKind,
    pub is_link: bool,
    pub ignored: bool,
    /// A sign-in or an agent's own folder is there, or in it.
    pub guarded: bool,
}
impl Listing {
    pub fn failed(at: Place, before: Option<&Self>, why: &Refusal) -> Self {
        let before = before.filter(|_| why.code() != ErrorCode::NotFound).cloned();
        let before = before.unwrap_or(Self { at, real: None, entries: vec![], problem: None });
        Self { problem: Some(Words::new(why.message())), ..before }
    }
    pub fn entry(&self, name: &str) -> Option<&Entry> {
        self.entries.iter().find(|it| *it.name == *name)
    }
}

/// Rows for what is in one folder. How many more there are is said. (v1: `FILES_DIR_MAX`)
pub const FOLDER_ROWS_MAX: usize = 20_000;
/// Names that are read of one folder. (v1: `FILES_ROWS_MAX`)
const FOLDER_NAMES_MAX: usize = 200_000;
pub const GIT_WAIT: Duration = Duration::from_secs(20);

/// Lists these folders, each by itself. Git is asked once for each repository that they are in. `users`: without it nothing is ignored.
pub fn list(outside: &mut dyn Outside, users: Option<&UsersGit>, folders: Vec<Place>) -> Vec<(Place, Result<Listing, Refusal>)> {
    let mut all = vec![];
    for at in folders {
        let is_late = outside.cancelled();
        let seen = if is_late { Err(Refusal::new(ErrorCode::Timeout, "There was no time to look there.")) } else { names(outside.files(), &at) };
        all.push((at, seen));
    }
    if let Some(users) = users {
        marks_ignored(outside, users, all.iter_mut().filter_map(|(_, seen)| seen.as_mut().ok()).collect());
    }
    all
}
fn names(files: &mut dyn Files, at: &Place) -> Result<Listing, Refusal> {
    let list = files.list(at, &Reach { entries: FOLDER_NAMES_MAX, depth: 0, enters: &|_| false })?;
    let real = list.item.at;
    let mut entry = |way: &Way, kind, sign_in: SignIn| {
        let name = way.path().to_string_lossy();
        if [".git", ".DS_Store"].contains(&&*name) {
            return None;
        }
        let leads = if kind == Kind::Link { way.from(&real).and_then(|at| files.at(&at, Last::Followed).ok()?.is) } else { None };
        let guards = |it: SignIn| matches!(it, SignIn::Is | SignIn::Holds | SignIn::Agents);
        Some(Entry {
            name: name.into(),
            kind: match leads.as_ref().map_or(kind, |it| it.kind) {
                Kind::Folder => EntryKind::Folder,
                _ if kind == Kind::Link => EntryKind::Link,
                _ => EntryKind::File,
            },
            is_link: kind == Kind::Link,
            ignored: false,
            guarded: guards(sign_in) || leads.is_some_and(|it| guards(it.sign_in)),
        })
    };
    let mut entries: Vec<_> = list.entries.iter().filter_map(|it| entry(&it.way, it.is.kind, it.is.sign_in)).collect();
    entries.sort_by(|a, b| (a.kind != EntryKind::Folder).cmp(&(b.kind != EntryKind::Folder)).then_with(|| by_name(&a.name, &b.name)));
    let problem = (list.inside == Inside::More).then(|| Words::new("There is so much in this folder that not all of it was read."));
    Ok(Listing { at: at.clone(), real: Some(real), entries, problem })
}
/// (Git that can't be asked marks nothing: the names are there all the same.)
fn marks_ignored(outside: &mut dyn Outside, users: &UsersGit, all: Vec<&mut Listing>) {
    let mut checkouts: BTreeMap<Place, Vec<&mut Listing>> = BTreeMap::new();
    for it in all.into_iter().filter(|it| !it.entries.is_empty()) {
        if let Some(Ok(Some((top, _)))) = it.real.as_ref().map(|real| git::belongs(outside.files(), real)) {
            checkouts.entry(top).or_default().push(it);
        }
    }
    let git = outside.git(users, GIT_WAIT);
    for (top, mut its) in checkouts {
        let way = |it: &Listing, entry: &Entry| it.real.as_ref().and_then(|real| Some(format!("{}/{}", top.way_to(real)?, entry.name).trim_start_matches('/').to_owned()));
        let ways: Vec<_> = its.iter().flat_map(|it| it.entries.iter().filter_map(|entry| way(it, entry))).collect();
        let asks = Ask::new(Look::CheckIgnore, ["--stdin", "-z"]).reads(ways.join("\0"));
        let said = git.find(&top).ok().flatten().and_then(|found| git.ask(&found.repository, &asks, asks.input().len() + 1).ok());
        // (1: it ignores none)
        let Some(said) = said.filter(|said| said.code == Some(0)) else { continue };
        let ignored: BTreeSet<_> = said.out.split(|byte| *byte == 0).collect();
        for it in &mut its {
            let marks: Vec<_> = it.entries.iter().map(|entry| way(it, entry).is_some_and(|way| ignored.contains(way.as_bytes()))).collect();
            it.entries.iter_mut().zip(marks).for_each(|(entry, is)| entry.ignored = is);
        }
    }
}

/// As file managers sort: whatever the case, and digits by the number that they are.
pub fn by_name(a: &str, b: &str) -> Ordering {
    let number = |text: &mut &str| {
        let (digits, rest) = text.split_at(text.find(|it: char| !it.is_ascii_digit()).unwrap_or(text.len()));
        *text = rest;
        digits.trim_start_matches('0').to_owned()
    };
    let (mut x, mut y) = (a, b);
    while let (Some(p), Some(q)) = (x.chars().next(), y.chars().next()) {
        let order = if p.is_ascii_digit() && q.is_ascii_digit() {
            let (p, q) = (number(&mut x), number(&mut y));
            p.len().cmp(&q.len()).then(p.cmp(&q))
        } else {
            (x, y) = (&x[p.len_utf8()..], &y[q.len_utf8()..]);
            p.to_ascii_lowercase().cmp(&q.to_ascii_lowercase())
        };
        if order.is_ne() {
            return order;
        }
    }
    x.len().cmp(&y.len()).then_with(|| a.cmp(b))
}

// ---- the command

impl Handle for FileList {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        let place = cx.place(&self.path, usual_base(cx).as_ref())?;
        reach(cx.model, cx.caller, &place, For::List).map(|it| Target::new(it.at, Is::Thing { started: false, taken_over: false }))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<FileListReply> {
        let place = cx.place(&self.path, usual_base(cx).as_ref())?;
        let bounds = bounds(cx.model, cx.caller, &place, For::List)?;
        cx.wait(on::work(ListsOne { bounds, git: launch::git(cx).ok() }), Listed { place, ignored: self.ignored == Some(true) })
    }
}
#[derive(Debug, Clone, PartialEq)]
struct ListsOne {
    bounds: Bounds,
    git: Option<UsersGit>,
}
impl Work for ListsOne {
    type Made = Listing;
    const POOL: Pool = Pool::Git;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(40);
    fn work(self, outside: &mut dyn Outside) -> Result<Listing, Refusal> {
        let found = self.bounds.look(outside.files())?;
        list(outside, self.git.as_ref(), vec![found.real]).remove(0).1
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Listed {
    place: Place,
    ignored: bool,
}
impl Step for Listed {
    type Came = Listing;
    type Reply = FileListReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Listing, Refusal>) -> Outcome<FileListReply> {
        let mut its = came?.entries;
        its.retain(|it| self.ignored || !it.ignored);
        let more = its.len().saturating_sub(FOLDER_ROWS_MAX);
        let entry = |it: Entry| FileEntry { name: it.name.into(), kind: it.kind, git: it.ignored.then_some(GitState::Ignored) };
        let entries = its.into_iter().take(FOLDER_ROWS_MAX).map(entry).collect();
        // (P4: what was changed, and whether git has said it)
        Ok(FileListReply { path: cx.see().file(&self.place), git_pending: false, entries, more: some(more) }.into())
    }
}
/// Of none nothing is said.
pub fn some(n: usize) -> Option<Count> {
    (n > 0).then(|| Count::new(n as u64).unwrap_or(Count::MAX))
}
