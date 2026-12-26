//! Who got a token, for what, and as long as which programs run. Only its hash is stored, so the store says nobody's.
//!
//! One that the user copied is for no program, and isn't stored at all: it is a script's, and ends with its core.
//!
//! A token says which program asks, and holds a well-behaved one to its limits. It doesn't stop a hostile program that
//! runs as the user anyway.

use deckhand_protocol::{
    authority::Holds,
    caller::Caller,
    error::{ErrorCode, Refusal},
    id::{AgentId, PluginId, SessionId, TabId},
    plugin::PluginCapability,
    policy::{AgentRights, Policy, Stranded},
    text::{Secret, Sha256},
};
use serde::{Deserialize, Serialize};
use sha2::Digest;

use super::{
    Cx, Own,
    io::{Io, ProcessId},
};
use crate::{model::Model, policy};

/// The names by which a program finds in its environment where it reaches Deckhand, and as whom.
pub const SOCKET: &str = "DECKHAND_SOCKET";
pub const TOKEN: &str = "DECKHAND_TOKEN";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Token {
    /// Whom it is for.
    pub caller: Caller,
    pub gets: Gets,
    /// Where they are, if they are in a tab or a session.
    #[serde(default)]
    pub tab: Option<TabId>,
    #[serde(default)]
    pub session: Option<SessionId>,
    pub good: Good,
}
/// What somebody was given with it. An agent's rights aren't here: `policy` knows them, and they change while it runs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Gets {
    /// What the table of authority says of such a caller.
    Nothing,
    /// Of the package with this hash, and of no other version.
    Plugin { package: Sha256, may: Vec<PluginCapability> },
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Good {
    /// While one of them runs. None yet: it isn't good for anything.
    While(Vec<ProcessId>),
    /// The same, and only for what they started themselves.
    Inside(Vec<ProcessId>),
}
impl Good {
    /// Whether it is good now: the very program that it was made for is there. A holder that is away tells nobody that one has
    /// ended, so the system is asked, each time. `line`: whoever comes with it, and whoever started them.
    pub(super) fn is_now(&self, io: &dyn Io, line: Option<&[ProcessId]>) -> bool {
        match self {
            Self::While(programs) => programs.iter().any(|it| io.runs(*it)),
            Self::Inside(programs) => programs.iter().any(|it| line.is_none_or(|line| line.contains(it)) && io.runs(*it)),
        }
    }
    /// It was made for a program that wasn't there yet, and nobody has said which one that is.
    pub(super) fn is_for_nobody_yet(&self) -> bool {
        let (Self::While(programs) | Self::Inside(programs)) = self;
        programs.is_empty()
    }
    /// Every program that it was made for has ended. (One that was never bound waits for its own.)
    fn is_over(&self, io: &dyn Io) -> bool {
        !self.is_for_nobody_yet() && !self.is_now(io, None)
    }
}

/// What names a token without telling it. It is all that is kept of one, of the window's (`Setup::window`), too.
pub fn hash(secret: &Secret) -> Sha256 {
    Sha256(sha2::Sha256::digest(secret.reveal()).into())
}

/// Makes a token. Nobody can read it again.
pub fn give(cx: &mut Cx<'_>, token: Token) -> Secret {
    let secret = cx.random_secret();
    cx.model.engine.tokens.insert(hash(&secret), token);
    secret
}
/// The user has copied the secret with this hash, and from now on it is one.
pub fn copied(cx: &mut Cx<'_>, secret: Sha256) {
    cx.model.engine.copied.insert(secret, ());
}
/// How many of those there are.
pub fn copies(model: &Model) -> usize {
    model.engine.copied.len()
}
/// This program runs with the token that was made for it. An agent with two programs has a token for each: so no program gets
/// what was made for another one.
pub fn bind(cx: &mut Cx<'_>, token: &Sha256, program: ProcessId) {
    if let Some(Token { good: Good::While(programs) | Good::Inside(programs), .. }) = cx.model.engine.tokens.change(token)
        && !programs.contains(&program)
    {
        programs.push(program);
    }
}
/// Everything that these callers have is over: `end`.
pub fn revoke(cx: &mut Cx<'_>, whose: impl Fn(&Caller) -> bool) {
    end(cx, |_, caller| whose(caller));
}
/// The same for one token.
pub fn take_back(cx: &mut Cx<'_>, token: &Sha256) {
    end(cx, |it, _| it == token);
}
/// They are over, and so are their links.
fn end(cx: &mut Cx<'_>, which: impl Fn(&Sha256, &Caller) -> bool) {
    let own = &mut cx.model.engine;
    let mut gone = own.tokens.remove_each(|it, token| which(it, &token.caller));
    gone.extend(own.copied.remove_each(|it, ()| which(it, &Caller::Script {})));
    let links: Vec<_> = own.links.iter().filter(|(_, link)| link.token.is_some_and(|token| gone.contains(&token))).map(|(id, _)| *id).collect();
    let why = Refusal::new(ErrorCode::UnknownToken, "Whoever this token was for may do nothing any more.");
    links.into_iter().for_each(|link| cx.end_link(link, why.clone()));
}
/// Somebody comes with this one. If its program has ended, it is taken back, whoever they are.
pub(super) fn look_after(cx: &mut Cx<'_>, secret: &Secret) {
    let token = hash(secret);
    if cx.model.engine.tokens.get(&token).is_some_and(|token| token.good.is_over(&*cx.io)) {
        take_back(cx, &token);
    }
}
/// After a start: whoever ended while no core was there has none any more. One that was never bound stays, for its
/// program may just have been started: whoever started it finds out.
pub(super) fn sort_out(cx: &mut Cx<'_>) {
    let io = &*cx.io;
    cx.model.engine.tokens.remove_each(|_, token| token.good.is_over(io));
}

pub fn get<'a>(model: &'a Model, token: &Sha256) -> Option<&'a Token> {
    model.engine.tokens.get(token)
}

impl Own {
    /// Whose the secret with this hash is, and what they were given, if it is good now. `line`: `Good::is_now`.
    pub(super) fn whose(&self, io: &dyn Io, secret: &Sha256, line: Option<&[ProcessId]>) -> Option<(&Caller, &Gets)> {
        if self.copied.get(secret).is_some() {
            return Some((&Caller::Script {}, &Gets::Nothing));
        }
        self.tokens.get(secret).filter(|token| token.good.is_now(io, line)).map(|token| (&token.caller, &token.gets))
    }
    /// Which tab and session somebody is in themselves. (By their token: all scripts are one caller.)
    pub(super) fn at(&self, token: Option<Sha256>) -> (Option<TabId>, Option<SessionId>) {
        token.and_then(|token| self.tokens.get(&token)).map_or((None, None), |token| (token.tab, token.session))
    }
}

/// What callers may, for `decide`.
pub(crate) struct Given<'a>(pub &'a Model);
impl Holds for Given<'_> {
    fn agent(&self, agent: &AgentId) -> Result<&AgentRights, Option<&Stranded>> {
        policy::stands(self.0, agent)
    }
    fn everywhere(&self) -> &Policy {
        self.0.policy.everywhere()
    }
    fn plugin(&self, plugin: &PluginId) -> Option<&[PluginCapability]> {
        self.0.engine.tokens.iter().find_map(|(_, token)| match (&token.caller, &token.gets) {
            (Caller::Plugin { plugin: of }, Gets::Plugin { may, .. }) if of == plugin => Some(&**may),
            _ => None,
        })
    }
}
