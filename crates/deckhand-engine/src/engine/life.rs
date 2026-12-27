//! Everything that isn't over: each request from the moment it is let in until its end is stored, what is waited for, the
//! workers, and what goes on next.
//!
//! **A request is in one place,** and only what is here moves it. Waits and the line of what goes on next hold no more than its
//! id, and a question what never changes of it. So whoever wants to know of one asks here, and a cancel counts wherever it is.
//!
//! **Each wait ends once** (`came`), whatever it was for and whoever ends it: what comes later finds nothing to end.

use std::{
    any::Any,
    collections::{BTreeMap, VecDeque},
    fmt::Debug,
    rc::Rc,
    time::Duration,
};

use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    command::Command,
    error::{ErrorCode, Refusal},
    id::{AskId, RequestId},
    message::{CallWhat, Final},
    number::Count,
};

use super::{
    Own,
    cx::{AnyStep, Begun, Came, GivenUp, Step},
    gate::Seen,
    io::{Effect, Io, Job, LinkId, Pool, Slot},
    on::{EndOf, Read, To, What},
    requests::{Asked, End, half_done, nobody_knows},
};
use crate::{
    limits::{CANCEL_WAIT, QUEUE_WAIT, workers},
    model::Model,
};

/// A request that isn't over.
#[derive(Debug)]
pub(super) struct Living {
    pub whole: Task,
    /// Another command that is done for it: `on::command`. While there is one, that is what goes on.
    pub part: Option<Part>,
    pub at: At,
    /// Nobody wants it any more, and why. What was begun and acts goes to its end; nothing else is begun.
    pub cancelled: Option<GivenUp>,
    /// It has had its `result`. What comes next of it is `finished`.
    pub told: bool,
    /// Something of it was stored, or has left and acts, or was begun beside it, or somebody has noticed it. From then on nobody may
    /// say that nothing was done.
    did: bool,
    /// The last reason that the engine itself had for not doing what was wanted. Its step may pass that on as it is.
    why: Option<Refusal>,
}
/// A command that is to be done, and what the user agreed to for it.
#[derive(Debug)]
pub(super) struct Task {
    pub asked: Asked,
    pub agreed: Option<Seen>,
    /// It waits for something, or has.
    has_begun: bool,
    /// It entered `Handle::propose` instead of `Handle::run`.
    pub proposed: bool,
}
#[derive(Debug)]
pub(super) struct Part {
    task: Task,
    /// What the whole waits with. The part's answer ends it.
    wait: u64,
    /// As for the whole.
    did: bool,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum At {
    /// Its command is the next to be done, in the line or just now.
    Next,
    Asks(AskId),
    Waits(u64),
}
impl Wait {
    pub fn is_late(&self, now: Moment) -> bool {
        self.until.is_some_and(|until| until <= now)
    }
}
impl Living {
    pub fn acted(&self) -> bool {
        self.part.as_ref().map_or(self.did, |part| part.did)
    }
    /// What goes on: its part, if it has one.
    pub fn task(&self) -> &Task {
        self.part.as_ref().map_or(&self.whole, |part| &part.task)
    }
}

#[derive(Debug)]
pub(super) struct Wait {
    /// Nobody's, if none.
    pub of: Option<RequestId>,
    pub step: Rc<dyn AnyStep>,
    /// Of what is waited for.
    pub effect: Effect,
    /// It does more than look, and has left: nobody may say that nothing was done.
    did: bool,
    on: Held,
    until: Option<Moment>,
    /// Why its job was told to end.
    why: Option<Refusal>,
}
#[derive(Debug)]
enum Held {
    /// For the answer of a client. The wait's number is the call's.
    Call {
        link: LinkId,
        read: Read,
    },
    /// For a place for its job.
    Queued {
        pool: Pool,
        at_most: Duration,
    },
    /// For the end of its job.
    Running(Slot),
    /// For the part of the same request. That always ends.
    Part,
    Word,
    EndOf(EndOf),
    /// It has come, and the step is in the line.
    Came(Came),
}

/// The places of one kind of worker, and the jobs that wait for one.
#[derive(Default)]
struct Workers {
    /// For each place: the job that is in it, and what goes on after it. One that was cancelled keeps it until it has really ended,
    /// whether anybody still waits for that or not.
    places: Vec<Option<(u64, Rc<dyn AnyStep>)>>,
    queue: VecDeque<(u64, Box<dyn Job>)>,
}

fn is_in(place: &Option<(u64, Rc<dyn AnyStep>)>, slot: Slot) -> bool {
    place.as_ref().is_some_and(|(generation, _)| *generation == slot.generation)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Next {
    Command(RequestId),
    Step(u64),
}
/// What goes on now, in a unit of its own.
pub(super) enum Goes {
    Command(RequestId),
    /// `did`: what it waited for did something, however it came out. `never_left`: `Cx::never_left`.
    Step {
        of: Option<RequestId>,
        step: Rc<dyn AnyStep>,
        came: Came,
        did: bool,
        never_left: bool,
    },
}
/// What leaves once a wait is registered.
pub(super) enum Leaves {
    Call(LinkId, Box<CallWhat>),
    Job(Pool),
    Nothing,
}

#[derive(Default)]
pub(super) struct Life {
    requests: BTreeMap<RequestId, Living>,
    waits: BTreeMap<u64, Wait>,
    workers: BTreeMap<Pool, Workers>,
    line: VecDeque<Next>,
    /// Counts waits and jobs of this run of the core. A call has the number of its wait.
    last: u64,
    /// The core has had its last turn: only what is for the end is begun, and goes on. All else stays as it stands.
    is_over: bool,
}

// ---- requests
impl Life {
    /// It counts from anywhere, by random bits. So no two runs of the core give a call the same number, and an answer to the run
    /// before isn't taken for one to this run, whatever became of the clock and the store.
    pub fn of(random: [u8; 32]) -> Self {
        let from = u64::from_be_bytes(random[..8].try_into().expect("eight bytes"));
        Self { last: from & (Count::MAX.get() >> 1), ..Self::default() }
    }
    /// It is done at once, before what stands in the line.
    pub fn let_in(&mut self, asked: Asked) {
        let id = asked.id;
        let before =
            self.requests.insert(id, Living { whole: Task { asked, agreed: None, has_begun: false, proposed: false }, part: None, at: At::Next, cancelled: None, told: false, did: false, why: None });
        assert!(before.is_none(), "{id} is here already");
    }
    pub fn get(&self, id: RequestId) -> Option<&Living> {
        self.requests.get(&id)
    }
    /// One that isn't over, as whoever asks knows.
    pub fn request(&self, id: RequestId) -> &Living {
        &self.requests[&id]
    }
    fn change(&mut self, id: RequestId) -> &mut Living {
        self.requests.get_mut(&id).expect("it isn't over")
    }
    pub fn requests(&self) -> impl Iterator<Item = (&RequestId, &Living)> {
        self.requests.iter()
    }
    pub fn of_client(&self, client: u64) -> impl Iterator<Item = &RequestId> {
        self.requests.keys().filter(move |id| id.client == client)
    }
    pub fn asks(&mut self, id: RequestId, ask: AskId) {
        self.change(id).at = At::Asks(ask);
    }
    /// The user has said yes.
    pub fn agreed(&mut self, id: RequestId, to: Seen) {
        let request = self.change(id);
        let task = request.part.as_mut().map_or(&mut request.whole, |part| &mut part.task);
        (task.agreed, request.at) = (Some(to), At::Next);
        self.line.push_back(Next::Command(id));
    }
    /// This task entered `Handle::propose` instead of `Handle::run`.
    pub fn proposed(&mut self, id: RequestId) {
        let request = self.change(id);
        request.part.as_mut().map_or(&mut request.whole, |part| &mut part.task).proposed = true;
    }
    /// Whether this is its first `result`.
    pub fn has_result_now(&mut self, id: RequestId) -> bool {
        !std::mem::replace(&mut self.change(id).told, true)
    }
    /// A unit of it changed something that is stored, or began something beside it that acts.
    pub fn did(&mut self, id: RequestId) {
        let request = self.change(id);
        request.did = true;
        request.part.iter_mut().for_each(|part| part.did = true);
    }
    pub fn has_begun(&self, id: RequestId) -> bool {
        self.requests.get(&id).is_some_and(|request| request.task().has_begun)
    }
    /// The engine itself can't do what this request wanted.
    pub fn because(&mut self, of: Option<RequestId>, why: &Refusal) {
        if let Some(id) = of {
            self.change(id).why = Some(why.clone());
        }
    }
    /// What its unit was refused with, as whoever asked is told it. If they hear that the disk is full, that a tab is gone or
    /// that there was no time, they take it that nothing was done, and send it again. So if something of it was done, that is
    /// said. Not of what a step says in its own words, or whoever did the work: they know best. Nor of a cancel or a no, for
    /// nobody sends it again after that.
    /// `why`: the engine's reason in this unit, if it had one.
    pub fn as_told(&mut self, of: Option<RequestId>, refusal: Refusal, why: Option<Refusal>) -> Refusal {
        let Some(id) = of else { return refusal };
        let request = self.change(id);
        request.why = why.or(request.why.take());
        let did = request.acted();
        let by_somebody = matches!(refusal.code(), ErrorCode::Cancelled | ErrorCode::Declined | ErrorCode::Interrupted);
        if !did || by_somebody || request.why.as_ref() != Some(&refusal) {
            return refusal;
        }
        let refusal = half_done(&refusal);
        request.why = Some(refusal.clone());
        refusal
    }
    /// This leaves now, and does more than look.
    pub fn acts(&mut self, id: u64) {
        let wait = self.waits.get_mut(&id).expect("nothing has ended it yet");
        wait.did = true;
        if let Some(of) = wait.of {
            self.did(of);
        }
    }
    /// Nobody wants it any more. Whoever takes it up next sees that, and what it waits for ends. Whoever was called can't be
    /// stopped: if that acts, they get the moment that a job has, to say what became of it.
    pub fn cancel(&mut self, id: RequestId, why: GivenUp, now: Moment, io: &mut dyn Io) {
        // (it can have ended in the very unit that cancels it)
        let Some(request) = self.requests.get_mut(&id).filter(|request| request.cancelled.is_none()) else { return };
        request.cancelled = Some(why);
        let At::Waits(wait) = request.at else { return };
        match self.waits.get_mut(&wait) {
            Some(Wait { on: Held::Call { .. }, effect: Effect::Writes | Effect::Acts, until: Some(until), .. }) => *until = (*until).min(now.after(CANCEL_WAIT)),
            _ => self.stop(wait, why.into(), now, io),
        }
    }
    /// It has its end, and isn't here any more. If that was only its part, the whole goes on with it: `None`.
    pub fn over(&mut self, id: RequestId, answer: &Final) -> Option<Living> {
        if let At::Waits(wait) = self.request(id).at {
            // (somebody else has answered it: `Cx::answers`. Its step doesn't go on, also if that has come by now)
            let word = self.waits.remove(&wait).expect("it waits for it");
            assert!(matches!(word.on, Held::Word | Held::Came(_)), "{id} is answered, and something is still done for it");
            self.line.retain(|next| *next != Next::Step(wait));
        }
        let request = self.change(id);
        let Some(wait) = request.part.as_ref().map(|part| part.wait) else { return self.requests.remove(&id) };
        request.at = At::Waits(wait);
        let came = match answer.clone() {
            Final::Ok(it) => Ok(Box::new(it.reply) as Box<dyn Any>),
            Final::Refused(it) => Err(it.refusal),
        };
        self.came(wait, came);
        None
    }
    /// Somebody's request goes on, or something is done here that does more than look.
    pub fn is_needed(&self) -> bool {
        !self.requests.is_empty() || self.waits.values().any(|wait| wait.effect > Effect::Looks)
    }
    pub fn ends(&mut self) {
        self.is_over = true;
    }
    pub fn is_over(&self) -> bool {
        self.is_over
    }
    /// Whether what this wait is for is still begun, and its step still done.
    fn goes_on(&self, wait: u64) -> bool {
        !self.is_over || self.waits[&wait].step.is_for_the_end()
    }
    pub fn has_line(&self) -> bool {
        !self.line.is_empty()
    }
    /// What goes on now. After a cancel, what only looked doesn't say what it saw: its step hears of the cancel instead.
    pub fn next(&mut self) -> Option<Goes> {
        let at = self.line.iter().position(|next| if let Next::Step(wait) = next { self.goes_on(*wait) } else { !self.is_over })?;
        let id = match self.line.remove(at)? {
            Next::Command(id) => return Some(Goes::Command(id)),
            Next::Step(id) => id,
        };
        let Some(Wait { of, step, effect, mut did, on: Held::Came(mut came), .. }) = self.waits.remove(&id) else { panic!("only what has come is in the line") };
        let never_left = effect > Effect::Looks && !did;
        if let Some(of) = of {
            let request = self.change(of);
            request.at = At::Next;
            did = request.part.take_if(|part| part.wait == id).map_or(did, |part| part.did);
            if let Some(why) = request.cancelled.filter(|_| !did) {
                came = Err(why.into());
            }
        }
        Some(Goes::Step { of, step, came, did, never_left })
    }
}

// ---- waits
impl Life {
    /// Everything that is waited for is registered before anything is sent, so an answer always finds it.
    pub fn register(&mut self, model: &Model, begun: Begun, of: Option<RequestId>, now: Moment) -> (u64, Leaves) {
        self.last += 1;
        let (id, effect) = (self.last, begun.what.effect());
        let mut at = At::Waits(id);
        if let Some(of) = of {
            let request = self.change(of);
            request.part.as_mut().map_or(&mut request.whole, |part| &mut part.task).has_begun = true;
        }
        let (on, at_most, leaves) = match begun.what {
            What::Call { to: To::Link(link), what, read, .. } => (Held::Call { link, read }, Some(begun.at_most), Leaves::Call(link, Box::new(what))),
            What::Call { .. } => unreachable!("`Cx` finds the window"),
            What::Job { job, pool, .. } => {
                self.workers.entry(pool).or_default().queue.push_back((id, job));
                (Held::Queued { pool, at_most: begun.at_most }, Some(QUEUE_WAIT), Leaves::Job(pool))
            }
            What::Command(command) => {
                at = At::Next;
                self.has_part(model, of.expect("only a request does another command"), command, id);
                (Held::Part, None, Leaves::Nothing)
            }
            What::Word => (Held::Word, Some(begun.at_most), Leaves::Nothing),
            What::EndOf(what) => (Held::EndOf(what), Some(begun.at_most), Leaves::Nothing),
        };
        self.waits.insert(id, Wait { of, step: begun.step, effect, did: false, on, until: at_most.map(|at_most| now.after(at_most)), why: None });
        if let Some(of) = of {
            self.change(of).at = at;
        }
        (id, leaves)
    }
    fn has_part(&mut self, model: &Model, id: RequestId, command: Command, wait: u64) {
        let request = self.change(id);
        // (the user decided about what was there when the whole came)
        let Asked { caller, token, after, .. } = request.whole.asked.clone();
        request.part = Some(Part { task: Task { asked: Asked::new(model, id, caller, token, command, after), agreed: None, has_begun: false, proposed: false }, wait, did: false });
        self.line.push_back(Next::Command(id));
    }
    /// The one end of each wait.
    pub fn came(&mut self, id: u64, came: Came) {
        let Some(wait) = self.waits.get_mut(&id).filter(|wait| !matches!(wait.on, Held::Came(_))) else { return };
        if let Held::Queued { pool, .. } = wait.on {
            self.workers.get_mut(&pool).expect("it has a queue").queue.retain(|(other, _)| *other != id);
        }
        // (it was done by then, so no cancel makes it undone)
        wait.did |= matches!(wait.on, Held::EndOf(_)) && came.is_ok();
        (wait.on, wait.until) = (Held::Came(came), None);
        self.line.push_back(Next::Step(id));
    }
    /// The answer to a call. Only the one who was asked can give it.
    pub fn answered(&mut self, link: LinkId, call: Count, answer: Final) {
        if let Some(Wait { on: Held::Call { link: of, read }, .. }) = self.waits.get(&call.get())
            && *of == link
        {
            let is_done = matches!(answer, Final::Ok(_));
            match read(answer) {
                // (they did it, and it is the engine that can't read what they say of it)
                Err(why) if is_done => self.refused(call.get(), why),
                came => self.came(call.get(), came),
            }
        }
    }
    /// It isn't waited for any longer. A job that runs is cancelled, and gets a moment to say how far it was.
    pub fn stop(&mut self, id: u64, why: Refusal, now: Moment, io: &mut dyn Io) {
        let Some(wait) = self.waits.get_mut(&id) else { return };
        let why = match wait.on {
            Held::Part | Held::Came(_) => return,
            // (it was told so already, and has its time to say how far it was, whoever else wants that)
            Held::Running(_) if wait.why.is_some() && wait.until > Some(now) => return,
            Held::Running(slot) if wait.why.is_none() => {
                io.cancel(slot);
                (wait.until, wait.why) = (Some(now.after(CANCEL_WAIT)), Some(why));
                return;
            }
            Held::Running(_) | Held::Call { .. } if wait.effect > Effect::Looks => nobody_knows("It didn't answer in time, and nobody can tell whether it was done."),
            Held::Running(_) | Held::Call { .. } | Held::Queued { .. } | Held::Word | Held::EndOf(_) => wait.why.take().unwrap_or(why),
        };
        self.refused(id, why);
    }
    /// A domain ends it, in its own words. What acts isn't ended like that: it is only stopped.
    pub fn end_with(&mut self, id: u64, why: Refusal, now: Moment, io: &mut dyn Io) {
        let Some(wait) = self.waits.get(&id) else { return };
        match wait.on {
            Held::Part => {}
            Held::Running(_) | Held::Call { .. } if wait.effect > Effect::Looks => self.stop(id, why, now, io),
            Held::Running(slot) => {
                io.cancel(slot);
                self.came(id, Err(why));
            }
            _ => self.came(id, Err(why)),
        }
    }
    /// The engine ends it, and not whoever was to do it.
    pub fn refused(&mut self, id: u64, why: Refusal) {
        self.because(self.waits.get(&id).and_then(|wait| wait.of), &why);
        self.came(id, Err(why));
    }
    /// Who waits for the end of this, and whose request that is. (Whoever was cancelled doesn't any more.)
    pub fn waits_for_end(&self, of: &EndOf) -> Vec<(u64, Option<RequestId>)> {
        self.waits.iter().filter(|(_, wait)| matches!(&wait.on, Held::EndOf(what) if what == of)).map(|(id, wait)| (*id, wait.of)).collect()
    }
    /// The step with which the rest of this request waits for the command that is done for it now.
    pub fn whole_waits_with(&self, id: RequestId) -> Option<&dyn AnyStep> {
        let part = self.requests.get(&id)?.part.as_ref()?;
        Some(&*self.waits.get(&part.wait)?.step)
    }
    /// What a client's requests wait for from somebody else: an answer to a call, or a word. No job, begun or queued, nor the end of
    /// what a domain does by itself.
    pub fn only_waited_for_by(&self, client: u64) -> Vec<(RequestId, u64)> {
        let such = self.waits.iter().filter(|(_, wait)| matches!(wait.on, Held::Call { .. } | Held::Word));
        such.filter_map(|(id, wait)| Some((wait.of.filter(|of| of.client == client)?, *id))).collect()
    }
    pub fn on_link(&self, link: LinkId) -> Vec<u64> {
        self.waits.iter().filter(|(_, wait)| matches!(wait.on, Held::Call { link: of, .. } if of == link)).map(|(id, _)| *id).collect()
    }
    /// One that nothing has ended yet.
    pub fn wait(&self, id: u64) -> &Wait {
        &self.waits[&id]
    }
    /// The jobs that do more than look, and have begun or are to.
    pub fn acting(&self) -> impl Iterator<Item = u64> {
        self.waits.iter().filter(|(_, wait)| wait.effect > Effect::Looks && matches!(wait.on, Held::Queued { .. } | Held::Running(_))).map(|(id, _)| *id)
    }
    pub fn late(&self, now: Moment) -> Vec<u64> {
        self.waits.iter().filter(|(_, wait)| wait.is_late(now)).map(|(id, _)| *id).collect()
    }
    pub fn deadline(&self) -> Option<Moment> {
        self.waits.values().filter_map(|wait| wait.until).min()
    }
    /// The waits with such a step.
    pub fn waits_with(&self, which: &dyn Fn(&dyn AnyStep) -> bool) -> impl Iterator<Item = u64> {
        self.waits.iter().filter(move |(_, wait)| which(&*wait.step)).map(|(id, _)| *id)
    }
    pub fn with<S: Step>(&self) -> impl Iterator<Item = (u64, &S)> {
        self.waits.iter().filter_map(|(id, wait)| Some((*id, wait.step.as_any().downcast_ref()?)))
    }
}

// ---- workers
impl Life {
    /// The jobs that haven't started, each with what goes on after it.
    pub fn queued(&self, pool: Pool) -> impl Iterator<Item = (&dyn Job, &dyn AnyStep)> {
        let queue = self.workers.get(&pool).into_iter().flat_map(|workers| &workers.queue);
        queue.map(|(wait, job)| (&**job, &*self.waits[wait].step))
    }
    /// What goes on after the jobs that have started and not ended yet.
    pub fn at_work(&self) -> impl Iterator<Item = &dyn AnyStep> {
        self.workers.values().flat_map(|workers| workers.places.iter().flatten()).map(|(_, step)| &**step)
    }
    /// Whether there is a place or room in the queue for one more job, beside `more` others.
    pub fn has_room(&self, pool: Pool, more: usize) -> bool {
        let (places, queue) = workers(pool);
        let queued = |workers: &Workers| workers.queue.iter().filter(|(wait, _)| self.goes_on(*wait)).count();
        let taken = self.workers.get(&pool).map_or(0, |workers| workers.places.iter().flatten().count() + queued(workers));
        taken + more < places + queue
    }
    /// The job that is the next to start, if there is a place for it.
    pub fn next_job(&mut self, pool: Pool) -> Option<u64> {
        let workers = self.workers.get_mut(&pool)?;
        workers.places.resize(crate::limits::workers(pool).0, None);
        let workers = workers.places.iter().any(Option::is_none).then(|| &self.workers[&pool])?;
        workers.queue.iter().map(|(wait, _)| *wait).find(|wait| self.goes_on(*wait))
    }
    /// Starts this one: `next_job`. Its time begins now.
    pub fn start(&mut self, pool: Pool, id: u64, now: Moment, io: &mut dyn Io) {
        let workers = self.workers.get_mut(&pool).expect("it has a queue");
        let at = workers.places.iter().position(Option::is_none).expect("there is a place");
        let next = workers.queue.iter().position(|(wait, _)| *wait == id).expect("it is queued");
        let (_, job) = workers.queue.remove(next).expect("just there");
        self.last += 1;
        let slot = Slot { pool, at, generation: self.last };
        let wait = self.waits.get_mut(&id).expect("what is queued is waited for");
        workers.places[at] = Some((slot.generation, wait.step.clone()));
        let Held::Queued { at_most, .. } = wait.on else { panic!("it runs already") };
        (wait.on, wait.until) = (Held::Running(slot), Some(now.after(at_most)));
        io.start(slot, job);
    }
    /// A job has ended: its place is free, and whoever still waits for it goes on.
    pub fn ended(&mut self, slot: Slot, made: Came) {
        let place = self.workers.get_mut(&slot.pool).and_then(|workers| workers.places.get_mut(slot.at));
        let Some(place) = place.filter(|place| is_in(place, slot)) else { return };
        *place = None;
        let Some((id, wait)) = self.waits.iter_mut().find(|(_, wait)| matches!(wait.on, Held::Running(on) if on == slot)) else { return };
        // What was done in time isn't called late. And what only looked says why it was ended, not how; so does whoever only says that
        // they were cancelled, if that was Deckhand's doing.
        let (id, why, only_looked) = (*id, wait.why.take(), wait.effect == Effect::Looks);
        match (made, why) {
            (Err(how), Some(why)) if only_looked || (how.code(), why.code()) == (ErrorCode::Cancelled, ErrorCode::Interrupted) => self.refused(id, why),
            (made, _) => self.came(id, made),
        }
    }
}

// ---- what always holds
impl Life {
    pub fn check(&self, own: &Own) {
        for (id, request) in &self.requests {
            let whole = request.part.as_ref().map(|part| part.wait);
            // Every place that has it, looked for from the other side. (The whole waits beside its part, and only for that.)
            let asks = own.asks.iter().filter(|(_, question)| question.asked.id == *id).map(|(ask, _)| At::Asks(*ask));
            let waits = self.waits.iter().filter(|(_, wait)| wait.of == Some(*id) && !matches!(wait.on, Held::Part)).map(|(wait, _)| At::Waits(*wait));
            let next = self.line.iter().filter(|next| **next == Next::Command(*id)).map(|_| At::Next);
            assert_eq!(asks.chain(waits).chain(next).collect::<Vec<_>>(), [request.at], "{id} isn't in one place, or in another one than it says");
            let parts: Vec<_> = self.waits.iter().filter(|(_, wait)| wait.of == Some(*id) && matches!(wait.on, Held::Part)).map(|(wait, _)| *wait).collect();
            assert_eq!(parts, Vec::from_iter(whole.filter(|wait| request.at != At::Waits(*wait))), "{id} waits for a part that isn't there, or the other way round");
        }
        let line = self.line.iter().filter_map(|next| if let Next::Command(id) = next { Some(*id) } else { None });
        for id in own.asks.iter().map(|(_, question)| question.asked.id).chain(self.waits.values().filter_map(|wait| wait.of)).chain(line) {
            assert!(self.requests.contains_key(&id), "{id} is over, and something is left of it");
        }
        for (id, record) in own.requests.iter() {
            // (a no to its part is written down before the whole has heard of it)
            let fits = if self.requests.contains_key(id) { matches!(record.end, End::Running | End::Over(Final::Refused(_))) } else { record.end != End::Running };
            assert!(fits, "{id} is said to run, and nothing will end it, or the other way round");
        }
        for wait in self.waits.values().filter(|wait| wait.effect > Effect::Looks && !matches!(wait.on, Held::Came(_))) {
            let runs = |id: RequestId| own.requests.get(&id).is_some_and(|record| record.end == End::Running);
            assert!(wait.of.is_none_or(runs), "{:?} does something, and has no record", wait.of);
        }
        self.check_waits();
    }
    fn check_waits(&self) {
        for (id, wait) in &self.waits {
            let fits = match wait.on {
                Held::Queued { pool, .. } => wait.until.is_some() && self.workers[&pool].queue.iter().any(|(other, _)| other == id),
                Held::Running(slot) => wait.until.is_some() && is_in(&self.workers[&slot.pool].places[slot.at], slot),
                Held::Call { .. } | Held::Word | Held::EndOf(_) => wait.until.is_some(),
                Held::Part | Held::Came(_) => true,
            };
            assert!(fits, "{id} waits for something that never ends: {wait:?}");
        }
        let mut line: Vec<_> = self.line.iter().filter_map(|next| if let Next::Step(id) = next { Some(*id) } else { None }).collect();
        line.sort_unstable();
        let came = self.waits.iter().filter(|(_, wait)| matches!(wait.on, Held::Came(_))).map(|(id, _)| *id);
        assert_eq!(line, came.collect::<Vec<_>>(), "what has come goes on once");
        for (pool, workers) in &self.workers {
            let (places, queue) = crate::limits::workers(*pool);
            assert!(workers.places.len() <= places && workers.queue.len() <= queue + places, "more jobs than there is room for");
            assert!(workers.queue.iter().all(|(id, _)| self.waits.contains_key(id)), "a job that nobody waits for");
            assert!(workers.places.iter().all(Option::is_some) || !workers.queue.iter().any(|(id, _)| self.goes_on(*id)), "a job waits beside a free place");
        }
    }
    /// For the test of `check`.
    #[cfg(test)]
    pub fn lose(&mut self, what: &str) {
        match what {
            "requests" => self.requests.clear(),
            "waits" => self.waits.retain(|_, wait| matches!(wait.on, Held::Part)),
            "wholes" => self.waits.retain(|_, wait| !matches!(wait.on, Held::Part)),
            "steps" => self.line.clear(),
            "once" => self.line.extend(self.requests.keys().next().map(|id| Next::Command(*id))),
            _ => unreachable!("{what}"),
        }
    }
}
