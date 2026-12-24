//! What is to be started. Whoever wants a program says all of this, and only `launch` makes a start of it.

use std::{collections::BTreeMap, fmt, time::Duration};

use deckhand_holder_wire::launch::{Confinement, Launch, Role};
use deckhand_protocol::{
    activity::Exit,
    caller::Placement,
    error::{ErrorCode, Refusal},
    id::{AgentId, SessionId, TabId},
};
use serde::{Deserialize, Serialize};

use super::env::{self, Env, UsersOwn};
use crate::{
    engine::io::{Effect, Outside, Pool, Work},
    model::place::Place,
};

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
not_printed! { Spec LaunchPlan Look }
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
        let path = |place: &Place| place.path().to_str().expect("a place is text").to_string();
        let argv = [path(&program)].into_iter().chain(args).collect();
        let env = env::of(users, env, own).into_iter().map(|(name, is)| format!("{name}={is}")).collect();
        let launch = Launch { argv, env, cwd: path(&folder), label, role, confinement: Confinement };
        launch.check().map_err(|fault| Refusal::new(ErrorCode::BadArguments, format!("It can't be started like that: {}.", fault.1)))?;
        Ok(launch)
    }
}

/// A program that only looks, like `claude --version`. A worker runs it, and nobody has to keep it: whatever does something is
/// the session holder's child. `launch::look` makes one.
#[derive(PartialEq, Eq)]
pub struct Look(pub(super) Launch);
impl Look {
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
