//! Which request is answered when, and which call runs. It has no threads, links or clock: it is told what [`Came`], and says
//! what is to be done about it ([`Do`]). `mod` does that.
//!
//! What it holds to, in whatever order things come:
//!
//! 1. **Each request has one answer.** One that was cancelled has none, unless that was under way by then.
//! 2. **A call is begun once,** in the order in which they came. Whatever becomes of it, nothing begins it again.
//! 3. **Only the call that was cancelled is stopped.** Or all of them, once nobody asks any more.
//! 4. No more run, wait or lie here than [`Limits`] says. A call has its place until its answer is taken, so what nobody reads
//!    keeps the next one from beginning.
//! 5. The list, and what a harness is told at the start, wait until it is known what this agent has, or that it can't be known.
//!    What was known stays, as long as nobody says otherwise.
//! 6. Whoever does a call hears whether its answer was taken, all of it.

use std::{
    collections::{BTreeMap, VecDeque},
    mem,
};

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
    pub wait: usize,
    /// Of the lines of all calls that run or wait.
    pub bytes: usize,
    /// Of answers that nobody takes, but for those of calls. Each counts for [`LINE_MIN`] at least.
    pub untaken: usize,
}
/// So there are never so many that looking through them takes long.
const LINE_MIN: usize = 1 << 10;
pub const LIMITS: Limits = Limits { run: 8, wait: 64, bytes: 32 << 20, untaken: 4 << 20 };

/// A call's, never used twice.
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
    /// What somebody was told who asked the core which tools there are.
    Looked(Looked),
    /// It was asked for long enough.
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
    Begin(Number, Tool, Typed),
    Stop(Number),
    /// Whether the answer of this call was taken. It comes once for each that began.
    Taken(Number, bool),
    /// Ask the core again which tools there are.
    Look,
}

#[derive(Debug, Clone)]
pub struct Server {
    profile: Profile,
    limits: Limits,
    known: Known,
    /// The tools that the harness has been told of, as JSON. Empty: that nobody knows them. `None`: it hasn't asked yet, or knows
    /// that it has to ask again.
    told: Option<String>,
    /// These wait until it is known.
    owes: Vec<(Id, Asks)>,
    calls: BTreeMap<Number, One>,
    last: Number,
    out: VecDeque<Out>,
    /// Whose line is under way.
    writes: Option<Of>,
    is_over: bool,
    is_deaf: bool,
}
#[derive(Debug, Clone)]
enum Known {
    /// And why, if somebody has tried.
    NotYet(Option<String>),
    Never(String),
    Are(Offers),
}
#[derive(Debug, Clone)]
struct One {
    id: Id,
    bytes: usize,
    is: Is,
}
#[derive(Debug, Clone, PartialEq)]
enum Is {
    Waiting(Tool, Typed),
    Running,
    /// It runs still, and nobody wants its answer.
    Unwanted,
    /// Its answer waits to be taken.
    Answered,
    /// Only whoever did it still has something to do.
    Over,
}
#[derive(Debug, Clone)]
struct Out {
    line: String,
    of: Of,
}
/// What a line answers.
#[derive(Debug, Clone, PartialEq)]
enum Of {
    /// It is news, or about something that had no id.
    Nothing,
    Request(Id),
    Call(Number),
}

impl Server {
    pub fn new(profile: Profile, limits: Limits) -> Self {
        let (calls, out) = (BTreeMap::new(), VecDeque::new());
        Self { profile, limits, known: Known::NotYet(None), told: None, owes: vec![], calls, last: 0, out, writes: None, is_over: false, is_deaf: false }
    }
    /// Whether somebody waits for [`Came::Late`].
    pub fn is_unsure(&self) -> bool {
        matches!(self.known, Known::NotYet(_))
    }
    /// Nobody asks any more, and nothing is left to do.
    pub fn is_done(&self) -> bool {
        self.is_over && self.calls.is_empty() && self.out.is_empty() && self.writes.is_none()
    }
    pub fn is_deaf(&self) -> bool {
        self.is_deaf
    }

