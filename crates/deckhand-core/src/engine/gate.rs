//! Whether something may be done: asked before a command, before each step after a wait, before anything leaves, and
//! of every open question. Always in the same way, about what is so now.

use std::rc::Rc;

use deckhand_protocol::{
    authority::{Target, Verdict, decide},
    command::Command,
    error::{ErrorCode, Refusal},
    id::machine_of,
};

use super::{
    Cx, Handlers,
    command::{AnyCommand, Elsewhere},
    life::Task,
    tokens::Given,
};
use crate::tables;

/// What the user is asked about. They agree to both by their value: if either is another by now, it is another question.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Seen {
    pub about: Target,
    /// What would be lost: `Warning`. Nothing: it only has to be agreed to.
    pub lost: Vec<String>,
}
impl Seen {
    /// Whether somebody who agreed to this agreed to that. Less may be lost by now, and nothing else.
    pub fn covers(&self, now: &Self) -> bool {
        self.about == now.about && now.lost.iter().all(|it| self.lost.contains(it))
    }
}

/// Who does a command: the domain that has it, or the other machine whose things it names.
pub(super) enum Whose<'a> {
    Ours(&'a dyn AnyCommand),
    Elsewhere(Elsewhere),
}
impl<'a> Whose<'a> {
    pub fn of(command: &'a Rc<Command>, handlers: Handlers) -> Result<Self, Refusal> {
        // (first: what is done here may name things of two machines, like a copy that goes from one to the other)
        if tables::stays_here(command.name()) {
            return Ok(Self::Ours(handlers(command)));
        }
        match machine_of(&mut (**command).clone()) {
            Ok(None) => Ok(Self::Ours(handlers(command))),
            Ok(Some(machine)) => Ok(Self::Elsewhere(Elsewhere { machine, command: command.clone() })),
            Err(_) => Err(Refusal::new(ErrorCode::MixedMachines, "This names things on two machines.")),
        }
    }
    pub fn it(&self) -> &dyn AnyCommand {
        match self {
            Self::Ours(it) => *it,
            Self::Elsewhere(it) => it,
        }
    }
}

impl<'a> Cx<'a> {
    /// What the user has to agree to before this request is done, and how it is put to them. `None`: it may be done.
    pub(super) fn may(&mut self) -> Result<Option<(Seen, String)>, Refusal> {
        let request = self.life.request(self.asked.expect("a request").id);
        if request.part.is_some() {
            // What it is a part of has to be right still, too.
            agreed(self.may_do(&request.whole)?)?;
        }
        self.may_do(request.task())
    }
    fn may_do(&mut self, task: &'a Task) -> Result<Option<(Seen, String)>, Refusal> {
        let asked = &task.asked;
        self.asked = Some(asked);
        // (whoever only hung up has theirs still)
        let is_good = asked.token.is_none_or(|token| self.model.engine.tokens.get(&token).is_some_and(|it| it.good.is_now(&*self.io, None)));
        if !is_good {
            self.turn.ended.extend(asked.token);
            return Err(Refusal::new(ErrorCode::UnknownToken, "Whoever asked for this may do nothing any more."));
        }
        let whose = Whose::of(&asked.command, self.handlers)?;
        let command = whose.it();
        let about = command.about(self)?;
        let verdict = decide(asked.caller.asker(&Given(self.model)), asked.command.name(), &about);
        self.granted = verdict == Verdict::Granted;
        let asks = match verdict {
            Verdict::Refuse(refusal) => return Err(refusal),
            Verdict::Ask => true,
            Verdict::Allow | Verdict::Granted => false,
        };
        let warning = command.warns(self);
        // (`decide` asks nothing of whoever has nobody to answer, and this is no different. But no setting lifts it, so it isn't
        // `Unattended`.)
        if let Some(warning) = warning.as_ref().filter(|_| asked.caller.asker(&Given(self.model)).is_unattended()) {
            return Err(Refusal::new(ErrorCode::UserOnly, format!("This needs the user's yes, and nobody watches a job. {}", warning.words)));
        }
        let seen = Seen { about, lost: warning.as_ref().map(|warning| warning.what.clone()).unwrap_or_default() };
        // (Also if it isn't what they agreed to any more. Sent anew it would be done without a question, so none is asked here.)
        if warning.is_none() && !asks || task.agreed.as_ref().is_some_and(|agreed| agreed.covers(&seen)) {
            return Ok(None);
        }
        let words = warning.map_or(String::new(), |warning| format!(" {}", warning.words));
        Ok(Some((seen, command.asks(self) + &words)))
    }
    /// Whether whoever sent it still wants it. Without that nothing of it begins.
    pub(super) fn wanted(&self) -> Result<(), Refusal> {
        match &self.life.request(self.asked.expect("a request").id).cancelled {
            Some(why) => Err(why.clone()),
            None => Ok(()),
        }
    }
    /// Whether what has begun may go on. Nobody is asked any more.
    pub(super) fn still(&mut self) -> Result<(), Refusal> {
        agreed(self.may()?)
    }
}
/// What has begun asks nobody any more.
fn agreed(asks: Option<(Seen, String)>) -> Result<(), Refusal> {
    match asks {
        None => Ok(()),
        Some((_, words)) => Err(Refusal::new(ErrorCode::Stale, format!("Meanwhile it isn't what was agreed to any more. {words}"))),
    }
}
