//! One run: a core in the made-up world, and the people at its links. What people do and what goes wrong stands in `domains`;
//! here is what it means for everybody. Whatever happens is told to the judge, in its order.

use std::{collections::BTreeMap, time::Duration};

use deckhand_core::{
    engine::{
        Cx,
        io::{Effect, LinkId, Pool, ProcessId, Slot},
        testing::{self, At, Desk, Ends, Left, Saw, Seen, Someone, What as Leaves, for_agent, for_script, holder::Scripted},
        tokens,
    },
    limits::workers,
    probe::a_script,
};
use deckhand_protocol::{
    caller::Caller,
    command::{
        Command,
        desk::{ConfirmAccept, ConfirmCancel, RequestCancel, RequestOutcome, RequestOutcomeReply},
    },
    error::{ErrorCode, Refusal},
    hello::Again,
    id::{AgentId, RequestId},
    message::{CallWhat, ClientMessage, CoreMessage, Event, EventName, EventsSubscribe, Final, Finally, Finished, Request, ResultMessage, Said},
    number::Count,
    policy::{Level, Reach},
    view::{Asked as Question, ViewName, Views},
};
use serde_json::{Value, json};

use crate::{
    judge::{About, Asked, Judge, Rows, breaks},
    lane::{Dice, Did, Does, What, json},
};

/// What a link takes, of views and of all else, before whoever doesn't read it feels that.
const SMALL: (usize, usize) = (1 << 10, 12 << 10);

/// What an agent is told that has too few rights.
const NOT_ALLOWED: &[ErrorCode] = &[ErrorCode::NotPermitted, ErrorCode::OutOfReach, ErrorCode::UserOnly, ErrorCode::Stale];

/// Who is there, by their place in `Run::people`.
pub const WINDOW: usize = 0;
/// This one reaches every project, and the other only its own.
pub const AGENT: usize = 1;
pub const OTHER_AGENT: usize = 2;
pub const BROWSER: usize = 3;
/// A command line of the user's.
pub const SCRIPT: usize = 4;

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
    Away,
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
    /// An agent's: what it may do without a question. `None`: an older store is back, and has what it could do then.
    level: Option<Level>,
}
/// Somebody was asked to do something, and hasn't answered.
#[derive(Clone)]
pub struct Called {
    pub who: usize,
    pub call: Count,
}
struct Dies {
    how: Ends,
    /// What was on its way when it ended still arrives.
    they_hear: bool,
}

pub struct Run {
    pub judge: Judge,
    pub desk: Desk,
    pub people: Vec<Person>,
    /// The numbers of the answers that came since somebody last said hello, each with its link.
    came: Vec<(LinkId, Count)>,
    /// What left, does something, and no request wants.
    pub unclaimed: Vec<Leaves>,
    pub calls: Vec<Called>,
    /// Those that were answered, or whose link is gone.
    pub old_calls: Vec<Called>,
    /// What left in this step and does more than look.
    pub just_left: Vec<Leaves>,
    /// The events that somebody read in this step (`listens`).
    pub heard: Vec<(usize, Event)>,
    dies: Option<Dies>,
    windows: u64,
    /// How often the core was started after the first time.
    pub starts: u64,
    /// How often it began with less than the one before had stored: after a power cut, or on an older store.
    pub lost: u64,
    /// It says all that happens.
    pub is_loud: bool,
    /// The judge is told something else than what the world saw.
    #[cfg(test)]
    lie: Option<tests::Lie>,
}

impl Run {
    pub fn new(is_loud: bool) -> Self {
        let mut desk = Desk::new();
        let store = {
            let mut world = desk.there.0.borrow_mut();
            (world.small, world.seen) = (Some(SMALL), Some(Seen::default()));
            world.store.clone()
        };
        let somebody = |it, kind| Person { it, kind, is: Is::Here, reads: Reads::All, level: Some(Level::Free) };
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
        for who in [AGENT, BROWSER] {
            desk.watch(&mut people[who].it, &[ViewName::Notifications]);
        }
        let (came, unclaimed, calls, old_calls, just_left, heard, dies, windows, starts, lost) = Default::default();
        let judge = Judge::new(store);
        let mut run = Self {
            judge,
            desk,
            people,
            came,
            unclaimed,
            calls,
            old_calls,
            just_left,
            heard,
            dies,
            windows,
            starts,
            lost,
            is_loud,
            #[cfg(test)]
            lie: None,
        };
        for who in 0..run.people.len() {
            run.judge.comes(run.people[who].it.run, Count::default(), None, &[]);
        }
        run.sees();
        run
    }

