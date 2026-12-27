//! What a worker has of the user's git: **questions to git itself, and nothing that is worked out from them.** No rule of a domain is
//! in it: whose repository it is, what may be lost, what asks the user.
//!
//! | Act | Runs of the user's own programs | What an `Err` means | And an `Ok` |
//! |---|---|---|---|
//! | [`find`](Git::find), [`submodules`](Git::submodules) | none | nobody knows | |
//! | [`ask`](Git::ask) | their filters, like Git LFS | nobody knows | git's own answer. `code: None`: there was more |
//! | [`change`](Git::change) | the same | **nothing was done** | it began. [`Did`] says how it ended |
//! | [`clone_to`](Git::clone_to) | the same | nothing was done | there is a folder of its own. [`Cloned`] says which, and whether the clone is done |
//! | [`commit`](Git::commit) | all that their terminal would: hooks, signing, their environment | nothing was done | the same, and whether there is a commit |
//!
//! **A question is one of two kinds,** [`Ask<Look>`](Ask) or [`Ask<Change>`](Ask), each with the few options that it may have
//! (`deckhand_files::git`). So a repository can't make git run a program of its own, but in a commit, and nobody asks for anything
//! else by accident. A commit isn't a question with an option more: it is an act of its own, which takes a message and nothing else.
//!
//! **Time.** All that one [`Outside::git`](super::Outside::git) is asked shares the time that it was given. When that is up, or when
//! the job is cancelled, nothing begins any more, git is asked to end, and what is left of it is killed with all that it started, but for
//! what has left its process group, as a daemon does. What became of it is said at most [`AFTER`] later. So a job's `AT_MOST` is that
//! time and [`AFTER`], and what else it does.
//!
//! **What was to change something and was ended has done nothing, a part, or all of it.** Nobody undoes it, and in a job that was
//! cancelled nobody can. Whoever wants it undone says what is its own, each thing by itself ([`Cloned::is`] or an [`Item`](super::files::Item),
//! a branch at the commit that it was made at, a checkout that its own git began), and the step that hears of it begins a job of its own for
//! that (`TakeBack`, `engine/proofs/git.rs`).
//!
//! **If the core is killed,** a git that it began goes on to its end by itself. Nobody hears of that, and the next core can meet its
//! lock.
//!
//! The world has them from `deckhand_files::system::git`: in `deckhand-serve`, and in a domain's test in a temporary folder
//! (`testing::a_real_worker`). A `Desk` has answers that the test writes (`testing::answers`): nobody imitates git.

use std::{io::ErrorKind, path::Path, time::Duration};

use deckhand_files::{
    acts::Gate,
    git::{self, GitError},
};
pub use deckhand_files::{
    git::{Ask, Change, CloneAs, Found, Head, Look, Repository, Submodule, Unsure},
    program::{AFTER, Answer, End, Ran},
};
use deckhand_protocol::error::{ErrorCode, Refusal};

use super::files::not_made;
use crate::model::place::Place;

pub type Did = git::Did<Place>;
pub type Cloned = git::Cloned<Place>;
pub type Committed = git::Committed<Place>;

pub trait Git {
    /// Time left in this job's shared git budget.
    fn remaining(&self) -> Duration;
    /// The repository that a folder is in, if any. Once, for a folder that the user trusts: keep what it says.
    fn find(&self, folder: &Place) -> Result<Option<Found>, Refusal>;
    /// Those of its submodules that are checked out. No answer says what was changed in one: ask each like any other repository.
    fn submodules(&self, of: &Repository) -> Result<Vec<Submodule>, Refusal>;
    /// So many bytes of the answer, at most: with more to say, git is ended, and has no `code`. One other than 0 is an answer, too.
    fn ask(&self, of: &Repository, what: &Ask<Look>, most: usize) -> Result<Answer, Refusal>;
    fn change(&self, of: &Repository, what: &Ask<Change>) -> Result<Did, Refusal>;
    /// Makes a repository of its own from one that is here, in a folder that it makes where nothing is. The one above has to be there.
    fn clone_to(&self, of: &Repository, to: &Place, how: &CloneAs) -> Result<Cloned, Refusal>;
    /// Commits what is staged, as if the user did it in their terminal.
    fn commit(&self, of: &Repository, message: &str) -> Result<Committed, Refusal>;
}

// ---- this machine's, with places

impl<G: Gate> Git for git::Git<G> {
    fn remaining(&self) -> Duration {
        git::Git::remaining(self)
    }
    fn find(&self, folder: &Place) -> Result<Option<Found>, Refusal> {
        git::Git::find(self, folder.path()).map_err(refusal)
    }
    fn submodules(&self, of: &Repository) -> Result<Vec<Submodule>, Refusal> {
        git::Git::submodules(self, of).map_err(refusal)
    }
    fn ask(&self, of: &Repository, what: &Ask<Look>, most: usize) -> Result<Answer, Refusal> {
        git::Git::ask(self, of, what, most).map_err(refusal)
    }
    fn change(&self, of: &Repository, what: &Ask<Change>) -> Result<Did, Refusal> {
        git::Git::change(self, of, what).map(did).map_err(refusal)
    }
    fn clone_to(&self, of: &Repository, to: &Place, how: &CloneAs) -> Result<Cloned, Refusal> {
        let git::Cloned { ran, is, left } = git::Git::clone_to(self, of, to.path(), how).map_err(refusal)?;
        Ok(Cloned { ran, is, left: left.as_deref().and_then(place) })
    }
    fn commit(&self, of: &Repository, message: &str) -> Result<Committed, Refusal> {
        let git::Committed { did: it, head } = git::Git::commit(self, of, message).map_err(refusal)?;
        Ok(Committed { did: did(it), head })
    }
}
/// (one whose name isn't text: then this is for the user to read, who finds it)
fn place(path: &Path) -> Option<Place> {
    Place::new(&path.to_string_lossy()).ok()
}
fn did(it: git::Did) -> Did {
    Did { ran: it.ran, left: it.left.as_deref().and_then(place) }
}
pub(in crate::engine) fn refusal(why: GitError) -> Refusal {
    let code = match &why {
        GitError::NotMade(at, why) => return not_made(&at.file_name().unwrap_or_default().to_string_lossy(), &(*why).into()),
        GitError::NotInstalled => ErrorCode::NotInstalled,
        GitError::Missing(_) => ErrorCode::NotFound,
        GitError::Malformed(_) => ErrorCode::NotReadable,
        GitError::NotOurs(_) | GitError::Guest(_) => ErrorCode::NoAccess,
        GitError::Io(why) if why.kind() == ErrorKind::PermissionDenied => ErrorCode::NoAccess,
        GitError::Redirected(_) => ErrorCode::Conflict,
        GitError::NotAllowed(_) => ErrorCode::BadArguments,
        GitError::TimedOut => ErrorCode::Timeout,
        GitError::TooMuch => ErrorCode::TooLarge,
        GitError::Stopped => ErrorCode::Cancelled,
        GitError::Killed | GitError::Broken(..) | GitError::Io(_) => ErrorCode::ProgramFailed,
    };
    Refusal::new(code, format!("Git can't do that: {why}."))
}
