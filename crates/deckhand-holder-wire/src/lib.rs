//! What the core and the session holder say to each other, and what a holder hands to the next one
//! (docs/plans/rust-core-rewrite.md §3.4). Pure: no sockets, no clock, no processes.
//!
//! - [`frame`]: the header every message has, and the bound on each kind of message.
//! - [`message`]: the messages. `HELLO`, `WELCOME`, `REFUSED`, `UPGRADE` and the header freeze at the first
//!   release, because a running holder outlives updates of the app. The rest is versioned and only grows.
//! - [`launch`]: what the core asks the holder to start. [`record`]: what the holder says about it.
//! - [`attach`]: the rules of the first moments of a link, for both ends.
//! - [`state`]: everything a holder hands over when it replaces itself. [`handoff`]: the bytes around that.
//! - [`io`]: what the holder's logic needs of the world, so that a simulator can be the world.
//!
//! `schema/holder-v2.json` has all of it for people, and golden bytes; `tests/it/schema.rs` keeps the two equal.

pub mod attach;
pub mod frame;
pub mod handoff;
pub mod io;
pub mod launch;
pub mod limits;
pub mod message;
pub mod record;
pub mod secret;
pub mod state;

/// A child's name: chosen and stored by the core before the start, and never used again. Never 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize)]
pub struct ChildKey(std::num::NonZeroU64);

impl ChildKey {
    pub fn new(key: u64) -> Option<Self> {
        std::num::NonZeroU64::new(key).map(Self)
    }
    pub fn get(self) -> u64 {
        self.0.get()
    }
}

/// A holder's name: random, and kept through its upgrades. Another one means that the children are gone.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct Instance(pub [u8; 16]);

/// A moment in nanoseconds, on a clock that all processes share, that `execve` doesn't reset and that stands
/// still while the machine sleeps.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
pub struct Moment(pub u64);

impl Moment {
    pub fn after(self, wait: std::time::Duration) -> Self {
        Self(self.0.saturating_add(u64::try_from(wait.as_nanos()).unwrap_or(u64::MAX)))
    }
    pub fn since(self, earlier: Self) -> std::time::Duration {
        std::time::Duration::from_nanos(self.0.saturating_sub(earlier.0))
    }
}

/// The wire versions a program speaks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Versions {
    pub oldest: u32,
    pub newest: u32,
}

impl Versions {
    /// Versions begin at 1, and the newest isn't older than the oldest. Anything else says nothing.
    pub fn is_a_range(self) -> bool {
        (1..=self.newest).contains(&self.oldest)
    }
    /// The version that both speak: the lower of the two newest, if neither has given it up.
    pub fn shared(self, other: Self) -> Option<u32> {
        let wire = self.newest.min(other.newest);
        (self.is_a_range() && other.is_a_range() && wire >= self.oldest.max(other.oldest)).then_some(wire)
    }
}
