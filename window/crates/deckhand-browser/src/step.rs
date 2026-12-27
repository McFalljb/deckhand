//! What a tab's logic runs with: the engine, the time, and what it wants done. A step never calls
//! back into GPUI: [`crate::BrowserTabs`] carries its effects out after it.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use deckhand_protocol::error::Refusal;
use deckhand_protocol::id::{DownloadId, TabId};
use deckhand_protocol::message::Final;
use deckhand_shown::tabs::Key;
use serde_json::Value;

use crate::agent::Picture;
use crate::engine::{BrowserId, Engine};
use crate::files::Places;
use crate::page::download_id;
use crate::polish::{DOWNLOADS_PER_TAB, Download, DownloadState};

#[derive(Debug)]
pub enum Effect {
    /// what the core asked for has its answer
    Finish {
        call: u64,
        answer: Final,
    },
    /// ...which is this picture of the tab
    Shot {
        call: u64,
        tab: TabId,
        picture: Picture,
    },
    /// the tab's pictures that are being written are nobody's any more: this is the answer instead
    CallOffShots {
        tab: TabId,
        why: Refusal,
    },
    /// the user is told
    Toast(String),
    OpenUrl(String),
    OpenFile(PathBuf),
    Reveal(PathBuf),
    /// the tab's comment is being written: its picture is made now
    Draft(TabId),
}

/// A download, and the tab whose bar shows it. It outlives its tab.
#[derive(Debug)]
pub struct TabDownload {
    pub tab: Key,
    pub file: Download,
}

#[derive(Default)]
pub struct Downloads(pub Vec<TabDownload>);

impl Downloads {
    pub fn find(&mut self, id: DownloadId) -> Option<&mut Download> {
        self.0.iter_mut().map(|d| &mut d.file).find(|d| download_id(d.id) == id)
    }

    pub fn of(&self, tab: Key) -> impl DoubleEndedIterator<Item = &Download> {
        self.0.iter().filter(move |d| d.tab == tab).map(|d| &d.file)
    }

    /// The one the tab's bar shows: its newest that was not dismissed.
    pub fn bar(&self, tab: Key) -> Option<&Download> {
        self.of(tab).rev().find(|d| !d.dismissed)
    }

    pub fn going(&self, tab: Key) -> usize {
        self.of(tab).filter(|d| d.state == DownloadState::Going).count()
    }

    /// At most [`DOWNLOADS_PER_TAB`] a tab: the oldest finished go.
    pub fn add(&mut self, tab: Key, id: u32, path: PathBuf) {
        self.0.retain(|d| d.file.id != id); // one CEF used before
        self.0.push(TabDownload { tab, file: Download::new(id, path) });
        while self.of(tab).count() > DOWNLOADS_PER_TAB {
            let Some(oldest) = self.0.iter().position(|d| d.tab == tab && d.file.state != DownloadState::Going) else { break };
            self.0.remove(oldest);
        }
    }

    /// What CEF says of one. False: Deckhand didn't name it.
    pub fn update(&mut self, id: u32, state: i32, received: i64, total: i64, path: &str, quarantined: bool) -> bool {
        let Some(TabDownload { file, .. }) = self.0.iter_mut().find(|d| d.file.id == id) else { return false };
        let was = file.state;
        (file.received, file.total) = (received, total);
        if !path.is_empty() {
            file.path = path.into(); // CEF's own, when it differs
        }
        file.state = match state {
            2 => DownloadState::Done,
            3 => DownloadState::Cancelled,
            4 => DownloadState::Failed,
            _ => DownloadState::Going,
        };
        if file.state == DownloadState::Done {
            file.quarantined = quarantined;
        }
        if file.state != was && matches!(file.state, DownloadState::Cancelled | DownloadState::Failed) {
            remove_empty(&file.path);
        }
        true
    }
}

/// The empty file that held a download's name goes; never anything with content.
pub fn remove_empty(path: &std::path::Path) {
    if path.symlink_metadata().is_ok_and(|m| m.is_file() && m.len() == 0) {
        let _ = std::fs::remove_file(path);
    }
}

pub struct Step<'a> {
    pub engine: &'a dyn Engine,
    pub now: Instant,
    pub effects: &'a mut Vec<Effect>,
    /// the nearest deadline that did not pass
    pub next: &'a mut Option<Instant>,
    pub downloads: &'a mut Downloads,
    pub places: &'a Places,
    pub downloads_dir: &'a std::path::Path,
    /// a dialog, a menu or another layer of Deckhand's is over the panes: no page gets input
    pub covered: bool,
    /// how many more frames may be copied for screenshots
    pub pictures: usize,
}

impl Step<'_> {
    /// Whether `at` has passed. If not, the tabs are looked at again then.
    pub fn due(&mut self, at: Instant) -> bool {
        if at <= self.now {
            return true;
        }
        *self.next = Some(self.next.map_or(at, |next| next.min(at)));
        false
    }

    pub fn since(&mut self, at: Instant, wait: Duration) -> bool {
        self.due(at + wait)
    }

    pub fn finish(&mut self, call: u64, answer: impl Into<Final>) {
        self.effects.push(Effect::Finish { call, answer: answer.into() });
    }

    pub fn devtools(&self, id: BrowserId, message: &Value) -> bool {
        self.engine.devtools(id, &message.to_string())
    }
}