    // ---- for a lane
    pub fn reached(&mut self, what: impl Into<String>) {
        self.judge.reached(what);
    }
    /// Somebody who can ask for something now.
    pub fn somebody(&self, dice: &mut Dice) -> Option<usize> {
        dice.one_of((0..self.people.len()).filter(|who| self.is_here(*who)))
    }
    /// It has a link that the core still listens to: what it says on another is lost.
    pub fn is_here(&self, who: usize) -> bool {
        self.people[who].is == Is::Here && !self.is_dead() && !self.is_dropped(who)
    }
    pub fn is_an_agent(&self, who: usize) -> bool {
        matches!(self.people[who].kind, Kind::Agent(_))
    }
    /// The number that the next request will have in the book.
    pub fn next_request(&self) -> usize {
        self.judge.book.len()
    }
    /// `does`: everything that the request changes, starts or asks of others, in this order. Whatever acts and isn't here makes
    /// the run fail.
    pub fn asks(&mut self, who: usize, command: impl Into<Command>, does: Vec<Does>) -> &mut Asked {
        assert!(!does.is_empty(), "say what it does, or that it does `Does::nothing`, and why");
        self.sees();
        let command = command.into();
        let id = self.desk.asks(&mut self.people[who].it, command.clone());
        let n = self.writes(id, who, command, does, None);
        &mut self.judge.book[n]
    }
    /// The same, and it is only on its way: the core hasn't looked at it. (`desk.serves`)
    pub fn puts(&mut self, who: usize, command: impl Into<Command>, does: Vec<Does>) {
        self.sees();
        let command = command.into();
        let id = self.desk.puts_request(&mut self.people[who].it, command.clone());
        self.writes(id, who, command, does, None);
    }
    /// Into the judge's book. (What the core did with it already is looked at after that.)
    fn writes(&mut self, id: RequestId, who: usize, command: Command, does: Vec<Does>, about: Option<About>) -> usize {
        if self.is_loud {
            println!("    {who} asks {id}: {}", json(&command));
        }
        let n = self.judge.asks(Asked::new(id, who, command, does, about));
        self.is_sent(n);
        n
    }
    fn is_sent(&mut self, n: usize) {
        let person = &self.people[self.judge.book[n].who];
        // (what a level doesn't allow is `decide`'s to say, and proved there)
        let may_all = person.level == Some(Level::Free) && matches!(person.kind, Kind::Window | Kind::Agent(_));
        let now = self.now();
        self.judge.is_sent(n, now, if may_all { &[] } else { NOT_ALLOWED });
    }
    /// Something that has no answer.
    pub fn says(&mut self, who: usize, message: &ClientMessage) {
        self.sees();
        self.desk.says(&self.people[who].it, message);
    }
    /// It wants to hear of these events from now on, wherever they are.
    pub fn listens(&mut self, who: usize, events: &[EventName]) {
        let all = EventsSubscribe { only: Some(events.to_vec()), session: None, project: None, harness: None, since: None };
        self.says(who, &ClientMessage::EventsSubscribe(all));
    }
    /// The holder does something, and says so if somebody is linked to it.
    pub fn holder_says(&mut self, does: impl FnOnce(&mut Scripted) -> Vec<u8>) {
        self.sees();
        let is_linked = self.desk.there.0.borrow().holder.linked;
        if is_linked {
            self.desk.holder(|holder| vec![does(holder)]);
        } else {
            does(&mut self.desk.there.0.borrow_mut().holder);
        }
    }
    /// From now on everybody's request can be refused with this, those that aren't over included.
    pub fn trouble(&mut self, code: ErrorCode) {
        self.sees();
        self.judge.trouble(code);
    }
    /// It is over: requests that come after this can't, nor those that go on.
    pub fn no_trouble(&mut self, code: ErrorCode) {
        self.sees();
        self.judge.no_trouble(code);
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
        self.sees();
        self.desk.does(what);
    }
    pub fn now(&self) -> u64 {
        self.desk.there.0.borrow().now
    }
    pub fn is_dead(&self) -> bool {
        self.desk.there.0.borrow().is_dead
    }
    /// What somebody asked for, and hasn't heard the end of.
    fn open(&self) -> Vec<usize> {
        let book = &self.judge.book;
        (0..book.len()).filter(|n| !book[*n].is_heard && book[*n].about.is_none()).collect()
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
    fn restart(&mut self, observe: impl FnOnce(&Run, &Rows)) {
        let Dies { how, they_hear } = self.dies.take().expect("it was to die");
        self.sees();
        if they_hear {
            (0..self.people.len()).for_each(|who| self.hears(who));
        }
        let died_at = self.desk.there.0.borrow_mut().died_at.take();
        if matches!(how, Ends::PutBack) {
            self.reached("an older store was put back");
        }
        self.reached(died_at.map_or("killed between two turns".into(), |what| format!("killed at a {what}")));
        if self.is_loud {
            println!("    the core ends ({how:?}, {}), and the next one begins", died_at.unwrap_or("between two turns"));
        }
        self.has_ended(how, observe);
        // (the next one needs a moment to start)
        self.desk.there.0.borrow_mut().now += 1;
        self.starts += 1;
        self.lost += u64::from(how != Ends::Killed);
        self.desk.restart(how);
        self.trouble(ErrorCode::NoWindow);
    }
    /// The next core reads this store, and everybody has lost their link.
    fn has_ended(&mut self, how: Ends, observe: impl FnOnce(&Run, &Rows)) {
        let rights = |store: &Rows| store.iter().filter(|((table, _), _)| ["policy", "agent_origins"].contains(&table.as_str())).map(|(_, row)| row.clone()).collect::<Vec<_>>();
        let (next, has_other_rights) = {
            let world = self.desk.there.0.borrow();
            let next = match how {
                Ends::Killed => &world.store,
                Ends::PowerCut => &world.on_drive,
                Ends::PutBack => world.copy.as_ref().expect("somebody made one"),
            };
            (next.clone(), rights(next) != rights(&world.store))
        };
        if how != Ends::PutBack {
            observe(self, &next);
        }
        for person in &mut self.people {
            if has_other_rights {
                person.level = None;
            }
            if person.is != Is::Over {
                person.is = Is::Away;
            }
        }
        self.old_calls.append(&mut self.calls);
        let now = self.now() + 1;
        self.judge.core_ends(how, next, now, self.people.iter().map(|it| it.it.run));
    }
    /// Time goes on.
    pub fn later(&mut self, by: Duration) {
        self.sees();
        let end = self.now() + by.as_millis() as u64;
        self.judge.waits(end);
        self.desk.later(by);
        self.sees();
        self.judge.passes(end);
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
        self.sees();
        let in_time = !self.desk.there.0.borrow().cancelled.contains(&slot);
        let is_done = self.desk.works_in(slot, through);
        self.came(At::Worker(slot), is_done, in_time);
        self.sees();
    }
    /// Something that had left is over. `in_time`: the core hadn't given it up.
    fn came(&mut self, at: At, is_done: bool, in_time: bool) -> Option<usize> {
        let world = self.desk.there.0.borrow();
        let is_all_done = |what: &What| if let What::File { at, text } = what { world.files.get(at).is_some_and(|file| file == text.as_bytes()) } else { is_done };
        self.judge.came(at, world.now, in_time, is_all_done)
    }
    /// Whoever was called answers. A refusal is in their own words.
    pub fn answers(&mut self, nth: usize, ok: bool) {
        self.sees();
        let call = self.calls.remove(nth);
        if let Some(n) = self.came(At::Client(call.call.get()), ok, true)
            && !ok
        {
            self.judge.book[n].in_own_words([ErrorCode::NotNow]);
        }
        self.says_again(&call, call.who, ok);
        self.old_calls.push(call);
    }
    /// The same answer once more, or from somebody who wasn't asked: nobody waits for it.
    pub fn says_again(&mut self, call: &Called, who: usize, ok: bool) {
        self.sees();
        let answer = if ok { testing::done() } else { Refusal::new(ErrorCode::NotNow, "It can't.").into() };
        self.desk.answers(&self.people[who].it, call.call, answer);
    }

    // ---- people
    /// `by_them`: it hangs up, and has ended.
    pub fn leaves(&mut self, who: usize, by_them: bool) {
        self.sees();
        self.loses_link(who, by_them && matches!(self.people[who].kind, Kind::Agent(_) | Kind::Script));
        if by_them {
            self.people[who].is = Is::Over;
            self.desk.hangs_up(&self.people[who].it);
        } else {
            self.desk.leaves(&self.people[who].it);
        }
    }
    fn loses_link(&mut self, who: usize, by_them: bool) {
        self.people[who].is = Is::Away;
        let theirs = self.calls.extract_if(.., |call| call.who == who).collect::<Vec<_>>();
        self.old_calls.extend(theirs);
        self.judge.goes(self.people[who].it.run, self.now(), by_them);
        if self.people[who].kind == Kind::Window {
            self.judge.window_goes();
        }
    }
    /// With the answers that it has, or as a new run. Whatever it doesn't hear the end of then, it asks about.
    pub fn comes_back(&mut self, who: usize) -> Did {
        let was = self.people[who].is;
        if was == Is::Here {
            return None;
        }
        self.sees();
        let is_same = was == Is::Away && self.people[who].kind != Kind::Browser;
        let mut it = self.people[who].it.clone();
        let received = if is_same { it.serial } else { Count::default() };
        self.came.clear();
        self.judge.has(it.run, received);
        let came = if is_same { self.desk.tries_to_come_back(&mut it).map(|()| it) } else { self.comes_anew(who) };
        let it = match came {
            Ok(it) => it,
            Err(_) if self.is_dead() => return Some(()),
            Err(refusal) => {
                // (its token went with an older store, or can't be stored)
                assert!(matches!(refusal.code(), ErrorCode::UnknownToken | ErrorCode::NotAccepting), "{who} may not come back: {refusal:?}");
                self.people[who].is = Is::Over;
                return None;
            }
        };
        let again = it.welcome.again;
        self.is_here_again(who, it);
        if self.is_dead() {
            return Some(());
        }
        self.is_welcomed(who, received, again);
        // (else it has heard, or hears now, whatever it had asked for)
        if again.is_none_or(|again| again.after != received) {
            self.asks_after(who);
        }
        Some(())
    }
    fn is_welcomed(&mut self, who: usize, received: Count, again: Option<Again>) {
        let it = &self.people[who].it;
        let came: Vec<_> = self.came.iter().filter(|(on, _)| *on == it.link).map(|(_, serial)| *serial).collect();
        self.judge.comes(it.run, received, again, &came);
        if self.people[who].kind == Kind::Window {
            self.no_trouble(ErrorCode::NoWindow);
        }
        self.hears(who);
    }
    fn is_here_again(&mut self, who: usize, it: Someone) {
        (self.people[who].it, self.people[who].is, self.people[who].reads) = (it, Is::Here, Reads::All);
        self.sees();
    }
    fn comes_anew(&mut self, who: usize) -> Result<Someone, Refusal> {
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
        self.sees();
        let new = self.newer_window();
        if self.is_dead() {
            return Some(());
        }
        let old = self.people[who].it.clone();
        let said = self.desk.last_words(old.link);
        let is_told = |message: &CoreMessage| matches!(message, CoreMessage::Call(call) if matches!(call.what, CallWhat::CloseWindow(_)));
        // (one that didn't read, until no more had room, lost its link for that, and hears of the newer one if it comes back)
        let is_full = |message: &CoreMessage| matches!(message, CoreMessage::Refused(it) if it.refusal.code() == ErrorCode::QueueFull);
        let was_full = self.people[who].reads != Reads::All && said.last().is_some_and(is_full);
        assert!(was_full || said.iter().any(is_told), "the older window isn't told to close: {said:?}");
        // (what it had asked for can be over by now, for nobody else did what it was to do)
        self.loses_link(who, false);
        self.desk.leaves(&old);
        self.is_here_again(who, new.expect("it is the newer one"));
        self.is_welcomed(who, Count::default(), None);
        self.asks_after(who);
        Some(())
    }
    fn agent(&self, who: usize) -> Option<(u64, Caller)> {
        let Kind::Agent(n) = self.people[who].kind else { return None };
        Some((n, Caller::Agent { agent: AgentId::here(n), role: deckhand_protocol::caller::AgentRole::TabAgent }))
    }
    /// An agent gets other rights than it had.
    pub fn may_now(&mut self, who: usize, level: Level) -> Did {
        let (n, _) = self.agent(who).filter(|_| self.people[who].level != Some(level))?;
        self.does(|cx| may(cx, n, level));
        if self.is_dead() {
            self.people[who].level = None;
        } else if self.desk.there.0.borrow().trouble.is_none() {
            self.people[who].level = Some(level);
        }
        // (what this unit itself brought is judged after this)
        self.judge.may_hear(who, NOT_ALLOWED);
        Some(())
    }
    /// Its token is taken back, and so are its links.
    pub fn is_revoked(&mut self, who: usize) -> Did {
        let (_, caller) = self.agent(who).filter(|_| self.is_here(who))?;
        self.sees();
        self.judge.may_hear(who, &[ErrorCode::UnknownToken]);
        self.does(|cx| tokens::revoke(cx, |of| *of == caller));
        self.sees();
        let by = serde_json::to_value(&caller).expect("JSON");
        if !self.is_dead() && !self.is_dropped(who) && !self.rows("tokens").values().any(|token| token["caller"] == by) {
            breaks("a link ends with the token that it came with", "link", format!("{who} has no token any more, and can go on"));
        }
        // (a full disk keeps it from being done)
        if self.is_dropped(who) {
            self.judge.loses_its_rights(who);
            self.hears(who);
            self.people[who].is = Is::Over;
        }
        Some(())
    }
    fn is_dropped(&self, who: usize) -> bool {
        self.desk.there.0.borrow().dropped.contains(&self.people[who].it.link)
    }

    // ---- what people say
    /// What somebody asks about another request, and hears at once.
    fn asks_about(&mut self, who: usize, command: impl Into<Command>, about: About) {
        self.sees();
        let command = command.into();
        let id = self.desk.asks(&mut self.people[who].it, command.clone());
        self.writes(id, who, command, Does::nothing("it is about another"), Some(about));
        self.sees();
        self.hears(who);
    }
    fn can_talk(&self, who: usize) -> bool {
        self.is_here(who) && self.people[who].reads == Reads::All
    }
    /// It asks what became of everything that it has no end for.
    fn asks_after(&mut self, who: usize) {
        for n in self.open() {
            if self.judge.book[n].who == who && self.can_talk(who) {
                self.asks_what_became_of(n);
            }
        }
    }
    fn asks_what_became_of(&mut self, n: usize) {
        let Asked { who, id, .. } = self.judge.book[n];
        self.asks_about(who, RequestOutcome { request: id }, About::Became(n));
    }
    pub fn cancels(&mut self, dice: &mut Dice) -> Did {
        let live = self.judge.book.iter().enumerate().filter(|(_, asked)| asked.lives() && self.can_talk(asked.who));
        let (n, who, request) = dice.one_of(live.map(|(n, asked)| (n, asked.who, asked.id)))?;
        self.asks_about(who, RequestCancel { request }, About::Unwants(n, ErrorCode::Cancelled));
        Some(())
    }
    /// The user at the window answers one of the questions that they see. It can be an old one.
    pub fn decides(&mut self, dice: &mut Dice, yes: bool) -> Did {
        let who = (0..self.people.len()).find(|who| self.people[*who].kind == Kind::Window && self.can_talk(*who))?;
        let rows = self.people[who].it.views.views().confirmations.as_ref()?.0.clone();
        let (ask, row) = dice.one_of(rows)?;
        let Question::Confirm(asks) = row.asked else { return None };
        let n = self.judge.of(self.desk.asked_by(ask)?, "question");
        if yes {
            self.asks_about(who, ConfirmAccept { ask, token: asks.token? }, About::Agrees(n, asks.summary.to_string()));
        } else {
            self.asks_about(who, ConfirmCancel { ask }, About::Unwants(n, ErrorCode::Declined));
        }
        Some(())
    }
    /// The very same request comes a second time.
    pub fn sends_again(&mut self, dice: &mut Dice) -> Did {
        let theirs = self.judge.book.iter().enumerate().filter(|(_, asked)| self.is_here(asked.who) && self.people[asked.who].it.run == asked.id.client);
        let n = dice.one_of(theirs.map(|(n, _)| n))?;
        self.sees();
        let Asked { who, id, ref command, .. } = self.judge.book[n];
        let command = command.clone();
        // (the question can be about another request by now, which asked for the same)
        if let Command::ConfirmAccept(ConfirmAccept { ask, .. }) | Command::ConfirmCancel(ConfirmCancel { ask }) = &command
            && let Some(of) = self.desk.asked_by(*ask)
        {
            self.judge.is_about(n, of);
        }
        self.is_sent(n);
        self.desk.says(&self.people[who].it, &ClientMessage::Command(Request { id, command }));
        self.sees();
        Some(())
    }
    /// It says that it has all answers up to now.
    pub fn has_them(&mut self, who: usize) {
        self.sees();
        let it = &self.people[who].it;
        self.judge.has(it.run, it.serial);
        self.desk.has(it);
        self.sees();
    }

    // ---- what the judge is told
    /// After every step: what the core did, and what everybody was told.
    pub fn look(&mut self) {
        self.look_with(|_, _| {});
    }
    pub fn look_with(&mut self, observe: impl FnOnce(&Run, &Rows)) {
        self.sees();
        if !self.is_dead() {
            let before = self.desk.shown_anew;
            (0..self.people.len()).for_each(|who| self.hears(who));
            if self.desk.shown_anew > before {
                self.reached("a slow reader was shown everything anew");
            }
        }
        if self.desk.core.ending().is_some() && !self.is_dead() {
            self.rests();
        }
        if self.is_dead() {
            self.restart(observe);
        }
        self.sees();
    }
    /// Nobody has needed the core for a while, so it has ended by itself. Whoever comes next has one started.
    fn rests(&mut self) {
        let here: Vec<_> = (0..self.people.len()).filter(|who| self.is_here(*who)).collect();
        assert!(here.is_empty(), "the core ended although somebody was there: {here:?}");
        assert!(self.desk.owes_nothing(), "the core ended by itself, and something isn't stored");
        self.reached("the core ended, since nobody needed it, and another one was started");
        self.dies_now(Ends::Killed, true);
    }
    pub fn begins_step(&mut self) {
        self.just_left.clear();
        self.heard.clear();
    }
    /// All that the core did since, in its order. Whoever tells the judge something calls this first.
    fn sees(&mut self) {
        let (ran, saw) = {
            let mut world = self.desk.there.0.borrow_mut();
            let ran = |at: &At| matches!(at, At::Holder(key) if world.holder.ran.iter().any(|it| it.key == *key));
            let ran: Vec<_> = self.judge.is_out().filter(ran).collect();
            (ran, std::mem::take(&mut world.seen.as_mut().expect("`new` wants it").saw))
        };
        #[cfg(test)]
        let saw = {
            let mut saw = saw;
            self.lie.iter_mut().for_each(|lie| lie(&mut saw));
            saw
        };
        ran.into_iter().for_each(|at| _ = self.came(at, true, true));
        for it in saw {
            match it {
                Saw::Left(left) => self.left(&left),
                Saw::Commit { when, changes, stored } => {
                    if self.is_loud {
                        let changes = changes.iter().map(|it| format!("{}{} {}", if it.row.is_none() { "no " } else { "" }, it.table, it.key));
                        println!("    {} {}", if stored { "stored:" } else { "can't be stored:" }, changes.collect::<Vec<_>>().join(", "));
                    }
                    self.judge.commits(when, changes, stored);
                }
                Saw::Said(link, message) => {
                    if let CoreMessage::Result(ResultMessage { serial, .. }) | CoreMessage::Finished(Finished { serial, .. }) = &*message {
                        self.came.push((link, *serial));
                    }
                    self.judge.said(&message);
                }
            }
        }
    }
    fn left(&mut self, left: &Left) {
        let Left { what, effect, .. } = left;
        if self.is_loud {
            println!("    {what:?} leaves ({effect:?})");
        }
        let is_wanted = self.judge.left(left);
        if *effect > Effect::Looks {
            self.just_left.push(what.clone());
            self.unclaimed.extend((!is_wanted).then(|| what.clone()));
        }
    }

    // ---- what they read
    fn hears(&mut self, who: usize) {
        if self.people[who].is != Is::Here {
            return;
        }
        let person = &mut self.people[who];
        let said = match person.reads {
            Reads::All => self.desk.hears(&mut person.it),
            Reads::One => self.desk.hears_one(&mut person.it),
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
        match message {
            CoreMessage::Result(ResultMessage { id, result: Said::Final(Finally { answer }), .. }) | CoreMessage::Finished(Finished { id, answer, .. }) => {
                let n = self.judge.of(id, "answer");
                let book = &mut self.judge.book;
                // (unless they have sent it again since, and that has still to end)
                book[n].is_heard = !book[n].lives();
                if let (Some(About::Became(other)), Final::Ok(_)) = (&book[n].about, &answer) {
                    let other = *other;
                    let is_over = !matches!(answer.read::<RequestOutcome>().expect("an outcome"), RequestOutcomeReply::Running(_));
                    book[other].is_heard |= is_over && !book[other].lives();
                }
            }
            CoreMessage::Result(_) => {}
            CoreMessage::Call(call) => self.calls.push(Called { who, call: call.call }),
            CoreMessage::Event(event) => self.heard.push((who, event)),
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
        panic!("something waits for ever: {}", self.open().into_iter().map(|n| self.judge.book[n].to_string()).collect::<Vec<_>>().join(", "));
    }
    fn is_done(&self) -> bool {
        let is_over = self.open().is_empty() && !self.judge.book.iter().any(Asked::lives);
        is_over && self.calls.is_empty() && self.jobs().is_empty() && (0..self.people.len()).all(|who| self.is_here(who))
    }
    /// What holds then: everybody ends on the newest view, hears the same as before, and is served at once.
    pub fn at_rest(&mut self) {
        // (what is due just now is done, too)
        self.later(Duration::ZERO);
        self.look();
        for who in 0..self.people.len() {
            let before = json(self.people[who].it.views.views());
            self.desk.watches(&self.people[who].it);
            self.hears(who);
            assert_eq!(before, json(self.people[who].it.views.views()), "{who} was left with an older view");
        }
        for n in 0..self.next_request() {
            let asked = &self.judge.book[n];
            assert!(!asked.lacks_a_result(), "{asked} has no result");
            if asked.about.is_none() {
                self.asks_what_became_of(n);
            }
        }
        assert!(self.open().is_empty(), "somebody asked what became of these, and heard nothing");
        for who in [WINDOW, AGENT, OTHER_AGENT] {
            let n = self.next_request();
            self.asks(who, a_script("set last 1"), vec![Does::shared("probe", &"last", json!("1"))]);
            self.look();
            let end = &self.judge.book[n].end;
            assert!(matches!(end, Some(Final::Ok(_))), "{who} isn't served any more: {end:?}");
        }
        let questions = self.people[WINDOW].it.views.views().confirmations.as_ref().map_or(0, |all| all.0.len());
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
                    Is::Away => 1,
                    Is::Over => 2,
                },
                it.reads as u8,
                it.level.map_or(9, |level| level as u8),
            ]
        });
        let whole = [self.calls.len(), self.jobs().len(), self.desk.there.0.borrow().holder.unread()].map(|it| it as u8);
        people.chain(whole).chain(self.judge.shape()).fold(0xcbf2_9ce4_8422_2325, |hash, byte| of(byte, hash))
    }
}
fn may(cx: &mut Cx<'_>, agent: u64, level: Level) {
    testing::may(cx, agent, level, (agent == 1).then_some(Reach::AllLocal));
}
#[cfg(test)]
mod tests;
