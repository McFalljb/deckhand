//! The core that is attached: what it was told, what it still has to hear, and whose turn is next. All of this ends with
//! its link.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Bound::{Excluded, Unbounded};

use deckhand_holder_wire::io::LinkId;
use deckhand_holder_wire::message::{Piece, ToCore};
use deckhand_holder_wire::{ChildKey, Moment, Versions};

use crate::child::Child;
use crate::children::Children;
use crate::habits::TURN_MAX;
use crate::queue::Queue;

/// How far one child's streams were sent on this link.
#[derive(Clone, Copy, Debug)]
struct Sent {
    output: u64,
    errors: u64,
}

#[derive(Clone, Copy, Debug, Default)]
struct View {
    /// Its record isn't what the core was told.
    changed: bool,
    /// `None`: the core hasn't said yet where its output goes on.
    sent: Option<Sent>,
}

/// An upgrade that was asked for, and waits until all that was said before is sent.
#[derive(Clone, Debug)]
pub(crate) struct Asked {
    pub program: String,
    pub core: Versions,
    pub until: Moment,
}

#[derive(Debug)]
pub(crate) struct Core {
    pub link: LinkId,
    /// It is too new for this holder: it is told nothing, and may only ask for an upgrade.
    pub mute: bool,
    /// Asked for with the last frame that is heard. If it is refused, the link goes on.
    pub upgrade: Option<Asked>,
    views: BTreeMap<ChildKey, View>,
    /// The children it has to hear of: just those with something that wasn't sent.
    news: BTreeSet<ChildKey>,
    /// Who had the last turn.
    last: Option<ChildKey>,
    /// It was heard while a child had news. Until some of that is said nothing more is heard, or the answers would take all
    /// the room, for ever. So the two take turns: an answer waits for what is queued and one child's turn, and news for what is
    /// queued, the answers to one hearing, and each other child's turn.
    pub news_first: bool,
}

impl Core {
    pub fn new(link: LinkId, mute: bool) -> Self {
        Self { link, mute, upgrade: None, views: BTreeMap::new(), news: BTreeSet::new(), last: None, news_first: false }
    }

    /// How far its output was sent. `None`: it doesn't get it.
    pub fn output_sent(&self, key: ChildKey) -> Option<u64> {
        self.views.get(&key)?.sent.map(|s| s.output)
    }
    pub fn start_output(&mut self, key: ChildKey, output: u64, errors: u64) {
        self.views.entry(key).or_default().sent = Some(Sent { output, errors });
        self.news.insert(key);
    }
    /// Its record is another one now.
    pub fn changed(&mut self, key: ChildKey) {
        if !self.mute {
            self.views.entry(key).or_default().changed = true;
            self.news.insert(key);
        }
    }
    /// There is more of its output or of its errors.
    pub fn printed(&mut self, key: ChildKey) {
        if self.output_sent(key).is_some() {
            self.news.insert(key);
        }
    }
    pub fn forget(&mut self, key: ChildKey) {
        self.views.remove(&key);
        self.news.remove(&key);
    }
    pub fn has_news(&self) -> bool {
        !self.news.is_empty()
    }

    /// Says what one child has to say, at most its record and a piece of each stream. Then it is the next one's turn, so a
    /// child waits for that much of each other one, and never longer. `false`: nobody has any news.
    pub fn say_next(&mut self, children: &mut Children, queue: &mut Queue, now: Moment) -> bool {
        let after = self.last.map_or(Unbounded, Excluded);
        let Some(key) = self.news.range((after, Unbounded)).next().or(self.news.first()).copied() else { return false };
        (self.last, self.news_first) = (Some(key), false);
        let (Some(child), Some(view)) = (children.get_mut(key), self.views.get_mut(&key)) else { unreachable!("who has news is there") };
        if std::mem::take(&mut view.changed) {
            queue.put(&ToCore::Child { key, kind: child.kind, record: child.record(now) });
        }
        if let Some(sent) = &mut view.sent {
            let bytes = child.output.from(sent.output, TURN_MAX);
            if !bytes.is_empty() {
                queue.put(&ToCore::Output { key, piece: Piece { offset: sent.output, bytes: &bytes } });
                sent.output += bytes.len() as u64;
                child.told = child.told.max(sent.output);
            }
            // some may have been thrown away
            sent.errors = sent.errors.max(child.errors.base());
            let bytes = child.errors.from(sent.errors, TURN_MAX);
            if !bytes.is_empty() {
                queue.put(&ToCore::Errors { key, piece: Piece { offset: sent.errors, bytes: &bytes } });
                sent.errors += bytes.len() as u64;
            }
        }
        if !view.has_news(child) {
            self.news.remove(&key);
        }
        true
    }

    pub fn check(&self, children: &Children) {
        for (key, view) in &self.views {
            let child = children.get(*key).expect("only of children that are there");
            assert!(!child.is_released(), "nobody hears of a released child");
            assert!(!view.has_news(child) || self.news.contains(key), "no news is forgotten");
            if let Some(sent) = view.sent {
                let held = child.output.base()..=child.output.end();
                assert!(held.contains(&sent.output) && sent.errors <= child.errors.end(), "every byte is confirmed, held or not read yet");
            }
        }
        assert!(self.news.iter().all(|key| self.views.contains_key(key)));
        assert!(!self.mute || self.views.is_empty());
        assert!(!self.news_first || self.has_news(), "what is waited for before it is heard again is there");
    }
}

impl View {
    fn has_news(&self, child: &Child) -> bool {
        self.changed || self.sent.is_some_and(|s| s.output < child.output.end() || s.errors < child.errors.end())
    }
}
