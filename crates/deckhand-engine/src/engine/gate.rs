//! Whether something may be done: asked before a command, before each step after a wait, before anything leaves, and
//! of every open question. Always in the same way, about what is so now.

use std::rc::Rc;

use deckhand_protocol::{
    authority::{Target, Verdict, decide_losing},
    command::Command,
    error::{ErrorCode, Refusal},
    id::machine_of,
};

use super::{
    Cx,
    command::{AnyCommand, Elsewhere, stays_here},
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
        // (Also if it isn't what they agreed to any more. Sent anew it would be done without a question, so none is asked here.)
        if warning.is_none() && !asks {
            return Ok(None);
        }
        let (lost, loses) = warning.map_or_else(Default::default, |warning| (warning.what, format!(" {}", warning.words)));
        let seen = Seen { about, words: command.asks(self), lost };
        if task.agreed.as_ref().is_some_and(|agreed| agreed.covers(&seen)) {
            return Ok(None);
        }
        let words = format!("{}{loses}", seen.words);
        Ok(Some((seen, words)))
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
