//! The loop that the core lives in, and one life of a core around it: from its lock to the last thing that it takes away.

use std::{
    fs::File,
    ops::ControlFlow,
    path::Path,
    time::{Duration, Instant},
};

use deckhand_core::engine::{Broken, Core, Event, Io, Setup, ends::Ending, tokens};
use deckhand_holder_wire::Moment;
use deckhand_os::{
    lock,
    places::{self, Cores},
};
use deckhand_protocol::text::{Secret, Sha256};

use super::{Links, token::Ours};
use crate::{handover::GivesWay, holder, io::logs, launch::system::WAITS};

/// So many ends of jobs are told in one round.
const JOBS_A_ROUND: usize = 32;
/// So long what the session holder said is carried out in one round. What is left then is the first of the next.
const HOLDER_A_ROUND: Duration = Duration::from_millis(4);

/// What the loop looks at besides the links.
pub struct Around {
    /// The clock that the core has, too.
    pub now: fn() -> Moment,
    /// The next end of a job, or what the watch saw. Whoever has one wakes the loop ([`Links::waker`]).
    pub ended: Box<dyn FnMut() -> Option<Event>>,
    /// Whether this core was told to end from outside. Whoever does that wakes the loop, too.
    pub is_told_to_end: Box<dyn Fn() -> bool>,
    /// Asked in each round whether this core gives its place to another version now. `None`: it never does.
    pub gives_way: Option<GivesWay>,
    /// `None`: this core never has a session holder, and can start nothing.
    pub holder: Option<holder::Link>,
    pub machines: Option<crate::machines::Service>,
    pub edge: Option<crate::edge::machine::Runner>,
}

/// Sends what waits, sleeps until something happens, and takes it in.
fn wait(links: &Links, holder: Option<&holder::Link>, most: Option<Duration>) -> Result<(), String> {
    match holder {
        Some(holder) => holder.wait(most, |most, want| links.wait(most, want)),
        None => links.wait(most, None).map(drop),
    }
    .map_err(|e| format!("nothing can be waited for: {e}"))
}

