//! Which request is answered when, and which call runs. It has no threads, links or clock: it is told what [`Came`], and says
//! what is to be done about it ([`Do`]). `mod` does that.
//!
//! **Each line that has an answer has one record,** from the moment it was read until its answer was taken or nobody wants it any
//! more, with what it is at ([`At`]). There is no second list of anything. What it holds to, in whatever order things come:
//!
//! 1. **Each request has one answer.** One that was cancelled has none, unless that was under way by then. Two that wait never
//!    have the same id, also if one of them is wrong.
//! 2. **A call is begun once,** in the order in which they came. Whatever becomes of it, nothing begins it again.
//! 3. **Only the call that was cancelled is stopped.** Or all of them, once nobody asks any more or nobody reads.
//! 4. No more run, wait or lie here than [`Limits`] says. A call has its place until its answer is taken, so what nobody reads
//!    keeps the next one from beginning.
//! 5. **What an agent has is told by a look that began after it was asked for,** or, if the core can't be asked in time, as it was
//!    known last. A word of an older look never takes the place of a newer one's. If a harness was told something else than what
//!    is known now, it hears that there is something new.
//! 6. Whoever does a call hears whether its answer was taken, all of it.

use std::{collections::BTreeMap, mem};

use deckhand_protocol::{
    catalogue::tools::{Profile, Tool},
    error::{ErrorCode, Refusal},
    json::Typed,
};

use super::{
    offers::{Looked, Offers, Unknown},
    rpc::{self, Asks, Call, Done, Id, Said},
    tool,
};

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    /// Calls at a time, each with a link of its own.
    pub run: usize,
    /// Requests that wait for their place, or for what the core says.
    pub wait: usize,
    /// Of the lines of all requests that are here.
    pub bytes: usize,
    /// Of answers that lie behind the one that is being written, but for those of calls: these have their places. Each counts for
    /// [`LINE_MIN`] at least.
    pub untaken: usize,
}
/// So there are never so many that looking through them takes long: each line that comes does. Nor so few that a harness that reads
/// is taken for one that doesn't, because it asks faster than its answers go out.
pub const LINE_MIN: usize = 1 << 10;
pub const LIMITS: Limits = Limits { run: 8, wait: 64, bytes: 32 << 20, untaken: 4 << 20 };

/// Of a line, a look at what this agent has, or an answer's turn. They are counted together, so what has the higher one is later.
pub type Number = u64;

#[derive(Debug, Clone)]
pub enum Came {
    /// Without its end.
    Line(Vec<u8>),
    /// One of more than [`rpc::LINE_MAX`].
    TooLong,
    /// Nobody asks any more.
    End,
    /// Nobody takes answers any more.
    Deaf,
    /// It is time for another look.
    Again,
    /// What the core said to a look, or to a call when it began.
    Looked(Number, Looked),
    /// Somebody has waited long enough for a look ([`Server::waits_for_a_look`]).
    Late,
    Did(Number, Done),
    /// Nothing of this call goes on any more. Its `Did` came before.
    Gone(Number),
    /// The line that was to be written is.
    Wrote,
}
#[derive(Debug, Clone, PartialEq)]
pub enum Do {
    /// The next one only after `Wrote`.
    Write(String),
    /// `look`: what the core says to its link is that look's word.
    Begin {
        call: Number,
        look: Number,
        tool: Tool,
        arguments: Typed,
    },
    Stop(Number),
    /// Whether the answer of this call was taken. It comes once for each that began.
    Taken(Number, bool),
    /// Ask the core which tools there are. The next one only after this one's `Looked`.
    Look(Number),
}

