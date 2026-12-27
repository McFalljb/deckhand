//! Everything a holder hands to the one that replaces it; only its links stay behind. It is taken whole or refused
//! whole: a holder that got half of it would lose somebody's session.
//!
//! ```text
//! "DHS2" version u32 length u32 [head: that many bytes of JSON] [secret: 32 bytes] [each child's bytes]
//! ```
//!
//! The dry run proves that the new program can read it before the old one is gone. A new program reads every
//! version up to its own, and an old one never gets a newer one, since a holder is never downgraded.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::launch::{Kind, Size, is_path};
use crate::limits::{DESCRIPTORS_MAX, ERRORS_HELD_MAX, INPUT_HELD_MAX, MARK_MAX, OUTPUT_HELD_MAX, SERVICES_MAX, STATE_HEAD_MAX, STATE_MAX, STDIO_MAX, TERMINAL_LAST_MAX, TERMINALS_MAX, end_of};
use crate::record::{ChildRecord, Input, InputState, Process, Program, is_none_yet, is_yes, yes};
use crate::secret::Secret;
use crate::{ChildKey, Instance, Moment};

pub const VERSION: u32 = 1;
const MAGIC: [u8; 4] = *b"DHS2";

/// Why a state is refused, for the log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Refused(pub &'static str);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct State {
    pub instance: Instance,
    pub mark: Vec<u8>,
    /// Whether the children go on without a core.
    pub keeps_sessions: bool,
    pub run_dir: String,
    pub data_dir: String,
    /// The path the listener is bound to.
    pub socket: String,
    /// A successor that was named, and until when it is awaited.
    pub successor: Option<(Secret, Moment)>,
    pub watch: Watch,
    pub children: Vec<Child>,
}

/// The watch over the core.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Watch {
    /// The core's program; empty: none is watched.
    pub program: String,
    /// Cores in a row that failed.
    pub failures: u32,
    pub gave_up: bool,
    /// When the next one is started.
    pub start_at: Option<Moment>,
    /// Since when one that was started, or the last one after an upgrade, is awaited.
    pub awaited_since: Option<Moment>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Child {
    pub key: ChildKey,
    pub kind: Kind,
    pub label: String,
    pub process: Process,
    pub program: Option<Program>,
    pub launched: Moment,
    pub size: Option<Size>,
    pub adopted: bool,
    /// Killed, and only waiting to be reaped.
    pub released: bool,
    pub input: Input,
    /// `CLOSE_INPUT` came: the input ends when `queued` is written.
    pub closing: bool,
    /// Accepted and not written.
    pub queued: Vec<u8>,
    /// So many of the first bytes of `queued` came by `INPUT_IF_IDLE`. They have no offset, and `input` doesn't count
    /// them.
    pub queued_if_idle: usize,
    pub output_base: u64,
    /// So far any core was sent it.
    pub told: u64,
    pub output: Vec<u8>,
    pub errors_base: u64,
    pub errors: Vec<u8>,
}

/// What a descriptor that comes with the state is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Owner {
    Listener,
    /// The folder with the holder's sockets, locked: that there is one of it. It is in every state. A holder that is only tried
    /// gets it without the lock.
    HolderLock,
    /// The one that a core gave it. A holder that is only tried gets some file instead.
    Lock,
    /// A terminal: its input and output.
    Terminal(ChildKey),
    /// A stdio child's pipes.
    Input(ChildKey),
    Output(ChildKey),
    Errors(ChildKey),
}

