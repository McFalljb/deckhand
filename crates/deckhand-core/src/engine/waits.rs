//! What waits for something, and the workers. Each wait ends once: whatever comes first takes it out, and what comes later
//! finds nothing.

use std::{
    collections::{BTreeMap, VecDeque},
    fmt::Debug,
    time::Duration,
};

use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    command::Command,
    error::Refusal,
    message::{CallWhat, Final},
    number::Count,
};

use super::{
    cx::{AnyStep, Begun, Came, Ready, Step},
    io::{Effect, Io, Job, LinkId, Pool, Slot},
    on::{Read, To, What},
    requests::{Asked, TheUser, nobody_knows},
};
use crate::limits::{CANCEL_WAIT, QUEUE_WAIT, workers};

#[derive(Debug)]
pub(super) struct Wait {
    /// Nobody's, if none.
    pub asked: Option<Asked>,
    pub step: Box<dyn AnyStep>,
    on: Held,
    until: Option<Moment>,
    /// Why its job was cancelled.
    why: Option<Refusal>,
}
#[derive(Debug)]
enum Held {
    Call {
        call: Count,
        link: LinkId,
        read: Read,
        effect: Effect,
    },
    Queued {
        pool: Pool,
        effect: Effect,
        at_most: Duration,
    },
    Running {
        slot: Slot,
        effect: Effect,
    },
    /// Another command, with whatever that waits for. It always ends.
    Command,
    Word,
}

/// The places of one kind of worker, and the jobs that wait for one.
#[derive(Default)]
struct Workers {
    /// For each place: the job that is in it. One that was cancelled keeps it until it has really ended.
    places: Vec<Option<u64>>,
    queue: VecDeque<(u64, Box<dyn Job>)>,
}

#[derive(Default)]
pub(super) struct Waits {
    all: BTreeMap<u64, Wait>,
    workers: BTreeMap<Pool, Workers>,
    /// Counts waits, calls and jobs of this run of the core.
    last: u64,
}

impl Waits {
    pub fn take(&mut self, wait: u64) -> Option<Wait> {
        self.all.remove(&wait)
    }
    pub fn asked(&self, wait: u64) -> Option<&Asked> {
        self.all.get(&wait)?.asked.as_ref()
    }
    pub fn step(&self, wait: u64) -> &dyn AnyStep {
        &*self.all[&wait].step
    }
    pub fn of_requests(&self) -> impl Iterator<Item = (u64, &Asked)> {
        self.all.iter().filter_map(|(id, wait)| Some((*id, wait.asked.as_ref()?)))
    }
    /// The request that this is a part of, and that waits for it.
    pub fn whole_of(&self, asked: &Asked) -> Option<&Asked> {
        self.asked(asked.part_of?)
    }
    /// The user doesn't want a part of it.
    pub fn turned_down(&mut self, id: u64) {
        if let Some(asked) = self.all.get_mut(&id).and_then(|wait| wait.asked.as_mut()) {
            asked.user = Some(TheUser::Refused);
        }
    }
    /// Those that do something themselves, and how much. The others only wait for a part.
    pub fn at_work(&self) -> impl Iterator<Item = (&Asked, Effect)> {
        self.all.values().filter_map(|wait| {
            let effect = match wait.on {
                Held::Command => return None,
                Held::Call { effect, .. } | Held::Queued { effect, .. } | Held::Running { effect, .. } => effect,
                Held::Word => Effect::Looks,
            };
            Some((wait.asked.as_ref()?, effect))
        })
    }
    pub fn with<S: Step>(&self) -> impl Iterator<Item = (u64, &S)> {
        self.all.iter().filter_map(|(id, wait)| Some((*id, wait.step.as_any().downcast_ref()?)))
    }
    /// The jobs that haven't started, each with what goes on after it.
    pub fn queued(&self, pool: Pool) -> impl Iterator<Item = (&dyn Job, &dyn AnyStep)> {
        let queue = self.workers.get(&pool).into_iter().flat_map(|workers| &workers.queue);
        queue.map(|(wait, job)| (&**job, self.step(*wait)))
    }
    /// Whether there is a place or room in the queue for one more job, beside `more` others.
    pub fn has_room(&self, pool: Pool, more: usize) -> bool {
        let (places, queue) = workers(pool);
        let taken = self.workers.get(&pool).map_or(0, |workers| workers.places.iter().flatten().count() + workers.queue.len());
        taken + more < places + queue
    }

