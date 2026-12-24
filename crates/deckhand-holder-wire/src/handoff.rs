//! The bytes around the state when a holder replaces itself. An old giver meets a newer taker, so these are frozen
//! too, all but the state itself, which has a version of its own.
//!
//! ```text
//! taker  "DHT2" 0 u32                          its first words; the giver looks at who wrote them
//! giver  "DHG2" descriptors u32 state u64      then the descriptors, 64 to a message of one byte, then the state
//! taker  "DONE" 0 u32 0 u64                    it has everything
//!        "DRY " revision u32 oldest u32 newest u32      it was only a try, and it could have
//! giver  "GO  "                                only now may the taker serve
//! ```
//!
//! Without `GO` the taker ends. So a giver that stopped waiting and took over again never has a second owner beside
//! it. **A giver that lives never closes its end** before `GO`. So if it closes after `DONE`, the giver is dead and nobody
//! else can own anything: then the taker serves too.
//!
//! The taker is started with its end of the socket open, and with [`Taker::arguments`] after its program's path. It starts
//! with no other descriptor but its standard ones.

use crate::Versions;
use crate::limits::{DESCRIPTORS_MAX, STATE_MAX};
use crate::message::{Code, Fault};

pub const TAKE: [u8; 8] = *b"DHT2\0\0\0\0";
pub const GO: [u8; 4] = *b"GO  ";
/// The most descriptors that go with one byte.
pub const DESCRIPTORS_PER_MESSAGE: usize = 64;

/// What the giver is about to send.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Give {
    pub descriptors: usize,
    pub state: usize,
}

impl Give {
    pub fn to_bytes(self) -> [u8; 16] {
        let mut out = [0; 16];
        out[..4].copy_from_slice(b"DHG2");
        out[4..8].copy_from_slice(&(self.descriptors as u32).to_le_bytes());
        out[8..].copy_from_slice(&(self.state as u64).to_le_bytes());
        out
    }
    /// `None`: not a giver, or more than any holder has.
    pub fn read(bytes: &[u8; 16]) -> Option<Self> {
        let descriptors = u32::from_le_bytes(bytes[4..8].try_into().ok()?) as usize;
        let state = usize::try_from(u64::from_le_bytes(bytes[8..].try_into().ok()?)).ok()?;
        (bytes[..4] == *b"DHG2" && descriptors <= DESCRIPTORS_MAX && state <= STATE_MAX).then_some(Self { descriptors, state })
    }
}

/// What the taker says when it has read everything.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Took {
    Done,
    /// It was a try. This is the program it would have been.
    Dry {
        revision: u32,
        wire: Versions,
    },
}

impl Took {
    pub fn to_bytes(self) -> [u8; 16] {
        let (word, a, b, c) = match self {
            Self::Done => (b"DONE", 0, 0, 0),
            Self::Dry { revision, wire } => (b"DRY ", revision, wire.oldest, wire.newest),
        };
        let mut out = [0; 16];
        out[..4].copy_from_slice(word);
        for (place, n) in out[4..].as_chunks_mut::<4>().0.iter_mut().zip([a, b, c]) {
            *place = u32::to_le_bytes(n);
        }
        out
    }
    pub fn read(bytes: &[u8; 16]) -> Option<Self> {
        let n = |at: usize| u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]);
        match &bytes[..4] {
            b"DONE" if bytes[4..] == [0; 12] => Some(Self::Done),
            b"DRY " => Some(Self::Dry { revision: n(4), wire: Versions { oldest: n(8), newest: n(12) } }),
            _ => None,
        }
    }
}

/// How the taker is started.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Taker {
    /// `hold --run DIR --data DIR --dry-run-resume SOCKET`
    Dry { socket: i32 },
    /// `hold --run DIR --data DIR --resume SOCKET --keeper PID`. The keeper is the giver, and a child of the taker's.
    Real { socket: i32, keeper: i32 },
}

impl Taker {
    /// The folders are in the state too. Here they tell people which holder this is.
    pub fn arguments(self, run_dir: &str, data_dir: &str) -> Vec<String> {
        let last = match self {
            Self::Dry { socket } => vec!["--dry-run-resume".into(), socket.to_string()],
            Self::Real { socket, keeper } => vec!["--resume".into(), socket.to_string(), "--keeper".into(), keeper.to_string()],
        };
        ["hold", "--run", run_dir, "--data", data_dir].map(String::from).into_iter().chain(last).collect()
    }
}

/// Whether the tried program may take over from a holder of revision `ours`, for a core that speaks `core`. The same
/// revision may, since a build can be repeated. An older one never does, and neither does one that this core couldn't
/// talk to: nobody could ask that one for the next upgrade.
pub fn may_take_over(revision: u32, wire: Versions, ours: u32, core: Versions) -> Result<(), Fault> {
    if revision < ours {
        return Err(Fault(Code::Upgrade, "the new program is older: a holder is never downgraded"));
    }
    if wire.shared(core).is_none() {
        return Err(Fault(Code::Upgrade, "the new program doesn't speak this core's language"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_read_is_what_was_written_and_within_bounds() {
        let most = Give { descriptors: DESCRIPTORS_MAX, state: STATE_MAX };
        assert_eq!(Give::read(&most.to_bytes()), Some(most));
        assert_eq!(Give::read(&Give { descriptors: DESCRIPTORS_MAX + 1, ..most }.to_bytes()), None);
        assert_eq!(Give::read(&Give { state: STATE_MAX + 1, ..most }.to_bytes()), None);
        assert_eq!(Give::read(b"DHK1\0\0\0\0\0\0\0\0\0\0\0\0"), None, "v1's");
        for took in [Took::Done, Took::Dry { revision: 7, wire: Versions { oldest: 1, newest: 3 } }] {
            assert_eq!(Took::read(&took.to_bytes()), Some(took));
        }
        assert_eq!(Took::read(b"DONE\x01\0\0\0\0\0\0\0\0\0\0\0"), None);
    }

    #[test]
    fn a_holder_is_never_downgraded() {
        let (wire, core) = (Versions { oldest: 2, newest: 4 }, Versions { oldest: 1, newest: 3 });
        let may = |revision, wire| may_take_over(revision, wire, 7, core).is_ok();
        assert!(may(7, wire) && may(8, wire) && !may(6, wire));
        assert!(!may(8, Versions { oldest: 4, newest: 9 }), "the core speaks only older ones");
        for (oldest, newest) in [(0, 0), (0, 4), (3, 2), (5, 4), (4, 1)] {
            assert!(!may(8, Versions { oldest, newest }), "{oldest} to {newest} is no range");
        }
        assert!(may_take_over(8, wire, 7, Versions { oldest: 0, newest: 3 }).is_err(), "nor is the core's");
    }
}