    pub fn takes(&mut self, came: Came) -> Vec<Do> {
        let mut does = vec![];
        match came {
            Came::Line(_) | Came::TooLong if self.is_over => {}
            Came::Line(line) => self.reads(&line, &mut does),
            Came::TooLong => self.says(rpc::too_long(), Of::Nothing),
            Came::End => self.ends(&mut does),
            Came::Deaf => self.is_deaf = true,
            Came::Looked(looked) => self.looked(looked),
            Came::Late => {
                if let Known::NotYet(why) = &mut self.known {
                    let why = why.take().unwrap_or_else(|| "Deckhand didn't say in time which tools you have.".into());
                    self.knows(Known::Never(why));
                }
            }
            Came::Did(call, done) => self.did(call, &done, &mut does),
            Came::Gone(call) => {
                let gone = self.calls.remove(&call).expect("it began");
                assert!(matches!(gone.is, Is::Over), "it was told what became of its answer");
            }
            Came::Wrote => {
                let of = self.writes.take().expect("something was to be written");
                if let Of::Call(call) = of {
                    self.is_taken(call, true, &mut does);
                }
            }
        }
        if self.out.iter().filter(|out| !matches!(out.of, Of::Call(_))).map(|out| out.line.len().max(LINE_MIN)).sum::<usize>() > self.limits.untaken {
            self.is_deaf = true;
        }
        if self.is_deaf {
            self.ends(&mut does);
            for out in mem::take(&mut self.out) {
                if let Of::Call(call) = out.of {
                    self.is_taken(call, false, &mut does);
                }
            }
        }
        self.goes_on(&mut does);
        self.check();
        does
    }

    fn reads(&mut self, line: &[u8], does: &mut Vec<Do>) {
        let (id, asks) = match rpc::read(line) {
            Said::Nothing => return,
            Said::Wrong(answer) => return self.says(answer, Of::Nothing),
            Said::Cancels(id) => return self.cancels(&id, does),
            Said::Asks(id, _) if self.waits(&id) => return self.says(rpc::twice(), Of::Nothing),
            Said::Asks(id, asks) => (id, asks),
        };
        match asks {
            Asks::Ping => self.says(rpc::pong(&id), Of::Request(id)),
            Asks::Unsaid(why) => self.refuses(id, &Refusal::new(ErrorCode::BadArguments, why)),
            Asks::Begin(_) | Asks::List => {
                // (what is known can be old)
                if matches!(asks, Asks::List) {
                    does.push(Do::Look);
                }
                self.owes.push((id, asks));
                self.tells();
            }
            Asks::Call(Call { tool, arguments }) => {
                let Some(named) = self.profile.tools().into_iter().find(|one| one.name() == tool) else { return self.says(rpc::no_tool(&id, &tool), Of::Request(id)) };
                let waiting = self.calls.values().filter(|one| matches!(one.is, Is::Waiting(..))).count();
                let bytes = self.calls.values().map(|one| one.bytes).sum::<usize>() + line.len();
                if waiting >= self.limits.wait || bytes > self.limits.bytes {
                    let why = format!("{} of your calls run or wait already. This one wasn't begun.", self.calls.len());
                    return self.refuses(id, &Refusal::new(ErrorCode::QueueFull, why));
                }
                self.last += 1;
                self.calls.insert(self.last, One { id, bytes: line.len(), is: Is::Waiting(named, arguments) });
            }
        }
    }
    /// Whether an answer to this id is still to come.
    fn waits(&self, id: &Id) -> bool {
        let is_said = |of: &Of| matches!(of, Of::Request(of) if of == id);
        self.owes.iter().any(|(of, _)| of == id)
            || self.out.iter().map(|out| &out.of).chain(&self.writes).any(is_said)
            || self.calls.values().any(|one| one.id == *id && !matches!(one.is, Is::Unwanted | Is::Over))
    }
    fn cancels(&mut self, id: &Id, does: &mut Vec<Do>) {
        self.owes.retain(|(of, _)| of != id);
        self.out.retain(|out| !matches!(&out.of, Of::Request(of) if of == id));
        let Some((&call, one)) = self.calls.iter_mut().find(|(_, one)| one.id == *id && !matches!(one.is, Is::Unwanted | Is::Over)) else { return };
        match one.is {
            Is::Waiting(..) => drop(self.calls.remove(&call)),
            Is::Running => {
                one.is = Is::Unwanted;
                does.push(Do::Stop(call));
            }
            Is::Answered => {
                if let Some(at) = self.out.iter().position(|out| out.of == Of::Call(call)) {
                    self.out.remove(at);
                    self.is_taken(call, false, does);
                }
            }
            Is::Unwanted | Is::Over => unreachable!("it isn't one of these"),
        }
    }
    fn did(&mut self, call: Number, done: &Done, does: &mut Vec<Do>) {
        let one = self.calls.get_mut(&call).expect("it began");
        if one.is == Is::Unwanted {
            return self.is_taken(call, false, does);
        }
        assert_eq!(mem::replace(&mut one.is, Is::Answered), Is::Running, "it is done once");
        let line = rpc::did(&one.id, done);
        self.says(line, Of::Call(call));
    }
    fn is_taken(&mut self, call: Number, is_taken: bool, does: &mut Vec<Do>) {
        self.calls.get_mut(&call).expect("it began").is = Is::Over;
        does.push(Do::Taken(call, is_taken));
    }
    fn ends(&mut self, does: &mut Vec<Do>) {
        self.is_over = true;
        self.owes.clear();
        self.calls.retain(|_, one| !matches!(one.is, Is::Waiting(..)));
        for (call, one) in self.calls.iter_mut().filter(|(_, one)| one.is == Is::Running) {
            one.is = Is::Unwanted;
            does.push(Do::Stop(*call));
        }
    }