/// One round after the other, until something ends it: what that is. An error: this core can't go on, and the next one goes on
/// from its last commit.
///
/// In each round everybody has a share: each client a message, the workers' jobs their ends, the session holder its time.
pub fn live(core: &mut Core, links: &Links, around: &mut Around) -> Result<Ending, String> {
    let broken = |Broken| "a part of Deckhand broke off, and the next core goes on from what is stored".to_string();
    let turn = |core: &mut Core, event| core.turn(event).map_err(broken);
    let mut web = crate::edge::web::Runner::default();
    let holder = around.holder.as_ref();
    let mut has_more = false;
    loop {
        if holder.is_some_and(holder::Link::is_reserved) {
            return Ok(Ending::Successor);
        }
        // (whatever the user wanted counts more than what the system wants)
        if let Some(how) = core.ending().or((around.is_told_to_end)().then_some(Ending::Signal)) {
            return Ok(how);
        }
        has_more |= web.poll(core, links).map_err(broken)?;
        if let Some(machines) = &mut around.machines {
            machines.poll(core).map_err(|Broken| "The machine pairing writer stopped.".to_string())?;
        }
        if let Some(edge) = &mut around.edge {
            edge.sync(core.model());
            links.fence_machines(core, edge).map_err(broken)?;
            has_more |= edge.outbound(core).map_err(broken)?;
        }
        let ControlFlow::Continue(next) = around.gives_way.as_mut().map_or(ControlFlow::Continue(None), |way| way.looks(core)) else { return Ok(Ending::Successor) };
        let edge_due = around.edge.as_ref().and_then(crate::edge::machine::Runner::retry_after);
        let due = core.next_deadline().into_iter().chain(next).map(|at| at.since((around.now)())).chain(edge_due).min();
        wait(links, holder, if has_more { Some(Duration::ZERO) } else { due })?;
        // (what is there now came before it, so it is heard before it)
        let is_due = |core: &Core| core.next_deadline().is_some_and(|at| at <= (around.now)());
        let was_due = is_due(core);
        if let Some(edge) = &around.edge {
            links.incoming(core.model(), edge.incoming());
        }
        links.hear(was_due);
        while let Some(event) = links.next() {
            let from_window = matches!(&event, Event::Said { link, .. } if core.model().engine.window() == Some(*link));
            links.dispatch(core, event).map_err(broken)?;
            if from_window {
                // A change of listen address fences even a browser command already in this round.
                web.sync(core, links).map_err(broken)?;
            }
        }
        if let Some(holder) = holder {
            holder.hear(was_due);
            let until = (around.now)().after(HOLDER_A_ROUND);
            while let Some(said) = holder.next() {
                turn(core, Event::Holder(said))?;
                if (around.now)() >= until {
                    break;
                }
            }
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
        links.notes().iter().chain(&holder.map_or(vec![], holder::Link::notes)).for_each(|line| core.note(line));
        if cfg!(debug_assertions) {
            links.check();
            holder.into_iter().for_each(holder::Link::check);
        }
    }
}

/// For a core that hears nobody any more: what was said last goes on its way, until then, or until everybody has it. (No link has
/// more than [`super::LAST_WORDS`] for it.)
pub fn part(links: &Links, holder: Option<&holder::Link>, until: Instant) -> Result<(), String> {
    links.part();
    // (in this order: both are asked each time)
    while !links.have_parted() | !holder.is_none_or(holder::Link::has_left) {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        wait(links, holder, Some(left))?;
        links.hear(false);
        while links.next().is_some() {}
        if let Some(holder) = holder {
            holder.hear(true);
        }
    }
    Ok(())
}

/// What terminals show is kept for the next core, in a time of its own (`limits::SCREENS_WAIT`). Meanwhile everybody reads their last words.
/// Before each thing that is heard the core looks whether that time is over: whatever goes on ending makes it no longer.
fn keeps_screens(core: &mut Core, links: &Links, around: &mut Around) -> Result<(), String> {
    links.part();
    let mut has_more = false;
    while let Some(until) = core.keeps_screens() {
        links.have_parted();
        wait(links, around.holder.as_ref(), Some(if has_more { Duration::ZERO } else { until.since((around.now)()) }))?;
        if (around.now)() >= until {
            break;
        }
        links.hear(false);
        while links.next().is_some() {}
        around.holder.iter().for_each(|holder| holder.hear(true));
        let event = (around.ended)();
        has_more = event.is_some();
        if let Some(event) = event {
            core.turn(event).map_err(|Broken| "a part of Deckhand broke off at its end".to_string())?;
        }
    }
    Ok(())
}

/// The end of every core that ends as it should, also of one that never began. It began then, and once this is over nothing more
/// is said to anybody. Whoever knows of a holder has said how it leaves ([`holder::Link::leave`]).
fn leaves(links: &Links, holder: Option<&holder::Link>, began: Instant) -> Result<End, String> {
    part(links, holder, began + holder.map_or(WAITS.goodbye, holder::Link::goodbye)).map_err(|e| format!("not everybody heard the end: {e}"))?;
    let Some(holder) = holder else { return Ok(End::Over) };
    holder.notes().iter().for_each(|line| logs::say(line));
    if holder.is_reserved() {
        return Ok(End::ThereIsOne);
    }
    if !holder.has_left() {
        logs::say("the session holder didn't answer the goodbye, so it can take this end for a crash, and start a core again");
    }
    Ok(End::Over)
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
    /// There is another one for this data folder, or the session holder waits for one, and this one never did anything. The
    /// program ends with [`lock::THERE_IS_ONE`].
    ThereIsOne,
    /// It was told to, or nobody needed it.
    Over,
}
/// Why no core begins.
pub enum Instead {
    /// It was told to end before that, and has told this link how it leaves; or the holder doesn't want it.
    Leaves(holder::Link),
    Fails(String),
}
impl From<String> for Instead {
    fn from(why: String) -> Self {
        Self::Fails(why)
    }
}

/// The lock that a core has for its whole life. `None`: there is another one, and it didn't end in `other`.
pub fn the_lock(data: &Path, other: Duration) -> Result<Option<File>, String> {
    Cores::of(data).make()?;
    if places::close_to_others(data)? {
        logs::say("others could enter Deckhand's own folder in the data folder. Now they can't any more");
    }
    lock::take(&places::data_v2(data), Instant::now() + other)
}

/// A core's life, with [`the_lock`]. `core.sock` is there only while it answers, and with it the token that lets its window in.
///
/// **How it ends:** nobody comes in any more · its last turn, which stores what is owed ([`Core::end`]) · everybody reads their
/// last words and workers finish what they are in the middle of, both in the same [`LAST_WORDS`](super::LAST_WORDS), and the session holder hears the
/// goodbye, in its own time ([`Waits::goodbye`](crate::launch::system::Waits)) · its lock goes, last of all, or this process becomes another version with it ([`GivesWay::ends`]). **So nothing
/// of a core outlives its lock:** whoever has it knows that nobody else says anything as the core. Whoever goes on an error says no
/// goodbye: that is a crash, and the holder starts the next one.
pub fn serve(run: &Path, lock: File, make: impl FnOnce(&Links) -> Result<Parts, Instead>) -> Result<End, String> {
    let place = places::prepare_run(run)?;
    // Another core can have this runtime folder, too. From here until this one listens nobody else begins in it.
    let Some(starts) = lock::be_the_one(run)? else { return Err(format!("another core has been starting in {} for a while. Try again", run.display())) };
    let ours = Ours::new(&place)?;
    let links = Links::new().map_err(|e| format!("there are no descriptors left: {e}"))?;
    let Parts { mut io, setup, mut around, last } = match make(&links) {
        Ok(parts) => parts,
        Err(Instead::Leaves(holder)) => return leaves(&links, Some(&holder), Instant::now()),
        Err(Instead::Fails(why)) => return Err(why),
    };
    let holder = around.holder.clone();
    // (what is ours goes before the lock does, also if this ends early)
    let lives = |starts, mut ours: Ours| {
        let token = Secret::new(io.random().iter().map(|byte| format!("{byte:02x}")).collect::<String>());
        let mut core = Core::start(io, setup(tokens::hash(&token)), &deckhand_core::ALL)?;
        // An installed helper may connect as soon as launch sees core.sock.
        if let Some(machines) = &mut around.machines {
            machines.prepare(&mut core).map_err(|Broken| "The machine pairing writer stopped.".to_string())?;
        }
        if let Some(edge) = &mut around.edge {
            edge.sync(core.model());
        }
        ours.publish(&token)?;
        links.listen(Some(ours.listen()?));
        drop(starts);
        if let Some(holder) = &around.holder {
            holder.serves();
        }
        let lived = live(&mut core, &links, &mut around);
        links.listen(None);
        // A handover can exec the next version. Stop and reap every pairing child before releasing either lock.
        drop(around.machines.take());
        drop(around.edge.take());
        // (nobody waits for another one that is just starting there)
        match lock::take(run, Instant::now()) {
            Ok(Some(_lock)) => drop(ours),
            _ => ours.leave(),
        }
        if let Ok(how) = lived {
            core.end(how);
            if let Some(holder) = &around.holder {
                holder.leave(how.leave(), Some(how == Ending::Successor || core.keeps_sessions()));
            }
            keeps_screens(&mut core, &links, &mut around)?;
        }
        lived
    };
    let lived = lives(starts, ours);
    // The next core waits for this one: who still reads, and who still writes, have the same time.
    let began = Instant::now();
    last(Duration::ZERO);
    let ended = leaves(&links, holder.as_ref().filter(|_| lived.is_ok()), began);
    let is_through = last(links.last_words().saturating_sub(began.elapsed()));
    let gone = around.gives_way.filter(|_| lived.is_ok()).map_or(Ok(()), |way| way.ends(&lock, is_through));
    if !is_through {
        std::mem::forget(lock); // (somebody still writes, so it goes with this process)
    }
    lived.and(gone).and(ended)
}
