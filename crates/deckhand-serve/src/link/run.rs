//! The loop that the core lives in, and one life of a core around it: from its lock to the last thing that it takes away.

use std::{
    path::Path,
    time::{Duration, Instant},
};

use deckhand_core::engine::{Broken, Core, Event, Io, Setup, tokens};
use deckhand_holder_wire::Moment;
use deckhand_os::{
    lock,
    places::{self, Cores},
    process,
};
use deckhand_protocol::text::{Secret, Sha256};

use super::{LAST_WORDS, Links, token::Ours};

/// So many ends of jobs are told in one round.
const JOBS_A_ROUND: usize = 32;

/// What the loop looks at besides the links.
pub struct Around {
    /// The clock that the core has, too.
    pub now: fn() -> Moment,
    /// The next end of a job. Whoever has one wakes the loop ([`Links::waker`]).
    pub ended: Box<dyn FnMut() -> Option<Event>>,
    /// Whether this core has to end. The same goes for whoever wants that.
    pub is_over: Box<dyn Fn() -> bool>,
}

/// One round after the other, until it is over. An error: this core can't go on, and the next one goes on from its last commit.
pub fn live(core: &mut Core, links: &Links, around: &mut Around) -> Result<(), String> {
    let turn = |core: &mut Core, event| core.turn(event).map_err(|Broken| "a part of Deckhand broke off, and the next core goes on from what is stored".to_string());
    let mut has_more = false;
    while !(around.is_over)() {
        let due = core.next_deadline().map(|at| at.since((around.now)()));
        links.wait(if has_more { Some(Duration::ZERO) } else { due }).map_err(|e| format!("nothing can be waited for: {e}"))?;
        // (what has come by now came before it, so it is heard before it)
        let is_due = |core: &Core| core.next_deadline().is_some_and(|at| at <= (around.now)());
        let was_due = is_due(core);
        if was_due {
            links.hear_all();
        }
        while let Some(event) = links.next() {
            turn(core, event)?;
        }
        let mut jobs = 0;
        while jobs < JOBS_A_ROUND
            && let Some(event) = (around.ended)()
        {
            jobs += 1;
            turn(core, event)?;
        }
        has_more = jobs == JOBS_A_ROUND;
        if was_due && is_due(core) {
            turn(core, Event::Deadline)?;
        }
        links.notes().iter().for_each(|line| core.note(line));
        if cfg!(debug_assertions) {
            links.check();
        }
    }
    Ok(())
}

/// What a core is made of, but for its links.
pub struct Parts {
    /// With [`Links`] for its messages.
    pub io: Box<dyn Io>,
    /// `window`: what the token of its window becomes when it is hashed.
    pub setup: Box<dyn FnOnce(Sha256) -> Setup>,
    pub around: Around,
    /// However this core ended: from here on nothing of it begins anything, and what is in the middle of something has so long.
    /// Whether nothing of it does anything any more: then there can be another one, else only once this process has ended.
    pub last: Box<dyn Fn(Duration) -> bool>,
}

/// How a core ended that did nothing wrong.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    /// There is another one for this data folder, and nothing of it was touched. The program ends with [`lock::THERE_IS_ONE`].
    ThereIsOne,
    /// It was told to.
    Over,
}

/// A core's life. `core.sock` is there only while it answers, and with it the token that lets its window in.
pub fn serve(run: &Path, data: &Path, make: impl FnOnce(&Links) -> Result<Parts, String>) -> Result<End, String> {
    process::ignore_broken_pipes();
    Cores::of(data).make()?;
    let Some(lock) = lock::be_the_one(&places::data_v2(data))? else { return Ok(End::ThereIsOne) };
    let place = places::prepare_run(run)?;
    // Another core can have this runtime folder, too. From here until this one listens nobody else begins in it.
    let Some(starts) = lock::be_the_one(run)? else { return Err(format!("another core has been starting in {} for a while. Try again", run.display())) };
    let ours = Ours::new(&place)?;
    let links = Links::new().map_err(|e| format!("there are no descriptors left: {e}"))?;
    let Parts { mut io, setup, mut around, last } = make(&links)?;
    // (what is ours goes before the lock does, also if this ends early)
    let lives = |starts, mut ours: Ours| {
        let token = Secret::new(io.random().iter().map(|byte| format!("{byte:02x}")).collect::<String>());
        let mut core = Core::start(io, setup(tokens::hash(&token)))?;
        ours.publish(&token)?;
        links.listen(Some(ours.listen()?));
        drop(starts);
        let lived = live(&mut core, &links, &mut around);
        links.listen(None);
        // (nobody waits for another one that is just starting there)
        match lock::take(run, Instant::now()) {
            Ok(Some(_lock)) => drop(ours),
            _ => ours.leave(),
        }
        lived
    };
    let lived = lives(starts, ours);
    // The next core waits for this one: who still reads, and who still writes, have the same time.
    let until = Instant::now() + LAST_WORDS;
    last(Duration::ZERO);
    let parted = links.part().map_err(|e| format!("not everybody heard the end: {e}"));
    if !last(until.saturating_duration_since(Instant::now())) {
        std::mem::forget(lock);
    }
    lived.and(parted).map(|()| End::Over)
}
