//! One turn at a time: authority, confirmation, handler, durable write, view, result; pending requests and deadlines.

pub mod command;
pub mod cx;
pub mod io;
mod slots;
#[cfg(test)]
mod tests;

use std::{
    any::Any,
    collections::{BTreeMap, VecDeque},
    panic::{AssertUnwindSafe, catch_unwind},
};

use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    authority::{Holds, Verdict, decide},
    caller::Caller,
    command::{
        Command,
        desk::{ConfirmAccept, Done},
    },
    error::{ErrorCode, Refusal},
    id::{AgentId, AskId, PluginId, RequestId, StoreEpoch},
    message::{Call, ClientMessage, CoreMessage, Final, Finally, Finished, NeedsConfirmation, Pending, Request, ResultMessage, Said, read_client, write},
    number::{Count, Serial},
    plugin::PluginCapability,
    policy::{AgentRights, Policy},
    text::Text,
    view::{ViewDelta, ViewFull, ViewRev},
};

pub use command::{Handle, Outcome};
pub use cx::{Cx, Step};
pub use io::{Event, Io, LinkId, Now};

use crate::{
    model::{self, Model, rows::state},
    views::Shown,
};
use command::{Told, handler};
use cx::{On, Out, Ready, Turn, Waiting};
use io::{Lasts, Sent, Slot};
use slots::Slots;

state! {
    /// What the engine itself has to know after a crash.
    pub struct Own {
        /// Of every request that did something or waits.
        requests: Kept<RequestId, Became> = "requests",
        /// The last id of each kind. Never used again, not even after a refused command.
        ids: Kept<String, u64> = "ids",
        asks: Live<AskId, Question>,
    }
}

/// What became of a request.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Became {
    /// It has done nothing so far: a core that dies now makes it `not_run`.
    Waits,
    Running,
    Over(Final),
}

#[derive(Debug, Clone, PartialEq)]
struct Question {
    asked: Asked,
    question: String,
}

/// A command and who sent it.
#[derive(Debug, Clone, PartialEq)]
pub struct Asked {
    link: LinkId,
    id: RequestId,
    caller: Caller,
    command: Command,
    /// What the user has agreed to, in the words they saw.
    agreed: Option<String>,
}

struct Link {
    caller: Caller,
    shown: Shown,
    serial: u32,
}

/// The core can't go on: a turn that did something broke off. The next one starts from the last commit.
#[derive(Debug)]
pub struct Broken;

pub struct Core {
    model: Model,
    io: Box<dyn Io>,
    epoch: StoreEpoch,
    run: Serial,
    links: BTreeMap<LinkId, Link>,
    waits: BTreeMap<u64, Waiting>,
    /// Requests that can go on, each in a turn of its own.
    ready: VecDeque<Ready>,
    slots: Slots,
    last: u64,
}

impl Handle for ConfirmAccept {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let asked = cx.model.engine.asks.remove(&self.ask);
        let Question { asked, question } = asked.ok_or_else(|| Refusal::new(ErrorCode::AlreadyAnswered, "This was answered, or isn't asked any more."))?;
        cx.turn.ended.push(Ready::Command(Asked { agreed: Some(question), ..asked }));
        Ok(Done {}.into())
    }
}

struct Given;
impl Holds for Given {
    fn agent(&self, _: &AgentId) -> Option<&AgentRights> {
        None
    }
    fn everywhere(&self) -> &Policy {
        unimplemented!("part 3")
    }
    fn plugin(&self, _: &PluginId) -> Option<&[PluginCapability]> {
        None
    }
}

impl Core {
    pub fn new(io: Box<dyn Io>, epoch: StoreEpoch, run: Serial) -> Self {
        Self { model: Model::default(), io, epoch, run, links: BTreeMap::new(), waits: BTreeMap::new(), ready: VecDeque::new(), slots: Slots::new(8), last: 0 }
    }

    /// Everything that follows from one event, and nothing else.
    pub fn turn(&mut self, event: Event) -> Result<(), Broken> {
        match event {
            Event::Said { link, bytes } => self.said(link, &bytes)?,
            Event::Closed { link } => self.closed(link),
            Event::Done { slot, made } => self.done(slot, made.map(|made| made as Box<dyn Any>)),
            Event::Deadline => self.deadline()?,
        }
        while let Some(ready) = self.ready.pop_front() {
            match ready {
                Ready::Step(wait, came) => self.go_on(wait, came)?,
                Ready::Command(asked) => self.command(asked)?,
            }
        }
        Ok(())
    }

    pub fn next_deadline(&self) -> Option<Moment> {
        let waits = self.waits.values().filter_map(|wait| wait.until).min();
        waits.into_iter().chain(self.model.next(self.io.now())).min()
    }

