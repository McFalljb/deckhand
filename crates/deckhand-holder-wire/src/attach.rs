//! The first moments of a link, for both ends. Each side is given what it reads and what time it is.

use std::collections::BTreeSet;

use crate::launch::Kind;
use crate::limits::{DRAIN_BYTES_MAX, DRAIN_WAIT, LIST_WAIT, SERVICES_MAX, STDIO_MAX, TERMINALS_MAX, WELCOME_WAIT};
use crate::message::{Code, ToCore};
use crate::record::{ChildRecord, HolderRecord};
use crate::secret::Secret;
use crate::{ChildKey, Instance, Moment, Versions};

// ---- the holder's end

/// Whether this `HELLO` is welcome. A refused one ends nobody's link; a welcome one ends every older link: the attached
/// one after what it still said was done ([`Drain`]), any other unread, since nobody knows who it is.
/// The answer is the version for this link: one that both speak, or, for a core that this holder is too old for, the
/// newest it has, and then an `UPGRADE` is all that may come. `reserved`: the secret of a successor that was named and is still awaited. It is used up by the one that brings
/// it, and without one, a secret changes nothing.
pub fn answer_hello(ours: Versions, core: Versions, secret: Option<&[u8; 32]>, reserved: Option<&Secret>) -> Result<u32, Code> {
    if core.newest < ours.oldest {
        return Err(Code::Wire);
    }
    match reserved {
        Some(wanted) if !secret.is_some_and(|s| wanted.matches(s)) => Err(Code::Reserved),
        _ => Ok(core.newest.min(ours.newest)),
    }
}

/// How much, and how long, a `HELLO` still reads from the attached core's link before that link ends. All of a
/// dead core's words are in its socket by now. Somebody who goes on writing can't hold the holder there.
#[derive(Debug)]
pub struct Drain {
    left: usize,
    until: Moment,
}

impl Drain {
    pub fn new(now: Moment) -> Self {
        Self { left: DRAIN_BYTES_MAX, until: now.after(DRAIN_WAIT) }
    }
    /// How many of `wanted` bytes may still be read. 0: end the link, whatever is left in it.
    pub fn room(&self, now: Moment, wanted: usize) -> usize {
        if now < self.until { wanted.min(self.left) } else { 0 }
    }
    pub fn took(&mut self, bytes: usize) {
        self.left = self.left.checked_sub(bytes).expect("no more is read than there was room for");
    }
}

// ---- the core's end

/// What the holder told a core that attached.
#[derive(Debug, PartialEq, Eq)]
pub struct Attached {
    pub wire: u32,
    pub instance: Instance,
    pub mark: Vec<u8>,
    pub holder: HolderRecord,
    pub children: Vec<(ChildKey, Kind, ChildRecord)>,
    /// An older core's lock came along.
    pub lock: bool,
}

/// Why the link is of no use. The core closes it.
#[derive(Debug, PartialEq, Eq)]
pub enum AttachError {
    Refused {
        code: Code,
        wire: u32,
        text: String,
    },
    /// The holder is too old for this core. An `UPGRADE` may be sent on this link, and nothing else.
    TooOld {
        wire: u32,
    },
    /// It said something else than it should have.
    Nonsense(&'static str),
    /// It didn't answer in time, so it counts as away: not dead, and no second one is started beside it.
    Late,
}

/// A core between its `HELLO` and the end of the holder's list.
#[derive(Debug)]
pub struct Attaching {
    ours: Versions,
    until: Moment,
    welcome: Option<(u32, Instance, Vec<u8>)>,
    holder: Option<HolderRecord>,
    children: Vec<(ChildKey, Kind, ChildRecord)>,
    named: BTreeSet<ChildKey>,
    lock: bool,
}

impl Attaching {
    /// `HELLO` was sent now.
    pub fn new(ours: Versions, now: Moment) -> Self {
        Self { ours, until: now.after(WELCOME_WAIT), welcome: None, holder: None, children: vec![], named: BTreeSet::new(), lock: false }
    }

    /// When to stop waiting. A holder can move this only once, by its `WELCOME`.
    pub fn deadline(&self) -> Moment {
        self.until
    }

    /// Nothing came, and it is `now`.
    pub fn wait(&self, now: Moment) -> Result<(), AttachError> {
        if now < self.until { Ok(()) } else { Err(AttachError::Late) }
    }

    /// Takes the next message. `Some`: that was all, and from now on every frame is news.
    pub fn take(&mut self, said: ToCore, now: Moment) -> Result<Option<Attached>, AttachError> {
        self.wait(now)?;
        match (said, &self.welcome) {
            (ToCore::Refused { key: None, code, wire, text }, _) => Err(AttachError::Refused { code, wire, text: text.to_owned() }),
            (ToCore::Welcome { wire, instance, mark }, None) => {
                if wire > self.ours.newest {
                    return Err(AttachError::Nonsense("a version nobody asked for"));
                }
                if wire < self.ours.oldest {
                    return Err(AttachError::TooOld { wire });
                }
                self.welcome = Some((wire, instance, mark.to_vec()));
                self.until = now.after(LIST_WAIT);
                Ok(None)
            }
            (ToCore::Holder(record), Some(_)) if self.holder.is_none() => {
                self.holder = Some(record);
                Ok(None)
            }
            (ToCore::Child { key, kind, record }, Some(_)) => {
                let most = match kind {
                    Kind::Terminal => TERMINALS_MAX,
                    Kind::Service => SERVICES_MAX,
                    Kind::Stdio => STDIO_MAX,
                };
                if self.children.iter().filter(|c| c.1 == kind).count() == most {
                    return Err(AttachError::Nonsense("more children than a holder has"));
                }
                if !self.named.insert(key) {
                    return Err(AttachError::Nonsense("a child named twice"));
                }
                self.children.push((key, kind, record));
                Ok(None)
            }
            (ToCore::LockHeld, Some(_)) if !self.lock => {
                self.lock = true;
                Ok(None)
            }
            (ToCore::Listed, Some(_)) => {
                let holder = self.holder.take().ok_or(AttachError::Nonsense("a holder that says nothing of itself"))?;
                let (wire, instance, mark) = self.welcome.take().expect("it was just there");
                Ok(Some(Attached { wire, instance, mark, holder, children: std::mem::take(&mut self.children), lock: self.lock }))
            }
            _ => Err(AttachError::Nonsense("a message out of its turn")),
        }
    }
}

// ---- before the link

/// Whether a core that found nobody to attach to starts a holder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HolderStart {
    /// None runs.
    Launch,
    /// None runs, and sessions aren't kept.
    Without,
    /// One runs and can't be used now. A second one would hide its sessions, and start copies of them.
    Away,
}

/// `answered`: some holder's socket took the connection, whatever came after. A socket that refused every one
/// of several tries is a dead holder's.
pub fn holder_start(answered: bool, keep_sessions: bool) -> HolderStart {
    match (answered, keep_sessions) {
        (true, _) => HolderStart::Away,
        (false, true) => HolderStart::Launch,
        (false, false) => HolderStart::Without,
    }
}