#[derive(Serialize, Deserialize)]
struct Head {
    instance: String,
    mark: String,
    #[serde(default = "yes", skip_serializing_if = "is_yes")]
    keeps_sessions: bool,
    run_dir: String,
    data_dir: String,
    socket: String,
    successor_until: Option<Moment>,
    watch: Watch,
    children: Vec<ChildHead>,
    /// In the order the descriptors come in.
    descriptors: Vec<(What, u64)>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum What {
    Listener,
    HolderLock,
    Lock,
    Terminal,
    Input,
    Output,
    Errors,
}

#[derive(Serialize, Deserialize)]
struct ChildHead {
    key: u64,
    kind: Kind,
    label: String,
    process: Process,
    program: Option<Program>,
    launched: Moment,
    size: Option<Size>,
    adopted: bool,
    released: bool,
    input: Input,
    closing: bool,
    queued: usize,
    queued_if_idle: usize,
    output_base: u64,
    #[serde(default, skip_serializing_if = "is_none_yet")]
    told: u64,
    output: usize,
    errors_base: u64,
    errors: usize,
}

impl State {
    /// The bytes to hand over, and with them the descriptors in the order of `owners`. They may hold a secret, so
    /// they are wiped after use ([`crate::secret::wipe`]). Refused: there is no upgrade, and the holder goes on.
    pub fn write(&self, owners: &[Owner]) -> Result<Vec<u8>, Refused> {
        self.check(owners)?;
        let head = Head {
            instance: hex(&self.instance.0),
            mark: hex(&self.mark),
            keeps_sessions: self.keeps_sessions,
            run_dir: self.run_dir.clone(),
            data_dir: self.data_dir.clone(),
            socket: self.socket.clone(),
            successor_until: self.successor.as_ref().map(|s| s.1),
            watch: self.watch.clone(),
            children: self.children.iter().map(Child::head).collect(),
            descriptors: owners.iter().map(|o| o.written()).collect(),
        };
        let head = serde_json::to_vec(&head).map_err(|_| Refused("a head that can't be written"))?;
        if head.len() > STATE_HEAD_MAX {
            return Err(Refused("too much to say about the children"));
        }
        let secret = self.successor.as_ref().map(|s| &s.0.bytes()[..]).unwrap_or_default();
        let parts = self.children.iter().flat_map(|c| [&c.queued[..], &c.output, &c.errors]);
        let mut out = Vec::with_capacity(12 + head.len() + secret.len() + parts.clone().map(<[u8]>::len).sum::<usize>());
        out.extend(MAGIC);
        out.extend(VERSION.to_le_bytes());
        out.extend((head.len() as u32).to_le_bytes());
        out.extend(head);
        out.extend(secret);
        parts.for_each(|p| out.extend(p));
        if out.len() > STATE_MAX { Err(Refused("more bytes than a handoff carries")) } else { Ok(out) }
    }

    /// Reads all of it, or none. `descriptors`: how many came along. Whether each is what it is said to be, only the
    /// system can tell; the caller asks it.
    pub fn read(bytes: &[u8], descriptors: usize) -> Result<(Self, Vec<Owner>), Refused> {
        let mut rest = bytes;
        if take(&mut rest, 4)? != MAGIC {
            return Err(Refused("not a holder's state"));
        }
        let mut number = || Ok(u32::from_le_bytes(take(&mut rest, 4)?.try_into().expect("four bytes")));
        if number()? != VERSION {
            return Err(Refused("a version this holder doesn't read"));
        }
        let length = number()? as usize;
        if length > STATE_HEAD_MAX {
            return Err(Refused("a head that is too long"));
        }
        let written = take(&mut rest, length)?;
        let head: Head = serde_json::from_slice(written).map_err(|_| Refused("a head that can't be read"))?;
        // What this program didn't understand, it would have left out here. Nothing is ignored
        if serde_json::to_vec(&head).ok().as_deref() != Some(written) {
            return Err(Refused("a head with something this holder doesn't know"));
        }
        let successor = match head.successor_until {
            Some(until) => Some((Secret::take(&mut take(&mut rest, 32)?.try_into().expect("32 bytes")), until)),
            None => None,
        };
        let children = head.children.into_iter().map(|c| c.read(&mut rest)).collect::<Result<_, _>>()?;
        if !rest.is_empty() {
            return Err(Refused("bytes that belong to nobody"));
        }
        let owners = head.descriptors.into_iter().map(Owner::read).collect::<Result<Vec<_>, _>>()?;
        if owners.len() != descriptors {
            return Err(Refused("another number of descriptors than it names"));
        }
        let instance = unhex(&head.instance).and_then(|i| i.try_into().ok()).ok_or(Refused("no name of the holder"))?;
        let mark = unhex(&head.mark).ok_or(Refused("a mark that can't be read"))?;
        let state = Self {
            instance: Instance(instance),
            mark,
            keeps_sessions: head.keeps_sessions,
            run_dir: head.run_dir,
            data_dir: head.data_dir,
            socket: head.socket,
            successor,
            watch: head.watch,
            children,
        };
        state.check(&owners)?;
        Ok((state, owners))
    }

