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
    command::{Answer, AnyCommand, Elsewhere, Later, Told, Warning, proposes, stays_here},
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
        if let Command::ProjectAdd(add) = &**command
            && let deckhand_protocol::command::desk::NewProject::Folder(folder) = &add.what
            && let Some(machine) = folder.machine
        {
            return Ok(Self::Elsewhere(Elsewhere { machine, command: command.clone() }));
        }
        // Mirrored selections belong to this viewer, not to the local workspace tables.
        if stays_here(command.name()) && !matches!(&**command, Command::ProjectSelect(_) | Command::SessionFocus(_)) {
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
    pub(super) fn may(&mut self, may_look: bool) -> Result<May, Refusal> {
        let request = self.life.request(self.asked.expect("a request").id);
        if request.part.is_some() {
            // What it is a part of has to be right still, too.
            agreed(self.may_do(&request.whole, None, false)?, request.whole.proposed)?;
        }
        self.may_do(request.task(), None, may_look && !request.acted())
    }
    /// Policy asks for a yes, or a previous yes must be checked against what this look found.
    pub fn needs_confirmation(&self) -> bool {
        self.turn.preflight || self.asked.is_some_and(|it| self.life.request(it.id).task().agreed.is_some())
    }
    /// After looking, before doing anything: return this answer if the user has yet to agree to what was found.
    /// A yes starts the command again, so it looks again. Never replay an act, even if the user would agree.
    pub fn confirm<R>(&mut self, warning: Warning) -> Result<Option<Answer<R>>, Refusal> {
        self.wanted()?;
        let request = self.life.request(self.asked.expect("a request").id);
        if request.acted() || self.turn.did() || self.model.is_touched() || !self.turn.news.is_empty() {
            return Err(Refusal::new(ErrorCode::Interrupted, "Work has already begun. It cannot be repeated for confirmation."));
        }
        let (seen, words) = match self.may_do(request.task(), Some(warning), false)? {
            May::Run => return Ok(None),
            May::Ask(seen, words) => (seen, words),
            May::Propose => return Err(Refusal::new(ErrorCode::Stale, "Meanwhile this has to be proposed to the user.")),
        };
        let Told::Asks(ask) = self.ask(seen, words)? else { unreachable!() };
        self.turn.preflight = false;
        Ok(Some(Answer::Later(Later(Some(ask)))))
    }
    fn may_do(&mut self, task: &'a Task, found: Option<Warning>, preflight: bool) -> Result<May, Refusal> {
        let asked = &task.asked;
        self.asked = Some(asked);
        // (whoever only hung up has theirs still)
        let is_good = asked.token.is_none_or(|token| self.model.engine.whose(&*self.io, &token, None).is_some());
        if !is_good {
            self.turn.dead.extend(asked.token);
            return Err(Refusal::new(ErrorCode::UnknownToken, "Whoever asked for this may do nothing any more."));
        }
        if matches!(asked.caller, Caller::UserElsewhere { .. }) && matches!(&*asked.command, Command::PluginAction(_)) {
            return Err(Refusal::new(ErrorCode::UserOnly, "A plugin must ask under its own identity."));
        }
        let whose = Whose::of(&asked.command, self.model.domains().commands)?;
        let command = whose.it();
        let about = command.about(self)?;
        let warning = Warning::all(command.warns(self).into_iter().chain(found));
        let verdict = decide_losing(asked.caller.asker(&Given(self.model)), asked.command.name(), &about, warning.as_ref().map(|warning| &*warning.words));
        self.granted = verdict == Verdict::Granted;
        let asks = match verdict {
            Verdict::Refuse(refusal) => return Err(refusal),
            Verdict::Ask => true,
            Verdict::Allow | Verdict::Granted => false,
        };
        if matches!(asked.caller, Caller::Agent { agent, .. } if agent.machine.is_some()) && (asks || warning.is_some()) {
            return Err(Refusal::new(ErrorCode::UserOnly, "The user must do this from the window."));
        }
        // For a local agent, an `Ask` about a local `LibraryItem` (except `skill.verify`) or `agent.send` becomes a proposal.
        // Visiting remote agents (`agent.machine.is_some()`) never route into local proposals.
        // Even if `warns` is present, nobody is asked twice: the user sees any warning on approval.
        if asks
            && matches!(asked.caller, Caller::Agent { agent, .. } if agent.machine.is_none())
            && matches!(whose, Whose::Ours(_))
            && proposes(asked.command.name())
            && (matches!(about.is, Is::LibraryItem { .. }) || asked.command.name() == deckhand_protocol::command::CommandName::AgentSend)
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
        if preflight && seen.lost.is_empty() && command.preflight() {
            self.turn.preflight = true;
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
    pub(super) fn still(&mut self, may_look: bool) -> Result<(), Refusal> {
        let may = self.may(may_look)?;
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