#[derive(Debug, Clone)]
pub struct Server {
    profile: Profile,
    limits: Limits,
    here: BTreeMap<Number, One>,
    last: Number,
    /// What this agent has, by the last look that found it out, and that one's number. Or why nobody could, if none has yet.
    known: (Looked, Number),
    /// The core couldn't be asked for so long that nobody waits for it any more.
    is_late: bool,
    /// The look that is out, and whether another one is needed after it.
    look: Option<(Number, bool)>,
    /// The tools that the harness has been told of, as JSON. Empty: that nobody knows them. `None`: it hasn't asked yet, or knows
    /// that it has to ask again.
    told: Option<String>,
    is_over: bool,
    is_deaf: bool,
}
/// A line that has an answer, or is one that nobody asked for.
#[derive(Debug, Clone)]
struct One {
    id: Id,
    bytes: usize,
    at: At,
    /// It is a call that has begun, so it has a place, and somebody has to hear what became of its answer.
    has_begun: bool,
}
#[derive(Debug, Clone, PartialEq)]
enum At {
    /// For a look that began later.
    Look(Asks),
    /// For its place.
    Place(Tool, Typed),
    Runs,
    /// It runs still, and nobody wants its answer.
    Unwanted,
    /// Its answer waits for its turn.
    Answered(Number, String),
    Written,
    /// Only whoever did it still has something to do.
    Over,
}

impl Server {
    pub fn new(profile: Profile, limits: Limits) -> Self {
        let nobody = Unknown { why: "Deckhand didn't say in time which tools you have.".into(), is_final: false };
        Self { profile, limits, here: BTreeMap::new(), last: 0, known: (Err(nobody), 0), is_late: false, look: None, told: None, is_over: false, is_deaf: false }
    }
    /// Who has waited longest for a look.
    pub fn waits_for_a_look(&self) -> Option<Number> {
        self.here.iter().find(|(_, one)| matches!(one.at, At::Look(_))).map(|(number, _)| *number)
    }
    /// Nothing more is taken in, and what still runs is about to end.
    pub fn is_over(&self) -> bool {
        self.is_over
    }
    pub fn is_deaf(&self) -> bool {
        self.is_deaf
    }
    /// Nobody asks any more, and nothing is left to do.
    pub fn is_done(&self) -> bool {
        self.is_over && self.here.is_empty()
    }

    pub fn takes(&mut self, came: Came) -> Vec<Do> {
        let mut does = vec![];
        match came {
            Came::Line(_) | Came::TooLong if self.is_over => {}
            Came::Line(line) => self.reads(&line, &mut does),
            Came::TooLong => self.says(rpc::too_long()),
            Came::End => self.ends(&mut does),
            Came::Deaf => self.breaks(&mut does),
            Came::Again => self.looks(false, &mut does),
            Came::Looked(look, looked) => self.looked(look, looked, &mut does),
            Came::Late => {
                self.is_late = true;
                self.tells(Number::MAX);
            }
            Came::Did(call, _) if self.here[&call].at == At::Unwanted => self.is_taken(call, false, &mut does),
            Came::Did(call, done) => {
                let answer = At::Answered(self.next(), rpc::did(&self.here[&call].id, &done));
                assert_eq!(self.at(call, answer), At::Runs, "it is done once");
            }
            Came::Gone(call) => assert_eq!(self.here.remove(&call).map(|one| one.at), Some(At::Over), "it was told what became of its answer"),
            // (what broke has no line under way any more, whatever still comes of it)
            Came::Wrote if self.is_deaf => {}
            Came::Wrote => {
                let written = self.here.iter().find(|(_, one)| one.at == At::Written).map(|(number, _)| *number);
                self.is_taken(written.expect("something was to be written"), true, &mut does);
            }
        }
        self.goes_on(&mut does);
        let untaken = self.here.values().filter(|one| !one.has_begun).map(|one| if let At::Answered(_, line) = &one.at { line.len().max(LINE_MIN) } else { 0 });
        if untaken.sum::<usize>() > self.limits.untaken {
            self.breaks(&mut does);
        }
        if cfg!(debug_assertions) {
            self.check();
        }
        does
    }