    /// Everything that always holds between turns of a holder that isn't starting a child just now.
    pub fn check(&self, owners: &[Owner]) -> Result<(), Refused> {
        if self.mark.len() > MARK_MAX {
            return Err(Refused("a mark that is too long"));
        }
        if ![&self.run_dir, &self.data_dir, &self.socket].into_iter().all(|p| is_path(p)) || !(self.watch.program.is_empty() || is_path(&self.watch.program)) {
            return Err(Refused("a path that isn't one"));
        }
        let owned: BTreeSet<_> = owners.iter().copied().collect();
        if owned.len() != owners.len() || owners.len() > DESCRIPTORS_MAX || ![Owner::Listener, Owner::HolderLock].iter().all(|owner| owned.contains(owner)) {
            return Err(Refused("a descriptor named twice, or no listener or lock of the holder's"));
        }
        let children: BTreeMap<_, _> = self.children.iter().map(|c| (c.key, c)).collect();
        if children.len() != self.children.len() {
            return Err(Refused("a child named twice"));
        }
        for (kind, most) in [(Kind::Terminal, TERMINALS_MAX), (Kind::Service, SERVICES_MAX), (Kind::Stdio, STDIO_MAX)] {
            if self.children.iter().filter(|c| c.kind == kind).count() > most {
                return Err(Refused("more children than a holder has"));
            }
        }
        let fits = |key: &ChildKey, kind: Kind| children.get(key).is_some_and(|c| c.kind == kind && !c.released);
        let nobodys = owners.iter().any(|o| match o {
            Owner::Listener | Owner::HolderLock | Owner::Lock => false,
            Owner::Terminal(key) => !fits(key, Kind::Terminal),
            Owner::Input(key) | Owner::Output(key) | Owner::Errors(key) => !fits(key, Kind::Stdio),
        });
        if nobodys {
            return Err(Refused("a descriptor of no such child"));
        }
        self.children.iter().try_for_each(|c| c.check(&owned))
    }
}

impl Child {
    /// What the holder says of it.
    pub fn record(&self, now: Moment) -> ChildRecord {
        ChildRecord {
            label: self.label.clone(),
            process: self.process.clone(),
            program: self.program,
            input: self.input,
            output_base: self.output_base,
            told: self.told,
            errors_end: self.errors_base + self.errors.len() as u64,
            age_ms: u64::try_from(now.since(self.launched).as_millis()).unwrap_or(u64::MAX),
            size: self.size,
            adopted: self.adopted,
        }
    }

    fn head(&self) -> ChildHead {
        ChildHead {
            key: self.key.get(),
            kind: self.kind,
            label: self.label.clone(),
            process: self.process.clone(),
            program: self.program,
            launched: self.launched,
            size: self.size,
            adopted: self.adopted,
            released: self.released,
            input: self.input,
            closing: self.closing,
            queued: self.queued.len(),
            queued_if_idle: self.queued_if_idle,
            output_base: self.output_base,
            told: self.told,
            output: self.output.len(),
            errors_base: self.errors_base,
            errors: self.errors.len(),
        }
    }