    /// Everything that is waited for is registered before anything is sent, so an answer always finds it.
    pub fn register(&mut self, begun: Begun, asked: Option<Asked>, now: Moment) -> (u64, Leaves) {
        self.last += 1;
        let id = self.last;
        let until = Some(now.after(begun.at_most));
        let (on, until, leaves) = match begun.what {
            What::Call { to, what, read, effect } => {
                let To::Link(link) = to else { unreachable!("`Cx` finds the window") };
                let call = Count::new(id).expect("counted");
                (Held::Call { call, link, read, effect }, until, Leaves::Call { link, call, what })
            }
            What::Job { job, pool, effect } => {
                self.workers.entry(pool).or_default().queue.push_back((id, job));
                (Held::Queued { pool, effect, at_most: begun.at_most }, Some(now.after(QUEUE_WAIT)), Leaves::Job(pool))
            }
            What::Command(command) => (Held::Command, None, Leaves::Command(command)),
            What::Word => (Held::Word, until, Leaves::Nothing),
        };
        self.all.insert(id, Wait { asked, step: begun.step, on, until, why: None });
        (id, leaves)
    }
    /// The job that is the next to start, if there is a place for it.
    pub fn next_job(&mut self, pool: Pool) -> Option<u64> {
        let workers = self.workers.get_mut(&pool)?;
        workers.places.resize(crate::limits::workers(pool).0, None);
        workers.places.contains(&None).then(|| workers.queue.front().map(|(wait, _)| *wait))?
    }
    /// Starts `next_job`. Its time begins now.
    pub fn start(&mut self, pool: Pool, now: Moment, io: &mut dyn Io) {
        let workers = self.workers.get_mut(&pool).expect("it has a queue");
        let at = workers.places.iter().position(Option::is_none).expect("there is a place");
        let (id, job) = workers.queue.pop_front().expect("there is a next one");
        self.last += 1;
        let slot = Slot { pool, at, generation: self.last };
        workers.places[at] = Some(slot.generation);
        let wait = self.all.get_mut(&id).expect("what is queued is waited for");
        let Held::Queued { effect, at_most, .. } = wait.on else { panic!("it runs already") };
        wait.on = Held::Running { slot, effect };
        wait.until = Some(now.after(at_most));
        io.start(slot, job);
    }
    /// A job has ended: its place is free. What goes on, if anybody still waits for it.
    pub fn ended(&mut self, slot: Slot, made: Came) -> Option<Ready> {
        let place = self.workers.get_mut(&slot.pool)?.places.get_mut(slot.at)?;
        if *place != Some(slot.generation) {
            return None;
        }
        *place = None;
        let (id, wait) = self.all.iter_mut().find(|(_, wait)| matches!(wait.on, Held::Running { slot: on, .. } if on == slot))?;
        let looked = matches!(wait.on, Held::Running { effect: Effect::Looks, .. });
        // What was done in time isn't called late. And what only looked says why it was ended, not how.
        let why = wait.why.take().filter(|_| looked);
        Some(Ready::Step(*id, made.map_err(|refusal| why.unwrap_or(refusal))))
    }
    /// The answer to a call. Only the one who was asked can give it.
    pub fn answered(&self, link: LinkId, call: Count, answer: Final) -> Option<Ready> {
        self.all.iter().find_map(|(id, wait)| match &wait.on {
            Held::Call { call: asked, link: of, read, .. } if *asked == call && *of == link => Some(Ready::Step(*id, read(answer.clone()))),
            _ => None,
        })
    }
    /// It isn't waited for any longer. A job that runs is cancelled, and gets a moment to say how far it was.
    pub fn stop(&mut self, id: u64, why: Refusal, now: Moment, io: &mut dyn Io) -> Option<Ready> {
        let wait = self.all.get_mut(&id)?;
        let why = match wait.on {
            Held::Command => return None,
            Held::Running { slot, .. } if wait.why.is_none() => {
                io.cancel(slot);
                wait.until = Some(now.after(CANCEL_WAIT));
                wait.why = Some(why);
                return None;
            }
            Held::Running { effect: Effect::Writes | Effect::Acts, .. } | Held::Call { effect: Effect::Writes | Effect::Acts, .. } => {
                nobody_knows("It didn't answer in time, and nobody can tell whether it was done.")
            }
            Held::Running { .. } | Held::Call { .. } | Held::Word => wait.why.take().unwrap_or(why),
            Held::Queued { .. } => return Some(self.never(id, why)),
        };
        Some(Ready::Step(id, Err(why)))
    }
    /// It wasn't started, and won't be.
    pub fn never(&mut self, id: u64, why: Refusal) -> Ready {
        self.workers.values_mut().for_each(|workers| workers.queue.retain(|(other, _)| *other != id));
        Ready::Step(id, Err(why))
    }
    /// The request's sender doesn't want it any more.
    pub fn cancel(&mut self, id: u64) {
        if let Some(asked) = self.all.get_mut(&id).and_then(|wait| wait.asked.as_mut()) {
            asked.cancelled = true;
        }
    }
    /// What a client's requests wait for from somebody else: an answer to a call, or a word. No job, begun or queued.
    pub fn only_waited_for_by(&self, client: u64) -> impl Iterator<Item = u64> {
        self.all.iter().filter(move |(_, wait)| matches!(wait.on, Held::Call { .. } | Held::Word) && wait.asked.as_ref().is_some_and(|asked| asked.id.client == client)).map(|(id, _)| *id)
    }
    pub fn on_link(&self, link: LinkId) -> Vec<u64> {
        self.all.iter().filter(|(_, wait)| matches!(wait.on, Held::Call { link: of, .. } if of == link)).map(|(id, _)| *id).collect()
    }
    pub fn late(&self, now: Moment) -> Vec<u64> {
        self.all.iter().filter(|(_, wait)| wait.until.is_some_and(|until| until <= now)).map(|(id, _)| *id).collect()
    }
    pub fn next(&self) -> Option<Moment> {
        self.all.values().filter_map(|wait| wait.until).min()
    }

