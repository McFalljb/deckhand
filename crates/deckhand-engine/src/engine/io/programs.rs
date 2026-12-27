//! The programs that a worker runs. Only `launch` makes one of these: [`StartsPrograms`].

use std::{collections::BTreeMap, fmt, io::ErrorKind, sync::Arc, time::Duration};

use deckhand_files::program::{self, RunError};
use deckhand_holder_wire::launch::Launch;
use deckhand_protocol::{
    activity::Exit,
    error::{ErrorCode, Refusal},
};

use super::{Effect, Outside, Pool, Work};
use crate::engine::above::StartsPrograms;

/// The user's environment, or what a program is given of it.
pub type UsersOwn = BTreeMap<String, String>;

/// The environment that this core was started with, where `HOME`, `USER` and `SHELL` are those of the user's account. The login shell is
/// asked for more in it. Empty: nobody knows it, and no shell is asked. (Values can be secrets, and this ends in logs.)
#[derive(Clone, PartialEq, Eq, Default)]
pub struct BeganWith(pub UsersOwn);
impl fmt::Debug for BeganWith {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "BeganWith({} variables)", self.0.len())
    }
}

/// Nothing of it is said: a folder and an argument can tell something, too.
macro_rules! not_printed {
    ($($it:ident)*) => { $(
        impl fmt::Debug for $it {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, concat!(stringify!($it), "({})"), self.name())
            }
        }
    )* };
}
not_printed! { Look Run }

/// A program that only looks, like `claude --version`. A worker runs it, and nobody has to keep it: whatever does something is
/// the session holder's child. `launch::look` makes one.
#[derive(PartialEq, Eq)]
pub struct Look(Launch);
impl Look {
    pub fn new(_: impl StartsPrograms, launch: Launch) -> Self {
        Self(launch)
    }
    pub fn launch(&self) -> &Launch {
        &self.0
    }
    fn name(&self) -> &str {
        self.0.argv[0].rsplit('/').next().unwrap_or_default()
    }
}
/// What it said.
#[derive(Clone, PartialEq, Eq)]
pub struct Looked {
    pub exit: Exit,
    pub out: Vec<u8>,
    pub err: Vec<u8>,
    /// It said more than `out` has: that is only the start of it.
    pub cut: bool,
}
impl Work for Look {
    type Made = Looked;
    const POOL: Pool = Pool::Programs;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(10);
    fn work(self, outside: &mut dyn Outside) -> Result<Looked, Refusal> {
        outside.look(&self)
    }
}

/// The same, with all of its environment. `launch::run` makes one, and `Outside::run` runs it.
#[derive(Clone, PartialEq, Eq)]
pub struct Run(program::Run);
impl Run {
    pub fn new(_: impl StartsPrograms, run: program::Run) -> Self {
        Self(run)
    }
    fn name(&self) -> &str {
        self.0.program.rsplit('/').next().unwrap_or_default()
    }
    /// Spend at most what remains of the job's budget. False means do not start.
    pub fn shorten(&mut self, left: Duration) -> bool {
        self.0.within = self.0.within.min(left);
        !self.0.within.is_zero()
    }
    /// For whoever has the system, or makes one up: `runs` is `deckhand_files::system::run`.
    pub fn by<T>(&self, runs: impl FnOnce(&program::Run) -> Result<T, RunError>) -> Result<T, Refusal> {
        runs(&self.0).map_err(|why| {
            let code = match &why {
                RunError::Stopped => ErrorCode::Cancelled,
                RunError::TimedOut => ErrorCode::Timeout,
                RunError::Io(why) if why.kind() == ErrorKind::NotFound => ErrorCode::NotFound,
                RunError::Io(why) if why.kind() == ErrorKind::PermissionDenied => ErrorCode::NoAccess,
                _ => ErrorCode::ProgramFailed,
            };
            let folder = self.0.folder.file_name().unwrap_or(self.0.folder.as_os_str()).display();
            Refusal::new(code, format!("{} can't be run in {folder}: {why}.", self.name()))
        })
    }
}

/// The git that is first on the user's `PATH`, and their environment for it: it finds their settings, their filters and their signing
/// program by that. `launch::git` makes one, and a job keeps it.
#[derive(Clone, PartialEq, Eq)]
pub struct UsersGit(Arc<UsersOwn>);
impl UsersGit {
    pub fn new(_: impl StartsPrograms, users: Arc<UsersOwn>) -> Self {
        Self(users)
    }
    /// For whoever has the system: `deckhand_files::system::git`.
    pub fn env(&self) -> &Arc<UsersOwn> {
        &self.0
    }
}
impl fmt::Debug for UsersGit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("UsersGit")
    }
}
