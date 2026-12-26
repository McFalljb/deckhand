//! Which chats there are: a worker goes through a folder of a harness's in small steps, and what it has seen by the end is all there is.

use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet, VecDeque},
};

use deckhand_files::{
    sqlite::memory::{Chat, Listed, Owner, Root, SignIn as Account, SoFar, Stamp, Step},
    transcript::{Clean, Harness, Work, antigravity},
};
use deckhand_protocol::error::{ErrorCode, Refusal};

use super::{
    Failed, Round, SECOND,
    chat::{InFolder, whose},
};
use crate::{
    engine::io::{
        Outside,
        files::{Files, Kind, Last, Page, Thing},
    },
    model::place::{Place, Way},
    workspace::Mains,
};

/// Things that a step looks at.
const ENTRIES: usize = if cfg!(test) { 40 } else { 2000 };
/// Things in one folder with chats, with all below it. v1 had 80,000.
const ENTRIES_MAX: usize = 200_000;
/// Of Antigravity's list, which is read whole.
const LIST_MAX: usize = 64 << 20;

/// A folder with chats, and by which sign-in they are.
#[derive(Debug, Clone, PartialEq)]
pub struct ChatsIn {
    pub harness: Harness,
    pub account: Option<Place>,
    pub folder: Place,
}
/// Where its chats really are.
enum Really {
    Here(Place),
    /// Its harness has none. (It would have them here.)
    Nowhere(Place),
    /// Nobody can say. What was found there before stays.
    Unknown,
}
impl ChatsIn {
    /// As the index knows it: by what somebody has configured, wherever that leads today.
    pub fn root(&self) -> Root {
        Root { sign_in: Account { harness: self.harness, folder: self.account.clone().map(String::from) }, folder: self.folder.clone().into() }
    }
    /// The folder of an account can be a link: then that is where the user has it. **The one with its chats can't,** and it has to lie in
    /// that account's, wherever that leads now: what is elsewhere can be another account's, and would be this one's then.
    fn really(&self, files: &mut dyn Files) -> Really {
        let Ok(found) = files.at(&self.folder, Last::Itself) else { return Really::Unknown };
        let mut holds = |account| files.at(account, Last::Followed).is_ok_and(|it| it.real.way_to(&found.real).is_some());
        if !self.account.as_ref().is_none_or(&mut holds) {
            return Really::Unknown;
        }
        match found.is {
            Some(is) if is.kind == Kind::Folder => Really::Here(found.real),
            Some(_) => Really::Unknown,
            // (else the account is missing, or the disk that it is on)
            None if found.real.folder().is_some_and(|account| files.at(&account, Last::Followed).is_ok_and(|it| it.is.is_some())) => Really::Nowhere(found.real),
            None => Really::Unknown,
        }
    }
}

/// Somebody looks into one of the folders, and has come this far.
#[derive(Debug, PartialEq)]
pub struct Look {
    /// `None`: it is nobody's any more, so nothing is there.
    of: Option<ChatsIn>,
    /// Its number in the index. `None`: they haven't begun.
    root: Option<i64>,
    /// The folders down to where they are, and in each the last name that they have seen.
    at: Vec<(Place, Option<Way>)>,
    entries: usize,
    /// Whether they could look at everything so far. If not, what they don't find isn't gone.
    is_whole: bool,
    /// The readings of what they have found.
    seen: BTreeSet<i64>,
}
impl Look {
    pub fn at(of: &ChatsIn) -> Self {
        Self { of: Some(of.clone()), root: None, at: vec![], entries: 0, is_whole: true, seen: BTreeSet::new() }
    }
    pub fn nobodys(root: i64) -> Self {
        Self { of: None, root: Some(root), at: vec![], entries: 0, is_whole: true, seen: BTreeSet::new() }
    }
    /// What is left of it, if anything is. `round` hears what there is to read.
    pub fn step(mut self, outside: &mut dyn Outside, round: &mut Round, mains: &Mains) -> Result<Option<Self>, Failed> {
        let root = match self.root {
            Some(root) => root,
            None => match self.begins(outside, round)? {
                Some(root) => root,
                None => return Ok(None),
            },
        };
        if !self.at.is_empty() {
            let InFolder { harness, real } = &round.folders[&root];
            let found = match harness {
                Harness::Antigravity => self.on_a_list(outside, (root, real), round.since, mains)?,
                harness => self.walk(outside.files(), *harness, real),
            };
            if outside.cancelled() {
                return Err(Refusal::new(ErrorCode::Cancelled, "Looking for chats was stopped.").into());
            }
            let index = outside.index()?;
            for file in found {
                let (known, is_behind) = index.listed(root, &file, round.since)?;
                self.seen.extend(known);
                round.all += 1;
                if !is_behind {
                    round.oldest = round.oldest.min(file.stamp.written);
                } else if self.of.as_ref().is_some_and(|of| of.harness != Harness::Antigravity) {
                    round.reads.insert((Reverse(file.stamp.written), root, file.path.clone()), file);
                }
            }
        }
        // (once all is seen, a part of what isn't there any more goes)
        let is_left = !self.at.is_empty() || self.is_whole && outside.index()?.lets_go(root, &self.seen)?;
        Ok(is_left.then_some(self))
    }
    /// `None`: nobody can say what is there.
    fn begins(&mut self, outside: &mut dyn Outside, round: &mut Round) -> Result<Option<i64>, Failed> {
        let of = self.of.as_ref().expect("somebody's");
        let real = match of.really(outside.files()) {
            Really::Unknown => return Ok(None),
            Really::Here(real) => {
                self.at = vec![(real.clone(), None)];
                real
            }
            Really::Nowhere(real) => real,
        };
        self.root = outside.index()?.root(&of.root(), &String::from(real.clone()))?;
        round.folders.extend(self.root.map(|root| (root, InFolder { harness: of.harness, real })));
        Ok(self.root)
    }

