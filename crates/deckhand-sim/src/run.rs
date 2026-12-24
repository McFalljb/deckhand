//! One run: a core in the made-up world, the people at its links, and the book of what each asked. What people do and what
//! goes wrong stands in `domains`; here is what it means for everybody, and when the book is looked at.

use std::{collections::BTreeMap, time::Duration};

use deckhand_core::{
    engine::{
        Cx,
        io::{Effect, Pool, ProcessId, Slot},
        testing::{self, Desk, Ends, Left, Someone, for_agent, for_script, holder::Scripted},
        tokens,
    },
    limits::{CALL_WAIT, CLIENT_WAIT, workers},
    probe::a_script,
};
use deckhand_protocol::{
    caller::Caller,
    command::{
        Command,
        desk::{ConfirmAccept, ConfirmCancel, RequestCancel, RequestOutcome},
    },
    error::{ErrorCode, Refusal},
    id::{AgentId, RequestId},
    message::{ClientMessage, CoreMessage, Final, Finally, Finished, ResultMessage, Said},
    number::Count,
    policy::{Level, Reach},
    view::{Asked as Question, ViewName, Views},
};
use serde_json::{Value, json};

use crate::{
    book::Asked,
    lane::{Dice, Did, Does, What, json},
};

/// What a link takes, of views and of all else, before whoever doesn't read it feels that.
const SMALL: (usize, usize) = (1 << 10, 12 << 10);

