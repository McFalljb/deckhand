//! `deckhand_engine::engine::testing` with all domains.

use std::path::Path;

use deckhand_engine::engine::testing as made_up;
pub use deckhand_engine::engine::testing::*;
pub use deckhand_policy::testing::{check_all, is_on, may};

use crate::{
    docs::testing::finds_copies,
    engine::Core,
    launch::{self, UsersGit},
    tables::WITH_SCRIPTS,
};

pub static ALL: Cast = Cast { domains: &WITH_SCRIPTS, is_on, says: crate::probe::says, at_the_end: check_all, at_first: finds_copies };
made_up::desk!(crate::engine::testing::ALL);

#[cfg(test)]
impl Desk {
    /// Production adapters with the same made-up files, programs and holder as the scripted desk.
    pub(crate) fn with_adapters() -> Self {
        static DOMAINS: crate::model::Domains = crate::model::Domains { commands: crate::probe::handlers, ..crate::tables::OF_ALL };
        static CAST: Cast = Cast { domains: &DOMAINS, ..ALL };
        Self::of(setup(), &CAST)
    }
}

pub fn start(there: &There) -> Result<Core, String> {
    made_up::start(there, setup(), &ALL)
}
/// The git of somebody whose home this is, without any of this machine's settings, or with these of theirs too. `path`: this machine's
/// `PATH`.
pub fn users_git(home: &Path, path: &str, more: &[(&str, &str)]) -> UsersGit {
    let home = home.to_str().expect("text");
    let theirs = [("HOME", home), ("PATH", path), ("GIT_CONFIG_NOSYSTEM", "1"), ("GIT_CONFIG_GLOBAL", &format!("{home}/.gitconfig"))];
    let (mut desk, mut git) = (Desk::new(), None);
    desk.does(|cx| {
        launch::users_environment(cx, theirs.iter().chain(more).map(|(name, is)| (name.to_string(), is.to_string())).collect());
        git = Some(launch::git(cx).unwrap());
    });
    git.expect("it was made")
}