    fn next(&mut self) -> Number {
        self.last += 1;
        self.last
    }
    fn reads(&mut self, line: &[u8], does: &mut Vec<Do>) {
        let (id, asks) = match rpc::read(line) {
            Said::Nothing => return,
            Said::Cancels(id) => return self.cancels(&id, does),
            Said::Asks(id, _) if self.who(&id).is_some() => (Id::none(), Asks::Wrong(rpc::twice())),
            Said::Asks(id, asks) => (id, asks),
        };
        let number = self.next();
        let waiting = self.here.values().filter(|one| matches!(one.at, At::Look(_) | At::Place(..))).count();
        let is_full = waiting >= self.limits.wait || self.here.values().map(|one| one.bytes).sum::<usize>() + line.len() > self.limits.bytes;
        let full = || format!("{waiting} of your requests wait already, or they are too long together. This one wasn't begun.");
        // (what is answered at once waits for nothing, and has its bound where answers lie)
        let answered = |line| At::Answered(number, line);
        let at = match asks {
            Asks::Begin(_) | Asks::List if is_full => answered(rpc::error(&id, &rpc::no_answer(&full()))),
            Asks::Begin(_) | Asks::List => At::Look(asks),
            Asks::Call(Call { tool, arguments }) => match self.profile.tools().into_iter().find(|one| one.name() == tool) {
                None => answered(rpc::error(&id, &rpc::no_tool(&tool))),
                Some(_) if is_full => answered(self.refuses(&id, ErrorCode::QueueFull, full())),
                Some(tool) => At::Place(tool, arguments),
            },
            Asks::Ping => answered(rpc::pong(&id)),
            Asks::Unsaid(why) => answered(self.refuses(&id, ErrorCode::BadArguments, why)),
            Asks::Wrong(mistake) => answered(rpc::error(&id, &mistake)),
        };
        if matches!(at, At::Look(_)) {
            self.looks(true, does);
        }
        self.here.insert(number, One { id, bytes: line.len(), at, has_begun: false });
    }
    /// Whose answer with this id is still to come. (Lines without one have nothing in common.)
    fn who(&self, id: &Id) -> Option<Number> {
        self.here.iter().find(|(_, one)| one.id == *id && *id != Id::none() && !matches!(one.at, At::Unwanted | At::Over)).map(|(number, _)| *number)
    }
    fn cancels(&mut self, id: &Id, does: &mut Vec<Do>) {
        let Some(number) = self.who(id) else { return };
        match self.here[&number].at {
            At::Runs => self.stops(number, does),
            // (it is on its way)
            At::Written => {}
            _ => self.is_taken(number, false, does),
        }
    }
    fn stops(&mut self, call: Number, does: &mut Vec<Do>) {
        self.at(call, At::Unwanted);
        does.push(Do::Stop(call));
    }
    fn at(&mut self, number: Number, at: At) -> At {
        mem::replace(&mut self.here.get_mut(&number).expect("it is here").at, at)
    }
    /// Nothing more comes of it but, if it is a call that began, what whoever did it still has to do.
    fn is_taken(&mut self, number: Number, is_taken: bool, does: &mut Vec<Do>) {
        if self.here[&number].has_begun {
            self.at(number, At::Over);
            does.push(Do::Taken(number, is_taken));
        } else {
            self.here.remove(&number);
        }
    }
    fn ends(&mut self, does: &mut Vec<Do>) {
        self.is_over = true;
        self.here.retain(|_, one| !matches!(one.at, At::Look(_) | At::Place(..)));
        let runs: Vec<_> = self.here.iter().filter(|(_, one)| one.at == At::Runs).map(|(call, _)| *call).collect();
        runs.into_iter().for_each(|call| self.stops(call, does));
    }
    /// Nobody reads, so it ends, and no answer is taken any more.
    fn breaks(&mut self, does: &mut Vec<Do>) {
        self.is_deaf = true;
        self.ends(does);
        let answers: Vec<_> = self.here.iter().filter(|(_, one)| matches!(one.at, At::Answered(..) | At::Written)).map(|(number, _)| *number).collect();
        answers.into_iter().for_each(|number| self.is_taken(number, false, does));
    }

    // ---- what the agent has