/// What an agent is told that has too few rights.
const NOT_ALLOWED: &[ErrorCode] = &[ErrorCode::NotPermitted, ErrorCode::OutOfReach, ErrorCode::UserOnly, ErrorCode::Stale];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Window,
    Agent(u64),
    /// Its page is loaded anew each time.
    Browser,
    /// A command line, or whatever else the user runs.
    Script,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Is {
    Here,
    /// Its link is lost, and it can come back.
    Away {
        since: u64,
    },
    /// Whoever comes next is a new run of it.
    Over,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reads {
    All,
    /// One message after each step.
    One,
    Nothing,
}
pub struct Person {
    pub it: Someone,
    kind: Kind,
    pub is: Is,
    pub reads: Reads,
    /// An agent's: what it may do without a question.
    level: Level,
    /// The last of its requests that it has the end of.
    last: u64,
}
/// Somebody was asked to do something, and hasn't answered.
#[derive(Clone)]
pub struct Called {
    pub who: usize,
    pub call: Count,
    pub what: String,
}
struct Dies {
    how: Ends,
    /// What was on its way when it ended still arrives.
    they_hear: bool,
}

pub struct Run {
    pub desk: Desk,
    pub people: Vec<Person>,
    pub book: Vec<Asked>,
    /// What nobody asked for, and a lane says will come.
    expected: Vec<Does>,
    /// Why anybody's request may be refused just now.
    troubles: Vec<ErrorCode>,
    pub calls: Vec<Called>,
    /// Those that were answered, or whose link is gone.
    pub old_calls: Vec<Called>,
    /// What left as a call and has no answer, whether somebody has read it or not: the number of the last such call, and when.
    unanswered: BTreeMap<String, (u64, u64)>,
    /// The answers to what isn't in the book.
    replies: Vec<(RequestId, Final)>,
    dies: Option<Dies>,
    /// How much of what left was looked at, and how much of that before this step.
    looked: usize,
    before: usize,
    windows: u64,
    /// It says all that happens.
    pub is_loud: bool,
    pub reached: BTreeMap<String, u64>,
}

impl Run {
    pub fn new(is_loud: bool) -> Self {
        let mut desk = Desk::new();
        desk.there.0.borrow_mut().small = Some(SMALL);
        let somebody = |it, kind| Person { it, kind, is: Is::Here, reads: Reads::All, level: Level::Free, last: 0 };
        desk.does(|cx| {
            may(cx, 1, Level::Free);
            may(cx, 2, Level::Free);
        });
        let mut people = vec![
            somebody(desk.window(), Kind::Window),
            somebody(desk.program(for_agent(1)), Kind::Agent(1)),
            somebody(desk.program(for_agent(2)), Kind::Agent(2)),
            somebody(desk.browser(), Kind::Browser),
            somebody(desk.program(for_script()), Kind::Script),
        ];
        for who in [1, 3] {
            desk.watch(&mut people[who].it, &[ViewName::Notifications]);
        }
        let looked = desk.there.0.borrow().left.len();
        let (book, expected, troubles, calls, old_calls, unanswered, replies, dies, windows, reached) = Default::default();
        Self { desk, people, book, expected, troubles, calls, old_calls, unanswered, replies, dies, looked, before: looked, windows, is_loud, reached }
    }

    // ---- for a lane
    pub fn reached(&mut self, what: impl Into<String>) {
        *self.reached.entry(what.into()).or_default() += 1;
    }
    /// Somebody who can ask for something now.
    pub fn somebody(&self, dice: &mut Dice) -> Option<usize> {
        dice.one_of((0..self.people.len()).filter(|who| self.is_here(*who)))
    }
    pub fn is_here(&self, who: usize) -> bool {
        self.people[who].is == Is::Here && !self.is_dead()
    }
    pub fn is_an_agent(&self, who: usize) -> bool {
        matches!(self.people[who].kind, Kind::Agent(_))
    }
    /// The number that the next request will have in the book.
    pub fn next_request(&self) -> usize {
        self.book.len()
    }
    /// `does`: everything that the request changes, starts or asks of others, in this order. Whatever acts and isn't here makes
    /// the run fail.
    pub fn asks(&mut self, who: usize, command: impl Into<Command>, does: Vec<Does>) -> &mut Asked {
        assert!(!does.is_empty(), "say what it does, or that it does `Does::nothing`, and why");
        let (command, reasons) = (command.into(), self.reasons_for(who));
        let id = self.desk.asks(&mut self.people[who].it, command.clone());
        if self.is_loud {
            println!("    {who} asks {id}: {}", json(&command));
        }
        self.book.push(Asked::new(id, who, command, does, reasons, self.now()));
        self.book.last_mut().expect("just put there")
    }
    /// Why it may be refused before anything is done, and just now.
    fn reasons_for(&self, who: usize) -> (Vec<ErrorCode>, Vec<ErrorCode>) {
        // (what a level doesn't allow is `decide`'s to say, and proved there)
        let may_all = self.people[who].level == Level::Free && matches!(self.people[who].kind, Kind::Window | Kind::Agent(_));
        (if may_all { vec![] } else { NOT_ALLOWED.to_vec() }, self.troubles.clone())
    }
    /// The same, and it is only on its way: the core hasn't looked at it. (`desk.serves`)
    pub fn puts(&mut self, who: usize, command: impl Into<Command>, does: Vec<Does>) {
        let command = command.into();
        let id = self.desk.puts_request(&mut self.people[who].it, command.clone());
        let reasons = self.reasons_for(who);
        self.book.push(Asked::new(id, who, command, does, reasons, self.now()));
    }
    /// The holder does something, and says so if somebody is linked to it.
    pub fn holder_says(&mut self, does: impl FnOnce(&mut Scripted) -> Vec<u8>) {
        let is_linked = self.desk.there.0.borrow().holder.linked;
        if is_linked {
            self.desk.holder(|holder| vec![does(holder)]);
        } else {
            does(&mut self.desk.there.0.borrow_mut().holder);
        }
    }
    /// Something will leave that nobody asked for: once, if it acts.
    pub fn expects(&mut self, does: Does) {
        self.expected.push(does);
    }
    /// From now on everybody's request can be refused with this, those that aren't over included.
    pub fn trouble(&mut self, code: ErrorCode) {
        if !self.troubles.contains(&code) {
            self.troubles.push(code);
        }
        self.book.iter_mut().filter(|asked| !asked.is_over()).for_each(|asked| asked.may_be(code));
        if code == ErrorCode::DiskFull {
            self.book.iter_mut().for_each(Asked::has_no_room);
        }
    }
    /// It is over: requests that come after this can't, nor those that weren't until now.
    pub fn no_trouble(&mut self, code: ErrorCode) {
        self.troubles.retain(|it| *it != code);
        (0..self.people.len()).for_each(|who| self.hears(who));
        (0..self.people.len()).for_each(|who| self.was_not(who, &[code]));
    }
    fn was_not(&mut self, who: usize, codes: &[ErrorCode]) {
        if self.can_talk(who) {
            // (what was asked over a window before this one is told to nobody)
            let run = self.people[who].it.run;
            let theirs = self.book.iter_mut().filter(|asked| asked.id.client == run);
            theirs.for_each(|asked| codes.iter().for_each(|code| asked.is_not(*code)));
        }
    }
    /// Whoever has this view, and what they see.
    pub fn who_see(&self, view: ViewName) -> Vec<(usize, &Views)> {
        self.people.iter().enumerate().filter(|(who, it)| self.is_here(*who) && it.it.watches.contains(&view)).map(|(who, it)| (who, it.it.views.views())).collect()
    }
    /// What the store has in a table, by its keys.
    pub fn rows(&self, table: &str) -> BTreeMap<String, Value> {
        let world = self.desk.there.0.borrow();
        world.store.iter().filter(|((of, _), _)| of == table).map(|((_, key), row)| (key.clone(), serde_json::from_str(row).expect("a row is JSON"))).collect()
    }
    /// Something that the world does to the model.
    pub fn does(&mut self, what: impl FnOnce(&mut Cx<'_>)) {
        self.desk.does(what);
    }
    /// What left in this step and does more than look.
    pub fn just_left(&self) -> Vec<String> {
        self.desk.there.0.borrow().left[self.before..self.looked].iter().filter(|left| left.effect > Effect::Looks).map(|left| left.what.clone()).collect()
    }
    pub fn now(&self) -> u64 {
        self.desk.there.0.borrow().now
    }
    pub fn is_dead(&self) -> bool {
        self.desk.there.0.borrow().is_dead
    }
    fn left(&self) -> usize {
        self.desk.there.0.borrow().left.len()
    }
    fn open(&self) -> Vec<usize> {
        (0..self.book.len()).filter(|n| !self.book[*n].is_over()).collect()
    }

    // ---- what goes wrong
    /// The core ends once so many more things have left it.
    pub fn dies(&mut self, how: Ends, in_so_many: u64, they_hear: bool) {
        self.dies = Some(Dies { how, they_hear });
        self.desk.there.0.borrow_mut().lives = Some(in_so_many);
    }
    /// The same, just now: between two turns.
    pub fn dies_now(&mut self, how: Ends, they_hear: bool) {
        self.dies(how, 0, they_hear);
        self.desk.there.0.borrow_mut().is_dead = true;
    }
    fn restart(&mut self) {
        let Dies { how, they_hear } = self.dies.take().expect("it was to die");
        self.what_left();
        let may_lack = how != Ends::Killed || self.desk.there.0.borrow().may_lack;
        if they_hear {
            (0..self.people.len()).for_each(|who| self.hears(who));
        }
        let died_at = self.desk.there.0.borrow_mut().died_at.take();
        self.reached(died_at.map_or("killed between two turns".into(), |what| format!("killed at a {what}")));
        // (the next one needs a moment to start)
        self.desk.there.0.borrow_mut().now += 1;
        self.desk.restart(how);
        if self.is_loud {
            println!("    the core ends ({how:?}, {}), and the next one begins", died_at.unwrap_or("between two turns"));
        }
        let now = self.now();
        self.people.iter_mut().filter(|it| it.is != Is::Over).for_each(|it| it.is = Is::Away { since: now });
        self.old_calls.append(&mut self.calls);
        self.unanswered.clear();
        self.replies.clear();
        let there = self.desk.there.clone();
        for asked in &mut self.book {
            asked.outlives_core();
            if may_lack {
                asked.loses(&there.0.borrow());
            }
        }
        self.trouble(ErrorCode::NoWindow);
    }
    /// Time goes on. Whatever waits for something in the world by then, and doesn't get it, can be told that it was too late.
    pub fn later(&mut self, by: Duration) {
        let until = self.now() + by.as_millis() as u64;
        let (jobs, full) = (self.jobs(), self.has_no_worker());
        for n in self.open() {
            let waits = self.book[n].waits(|what| self.unanswered.contains_key(what) || jobs.iter().any(|(_, job)| job == what), full);
            if waits && until - self.book[n].since >= CALL_WAIT.as_millis() as u64 {
                self.book[n].may_be(ErrorCode::Timeout);
            }
        }
        for who in 0..self.people.len() {
            if let Is::Away { since } = self.people[who].is
                && until - since >= CLIENT_WAIT.as_millis() as u64
            {
                self.is_forgotten(who);
                self.reached("somebody was away for too long");
            }
        }
        self.desk.later(by);
    }
    /// Nobody comes for what this one asked.
    fn is_forgotten(&mut self, who: usize) {
        self.people[who].last = 0;
        for asked in self.book.iter_mut().filter(|asked| asked.who == who) {
            asked.forgotten = true;
            asked.may_be(ErrorCode::Cancelled);
        }
    }

    // ---- workers and others who do what the core asks
    pub fn jobs(&self) -> Vec<(Slot, String)> {
        self.desk.there.0.borrow().jobs.iter().map(|(slot, job)| (*slot, format!("{job:?}"))).collect()
    }
    /// Every worker of some kind has a job, so others may wait for one.
    pub fn has_no_worker(&self) -> bool {
        let jobs = self.jobs();
        Pool::ALL.iter().any(|pool| jobs.iter().filter(|(slot, _)| slot.pool == *pool).count() >= workers(*pool).0)
    }
    /// A job comes to its end. `through`: if it was cancelled, it had done all of it before it heard.
    pub fn works(&mut self, slot: Slot, through: bool) {
        let (_, what) = self.jobs().into_iter().find(|(at, _)| *at == slot).expect("it runs");
        let cancelled = self.desk.there.0.borrow().cancelled.contains(&slot);
        let now = self.now();
        let is_done = self.desk.works_in(slot, through);
        self.book.iter_mut().for_each(|asked| asked.ends(&what, is_done, !cancelled, now));
    }
    /// Whoever was called answers. A refusal is in their own words.
    pub fn answers(&mut self, nth: usize, ok: bool) {
        let call = self.calls.remove(nth);
        let Some((_, at)) = self.unanswered.get(&call.what).copied().filter(|(number, _)| *number == call.call.get()) else {
            // (its request was over, and was sent again: nobody waits for this one)
            return self.says_again(&call, call.who, ok);
        };
        self.unanswered.remove(&call.what);
        let now = self.now();
        let in_time = now - at < CALL_WAIT.as_millis() as u64;
        for asked in self.book.iter_mut().filter(|asked| asked.claims(&call.what).is_some()) {
            asked.ends(&call.what, ok, in_time, now);
            if !ok {
                asked.says.push(ErrorCode::NotNow);
            }
        }
        self.says_again(&call, call.who, ok);
        self.old_calls.push(call);
    }
    /// The same answer once more, or from somebody who wasn't asked: nobody waits for it.
    pub fn says_again(&mut self, call: &Called, who: usize, ok: bool) {
        let answer = if ok { deckhand_core::engine::testing::done() } else { Refusal::new(ErrorCode::NotNow, "It can't.").into() };
        self.desk.answers(&self.people[who].it, call.call, answer);
    }

    // ---- people
    /// `by_them`: it hangs up, and has ended.
    pub fn leaves(&mut self, who: usize, by_them: bool) {
        self.loses_link(who);
        if by_them {
            self.is_forgotten(who);
            self.people[who].is = Is::Over;
            self.desk.hangs_up(&self.people[who].it);
        } else {
            self.desk.leaves(&self.people[who].it);
        }
    }
    fn loses_link(&mut self, who: usize) {
        self.people[who].is = Is::Away { since: self.now() };
        let theirs = self.calls.extract_if(.., |call| call.who == who).collect::<Vec<_>>();
        self.old_calls.extend(theirs);
        if self.people[who].kind == Kind::Window {
            self.unanswered.clear();
            self.trouble(ErrorCode::NoWindow);
            self.book.iter_mut().filter(|asked| !asked.is_over()).for_each(|asked| asked.may_be(ErrorCode::Gone));
        }
    }
    /// With the answers that it has, or as a new run. Whatever it doesn't hear the end of then, it asks about.
    pub fn comes_back(&mut self, who: usize) -> Did {
        let was = self.people[who].is;
        if was != Is::Over && self.people[who].kind != Kind::Browser {
            // (its hello says which answers it has, also if the core ends before it says anything to that)
            self.lets_go(who);
        }
        let mut it = self.people[who].it.clone();
        let came = match was {
            Is::Here => return None,
            Is::Away { .. } if self.people[who].kind != Kind::Browser => self.desk.tries_to_come_back(&mut it).map(|()| it),
            Is::Away { .. } | Is::Over => self.comes_anew(who),
        };
        if self.is_dead() {
            return Some(());
        }
        let it = match came {
            Ok(it) => it,
            Err(refusal) => {
                // (its token went with an older store, or can't be stored)
                assert_eq!(refusal.code(), ErrorCode::UnknownToken, "{who} may not come back: {refusal:?}");
                self.is_forgotten(who);
                self.people[who].is = Is::Over;
                return None;
            }
        };
        // (some of its answers can be gone, or all)
        let goes_on = was != Is::Over && it.welcome.again.is_some_and(|again| again.after == self.people[who].it.serial);
        (self.people[who].it, self.people[who].is, self.people[who].reads) = (it, Is::Here, Reads::All);
        if self.people[who].kind == Kind::Window {
            self.no_trouble(ErrorCode::NoWindow);
        }
        self.hears(who);
        if !goes_on {
            self.asks_after(who);
        }
        Some(())
    }
    fn comes_anew(&mut self, who: usize) -> Result<Someone, Refusal> {
        self.is_forgotten(who);
        let mut it = match self.people[who].kind {
            Kind::Window => return self.newer_window(),
            Kind::Agent(n) => self.desk.tries_program(for_agent(n))?,
            Kind::Browser => self.desk.pairs(testing::a_browser())?,
            Kind::Script => self.desk.tries_program(for_script())?,
        };
        let watches = self.people[who].it.watches.clone();
        self.desk.watch(&mut it, &watches);
        Ok(it)
    }
    fn newer_window(&mut self) -> Result<Someone, Refusal> {
        self.windows += 1;
        let program = |started| ProcessId { pid: 100, started };
        {
            let mut world = self.desk.there.0.borrow_mut();
            world.runs.remove(&program(self.windows));
            world.runs.insert(program(1 + self.windows));
        }
        self.desk.window_of(program(1 + self.windows))
    }
    /// The user opens Deckhand a second time. The older window is told to close.
    pub fn second_window(&mut self) -> Did {
        let who = (0..self.people.len()).find(|who| self.people[*who].kind == Kind::Window && self.is_here(*who))?;
        let new = self.newer_window();
        if self.is_dead() {
            return Some(());
        }
        let old = std::mem::replace(&mut self.people[who].it, new.expect("it is the newer one"));
        let said = self.desk.last_words(old.link);
        let is_told = |message: &CoreMessage| matches!(message, CoreMessage::Call(call) if matches!(call.what, deckhand_protocol::message::CallWhat::CloseWindow(_)));
        assert!(said.iter().any(is_told), "the older window isn't told to close: {said:?}");
        self.is_forgotten(who);
        self.desk.leaves(&old);
        self.loses_link(who);
        (self.people[who].is, self.people[who].reads) = (Is::Here, Reads::All);
        self.no_trouble(ErrorCode::NoWindow);
        self.hears(who);
        self.asks_after(who);
        Some(())
    }
    fn agent(&self, who: usize) -> Option<(u64, Caller)> {
        let Kind::Agent(n) = self.people[who].kind else { return None };
        Some((n, Caller::Agent { agent: AgentId::here(n), role: deckhand_protocol::caller::AgentRole::TabAgent }))
    }
    /// An agent gets other rights than it had.
    pub fn may_now(&mut self, who: usize, level: Level) -> Did {
        let (n, _) = self.agent(who).filter(|_| self.people[who].level != level)?;
        self.does(|cx| may(cx, n, level));
        if !self.troubles.contains(&ErrorCode::DiskFull) {
            self.people[who].level = level;
        }
        self.was_not(who, NOT_ALLOWED);
        for asked in self.book.iter_mut().filter(|asked| asked.who == who && !asked.is_over()) {
            NOT_ALLOWED.iter().for_each(|code| asked.may_be(*code));
        }
        Some(())
    }
    /// Its token is taken back, and so are its links.
    pub fn is_revoked(&mut self, who: usize) -> Did {
        let (_, caller) = self.agent(who).filter(|_| self.is_here(who))?;
        for asked in self.book.iter_mut().filter(|asked| asked.who == who && !asked.is_over()) {
            asked.may_be(ErrorCode::UnknownToken);
        }
        self.does(|cx| tokens::revoke(cx, |of| *of == caller));
        // (a full disk keeps it from being done)
        if self.is_dropped(who) {
            if !self.is_dead() {
                // (from now on nothing more of theirs leaves)
                self.what_left();
                let left = self.left();
                self.book.iter_mut().filter(|asked| asked.who == who).for_each(|asked| _ = asked.stopped.get_or_insert(left));
            }
            self.hears(who);
            self.is_forgotten(who);
            self.people[who].is = Is::Over;
        }
        Some(())
    }
    fn is_dropped(&self, who: usize) -> bool {
        self.desk.there.0.borrow().dropped.contains(&self.people[who].it.link)
    }

    // ---- what people say
    /// Sends something that isn't in the book, and what came of it. Nothing: the core was killed first.
    fn command(&mut self, who: usize, command: impl Into<Command>) -> Option<Final> {
        let id = self.desk.asks(&mut self.people[who].it, command);
        self.what_left();
        self.hears(who);
        let at = self.replies.iter().position(|(of, _)| *of == id)?;
        Some(self.replies.swap_remove(at).1)
    }
    fn can_talk(&self, who: usize) -> bool {
        self.is_here(who) && self.people[who].reads == Reads::All
    }
    /// It asks what became of everything that it has no end for.
    fn asks_after(&mut self, who: usize) {
        for n in self.open() {
            if self.book[n].who == who && self.can_talk(who) {
                let word = self.asks_what_became_of(n);
                word.into_iter().for_each(|word| self.reached(word));
            }
        }
    }
    fn asks_what_became_of(&mut self, n: usize) -> Option<&'static str> {
        let left = self.left();
        let answer = self.command(self.book[n].who, RequestOutcome { request: self.book[n].id })?;
        let said = answer.read::<RequestOutcome>().expect("an outcome");
        // (its own end can have come just before)
        let word = self.book[n].is(said, left);
        if self.is_loud {
            println!("    {}: {word}", self.book[n]);
        }
        Some(word)
    }
    pub fn cancels(&mut self, dice: &mut Dice) -> Did {
        let n = dice.one_of(self.open().into_iter().filter(|n| self.can_talk(self.book[*n].who)))?;
        let (before, reasons) = (self.book[n].stopped, self.book[n].reasons.clone());
        self.book[n].stopped = Some(self.left());
        self.book[n].may_be(ErrorCode::Cancelled);
        let answer = self.command(self.book[n].who, RequestCancel { request: self.book[n].id });
        match answer {
            Some(Final::Ok(_)) => self.reached("a request was cancelled"),
            Some(Final::Refused(it)) => {
                assert_eq!(it.refusal.code(), ErrorCode::NotFound, "a cancel");
                if !self.book[n].is_over() {
                    (self.book[n].stopped, self.book[n].reasons) = (before, reasons);
                }
            }
            None => self.book[n].stopped = before,
        }
        Some(())
    }
    /// The user at the window answers one of the questions that they see. It can be an old one.
    pub fn decides(&mut self, dice: &mut Dice, yes: bool) -> Did {
        let who = (0..self.people.len()).find(|who| self.people[*who].kind == Kind::Window && self.can_talk(*who))?;
        let rows = self.people[who].it.views.views().confirmations.as_ref()?.0.clone();
        let (ask, row) = dice.one_of(rows)?;
        let Question::Confirm(asks) = row.asked else { return None };
        let of = self.desk.asked_by(ask)?;
        let n = self.book.iter().position(|asked| asked.id == of).expect("a question is about a request");
        if yes {
            self.book[n].agreed.push(asks.summary.to_string());
            let answer = self.command(who, ConfirmAccept { ask, token: asks.token? });
            if matches!(answer, Some(Final::Refused(_))) {
                self.book[n].agreed.pop();
            } else {
                self.reached("the user said yes");
            }
        } else {
            self.book[n].may_be(ErrorCode::Declined);
            let left = self.left();
            let before = self.book[n].stopped.replace(left);
            match self.command(who, ConfirmCancel { ask }) {
                Some(Final::Ok(_)) => self.reached("the user said no"),
                Some(Final::Refused(_)) => panic!("they see a question, and may not say no to it"),
                None => self.book[n].stopped = before,
            }
        }
        Some(())
    }
    /// The very same request comes a second time.
    pub fn sends_again(&mut self, dice: &mut Dice) -> Did {
        let n = dice.one_of((0..self.book.len()).filter(|n| {
            let who = self.book[*n].who;
            self.is_here(who) && self.people[who].it.run == self.book[*n].id.client
        }))?;
        let (now, who, id, command) = (self.now(), self.book[n].who, self.book[n].id, self.book[n].command.clone());
        let reasons = self.reasons_for(who);
        let is_up_to_date = self.can_talk(who);
        self.book[n].again(is_up_to_date, reasons, now);
        self.desk.says(&self.people[who].it, &ClientMessage::Command(deckhand_protocol::message::Request { id, command }));
        Some(())
    }
    /// It says that it has all answers up to now.
    pub fn has_them(&mut self, who: usize) {
        self.lets_go(who);
        self.desk.has(&self.people[who].it);
    }
    /// The core needn't know any more what became of all that came before the last one that they have the answer to.
    fn lets_go(&mut self, who: usize) {
        let (run, last) = (self.people[who].it.run, self.people[who].last);
        self.book.iter_mut().filter(|asked| asked.id.client == run && asked.id.seq.get() <= last).for_each(|asked| asked.forgotten = true);
    }

    // ---- the judge
    /// After every step: what has left, and what everybody was told.
    pub fn look(&mut self) {
        if !self.is_dead() {
            self.what_left();
            let before = self.desk.shown_anew;
            (0..self.people.len()).for_each(|who| self.hears(who));
            if self.desk.shown_anew > before {
                self.reached("a slow reader was shown everything anew");
            }
        }
        if self.is_dead() {
            self.restart();
        }
    }
    pub fn begins_step(&mut self) {
        self.before = self.looked;
    }
    /// Whatever does something was wanted by exactly one, and leaves once: only from a store that the drive has, and that
    /// says that its request runs.
    fn what_left(&mut self) {
        let there = self.desk.there.clone();
        let world = there.0.borrow();
        for at in self.looked..world.left.len() {
            let left = &world.left[at];
            if let Some(number) = left.call {
                self.unanswered.insert(left.what.clone(), (number, left.at));
            }
            let claims: Vec<_> = self.book.iter().enumerate().filter_map(|(n, asked)| Some((n, asked.claims(&left.what)?))).collect();
            if self.is_loud {
                println!("    {} leaves ({:?})", left.what, left.effect);
            }
            if left.effect == Effect::Looks {
                for (n, nth) in claims {
                    assert!(!matches!(self.book[n].does[nth].what, What::Acts(_) | What::Runs(_)), "{} acts, and leaves as if it only looked", left.what);
                    self.book[n].begins(nth, &world);
                }
                continue;
            }
            let expected = self.expected.iter().filter(|does| does.is(&left.what)).count();
            assert_eq!(claims.len() + expected, 1, "{} leaves, and so many want it", left.what);
            is_the_first(&world.left[..=at]);
            if let Some((n, nth)) = claims.first() {
                let asked = &mut self.book[*n];
                assert!(left.running.contains(&asked.id), "{} leaves, and the store doesn't know that {asked} runs", left.what);
                assert!(asked.stopped.is_none_or(|stopped| at < stopped), "{} leaves after {asked} was over, or nobody wanted it any more", left.what);
                asked.begins(*nth, &world);
            }
        }
        self.looked = world.left.len();
        self.book.iter_mut().filter(|asked| !asked.is_over()).for_each(|asked| asked.sees(&world));
    }
    fn hears(&mut self, who: usize) {
        if self.people[who].is != Is::Here {
            return;
        }
        let person = &mut self.people[who];
        let said = match person.reads {
            Reads::All => self.desk.hears(&mut person.it),
            Reads::One => self.desk.hears_until(&mut person.it, |_| true),
            Reads::Nothing => vec![],
        };
        said.into_iter().for_each(|message| self.heard(who, message));
        if !self.is_dead() && self.is_dropped(who) {
            if self.is_loud {
                println!("    the core ends the link of {who}");
            }
            self.reached("the core ended a link");
            self.leaves(who, false);
        }
    }
    fn heard(&mut self, who: usize, message: CoreMessage) {
        if self.is_loud {
            let text = json(&message);
            println!("    {who} hears {}", &text[..text.floor_char_boundary(300)]);
        }
        if let CoreMessage::Result(ResultMessage { id, result: Said::Final(_), .. }) | CoreMessage::Finished(Finished { id, .. }) = &message {
            self.people[who].last = self.people[who].last.max(id.seq.get());
        }
        let left = self.left();
        let of = |id: RequestId| self.book.iter().position(|asked| asked.id == id);
        match message {
            CoreMessage::Result(ResultMessage { id, result, .. }) => {
                let n = of(id);
                let end = if let Said::Final(Finally { answer }) = result { Some(answer) } else { None };
                self.what_left();
                match n {
                    Some(n) => self.book[n].result(end, left),
                    None => self.replies.extend(end.map(|answer| (id, answer))),
                }
            }
            CoreMessage::Finished(Finished { id, answer, .. }) => {
                let n = of(id);
                self.what_left();
                match n {
                    Some(n) => self.book[n].finished(answer, left),
                    None => self.replies.push((id, answer)),
                }
            }
            CoreMessage::Call(call) => {
                let called = Called { who, call: call.call, what: json(&call.what) };
                self.calls.push(called);
            }
            _ => {}
        }
    }

    // ---- afterwards
    /// Nothing breaks any more.
    pub fn mends(&mut self) {
        {
            let mut world = self.desk.there.0.borrow_mut();
            (world.trouble, world.lives) = (None, None);
        }
        if !self.is_dead() {
            self.dies = None;
        }
        self.no_trouble(ErrorCode::DiskFull);
        self.people.iter_mut().for_each(|it| it.reads = Reads::All);
        self.later(Duration::from_secs(5));
        self.look();
    }
    /// Whatever was begun ends, and everybody hears all that they are owed.
    pub fn heals(&mut self) {
        for round in 0..400 {
            self.look();
            for who in 0..self.people.len() {
                self.people[who].reads = Reads::All;
                self.comes_back(who);
                self.may_now(who, Level::Free);
            }
            if self.is_done() {
                return;
            }
            self.jobs().into_iter().for_each(|(slot, _)| self.works(slot, true));
            self.look();
            (0..self.calls.len()).for_each(|_| self.answers(0, true));
            self.decides(&mut Dice(round), round % 2 == 0);
            if round % 10 == 9 {
                self.later(Duration::from_secs(61));
                (0..self.people.len()).for_each(|who| self.asks_after(who));
            }
        }
        panic!("something waits for ever: {}", self.open().into_iter().map(|n| self.book[n].to_string()).collect::<Vec<_>>().join(", "));
    }
    fn is_done(&self) -> bool {
        self.open().is_empty() && self.calls.is_empty() && self.jobs().is_empty() && (0..self.people.len()).all(|who| self.is_here(who))
    }
    /// What holds then: everybody ends on the newest view, hears the same as before, and is served at once.
    pub fn at_rest(&mut self) {
        for who in 0..self.people.len() {
            let before = json(self.people[who].it.views.views());
            self.desk.watches(&self.people[who].it);
            self.hears(who);
            assert_eq!(before, json(self.people[who].it.views.views()), "{who} was left with an older view");
        }
        for n in 0..self.book.len() {
            self.asks_what_became_of(n);
            assert!(self.book[n].is_over(), "{} never ends", self.book[n]);
        }
        for who in 0..3 {
            let n = self.next_request();
            self.asks(who, a_script("set last 1"), vec![Does::shared("probe", &"last", json!("1"))]);
            self.look();
            assert!(matches!(self.book[n].end, Some(Final::Ok(_))), "{who} isn't served any more: {:?}", self.book[n].end);
        }
        let questions = self.people[0].it.views.views().confirmations.as_ref().map_or(0, |all| all.0.len());
        assert_eq!(questions, 0, "somebody is still asked about what is over");
        let now = self.desk.there.0.borrow().now;
        assert!(self.desk.core.next_deadline().is_none_or(|at| at.0 > now * 1_000_000), "the core never sleeps");
    }

    /// How everything stands, without names and numbers: for the count of different situations.
    pub fn shape(&self) -> u64 {
        let of = |byte: u8, hash: u64| (hash ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3);
        let people = self.people.iter().flat_map(|it| {
            [
                match it.is {
                    Is::Here => 0,
                    Is::Away { .. } => 1,
                    Is::Over => 2,
                },
                it.reads as u8,
                it.level as u8,
            ]
        });
        let whole = [self.calls.len(), self.jobs().len(), self.troubles.len(), self.desk.there.0.borrow().holder.unread()].map(|it| it as u8);
        let open = self.book.iter().filter(|asked| !asked.is_over()).flat_map(Asked::shape);
        people.chain(whole).chain(open).fold(0xcbf2_9ce4_8422_2325, |hash, byte| of(byte, hash))
    }
}
/// What acts isn't done twice, and the drive has all that led to it.
fn is_the_first(all: &[Left]) {
    let (left, before) = all.split_last().expect("one has left");
    if left.effect == Effect::Acts {
        assert!(left.is_on_drive, "{} leaves, and the drive doesn't have what led to it", left.what);
        assert!(before.iter().all(|other| other.what != left.what), "{} leaves twice", left.what);
    }
}
fn may(cx: &mut Cx<'_>, agent: u64, level: Level) {
    testing::may(cx, agent, level, (agent == 1).then_some(Reach::AllLocal));
}
