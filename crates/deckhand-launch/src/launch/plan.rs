//! What is to be started. Whoever wants a program says all of this, and only `launch` makes a start of it.

use std::{collections::BTreeMap, fmt, time::Duration};

use deckhand_files::program;
use deckhand_holder_wire::launch::{Confinement, Launch, Role};
use deckhand_protocol::{
    caller::Placement,
    error::{ErrorCode, Refusal},
    id::{AgentId, SessionId, TabId},
};
use serde::{Deserialize, Serialize};

use super::{
    Sole,
    env::{self, Env, UsersOwn},
};
use crate::{engine::io::Run, model::place::Place};

/// A program, and what it is given. (It isn't printed, and no `Step` can hold one: it is made in the unit in which it starts.)
pub struct Spec {
    /// Its file. It isn't looked up anywhere.
    pub program: Place,
    pub args: Vec<String>,
    /// Where it starts.
    pub folder: Place,
    pub env: Env,
}
pub struct LaunchPlan {
    pub spec: Spec,
    /// How the session holder is connected to it.
    pub role: Role,
    pub placement: Placement,
    /// Who it is for Deckhand, if it can ask it for something.
    pub speaks: Option<Speaks>,
}
/// Who a program is when it asks Deckhand for something. It gets a token of its own for that.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Speaks {
    pub speaker: Speaker,
    /// Where it is itself.
    pub tab: Option<TabId>,
    pub session: Option<SessionId>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Speaker {
    /// What it may, `policy` says: when it is started, and each time it asks for something.
    Agent(AgentId),
    Script,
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
not_printed! { Spec LaunchPlan }
impl LaunchPlan {
    fn name(&self) -> &str {
        self.spec.name()
    }
}

impl Spec {
    fn name(&self) -> &str {
        self.program.name()
    }
    /// The whole of it, for whoever starts it. `own`: what only `launch` gives.
    pub(super) fn launch(self, users: &UsersOwn, own: BTreeMap<&str, String>, role: Role, label: String) -> Result<Launch, Refusal> {
        let Self { program, args, folder, env } = self;
        if env.sets.keys().any(|name| name.is_empty() || name.contains('=')) {
            return Err(Refusal::new(ErrorCode::BadArguments, "A variable of its environment has no name, or one with a = in it."));
        }
        let argv = [path_of(&program)].into_iter().chain(args).collect();
        let env = env::of(users, env, own).into_iter().map(|(name, is)| format!("{name}={is}")).collect();
        let launch = Launch { argv, env, cwd: path_of(&folder), label, role, confinement: Confinement };
        launch.check().map_err(|fault| Refusal::new(ErrorCode::BadArguments, format!("It can't be started like that: {}.", fault.1)))?;
        Ok(launch)
    }
}

fn path_of(place: &Place) -> String {
    place.path().to_str().expect("a place is text").into()
}

/// Where a program is that a worker runs.
#[derive(Clone, PartialEq, Eq)]
pub enum Program {
    At(Place),
    /// The first of this name on the `PATH` that it is given, as in a terminal. A folder on it that isn't a whole path doesn't count: what
    /// is in there can be anybody's.
    Named(String),
}
/// A program that changes something in a folder and then ends, like a check that a skill names. All else that does something is a
/// [`LaunchPlan`]: nobody but the job that runs this one keeps it, and it can't outlive that.
pub struct ToRun {
    pub program: Program,
    pub args: Vec<String>,
    /// Where it starts. It isn't kept from going elsewhere.
    pub folder: Place,
    pub env: Env,
    /// How long it may take, once it has begun. The job's own time is this and `engine::io::git::AFTER`, and what else it does.
    pub within: Duration,
}
impl ToRun {
    pub(super) fn run(self, users: &UsersOwn) -> Result<Run, Refusal> {
        let Self { program, args, folder, env, within } = self;
        let bad = |why: &str| Refusal::new(ErrorCode::BadArguments, format!("It can't be run like that: {why}."));
        let program = match program {
            Program::At(place) => path_of(&place),
            Program::Named(name) if name.is_empty() || name.contains('/') => return Err(bad("its program is neither a place nor a name")),
            Program::Named(name) => name,
        };
        let env = env::of(users, env, BTreeMap::new());
        if env.keys().any(|name| name.is_empty() || name.contains('=')) {
            return Err(bad("a variable of its environment has no name, or one with a = in it"));
        }
        if [&program].into_iter().chain(&args).chain(env.iter().flat_map(|(name, is)| [name, is])).any(|text| text.contains('\0')) {
            return Err(bad("there is a zero byte in it"));
        }
        Ok(Run::new(Sole(()), program::Run { program, args, folder: folder.path().into(), env, within }))
    }
}