    /// For the test of `check`.
    #[cfg(test)]
    pub fn lose(&mut self, which: impl Fn(&Asked) -> bool) {
        self.all.retain(|_, wait| !wait.asked.as_ref().is_some_and(&which));
    }
    pub fn check(&self) {
        for (id, wait) in &self.all {
            let fits = match wait.on {
                Held::Queued { pool, .. } => wait.until.is_some() && self.workers[&pool].queue.iter().any(|(other, _)| other == id),
                Held::Running { slot, .. } => wait.until.is_some() && self.workers[&slot.pool].places[slot.at] == Some(slot.generation),
                Held::Call { .. } | Held::Word => wait.until.is_some(),
                // (its part has the same id, or is about to begin)
                Held::Command => wait.asked.is_some(),
            };
            assert!(fits, "{id} waits for something that never ends: {wait:?}");
        }
        for (pool, workers) in &self.workers {
            let (places, queue) = crate::limits::workers(*pool);
            assert!(workers.places.len() <= places && workers.queue.len() <= queue + places, "more jobs than there is room for");
            assert!(workers.queue.iter().all(|(id, _)| self.all.contains_key(id)), "a job that nobody waits for");
            assert!(workers.queue.is_empty() || workers.places.iter().all(Option::is_some), "a job waits beside a free place");
        }
    }
}

/// What leaves once a wait is registered.
pub(super) enum Leaves {
    Call { link: LinkId, call: Count, what: CallWhat },
    Job(Pool),
    Command(Command),
    Nothing,
}