    /// The next files with chats. Once there is nothing more to see, `at` is empty.
    fn walk(&mut self, files: &mut dyn Files, harness: Harness, real: &Place) -> Vec<Listed> {
        let (mut room, mut found) = (ENTRIES, vec![]);
        // (what was read of each folder and not looked at yet. The next step reads it again)
        let mut pages: Vec<Option<Unseen>> = self.at.iter().map(|_| None).collect();
        while let (Some((folder, after)), Some(page)) = (self.at.last_mut(), pages.last_mut()) {
            let Some(Unseen { entries, more }) = page else {
                if room == 0 {
                    break;
                }
                // (there has to be room for what is in the folders in it)
                match files.page(folder, after.as_ref(), room.div_ceil(2)) {
                    Ok(Page { entries, more }) => {
                        room = room.saturating_sub(entries.len() + 1);
                        self.entries += entries.len();
                        *page = Some(Unseen { entries: entries.into(), more });
                    }
                    Err(_) => {
                        self.is_whole = false;
                        self.at.pop();
                        pages.pop();
                    }
                }
                continue;
            };
            let Some((name, is)) = entries.pop_front() else {
                match more.take() {
                    Some(more) => (*after, *page) = (Some(more), None),
                    None => drop((self.at.pop(), pages.pop())),
                }
                continue;
            };
            let path = name.from(folder);
            *after = Some(name);
            // (one whose name isn't text is none of a harness's)
            let Some(path) = path else { continue };
            if is.kind == Kind::File {
                found.extend(listed(harness, real, &path, &is));
            } else if is.kind == Kind::Folder && self.at.len() <= harness.depth() && real.way_to(&path).is_some_and(|way| harness.enters(way)) {
                self.at.push((path, None));
                pages.push(None);
            }
        }
        if self.entries > ENTRIES_MAX {
            (self.at, self.is_whole) = (vec![], false);
        }
        found
    }

    /// The same of Antigravity, which has all that it says of its chats in one file: so they are read here at once.
    fn on_a_list(&mut self, outside: &mut dyn Outside, (root, real): (i64, &Place), since: i64, mains: &Mains) -> Result<Vec<Listed>, Failed> {
        self.at.clear();
        let path = real.inside(antigravity::LIST).ok_or_else(|| Refusal::new(ErrorCode::NotReadable, "Antigravity's list of chats has no name."))?;
        let list = outside.files().chat(&path, real).and_then(|mut list| list.part(0, LIST_MAX));
        let chats = match list.map(antigravity::chats) {
            Ok(Ok(chats)) => chats,
            why => {
                self.is_whole = why.is_err_and(|why| why.code() == ErrorCode::NotFound);
                return Ok(vec![]);
            }
        };
        let at = |chat: &str| format!("{}/{chat}", path.path().display());
        let (mut all, mut steps, mut owners) = (vec![], vec![], BTreeMap::new());
        for it in chats {
            // (each is what the list says of it, whichever file that is in)
            let stamp = Stamp { disk: 0, file: 0, size: 0, written: it.written };
            let file = Listed { path: at(&it.conversation), stamp, conversation: it.conversation.clone(), parent: it.parent.as_deref().map(at) };
            if outside.index()?.listed(root, &file, since)?.1 {
                let owner = it.folder.as_ref().and_then(|folder| owners.entry(folder.clone()).or_insert_with(|| whose(outside.files(), folder, mains)).clone());
                steps.push(on_the_list(root, file.clone(), it, owner));
            }
            all.push(file);
        }
        assert!(outside.index()?.takes(&steps, since)?, "each begins anew");
        Ok(all)
    }
}
fn on_the_list(root: i64, file: Listed, it: antigravity::Summary, owner: Option<Owner>) -> Step {
    let ended = it.written / SECOND;
    let chat = Chat { conversation: it.conversation, owner, title: it.title, model: Clean::default(), role: Clean::default(), started: ended, ended, turns: 0, work: Work::default() };
    let so_far = SoFar { stamp: file.stamp, at: 0, ends: vec![], reader: String::new() };
    Step { root, file, begins: true, is_end: true, so_far, chat: Some(chat), pieces: vec![] }
}
/// Of a page of a folder.
struct Unseen {
    entries: VecDeque<(Way, Thing)>,
    more: Option<Way>,
}
fn listed(harness: Harness, real: &Place, path: &Place, is: &Thing) -> Option<Listed> {
    let way = real.way_to(path)?;
    let named = harness.chat_at(way)?;
    let parent = named.helper.and_then(|helper| real.inside(&helper.of)).map(String::from);
    Some(Listed { path: path.clone().into(), stamp: stamp_of(is), conversation: named.conversation, parent })
}
pub fn stamp_of(is: &Thing) -> Stamp {
    Stamp { disk: is.id.dev, file: is.id.ino, size: is.size, written: is.written }
}
