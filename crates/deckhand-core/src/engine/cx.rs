//! What a handler works with: the model, and everything else it may do.

use std::{
    any::Any,
    collections::{BTreeMap, VecDeque},
    fmt::Debug,
    path::Path,
    time::Duration,
};

use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    caller::Caller,
    command::CommandArgs,
    error::{ErrorCode, Refusal},
    id::{Id, Kind, Seq, TabId},
    message::{CallWhat, Final, TabCall, WithReply},
    number::Count,
};

use super::{
    Asked,
    command::{Answer, Later, Outcome, Told},
    io::{Io, Job, LinkId, Now, Slot, Work},
    slots::Slots,
};
use crate::model::{Model, News};

/// What a request does once it needn't wait any more. It holds ids and what the caller said, never what the model says.
pub trait Step: Debug + 'static {
    /// What it waits for.
    type Came: 'static;
    type Reply: deckhand_protocol::command::Wire;
    /// `came`, or why it won't: too late, cancelled, the one who was asked is gone. `came?` refuses the request with that.
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Self::Came, Refusal>) -> Outcome<Self::Reply>;
}

pub(super) trait AnyStep: Debug {
    fn go_on(self: Box<Self>, cx: &mut Cx<'_>, came: Result<Box<dyn Any>, Refusal>) -> Result<Told, Refusal>;
    fn as_any(&self) -> &dyn Any;
}
impl<S: Step> AnyStep for S {
    fn go_on(self: Box<Self>, cx: &mut Cx<'_>, came: Result<Box<dyn Any>, Refusal>) -> Result<Told, Refusal> {
        let came = came.map(|came| *came.downcast::<S::Came>().expect("what this step waits for"));
        Step::go_on(*self, cx, came).map(|answer| match answer {
            Answer::Now(reply) => Told::Reply(Final::Ok(WithReply { reply: deckhand_protocol::json::Typed::of(&reply) })),
            Answer::Later(_) => Told::Later,
        })
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

type Read = fn(Final) -> Result<Box<dyn Any>, Refusal>;
pub(super) enum On {
    Call {
        call: Count,
        link: LinkId,
        read: Read,
    },
    Slot(Slot),
    /// A domain says when.
    Word,
}
pub(super) struct Waiting {
    pub asked: Option<Asked>,
    pub step: Box<dyn AnyStep>,
    pub on: On,
    pub until: Option<Moment>,
}
/// A request that can go on.
pub(super) enum Ready {
    Step(u64, Result<Box<dyn Any>, Refusal>),
    /// The user has agreed to it.
    Command(Asked),
}
pub(super) enum Out {
    Call { link: LinkId, call: Count, what: CallWhat },
    Start { slot: Slot, job: Box<dyn Job> },
}

/// What a turn did besides changing the model. It leaves once the turn is stored.
#[derive(Default)]
pub(super) struct Turn {
    pub news: VecDeque<News>,
    pub out: Vec<Out>,
    pub waiting: Option<Waiting>,
    pub ended: Vec<Ready>,
    /// A file of the user's was written: that can't be taken back.
    pub wrote: bool,
}
impl Turn {
    pub fn did(&self) -> bool {
        self.wrote || !self.out.is_empty() || self.waiting.is_some() || !self.ended.is_empty()
    }
    pub fn leaves(&self) -> bool {
        !self.out.is_empty()
    }
}

pub struct Cx<'a> {
    pub model: &'a mut Model,
    /// Whose command this is; the core's own for what nobody asked for.
    pub caller: &'a Caller,
    pub(super) now: Now,
    pub(super) turn: &'a mut Turn,
    pub(super) io: &'a mut dyn Io,
    pub(super) waits: &'a BTreeMap<u64, Waiting>,
    pub(super) window: Option<LinkId>,
    pub(super) slots: &'a mut Slots,
}

impl Cx<'_> {
    pub fn now(&self) -> Now {
        self.now
    }
    /// One that was never used, and never will be again.
    pub fn new_id<K: Kind<Local = Seq>>(&mut self) -> Id<K> {
        let last = self.model.engine.ids.get(&K::PREFIX.to_string()).copied().unwrap_or(0);
        self.model.engine.ids.insert(K::PREFIX.into(), last + 1);
        Id::here(last + 1)
    }
    /// To the domains that use this one: each hears it in this turn, after the handler.
    pub fn tell(&mut self, news: impl Into<News>) {
        self.turn.news.push_back(news.into());
    }

    fn later<S: Step>(&mut self, on: On, at_most: Duration, step: S) -> Outcome<S::Reply> {
        let until = Some(self.now.mono.after(at_most));
        let before = self.turn.waiting.replace(Waiting { asked: None, step: Box::new(step), on, until });
        assert!(before.is_none(), "a request waits for one thing at a time");
        Ok(Answer::Later(Later(())))
    }
    /// Asks this machine's window about a tab, and goes on with its answer: a reply to `command`.
    pub fn ask_window<C: CommandArgs, S: Step<Came = C::Reply>>(&mut self, tab: TabId, command: C, step: S) -> Outcome<S::Reply>
    where
        C::Reply: 'static,
    {
        let Some(link) = self.window else { return Err(Refusal::new(ErrorCode::NoWindow, "Deckhand's window isn't open.")) };
        let call = self.new_id::<deckhand_protocol::id::Ask>().local.get();
        let call = Count::new(call).expect("counted");
        self.turn.out.push(Out::Call { link, call, what: CallWhat::Tab(TabCall { tab, by: self.caller.clone(), command: command.into() }) });
        let read: Read = |answer| answer.read::<C>().map(|reply| Box::new(reply) as Box<dyn Any>);
        self.later(On::Call { call, link, read }, Duration::from_secs(10), step)
    }
    /// Has a worker do it, and goes on with what it made.
    pub fn work<W: Work, S: Step<Came = W::Made>>(&mut self, work: W, at_most: Duration, step: S) -> Outcome<S::Reply> {
        let slot = self.slots.take().ok_or_else(|| Refusal::new(ErrorCode::Busy, "Too much is being done already."))?;
        self.turn.out.push(Out::Start { slot, job: Box::new(work) });
        self.later(On::Slot(slot), at_most, step)
    }
    /// Goes on when a domain says so, with `end`.
    pub fn wait<S: Step>(&mut self, at_most: Duration, step: S) -> Outcome<S::Reply> {
        self.later(On::Word, at_most, step)
    }
    /// What every request with such a step waited for has come. Each goes on in a turn of its own, right after this one.
    pub fn end<S: Step<Came: Clone>>(&mut self, came: &S::Came, which: impl Fn(&S) -> bool) {
        let waits = self.waits.iter().filter(|(_, waiting)| waiting.step.as_any().downcast_ref::<S>().is_some_and(&which));
        self.turn.ended.extend(waits.map(|(wait, _)| Ready::Step(*wait, Ok(Box::new(came.clone())))));
    }
    /// Writes a file of the user's. Not even a refusal takes it back.
    pub fn save(&mut self, path: &Path, text: &[u8]) -> Result<(), Refusal> {
        self.turn.wrote = true;
        self.io.save(path, text)
    }
}