    /// `is_asked_for`: for a request that has just come. So a look that is out already is too old for it.
    fn looks(&mut self, is_asked_for: bool, does: &mut Vec<Do>) {
        if let Some((_, needs_another)) = &mut self.look {
            *needs_another |= is_asked_for;
        } else if !self.is_over {
            let look = self.next();
            self.look = Some((look, false));
            does.push(Do::Look(look));
        }
    }
    fn looked(&mut self, look: Number, looked: Looked, does: &mut Vec<Do>) {
        if let Some((_, needs_another)) = self.look.take_if(|(out, _)| *out == look)
            && needs_another
        {
            self.looks(true, does);
        }
        // (one that couldn't ask knows nothing: a core that is started anew is back in a moment)
        let has_asked = looked.as_ref().map_or_else(|why| why.is_final, |_| true);
        if look > self.known.1 && has_asked {
            (self.known, self.is_late) = ((looked, look), false);
        } else if look > self.known.1 && self.known.0.is_err() {
            self.known.0 = looked;
        }
        if self.told.as_ref().is_some_and(|told| *told != self.tools()) && !self.is_over {
            self.told = None;
            self.says(rpc::list_changed());
        }
        if has_asked || self.is_late {
            self.tells(look);
        }
    }
    fn tools(&self) -> String {
        self.known.0.as_ref().map_or(String::new(), |offers| rpc::tools(&offers.server(self.profile).tools))
    }
    /// Answers those that this look began after.
    fn tells(&mut self, look: Number) {
        let asked: Vec<_> = self.here.range(..look).filter(|(_, one)| matches!(one.at, At::Look(_))).map(|(number, _)| *number).collect();
        for number in asked {
            let One { id, at: At::Look(asks), .. } = &self.here[&number] else { unreachable!("just seen") };
            let line = match (asks, &self.known.0) {
                (Asks::Begin(version), Ok(offers)) => rpc::begins(id, version, &offers.server(self.profile).instructions),
                (Asks::Begin(version), Err(Unknown { why, .. })) => rpc::begins(id, version, why),
                (_, Ok(_)) => rpc::lists(id, &self.tools()),
                (_, Err(Unknown { why, .. })) => rpc::error(id, &rpc::no_answer(why)),
            };
            if *asks == Asks::List {
                self.told = Some(self.tools());
            }
            let turn = self.next();
            self.at(number, At::Answered(turn, line));
        }
    }
    fn refuses(&self, id: &Id, code: ErrorCode, why: String) -> String {
        let nothing = Offers::default();
        rpc::did(id, &tool::refused(&Refusal::new(code, why), self.known.0.as_ref().unwrap_or(&nothing), self.profile))
    }

    // ---- the way out

    /// Something that is no answer to a request.
    fn says(&mut self, line: String) {
        let number = self.next();
        self.here.insert(number, One { id: Id::none(), bytes: 0, at: At::Answered(number, line), has_begun: false });
    }
    fn goes_on(&mut self, does: &mut Vec<Do>) {
        let next = self.here.iter().filter_map(|(number, one)| if let At::Answered(turn, _) = one.at { Some((turn, *number)) } else { None }).min();
        if let Some((_, number)) = next.filter(|_| self.here.values().all(|one| one.at != At::Written))
            && let At::Answered(_, line) = self.at(number, At::Written)
        {
            does.push(Do::Write(line));
        }
        while self.here.values().filter(|one| one.has_begun).count() < self.limits.run
            && let Some(call) = self.here.iter().find(|(_, one)| matches!(one.at, At::Place(..))).map(|(call, _)| *call)
        {
            let look = self.next();
            let At::Place(tool, arguments) = self.at(call, At::Runs) else { unreachable!("just seen") };
            self.here.get_mut(&call).expect("it is here").has_begun = true;
            does.push(Do::Begin { call, look, tool, arguments });
        }
    }
    fn check(&self) {
        let count = |is: fn(&One) -> bool| self.here.values().filter(|one| is(one)).count();
        let (begun, places, looks) = (count(|one| one.has_begun), count(|one| matches!(one.at, At::Place(..))), count(|one| matches!(one.at, At::Look(_))));
        assert!(begun <= self.limits.run && places + looks <= self.limits.wait, "too many");
        assert!(places == 0 || begun == self.limits.run, "a call waits only if there is no place");
        assert!(!self.is_over || places + looks == 0, "whoever has gone waits for nothing");
        let (written, answered) = (count(|one| one.at == At::Written), count(|one| matches!(one.at, At::Answered(..))));
        assert!(written == 1 || written == 0 && answered == 0, "one is written, and an answer waits only for the one before it");
        assert!(count(|one| !one.has_begun && matches!(one.at, At::Runs | At::Unwanted | At::Over)) == 0, "only what began runs or is over");
    }
}
