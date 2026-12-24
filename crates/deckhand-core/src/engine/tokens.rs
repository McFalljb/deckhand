//! Who got a token, for what, and as long as which programs run. Only its hash is stored, so the store says nobody's.
//!
//! A token says which program asks, and holds a well-behaved one to its limits. It doesn't stop a hostile program that
//! runs as the user anyway.

use deckhand_protocol::{
    authority::Holds,
    caller::Caller,
    error::{ErrorCode, Refusal},
    id::{AgentId, PluginId, SessionId, TabId},
    plugin::PluginCapability,
    policy::{AgentRights, Policy},
    text::{Secret, Sha256},
};
use serde::{Deserialize, Serialize};
use sha2::Digest;

use super::{
    Cx, Own,
    io::{Peer, ProcessId},
};
use crate::model::Model;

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
/// What somebody was given with it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Gets {
    /// What the table of authority says of such a caller.
    Nothing,
    Rights(Box<AgentRights>),
    /// Of the package with this hash, and of no other version.
    Plugin {
        package: Sha256,
        may: Vec<PluginCapability>,
    },
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Good {
    Anywhere,
    /// While one of them runs. None yet: it isn't good for anything.
    While(Vec<ProcessId>),
    /// The same, and only for what they started themselves.
    Inside(Vec<ProcessId>),
}
impl Good {
    fn programs(&mut self) -> Option<&mut Vec<ProcessId>> {
        match self {
            Self::Anywhere => None,
            Self::While(programs) | Self::Inside(programs) => Some(programs),
        }
    }
}

/// What names a token without telling it.
pub fn hash(secret: &Secret) -> Sha256 {
    Sha256(sha2::Sha256::digest(secret.reveal()).into())
}

/// Makes a token. Nobody can read it again.
pub fn give(cx: &mut Cx<'_>, token: Token) -> Secret {
    let secret = cx.random_secret();
    cx.model.engine.tokens.insert(hash(&secret), token);
    secret
}
/// This program runs with the token that was made for it, and that is what it may now. An agent with two programs has a token
/// for each: so no program gets what was made for another one.
pub fn bind(cx: &mut Cx<'_>, token: &Sha256, program: ProcessId, gets: Gets) {
    let Some(token) = cx.model.engine.tokens.change(token) else { return };
    token.gets = gets;
    if let Some(programs) = token.good.programs()
        && !programs.contains(&program)
    {
        programs.push(program);
    }
}
/// What an agent may do from now on.
pub fn change_rights(cx: &mut Cx<'_>, agent: &AgentId, rights: &AgentRights) {
    cx.model.engine.tokens.change_each(|_, token| {
        if matches!(&token.caller, Caller::Agent { agent: of, .. } if of == agent) {
            token.gets = Gets::Rights(Box::new(rights.clone()));
        }
    });
}
/// They are over, and so are their links.
pub fn revoke(cx: &mut Cx<'_>, whose: impl Fn(&Caller) -> bool) {
    let gone = cx.model.engine.tokens.remove_each(|_, token| whose(&token.caller));
    end_links(cx, &gone);
}
/// The same for one token.
pub fn take_back(cx: &mut Cx<'_>, token: &Sha256) {
    if cx.model.engine.tokens.get(token).is_some() {
        cx.model.engine.tokens.remove(token);
        end_links(cx, &[*token]);
    }
}
fn end_links(cx: &mut Cx<'_>, gone: &[Sha256]) {
    let links: Vec<_> = cx.model.engine.links.iter().filter(|(_, link)| link.token.is_some_and(|token| gone.contains(&token))).map(|(id, _)| *id).collect();
    links.into_iter().for_each(|link| cx.drop_link(link));
}
/// After a start: whoever ended while no core was there has none any more. One that was never bound stays, for its
/// program may just have been started: whoever started it finds out.
pub(super) fn sort_out(cx: &mut Cx<'_>) {
    let io = &*cx.io;
    cx.model.engine.tokens.remove_each(|_, token| matches!(&token.good, Good::While(programs) | Good::Inside(programs) if !programs.is_empty() && !programs.iter().any(|it| io.runs(*it))));
}

pub fn get<'a>(model: &'a Model, token: &Sha256) -> Option<&'a Token> {
    model.engine.tokens.get(token)
}

impl Own {
    /// Whether whoever is at `peer` may use this token now.
    pub(super) fn token(&self, cx: &Cx<'_>, secret: &Secret, peer: &Peer) -> Result<(Sha256, &Token), Refusal> {
        let unknown = || Refusal::new(ErrorCode::UnknownToken, "Deckhand doesn't know this token, or the program it was for has ended.");
        let Peer::Program { line, .. } = peer else { return Err(unknown()) };
        let hash = hash(secret);
        let token = self.tokens.get(&hash).ok_or_else(unknown)?;
        let good = match &token.good {
            Good::Anywhere => true,
            Good::While(programs) => programs.iter().any(|it| cx.runs(*it)),
            Good::Inside(programs) => programs.iter().any(|it| line.contains(it) && cx.runs(*it)),
        };
        if good { Ok((hash, token)) } else { Err(unknown()) }
    }
    /// Which tab and session somebody is in themselves. (By their token: all scripts are one caller.)
    pub(super) fn at(&self, token: Option<Sha256>) -> (Option<TabId>, Option<SessionId>) {
        token.and_then(|token| self.tokens.get(&token)).map_or((None, None), |token| (token.tab, token.session))
    }
}

/// What callers were given, for `decide`.
pub(crate) struct Given<'a>(pub &'a Model);
impl Holds for Given<'_> {
    fn agent(&self, agent: &AgentId) -> Option<&AgentRights> {
        self.0.engine.tokens.iter().find_map(|(_, token)| match (&token.caller, &token.gets) {
            (Caller::Agent { agent: of, .. }, Gets::Rights(rights)) if of == agent => Some(&**rights),
            _ => None,
        })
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
