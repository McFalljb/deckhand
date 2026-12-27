//! Whether something may be done: asked before a command, before each step after a wait, before anything leaves, and
//! of every open question. Always in the same way, about what is so now.

use std::rc::Rc;

use deckhand_protocol::{
    authority::{Is, Target, Verdict, decide_losing},
    caller::Caller,
    command::Command,
    error::{ErrorCode, Refusal},
    id::machine_of,
};

use super::{
    Cx,
    command::{AnyCommand, Elsewhere, proposes, stays_here},
    life::Task,
    tokens::Given,
};

/// What the user is asked about. They agree to all of it by its value: if anything is another by now, it is another question.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Seen {
    pub about: Target,
    /// What they read: `Handle::asks`. (`about` is only how far something is and of which kind, and so are many others.)
    pub words: String,
    /// What would be lost: `Warning`. Nothing: it only has to be agreed to.
    pub lost: Vec<String>,
}
impl Seen {
    /// Whether somebody who agreed to this agreed to that. Less may be lost by now, and nothing else.
    pub fn covers(&self, now: &Self) -> bool {
        self.about == now.about && self.words == now.words && now.lost.iter().all(|it| self.lost.contains(it))
    }
}

/// Who does a command: the domain that has it, or the other machine whose things it names.
pub(super) enum Whose<'a> {
    Ours(Box<dyn AnyCommand + 'a>),
    Elsewhere(Elsewhere),
}
impl<'a> Whose<'a> {
    pub fn of(command: &'a Rc<Command>, handlers: fn(&Command) -> Box<dyn AnyCommand + '_>) -> Result<Self, Refusal> {
        // (first: what is done here may name things of two machines, like a copy that goes from one to the other)
        if stays_here(command.name()) {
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
            Self::Ours(it) => &**it,
            Self::Elsewhere(it) => it,
        }
    }
}

/// What the gate decides before a command runs.
pub(super) enum May {
    /// It may run now.
    Run,
    /// An agent asked about a library item: record a proposal instead of running or asking a question.
    Propose,
    /// The user has to agree first.
    Ask(Seen, String),
}

impl<'a> Cx<'a> {
    /// What has to happen before this request is done: run, propose, or ask the user.
    pub(super) fn may(&mut self) -> Result<May, Refusal> {
        let request = self.life.request(self.asked.expect("a request").id);
        if request.part.is_some() {
            // What it is a part of has to be right still, too.
            agreed(self.may_do(&request.whole)?, request.whole.proposed)?;
        }
        self.may_do(request.task())
    }
    fn may_do(&mut self, task: &'a Task) -> Result<May, Refusal> {
        let asked = &task.asked;
        self.asked = Some(asked);
        // (whoever only hung up has theirs still)
        let is_good = asked.token.is_none_or(|token| self.model.engine.whose(&*self.io, &token, None).is_some());
        if !is_good {
            self.turn.dead.extend(asked.token);
            return Err(Refusal::new(ErrorCode::UnknownToken, "Whoever asked for this may do nothing any more."));
        }
        let whose = Whose::of(&asked.command, self.model.domains().commands)?;
        let command = whose.it();
        let about = command.about(self)?;
        let warning = command.warns(self);
        let verdict = decide_losing(asked.caller.asker(&Given(self.model)), asked.command.name(), &about, warning.as_ref().map(|warning| &*warning.words));
        self.granted = verdict == Verdict::Granted;
        let asks = match verdict {
            Verdict::Refuse(refusal) => return Err(refusal),
            Verdict::Ask => true,
            Verdict::Allow | Verdict::Granted => false,
        };
        // For a local agent, an `Ask` about a local `LibraryItem` becomes a proposal (except `skill.verify`).
        // Visiting remote agents (`agent.machine.is_some()`) never route into local proposals.
        // Even if `warns` is present, nobody is asked twice: the user sees any warning on approval.
        if asks
            && matches!(asked.caller, Caller::Agent { agent, .. } if agent.machine.is_none())
            && matches!(whose, Whose::Ours(_))
            && proposes(asked.command.name())
            && matches!(about.is, Is::LibraryItem { .. })
        {
            return Ok(May::Propose);
        }
        // (Also if it isn't what they agreed to any more. Sent anew it would be done without a question, so none is asked here.)
        if warning.is_none() && !asks {
            return Ok(May::Run);
        }
        let (lost, loses) = warning.map_or_else(Default::default, |warning| (warning.what, format!(" {}", warning.words)));
        let seen = Seen { about, words: command.asks(self), lost };
        if task.agreed.as_ref().is_some_and(|agreed| agreed.covers(&seen)) {
            return Ok(May::Run);
        }
        let words = format!("{}{loses}", seen.words);
        Ok(May::Ask(seen, words))
    }
    /// Whether whoever sent it still wants it. Without that nothing of it begins.
    pub(super) fn wanted(&self) -> Result<(), Refusal> {
        match self.life.request(self.asked.expect("a request").id).cancelled {
            Some(why) => Err(why.into()),
            None => Ok(()),
        }
    }
    /// Whether what has begun may go on. Nobody is asked any more.
    pub(super) fn still(&mut self) -> Result<(), Refusal> {
        let may = self.may()?;
        let proposed = self.life.request(self.asked.expect("a request").id).task().proposed;
        agreed(may, proposed)
    }
}
/// What has begun asks nobody any more.
fn agreed(may: May, proposed: bool) -> Result<(), Refusal> {
    match may {
        May::Run => Ok(()),
        May::Propose if proposed => Ok(()),
        May::Propose => Err(Refusal::new(ErrorCode::Stale, "Meanwhile this has to be proposed to the user.")),
        May::Ask(_, words) => Err(Refusal::new(ErrorCode::Stale, format!("Meanwhile it isn't what was agreed to any more. {words}"))),
    }
}
