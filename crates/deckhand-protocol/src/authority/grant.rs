//! Whether one saved grant of the user's answers for them, by what the core found out of it. `Is::LibraryItem { granted }` is whether any
//! does, and `decide` says what that comes to: it answers a question, and never a no. (`schema/smt/safety_dial.json` has every case.)

use crate::{command::library::GrantState, macros::choice};

choice! {
    /// Where a grant holds, seen from where the agent works.
    pub enum GrantPlace {
        /// It names no project.
        Anywhere,
        /// It names this one.
        Here,
        /// It names others.
        Elsewhere,
    }
    /// Whether a grant for one time has been taken for a change.
    pub enum GrantTaken { Not, ByThisRequest, ByAnother }
}
/// What there is to know of a grant for one question. Each is found by comparing whole values, and never by what the agent says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GrantFacts {
    pub state: GrantState,
    pub taken: GrantTaken,
    /// The harness is the same, and so is the folder of the account.
    pub same_account: bool,
    /// That account is the one that everybody has who chose none.
    pub default_account: bool,
    pub place: GrantPlace,
    /// It names this very thing, of this kind.
    pub names_it: bool,
}
impl GrantFacts {
    pub const fn answers(self) -> bool {
        let is_good = match (self.state, self.taken) {
            (GrantState::Active, GrantTaken::Not | GrantTaken::ByThisRequest) => true,
            // (its change is done, and the request that made it goes on to its end)
            (GrantState::Used, GrantTaken::ByThisRequest) => true,
            _ => false,
        };
        // Every agent without an account of its own has the default one. So that is somebody only within a project.
        let is_there = match self.place {
            GrantPlace::Here => true,
            GrantPlace::Elsewhere => false,
            GrantPlace::Anywhere => !self.default_account,
        };
        is_good && self.same_account && is_there && self.names_it
    }
    /// Every case there is.
    #[cfg(any(test, feature = "export"))]
    pub fn all() -> impl Iterator<Item = Self> {
        let states = GrantState::ALL.iter().flat_map(|state| GrantTaken::ALL.iter().flat_map(move |taken| GrantPlace::ALL.iter().map(move |place| (*state, *taken, *place))));
        states.flat_map(|(state, taken, place)| {
            (0..8).map(move |n| Self { state, taken, same_account: n & 1 == 0, default_account: n & 2 == 0, place, names_it: n & 4 == 0 })
        })
    }
}