    // ---- what the agent has

    fn looked(&mut self, looked: Looked) {
        match (looked, &mut self.known) {
            (Ok(offers), _) => self.knows(Known::Are(offers)),
            (Err(Unknown { why, is_final: true }), _) => self.knows(Known::Never(why)),
            // (a core that is started anew is back in a moment)
            (Err(Unknown { why, .. }), Known::NotYet(said)) => *said = Some(why),
            (Err(Unknown { why, .. }), Known::Never(said)) => *said = why,
            (Err(_), Known::Are(_)) => {}
        }
    }
    fn knows(&mut self, known: Known) {
        self.known = known;
        if self.is_over {
            return;
        }
        if self.told.as_ref().is_some_and(|told| *told != self.tools()) {
            self.told = None;
            self.says(rpc::list_changed(), Of::Nothing);
        }
        self.tells();
    }
    fn tools(&self) -> String {
        if let Known::Are(offers) = &self.known { rpc::tools(&offers.server(self.profile).tools) } else { String::new() }
    }
    /// Answers those that wait for it, if it is known.
    fn tells(&mut self) {
        if self.is_unsure() {
            return;
        }
        for (id, asks) in mem::take(&mut self.owes) {
            let line = match (&asks, &self.known) {
                (Asks::Begin(version), Known::Are(offers)) => rpc::begins(&id, version, &offers.server(self.profile).instructions),
                (Asks::Begin(version), Known::Never(why)) => rpc::begins(&id, version, why),
                (_, Known::Never(why)) => rpc::no_list(&id, why),
                (_, _) => rpc::lists(&id, &self.tools()),
            };
            if matches!(asks, Asks::List) {
                self.told = Some(self.tools());
            }
            self.says(line, Of::Request(id));
        }
    }
    fn refuses(&mut self, id: Id, why: &Refusal) {
        let nothing = Offers::default();
        let offers = if let Known::Are(offers) = &self.known { offers } else { &nothing };
        let line = rpc::did(&id, &tool::refused(why, offers, self.profile));
        self.says(line, Of::Request(id));
    }

    // ---- the way out

    fn says(&mut self, line: String, of: Of) {
        self.out.push_back(Out { line, of });
    }
    fn goes_on(&mut self, does: &mut Vec<Do>) {
        if self.writes.is_none()
            && let Some(Out { line, of }) = self.out.pop_front()
        {
            self.writes = Some(of);
            does.push(Do::Write(line));
        }
        let mut free = self.limits.run - self.running();
        for (call, one) in &mut self.calls {
            if free > 0 && matches!(one.is, Is::Waiting(..)) {
                let Is::Waiting(tool, arguments) = mem::replace(&mut one.is, Is::Running) else { unreachable!("just seen") };
                does.push(Do::Begin(*call, tool, arguments));
                free -= 1;
            }
        }
    }
    fn running(&self) -> usize {
        self.calls.values().filter(|one| !matches!(one.is, Is::Waiting(..))).count()
    }
    fn check(&self) {
        let waiting = self.calls.len() - self.running();
        assert!(self.running() <= self.limits.run && waiting <= self.limits.wait, "too many calls");
        assert!(waiting == 0 || self.running() == self.limits.run, "a call waits only if there is no place");
        assert!(self.out.is_empty() || self.writes.is_some(), "an answer waits only for the one before it");
        assert!(self.owes.is_empty() || self.is_unsure() && !self.is_over, "nobody waits for what is known");
        let answers = self.out.iter().map(|out| &out.of).chain(&self.writes).filter(|of| matches!(of, Of::Call(_))).count();
        assert_eq!(answers, self.calls.values().filter(|one| one.is == Is::Answered).count(), "each answer of a call is there once");
    }
}