    fn check(&self, owned: &BTreeSet<Owner>) -> Result<(), Refused> {
        let Self { key, kind, input, .. } = self;
        self.record(self.launched).check(*kind).map_err(Refused)?;
        let ended_terminal = *kind == Kind::Terminal && matches!(self.process, Process::Ended { .. });
        let last = if ended_terminal { TERMINAL_LAST_MAX } else { 0 };
        if self.queued.len() > INPUT_HELD_MAX || self.output.len() > OUTPUT_HELD_MAX + last || self.errors.len() > ERRORS_HELD_MAX {
            return Err(Refused("a child with more than a holder keeps"));
        }
        let output_end = end_of(self.output_base, self.output.len()).ok_or(Refused("output that no stream reaches"))?;
        if self.told > output_end {
            return Err(Refused("more was sent of its output than there is"));
        }
        end_of(self.errors_base, self.errors.len()).ok_or(Refused("error output that no stream reaches"))?;
        let (writes, reads) = match kind {
            Kind::Terminal => (owned.contains(&Owner::Terminal(*key)), owned.contains(&Owner::Terminal(*key))),
            _ => (owned.contains(&Owner::Input(*key)), owned.contains(&Owner::Output(*key))),
        };
        let runs = match self.process {
            Process::Starting => return Err(Refused("a child that is still starting")),
            Process::Running => true,
            Process::Failed { .. } => false,
            // what isn't read yet must still be there to read, and a terminal is read to its end at once
            Process::Ended { out_end, .. } if out_end < output_end || (out_end > output_end && (!reads || ended_terminal)) => return Err(Refused("an end that isn't where the output ends")),
            Process::Ended { .. } => false,
        };
        let left = input.accepted - input.written;
        if self.queued_if_idle > self.queued.len() || (self.queued_if_idle > 0 && *kind != Kind::Terminal) {
            return Err(Refused("text for a shell that isn't one's"));
        }
        let right = match input.state {
            InputState::Open => writes && left == (self.queued.len() - self.queued_if_idle) as u64,
            InputState::Closed | InputState::Broken => self.queued.is_empty(),
        };
        if !right || (*kind == Kind::Stdio && writes != (input.state == InputState::Open)) || (self.closing && ((*kind, input.state) != (Kind::Stdio, InputState::Open) || self.queued.is_empty())) {
            return Err(Refused("input that doesn't add up"));
        }
        let silent = self.output.is_empty() && self.errors.is_empty() && self.queued.is_empty();
        if self.released && !(runs && silent) {
            return Err(Refused("a released child that isn't only waiting to be reaped"));
        }
        if (*kind == Kind::Service && !silent) || (*kind == Kind::Terminal && !self.errors.is_empty()) {
            return Err(Refused("bytes of a stream this kind of child doesn't have"));
        }
        Ok(())
    }
}

impl ChildHead {
    fn read(self, rest: &mut &[u8]) -> Result<Child, Refused> {
        // each length is compared with what is there before anything is copied
        let mut bytes = |n: usize| take(rest, n).map(<[u8]>::to_vec);
        Ok(Child {
            key: ChildKey::new(self.key).ok_or(Refused("a child without a key"))?,
            kind: self.kind,
            label: self.label,
            process: self.process,
            program: self.program,
            launched: self.launched,
            size: self.size,
            adopted: self.adopted,
            released: self.released,
            input: self.input,
            closing: self.closing,
            queued: bytes(self.queued)?,
            queued_if_idle: self.queued_if_idle,
            output_base: self.output_base,
            told: self.told,
            output: bytes(self.output)?,
            errors_base: self.errors_base,
            errors: bytes(self.errors)?,
        })
    }
}

impl Owner {
    fn written(self) -> (What, u64) {
        match self {
            Self::Listener => (What::Listener, 0),
            Self::HolderLock => (What::HolderLock, 0),
            Self::Lock => (What::Lock, 0),
            Self::Terminal(key) => (What::Terminal, key.get()),
            Self::Input(key) => (What::Input, key.get()),
            Self::Output(key) => (What::Output, key.get()),
            Self::Errors(key) => (What::Errors, key.get()),
        }
    }
    fn read((what, key): (What, u64)) -> Result<Self, Refused> {
        let child = ChildKey::new(key).ok_or(Refused("a descriptor of no child"));
        match what {
            What::Listener | What::HolderLock | What::Lock if key != 0 => Err(Refused("a child's descriptor that isn't one")),
            What::Listener => Ok(Self::Listener),
            What::HolderLock => Ok(Self::HolderLock),
            What::Lock => Ok(Self::Lock),
            What::Terminal => child.map(Self::Terminal),
            What::Input => child.map(Self::Input),
            What::Output => child.map(Self::Output),
            What::Errors => child.map(Self::Errors),
        }
    }
}

fn take<'a>(rest: &mut &'a [u8], n: usize) -> Result<&'a [u8], Refused> {
    rest.split_off(..n).ok_or(Refused("cut short"))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    let digits = text.as_bytes();
    if !digits.len().is_multiple_of(2) || digits.iter().any(|c| !matches!(c, b'0'..=b'9' | b'a'..=b'f')) {
        return None;
    }
    digits.chunks(2).map(|pair| u8::from_str_radix(str::from_utf8(pair).ok()?, 16).ok()).collect()
}
