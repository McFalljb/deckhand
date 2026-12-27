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
pub const ENTRIES: usize = if cfg!(test) { 40 } else { 2000 };
/// Things in one folder with chats, with all below it. v1 had 80,000.
const ENTRIES_MAX: usize = if cfg!(test) { 1000 } else { 200_000 };
/// Of Antigravity's list, which is read whole.
const LIST_MAX: usize = 64 << 20;

/// A folder with chats, and by which sign-in they are.
#[derive(Debug, Clone, PartialEq)]
pub struct ChatsIn {
    pub harness: Harness,
    pub account: Option<Place>,
    pub folder: Place,
}
impl ChatsIn {
    /// As the index knows it: by what somebody has configured, wherever that leads today.
    pub fn root(&self) -> Root {
        Root { sign_in: Account { harness: self.harness, folder: self.account.clone().map(String::from) }, folder: self.folder.clone().into() }
    }
    /// Where its chats really are, and whether there are any. `None`: nobody can say, and what was found there before stays.
    ///
    /// The folder of an account can be a link: then that is where the user has it. **The one with its chats can't,** and it has to lie right
    /// in that account's, wherever that leads now, as with every harness: what is elsewhere, also further down in it, can be another
    /// account's, and would be this one's then.
    fn really(&self, files: &mut dyn Files) -> Option<(Place, bool)> {
        let found = files.at(&self.folder, Last::Itself).ok()?;
        let above = found.real.folder()?;
        let account = files.at(self.account.as_ref().unwrap_or(&above), Last::Followed).ok()?;
        // (if there are none, the account is there: else it is missing, or the disk that it is on)
        let is_so = account.real == above && account.is.is_some() && found.is.as_ref().is_none_or(|is| is.kind == Kind::Folder);
        is_so.then_some((found.real, found.is.is_some()))
    }
}

/// Somebody looks into one of the folders, and has come this far.
#[derive(Debug, PartialEq)]
pub struct Look {
    of: ChatsIn,
    /// Its number in the index. `None`: they haven't begun.
    root: Option<i64>,
    /// The folders that are left, and of each the last name that they have seen. Those further down come later: so it is helpers that are
    /// passed over if there is too much, and no chat of the user's.
    at: VecDeque<(Place, Option<Way>)>,
    entries: usize,
    /// Whether they could look at everything so far. If not, what they don't find isn't gone.
    is_whole: bool,
    /// The readings of what they have found.
    seen: BTreeSet<i64>,
}
impl Look {
    pub fn at(of: &ChatsIn) -> Self {
        Self { of: of.clone(), root: None, at: VecDeque::new(), entries: 0, is_whole: true, seen: BTreeSet::new() }
    }
    /// What is left of it, if anything is. `round` hears what there is to read.
    pub fn step(mut self, outside: &mut dyn Outside, round: &mut Round, mains: &Mains) -> Result<Option<Self>, Failed> {
        let root = if self.root.is_some() { self.root } else { self.begins(outside, round)? };
        let Some(root) = root else { return Ok(None) };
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
                } else if self.of.harness != Harness::Antigravity {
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
        let Some((real, has_some)) = self.of.really(outside.files()) else { return Ok(None) };
        self.at.extend(has_some.then(|| (real.clone(), None)));
        self.root = outside.index()?.root(&self.of.root(), &String::from(real.clone()))?;
        round.folders.extend(self.root.map(|root| (root, InFolder { harness: self.of.harness, real })));
        Ok(self.root)
    }

    /// The next files with chats. Once there is nothing more to see, `at` is empty.
    fn walk(&mut self, files: &mut dyn Files, harness: Harness, real: &Place) -> Vec<Listed> {
        let (mut room, mut found, mut rest) = (ENTRIES, vec![], vec![]);
        while room > 0
            && let Some((folder, after)) = self.at.pop_front()
        {
            let Ok(Page { entries, more }) = files.page(&folder, after.as_ref(), room) else {
                self.is_whole = false;
                continue;
            };
            room = room.saturating_sub(entries.len() + 1);
            self.entries += entries.len();
            for (name, is) in entries {
                // (one whose name isn't text is none of a harness's)
                let Some(path) = name.from(&folder) else { continue };
                if is.kind == Kind::File {
                    found.extend(listed(harness, real, &path, &is));
                } else if is.kind == Kind::Folder && real.way_to(&path).is_some_and(|way| way.split('/').count() <= harness.depth() && harness.enters(way)) {
                    self.at.push_back((path, None));
                }
            }
            // (the next step's: whoever gives a page reads the whole folder for it)
            rest.extend(more.map(|more| (folder, Some(more))));
        }
        rest.into_iter().for_each(|it| self.at.push_front(it));
        if self.entries > ENTRIES_MAX {
            (self.at, self.is_whole) = (VecDeque::new(), false);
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
    let chat = Chat { conversation: it.conversation, owner, folder: None, title: it.title, model: Clean::default(), role: Clean::default(), started: ended, ended, turns: 0, work: Work::default() };
    let so_far = SoFar { stamp: file.stamp, at: 0, ends: vec![], reader: String::new() };
    Step { root, file, begins: true, is_end: true, so_far, chat: Some(chat), pieces: vec![] }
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