    fn said(&mut self, link: LinkId, bytes: &[u8]) -> Result<(), Broken> {
        let Some(caller) = self.links.get(&link).map(|link| link.caller.clone()) else { return Ok(()) };
        match read_client(bytes) {
            Ok(ClientMessage::Command(Request { id, command })) => self.command(Asked { link, id, caller, command, agreed: None }),
            Ok(ClientMessage::Answer(answer)) => {
                let wait = self.waits.iter().find_map(|(wait, waiting)| match &waiting.on {
                    On::Call { call, link: asked, read } if *call == answer.call && *asked == link => Some((*wait, *read)),
                    _ => None,
                });
                if let Some((wait, read)) = wait {
                    self.ready.push_back(Ready::Step(wait, read(answer.answer)));
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    /// Whether it may be done, and what the user has to agree to first.
    fn may(cx: &Cx<'_>, asked: &Asked) -> Result<Option<String>, Refusal> {
        let command = handler(&asked.command);
        let target = command.about(cx)?;
        let asks = match decide(asked.caller.asker(&Given), asked.command.name(), &target) {
            Verdict::Refuse(refusal) => return Err(refusal),
            Verdict::Ask => true,
            Verdict::Allow | Verdict::Granted => false,
        };
        let warning = command.warns(cx);
        Ok(match warning {
            None if asks => Some(command.asks(cx)),
            None => None,
            Some(warning) => Some(format!("{} {warning}", command.asks(cx))),
        })
    }

    fn command(&mut self, asked: Asked) -> Result<(), Broken> {
        let waited = asked.agreed.is_some();
        self.unit(Some(asked.clone()), waited, |cx| match Self::may(cx, &asked)? {
            Some(question) if asked.agreed.as_ref() != Some(&question) => {
                let ask: AskId = cx.new_id();
                cx.model.engine.asks.insert(ask, Question { asked, question });
                Ok(Told::Asks(ask))
            }
            _ => handler(&asked.command).run(cx),
        })
    }

    /// The step after a wait. Who may what, and what it is about, is looked at again.
    fn go_on(&mut self, wait: u64, came: Result<Box<dyn Any>, Refusal>) -> Result<(), Broken> {
        let Some(waiting) = self.waits.remove(&wait) else { return Ok(()) };
        let asked = waiting.asked.clone();
        self.unit(waiting.asked, true, |cx| {
            if let Some(asked) = &asked
                && let Some(question) = Self::may(cx, asked)?
                && asked.agreed.as_ref() != Some(&question)
            {
                return Err(Refusal::new(ErrorCode::Stale, format!("Meanwhile it isn't what was agreed to any more. {question}")));
            }
            waiting.step.go_on(cx, came)
        })
    }

    /// One turn: all of it is done, saved and shown, or none of it.
    fn unit(&mut self, asked: Option<Asked>, waited: bool, run: impl FnOnce(&mut Cx<'_>) -> Result<Told, Refusal>) -> Result<(), Broken> {
        let caller = asked.as_ref().map_or(Caller::Core {}, |asked| asked.caller.clone());
        let mut turn = Turn::default();
        let window = self.links.iter().find(|(_, link)| link.caller == Caller::UserHere {}).map(|(link, _)| *link);
        let now = self.io.now();
        let ran = catch_unwind(AssertUnwindSafe(|| {
            let mut cx = Cx { model: &mut self.model, caller: &caller, now, turn: &mut turn, io: &mut *self.io, waits: &self.waits, window, slots: &mut self.slots };
            let told = run(&mut cx);
            while let Some(news) = cx.turn.news.pop_front() {
                model::hear(&mut cx, &news);
            }
            told
        }));
        let did = self.model.tables().iter().any(|table| table.touched()) || turn.did();
        let mut told = match ran {
            Ok(told) => told,
            Err(_) if did => return Err(Broken),
            Err(_) => Err(Refusal::new(ErrorCode::Internal, "Deckhand made a mistake, and did nothing.")),
        };
        if told.is_err() && !turn.wrote {
            turn = Turn::default();
            self.undo();
        }
        // what is answered is stored with what was done
        if let Some(asked) = &asked {
            let became = match &told {
                Ok(Told::Asks(_)) => Some(Became::Waits),
                Ok(Told::Later) => Some(Became::Running),
                Ok(Told::Reply(reply)) => (did || waited).then(|| Became::Over(reply.clone())),
                Err(refusal) => waited.then(|| Became::Over(refusal.clone().into())),
            };
            if let Some(became) = became {
                self.model.engine.requests.insert(asked.id, became);
            }
        }
        let mut changes = vec![];
        self.model.tables().iter().for_each(|table| table.changes(&mut changes));
        let lasts = if turn.leaves() { Lasts::PowerCut } else { Lasts::Crash };
        if !changes.is_empty()
            && let Err(refusal) = self.io.commit(&changes, lasts)
        {
            self.undo();
            turn = Turn::default();
            told = Err(refusal);
        }
        self.model.tables_mut().iter_mut().for_each(|table| table.settle());
        self.leave(turn, asked, waited, told);
        Ok(())
    }

    fn undo(&mut self) {
        self.model.tables_mut().iter_mut().for_each(|table| table.undo());
    }

    /// The turn is stored. Now everybody is told: the views first, then what was asked of others, then the answer.
    fn leave(&mut self, turn: Turn, asked: Option<Asked>, waited: bool, told: Result<Told, Refusal>) {
        self.show();
        self.ready.extend(turn.ended);
        for out in turn.out {
            match out {
                Out::Call { link, call, what } => drop(self.io.send(link, write(&CoreMessage::Call(Call { call, what })))),
                Out::Start { slot, job } => self.io.start(slot, job),
            }
        }
        if let Some(waiting) = turn.waiting {
            self.last += 1;
            self.waits.insert(self.last, Waiting { asked: asked.clone(), ..waiting });
        }
        let Some(asked) = asked else { return };
        let answer = match told {
            Ok(Told::Reply(reply)) => reply,
            Err(refusal) => refusal.into(),
            Ok(Told::Later | Told::Asks(_)) if waited => return,
            Ok(Told::Later) => return self.say(&asked, Said::Pending(Pending {})),
            Ok(Told::Asks(ask)) => {
                let summary = Text::new(&self.model.engine.asks.get(&ask).expect("just asked").question).expect("a short text");
                return self.say(&asked, Said::NeedsConfirmation(NeedsConfirmation { ask, summary, token: None, detail: None }));
            }
        };
        if waited { self.finish(&asked, answer) } else { self.say(&asked, Said::Final(Finally { answer })) }
    }

    fn say(&mut self, asked: &Asked, result: Said) {
        let Some((serial, needs)) = self.serial(asked.link) else { return };
        let message = CoreMessage::Result(ResultMessage { id: asked.id, serial, needs, result });
        self.io.send(asked.link, write(&message));
    }
    fn finish(&mut self, asked: &Asked, answer: Final) {
        let Some((serial, needs)) = self.serial(asked.link) else { return };
        let message = CoreMessage::Finished(Finished { id: asked.id, serial, needs, answer });
        self.io.send(asked.link, write(&message));
    }
    fn serial(&mut self, link: LinkId) -> Option<(Count, ViewRev)> {
        let link = self.links.get_mut(&link)?;
        link.serial += 1;
        Some((link.serial.into(), ViewRev { epoch: self.run, rev: link.shown.rev() }))
    }

    fn show(&mut self) {
        for (id, link) in &mut self.links {
            let after = link.shown.rev();
            let Some(moved) = link.shown.moved(&self.model, &link.caller) else { continue };
            let at = ViewRev { epoch: self.run, rev: link.shown.rev() };
            let delta = CoreMessage::ViewDelta(ViewDelta { after, at, moved });
            if self.io.send_view(*id, write(&delta)) == Sent::No {
                let full = CoreMessage::ViewFull(ViewFull { at, views: link.shown.views().clone() });
                self.io.replace_views(*id, write(&full));
            }
        }
    }

    fn closed(&mut self, link: LinkId) {
        self.links.remove(&link);
    }
    fn done(&mut self, slot: Slot, made: Result<Box<dyn Any>, Refusal>) {
        if !self.slots.free(slot) {
            return;
        }
        let wait = self.waits.iter().find(|(_, waiting)| matches!(waiting.on, On::Slot(on) if on == slot)).map(|(wait, _)| *wait);
        self.ready.extend(wait.map(|wait| Ready::Step(wait, made)));
    }
    fn deadline(&mut self) -> Result<(), Broken> {
        let now = self.io.now().mono;
        let late: Vec<_> = self.waits.iter().filter(|(_, wait)| wait.until.is_some_and(|until| until <= now)).map(|(wait, _)| *wait).collect();
        self.ready.extend(late.into_iter().map(|wait| Ready::Step(wait, Err(Refusal::new(ErrorCode::Timeout, "Nobody answered in time.")))));
        self.unit(None, false, |cx| {
            model::due(cx);
            Ok(Told::Later)
        })
    }

    /// Every invariant. After every turn of every test.
    pub fn check(&self) {
        assert!(self.ready.is_empty() && !self.model.tables().iter().any(|table| table.touched()));
        self.model.check();
    }
}
