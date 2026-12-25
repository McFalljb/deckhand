//! One run: a core in the made-up world, the people at its links, and the book of what each asked. What people do and what
//! goes wrong stands in `domains`; here is what it means for everybody, and when the book is looked at.

use std::{
    collections::{BTreeMap, BTreeSet},
    ops::RangeInclusive,
    time::Duration,
};

use deckhand_core::{
    engine::{
        Cx,
        io::{Effect, LinkId, Pool, ProcessId, Slot},
        testing::{
            self, At, Desk, Ends, Left, Saw, Seen, Someone, What as Leaves, for_agent, for_script,
            holder::{Ran, Scripted},
        },
        tokens,
    },
    limits::{ANSWERS_KEPT_MAX, ASKS_PER_CALLER_MAX, CALL_WAIT, CLIENT_WAIT, PENDING_PER_CLIENT_MAX, workers},
    model::rows::Change,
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
    message::{CallWhat, ClientMessage, CoreMessage, Final, Finally, Finished, Request, ResultMessage, Said},
    number::Count,
    policy::{Level, Reach},
    view::{Asked as Question, ViewName, Views},
};
use serde_json::{Value, json};

use crate::{
    book::{Asked, End, Says, Store, Was},
    judge::{self, About, Judge, breaks},
    lane::{Dice, Did, Does, What, json},
    plan::{self, Broke},
};

/// What a link takes, of views and of all else, before whoever doesn't read it feels that.
const SMALL: (usize, usize) = (1 << 10, 12 << 10);

/// What an agent is told that has too few rights.
const NOT_ALLOWED: &[ErrorCode] = &[ErrorCode::NotPermitted, ErrorCode::OutOfReach, ErrorCode::UserOnly, ErrorCode::Stale];

/// Who is there, by their place in `Run::people`.
pub const WINDOW: usize = 0;
pub const BROWSER: usize = 3;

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

/// Which request's, as the how manieth thing that this does, and since the how manieth time that it began.
struct Out {
    n: usize,
    nth: usize,
    time: usize,
}

/// A request in both books.
pub struct Both<'a>(&'a mut Asked, Option<&'a mut judge::Asked>);
impl Both<'_> {
    pub fn because(&mut self, code: ErrorCode) {
        self.0.because(code);
        self.1.iter_mut().for_each(|asked| _ = asked.because(code));
    }
    pub fn in_own_words<const N: usize>(&mut self, codes: [ErrorCode; N]) {
        self.0.says.extend(codes);
        self.1.iter_mut().for_each(|asked| _ = asked.in_own_words(codes));
    }
}

pub struct Run {
    pub judge: Judge,
    /// What the new judge found, and the old one hasn't.
    found: Option<Broke>,
    /// The numbers of the answers that came since somebody last said hello, each with its link.
    came: Vec<(LinkId, Count)>,
    pub desk: Desk,
    pub people: Vec<Person>,
    pub book: Vec<Asked>,
    ids: BTreeMap<RequestId, usize>,
    /// Which requests write a row, and as the how manieth thing that they do.
    rows: BTreeMap<(String, String), Vec<(usize, usize)>>,
    /// What the world has seen stored so far.
    store: Store,
    /// What this core took from it. The answers that made it do so come after that, and later still to whoever has no link.
    gone: Store,
    /// What has left for a request, and isn't over.
    out: BTreeMap<At, Out>,
    /// How many things have left, or come back.
    moves: u64,
    /// The answers of this core that their clients haven't said they have, by its client and its number.
    told: BTreeMap<(u64, Count), CoreMessage>,
    /// The number of the last answer on each link.
    last: BTreeMap<LinkId, Count>,
    /// The runs of clients that have no link, and since when.
    away: BTreeMap<u64, u64>,
    /// Whose word a commit still owes the store.
    owed: BTreeSet<usize>,
    /// What nobody asked for, and a lane says will come.
    expected: Vec<Does>,
    /// Why anybody's request may be refused just now.
    troubles: Vec<ErrorCode>,
    pub calls: Vec<Called>,
    /// Those that were answered, or whose link is gone.
    pub old_calls: Vec<Called>,
    /// What left in this step and does more than look.
    pub just_left: Vec<Leaves>,
    /// What else people read in this step: events, and whatever isn't an answer or a call.
    pub heard: Vec<(usize, CoreMessage)>,
    dies: Option<Dies>,
    windows: u64,
    /// How often the core was started after the first time.
    pub starts: u64,
    /// It says all that happens.
    pub is_loud: bool,
    pub reached: BTreeMap<String, u64>,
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
        for who in [1, 3] {
            desk.watch(&mut people[who].it, &[ViewName::Notifications]);
        }
        let (book, ids, rows, gone, out, moves, told, last, away, owed, expected, troubles) = Default::default();
        let (calls, old_calls, just_left, heard, dies, windows, starts, reached) = Default::default();
        let (judge, found, came) = (Judge::new(store.clone()), None, vec![]);
        let mut run = Self {
            judge,
            found,
            came,
            desk,
            people,
            book,
            ids,
            rows,
            store,
            gone,
            out,
            moves,
            told,
            last,
            away,
            owed,
            expected,
            troubles,
            calls,
            old_calls,
            just_left,
            heard,
            dies,
            windows,
            starts,
            is_loud,
            reached,
        };
        for who in 0..run.people.len() {
            let id = run.people[who].it.run;
            run.tells(|judge| judge.comes(id, Count::default(), None, &[]));
        }
        run.sees();
        run
    }
    fn tells(&mut self, fact: impl FnOnce(&mut Judge)) {
        if self.found.is_none() {
            self.found = plan::caught(|| fact(&mut self.judge));
        }
    }
    /// At the end: whether the new judge has found what the old one didn't.
    pub fn agree(&mut self) {
        if let Some(Broke { at, what, why }) = self.found.take() {
            breaks("only the new judge", what.0.leak(), format!("{} {why} ({at})", what.1));
        }
    }
    pub fn asked(&mut self, n: usize) -> Both<'_> {
        Both(&mut self.book[n], self.judge.book.get_mut(n))
    }

    // ---- for a lane
    pub fn reached(&mut self, what: impl Into<String>) {
        *self.reached.entry(what.into()).or_default() += 1;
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
        self.book.len()
    }
    /// `does`: everything that the request changes, starts or asks of others, in this order. Whatever acts and isn't here makes
    /// the run fail.
    pub fn asks(&mut self, who: usize, command: impl Into<Command>, does: Vec<Does>) -> Both<'_> {
        assert!(!does.is_empty(), "say what it does, or that it does `Does::nothing`, and why");
        self.sees();
        let command = command.into();
        let id = self.desk.asks(&mut self.people[who].it, command.clone());
        let n = self.writes(id, who, command, does, None);
        self.asked(n)
    }
    /// The same, and it is only on its way: the core hasn't looked at it. (`desk.serves`)
    pub fn puts(&mut self, who: usize, command: impl Into<Command>, does: Vec<Does>) {
        self.sees();
        let command = command.into();
        let id = self.desk.puts_request(&mut self.people[who].it, command.clone());
        self.writes(id, who, command, does, None);
    }
    /// Into the book. (What the core did with it already is looked at after that.)
    fn writes(&mut self, id: RequestId, who: usize, command: Command, does: Vec<Does>, about: Option<About>) -> usize {
        let n = self.book.len();
        let its = judge::Asked::new(id, who, command.clone(), does.clone(), about.clone());
        self.tells(|judge| _ = judge.asks(its));
        let does: Vec<_> = does.into_iter().filter(|does| !does.beside).collect();
        if self.is_loud {
            println!("    {who} asks {id}: {}", json(&command));
        }
        for (nth, does) in does.iter().enumerate() {
            if let What::Row { table, key, .. } = &does.what {
                self.rows.entry((table.to_string(), key.clone())).or_default().push((n, nth));
            }
        }
        self.ids.insert(id, n);
        self.book.push(Asked::new(id, who, command, does, about));
        self.is_sent(n);
        n
    }
    fn is_sent(&mut self, n: usize) {
        let who = self.book[n].who;
        // (what a level doesn't allow is `decide`'s to say, and proved there)
        let may_all = self.people[who].level == Some(Level::Free) && matches!(self.people[who].kind, Kind::Window | Kind::Agent(_));
        let now = self.now();
        self.tells(|judge| judge.is_sent(n, now, if may_all { &[] } else { NOT_ALLOWED }));
        let (since, about) = (self.moves(), self.book[n].about.clone());
        if let Some(About::Unwants(other, code)) = about {
            self.book[other].reaches(code);
        }
        // (what is over can't be cancelled, and a question is answered once. This can be the second time that it is sent.)
        let is_new = self.book[n].is_new();
        let is_there = about.is_none_or(|about| match about {
            About::Became(_) => true,
            About::Unwants(other, ErrorCode::Cancelled) => self.book[other].surely_lives(),
            About::Unwants(other, _) | About::Agrees(other, _) => is_new && self.book[other].surely_lives() && self.book[other].may_ask(),
        });
        let asked = &mut self.book[n];
        if !is_there {
            [ErrorCode::NotFound, ErrorCode::AlreadyAnswered].into_iter().for_each(|code| asked.because(code));
        }
        asked.at_first = if may_all { vec![] } else { NOT_ALLOWED.to_vec() };
        asked.is_sent(&self.troubles, since);
        // (it can be refused for that and stored, and then the core ends before it says so)
        if self.has_too_many(n).is_some() {
            self.book[n].reaches(ErrorCode::QueueFull);
        }
        // (the same twice is one question, for the one that comes to it later)
        let command = self.book[n].command.clone();
        let same: Vec<_> = (0..self.book.len()).filter(|n| self.book[*n].who == who && self.book[*n].may_ask() && self.book[*n].command == command).collect();
        if same.len() > 1 {
            same.into_iter().for_each(|n| self.book[n].reaches(ErrorCode::Cancelled));
        }
    }
    /// Now, and which thing of all that have happened this is.
    fn moves(&mut self) -> (u64, u64) {
        self.moves += 1;
        (self.now(), self.moves)
    }
    /// Something that has no answer.
    pub fn says(&mut self, who: usize, message: &ClientMessage) {
        self.sees();
        self.desk.says(&self.people[who].it, message);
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
    /// Something will leave that nobody asked for: once, unless it says that it can be done again (`Effect::Writes`).
    pub fn expects(&mut self, does: Does) {
        self.expected.push(does);
    }
    /// From now on everybody's request can be refused with this, those that aren't over included.
    pub fn trouble(&mut self, code: ErrorCode) {
        self.sees();
        if !self.troubles.contains(&code) {
            self.troubles.push(code);
        }
        self.live(|_| true).for_each(|asked| asked.may_be(code));
        self.tells(|judge| judge.trouble(code));
    }
    /// It is over: requests that come after this can't, nor those that go on.
    pub fn no_trouble(&mut self, code: ErrorCode) {
        self.sees();
        self.troubles.retain(|it| *it != code);
        self.live(|_| true).for_each(|asked| asked.is_not(code));
        self.tells(|judge| judge.no_trouble(code));
    }
    fn live(&mut self, which: impl Fn(&Asked) -> bool) -> impl Iterator<Item = &mut Asked> {
        self.book.iter_mut().filter(move |asked| asked.lives() && which(asked))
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
        (0..self.book.len()).filter(|n| !self.book[*n].is_heard && self.book[*n].about.is_none()).collect()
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
        self.sees();
        if they_hear {
            (0..self.people.len()).for_each(|who| self.hears(who));
        }
        let died_at = self.desk.there.0.borrow_mut().died_at.take();
        self.reached(died_at.map_or("killed between two turns".into(), |what| format!("killed at a {what}")));
        if self.is_loud {
            println!("    the core ends ({how:?}, {}), and the next one begins", died_at.unwrap_or("between two turns"));
        }
        self.has_ended(how);
        // (the next one needs a moment to start)
        self.desk.there.0.borrow_mut().now += 1;
        self.starts += 1;
        self.desk.restart(how);
        self.trouble(ErrorCode::NoWindow);
    }
    /// What every request has of that. The next core reads this store.
    fn has_ended(&mut self, how: Ends) {
        let (older, next) = {
            let world = self.desk.there.0.borrow();
            let next = match how {
                Ends::Killed => world.store.clone(),
                Ends::PowerCut => world.on_drive.clone(),
                Ends::PutBack => world.copy.clone().expect("somebody made one"),
            };
            (how != Ends::Killed || world.may_lack, next)
        };
        let (runs, when, its) = (self.people.iter().map(|it| it.it.run).collect::<Vec<_>>(), self.now() + 1, next.clone());
        self.tells(|judge| judge.core_ends(how, its, when, runs));
        for asked in &mut self.book {
            let key = ("requests".to_string(), json(&asked.id));
            asked.notes(Was::CoreEnded { older, lacks: self.store.get(&key) != next.get(&key) });
            if older {
                asked.has_rows(&next);
            }
        }
        let rights = |store: &Store| store.iter().filter(|((table, _), _)| ["policy", "agent_origins"].contains(&table.as_str())).map(|(_, row)| row.clone()).collect::<Vec<_>>();
        if rights(&self.store) != rights(&next) {
            self.people.iter_mut().for_each(|it| it.level = None);
        }
        self.store = next;
        let now = self.now() + 1;
        self.people.iter_mut().filter(|it| it.is != Is::Over).for_each(|it| it.is = Is::Away);
        self.away = self.book.iter().map(|asked| (asked.id.client, now)).chain(self.people.iter().map(|it| (it.it.run, now))).collect();
        self.old_calls.append(&mut self.calls);
        (self.out, self.told, self.owed, self.gone) = Default::default();
    }
    /// Time goes on. Whatever waits for something in the world by then, and doesn't get it, can be told that it was too late.
    pub fn later(&mut self, by: Duration) {
        self.sees();
        let end = self.now() + by.as_millis() as u64;
        self.tells(|judge| judge.waits(end));
        for asked in self.live(|asked| asked.waits_for(|_| true) || asked.waits_for_a_worker()) {
            if end - asked.since.0 >= CALL_WAIT.as_millis() as u64 {
                asked.reaches(ErrorCode::Timeout);
            }
        }
        // (nobody waits for a client any more after just so long)
        let until = |since: u64| since + CLIENT_WAIT.as_millis() as u64;
        while let Some(at) = self.away.values().map(|since| until(*since)).min().filter(|at| *at <= end) {
            self.goes_on_to(at - 1);
            let gone: Vec<_> = self.away.extract_if(.., |_, since| until(*since) == at).map(|(run, _)| run).collect();
            for run in gone {
                self.live(|asked| asked.id.client == run).for_each(|asked| asked.reaches(ErrorCode::Cancelled));
                self.lets_go(run, &Was::LetGo, |_| true);
            }
            self.reached("somebody was away for too long");
            self.goes_on_to(at);
        }
        self.goes_on_to(end);
        self.tells(|judge| judge.passes(end));
    }
    fn goes_on_to(&mut self, at: u64) {
        self.desk.later(Duration::from_millis(at.saturating_sub(self.now())));
        self.sees();
    }
    /// The core needn't know any more what became of these requests of a client. After that it can't tell those that did
    /// nothing from those that it doesn't know any more, up to the last.
    fn lets_go(&mut self, run: u64, was: &Was, which: impl Fn(&Asked) -> bool) {
        let mut last = 0;
        for asked in self.book.iter_mut().filter(|asked| asked.id.client == run && which(asked)) {
            asked.notes(was.clone());
            if asked.has_a_record() || asked.lives() {
                last = last.max(asked.id.seq.get());
            }
        }
        self.book.iter_mut().filter(|asked| asked.id.client == run && asked.id.seq.get() < last).for_each(|asked| asked.notes(Was::Passed));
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
        let (now, there) = (self.now(), self.desk.there.clone());
        self.tells(|judge| {
            let is_all_done = |what: &What| if let What::File { at, text } = what { there.0.borrow().files.get(at).is_some_and(|file| file == text.as_bytes()) } else { is_done };
            judge.came(at, now, in_time, is_all_done);
        });
        let Out { n, nth, time } = self.out.remove(&at)?;
        let since = self.moves();
        let is_done = match &self.book[n].does[nth].what {
            What::File { at, text } => self.desk.there.0.borrow().files.get(at).is_some_and(|file| file == text.as_bytes()),
            _ => is_done,
        };
        let asked = &mut self.book[n];
        if asked.times() != time {
            // (only a look: it was given up, and the same was asked anew)
            return None;
        }
        asked.notes(Was::Came(nth, is_done));
        asked.since = since;
        if in_time {
            asked.is_not(ErrorCode::Timeout);
        }
        Some(n)
    }
    /// Whoever was called answers. A refusal is in their own words.
    pub fn answers(&mut self, nth: usize, ok: bool) {
        self.sees();
        let call = self.calls.remove(nth);
        if let Some(n) = self.came(At::Client(call.call.get()), ok, true)
            && !ok
        {
            self.asked(n).in_own_words([ErrorCode::NotNow]);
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
        let (run, kind, now) = (self.people[who].it.run, self.people[who].kind, self.now());
        self.tells(|judge| judge.goes(run, now, by_them && matches!(kind, Kind::Agent(_) | Kind::Script)));
        if by_them && matches!(kind, Kind::Agent(_) | Kind::Script) {
            // (what waits for somebody else ends with it. Only a call leaves something to see that by.)
            for asked in self.live(|asked| asked.id.client == run) {
                asked.reaches(ErrorCode::Cancelled);
                if asked.waits_for(|what| matches!(what, What::Acts(Leaves::Call(_)) | What::Looks(Leaves::Call(_)))) {
                    asked.notes(Was::Unwanted { by_rights: false });
                }
            }
        }
        self.loses_link(who);
        if by_them {
            self.people[who].is = Is::Over;
            self.desk.hangs_up(&self.people[who].it);
        } else {
            self.desk.leaves(&self.people[who].it);
        }
    }
    fn loses_link(&mut self, who: usize) {
        let (run, now) = (self.people[who].it.run, self.now());
        self.people[who].is = Is::Away;
        self.away.insert(run, now);
        self.book.iter_mut().filter(|asked| asked.id.client == run).for_each(|asked| asked.is_alone = true);
        let theirs = self.calls.extract_if(.., |call| call.who == who).collect::<Vec<_>>();
        self.old_calls.extend(theirs);
        if self.people[who].kind == Kind::Window {
            self.tells(Judge::window_goes);
            self.out.retain(|at, _| !matches!(at, At::Client(_)));
            self.trouble(ErrorCode::NoWindow);
            self.live(|_| true).for_each(|asked| asked.may_be(ErrorCode::Gone));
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
        self.came.clear();
        if is_same {
            let (run, received) = (it.run, it.serial);
            self.tells(|judge| judge.has(run, received));
        }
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
        let (run, received) = (it.run, self.people[who].it.serial);
        let seen = self.told.range(of_run(run)).next_back().map_or(received, |((_, serial), _)| received.max(*serial));
        if let Some(again) = it.welcome.again.filter(|_| is_same) {
            // (its hello said which answers it has, and it was let in. What the core kept until then was more.)
            self.keeps_no_more(run, again.up_to.get().saturating_sub(seen.get()) as usize);
            self.has(run, received);
        } else {
            self.told.retain(|(client, _), _| *client != run);
        }
        let goes_on = is_same && it.welcome.again.is_some_and(|again| again.after == received);
        let is_known = is_same && self.away.contains_key(&run) && (self.told.range(of_run(run)).next().is_some() || self.book.iter().any(|asked| asked.id.client == run && asked.lives()));
        let (link, again) = (it.link, it.welcome.again);
        self.is_here_again(who, it);
        for asked in self.book.iter_mut().filter(|asked| asked.id.client == run) {
            // (what it had no answer to at all never came there)
            asked.is_alone = asked.awaits.0;
        }
        if self.is_dead() {
            return Some(());
        }
        let came: Vec<_> = self.came.iter().filter(|(on, _)| *on == link).map(|(_, serial)| *serial).collect();
        self.tells(|judge| judge.comes(run, if is_same { received } else { Count::default() }, again, &came));
        match again {
            Some(again) if is_same => self.is_welcomed(link, received, again, seen),
            None if is_known => breaks("whoever comes back within the hour finds all that is theirs", "welcome", format!("{who} is welcomed as if nothing were known of them")),
            _ => {}
        }
        if self.people[who].kind == Kind::Window {
            self.no_trouble(ErrorCode::NoWindow);
        }
        self.hears(who);
        if !goes_on {
            self.asks_after(who);
        }
        Some(())
    }
    /// What a welcome says is what comes: every answer after `after` and up to `up_to`, right behind it. Between `received` and
    /// that one is missing only if as many as are kept come after it. `seen`: the last one that the core ever gave.
    fn is_welcomed(&self, link: LinkId, received: Count, again: Again, seen: Count) {
        let last = self.last.get(&link).copied().unwrap_or(again.after);
        let no = |why: &str| breaks("a welcome says which answers come again", "welcome", format!("{why}: {again:?} for whoever has {received:?}, and {last:?} was the last to come"));
        if again.after < received || again.up_to < seen {
            no("the core counts anew in the middle of its run");
        }
        if last < again.up_to {
            no("not all of them come");
        }
        if again.after > received && again.up_to.get() - again.after.get() < ANSWERS_KEPT_MAX as u64 {
            no("some are gone, and they weren't too many");
        }
    }
    fn is_here_again(&mut self, who: usize, it: Someone) {
        self.away.remove(&it.run);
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
        let now = self.now();
        self.tells(|judge| judge.goes(old.run, now, false));
        let is_told = |message: &CoreMessage| matches!(message, CoreMessage::Call(call) if matches!(call.what, CallWhat::CloseWindow(_)));
        assert!(said.iter().any(is_told), "the older window isn't told to close: {said:?}");
        // (what it had asked for can be over by now, for nobody else did what it was to do)
        self.loses_link(who);
        self.desk.leaves(&old);
        let new = new.expect("it is the newer one");
        let run = new.run;
        self.is_here_again(who, new);
        self.tells(|judge| judge.comes(run, Count::default(), None, &[]));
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
        let (n, _) = self.agent(who).filter(|_| self.people[who].level != Some(level))?;
        self.does(|cx| may(cx, n, level));
        if self.is_dead() {
            self.people[who].level = None;
        } else if !self.troubles.contains(&ErrorCode::DiskFull) {
            self.people[who].level = Some(level);
        }
        // (what this unit itself brought is judged after this)
        self.live(|asked| asked.who == who).for_each(|asked| NOT_ALLOWED.iter().for_each(|code| asked.reaches(*code)));
        self.tells(|judge| judge.book.iter_mut().filter(|asked| asked.who == who && asked.lives()).for_each(|asked| NOT_ALLOWED.iter().for_each(|code| asked.reaches(*code))));
        Some(())
    }
    /// Its token is taken back, and so are its links.
    pub fn is_revoked(&mut self, who: usize) -> Did {
        let (_, caller) = self.agent(who).filter(|_| self.is_here(who))?;
        self.sees();
        self.live(|asked| asked.who == who).for_each(|asked| asked.reaches(ErrorCode::UnknownToken));
        self.tells(|judge| judge.book.iter_mut().filter(|asked| asked.who == who && asked.lives()).for_each(|asked| asked.reaches(ErrorCode::UnknownToken)));
        self.does(|cx| tokens::revoke(cx, |of| *of == caller));
        self.sees();
        let by = serde_json::to_value(&caller).expect("JSON");
        if !self.is_dead() && !self.is_dropped(who) && !self.rows("tokens").values().any(|token| token["caller"] == by) {
            breaks("a link ends with the token that it came with", "link", format!("{who} has no token any more, and can go on"));
        }
        // (a full disk keeps it from being done)
        if self.is_dropped(who) {
            self.live(|asked| asked.who == who).for_each(|asked| asked.notes(Was::Unwanted { by_rights: true }));
            self.tells(|judge| judge.book.iter_mut().filter(|asked| asked.who == who).for_each(|asked| asked.is_unwanted(true)));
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
            if self.book[n].who == who && self.can_talk(who) {
                self.asks_what_became_of(n);
            }
        }
    }
    fn asks_what_became_of(&mut self, n: usize) {
        self.asks_about(self.book[n].who, RequestOutcome { request: self.book[n].id }, About::Became(n));
    }
    pub fn cancels(&mut self, dice: &mut Dice) -> Did {
        let n = dice.one_of((0..self.book.len()).filter(|n| self.book[*n].lives() && self.can_talk(self.book[*n].who)))?;
        self.asks_about(self.book[n].who, RequestCancel { request: self.book[n].id }, About::Unwants(n, ErrorCode::Cancelled));
        Some(())
    }
    /// The user at the window answers one of the questions that they see. It can be an old one.
    pub fn decides(&mut self, dice: &mut Dice, yes: bool) -> Did {
        let who = (0..self.people.len()).find(|who| self.people[*who].kind == Kind::Window && self.can_talk(*who))?;
        let rows = self.people[who].it.views.views().confirmations.as_ref()?.0.clone();
        let (ask, row) = dice.one_of(rows)?;
        let Question::Confirm(asks) = row.asked else { return None };
        let of = self.desk.asked_by(ask)?;
        let n = *self.ids.get(&of).expect("a question is about a request");
        if yes {
            self.asks_about(who, ConfirmAccept { ask, token: asks.token? }, About::Agrees(n, asks.summary.to_string()));
        } else {
            self.asks_about(who, ConfirmCancel { ask }, About::Unwants(n, ErrorCode::Declined));
        }
        Some(())
    }
    /// The very same request comes a second time.
    pub fn sends_again(&mut self, dice: &mut Dice) -> Did {
        let n = dice.one_of((0..self.book.len()).filter(|n| {
            let who = self.book[*n].who;
            self.is_here(who) && self.people[who].it.run == self.book[*n].id.client
        }))?;
        self.sees();
        let (who, id, command) = (self.book[n].who, self.book[n].id, self.book[n].command.clone());
        // (the question can be about another request by now, which asked for the same)
        if let Command::ConfirmAccept(ConfirmAccept { ask, .. }) | Command::ConfirmCancel(ConfirmCancel { ask }) = &command
            && let Some(of) = self.desk.asked_by(*ask)
            && let Some(About::Agrees(other, _) | About::Unwants(other, _)) = &mut self.book[n].about
        {
            *other = self.ids[&of];
            let its = self.book[n].about.clone();
            self.tells(|judge| judge.book[n].about = its);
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
        let (run, received) = (it.run, it.serial);
        self.tells(|judge| judge.has(run, received));
        self.has(run, received);
        self.desk.has(&self.people[who].it);
        self.sees();
    }
    /// A client really said that it has the answers up to this one: those that are the end of their request.
    fn has(&mut self, run: u64, received: Count) {
        self.lets_go(run, &Was::Has, |asked| asked.end().is_some() && asked.serial.is_some_and(|serial| serial <= received));
        self.told.retain(|(client, serial), _| *client != run || *serial > received);
    }
    /// So many answers are kept for a client, and no more. The oldest go: what the store had from the core before (first of all
    /// that of which nobody can tell), and then by their number. `unseen`: those that were made while it had no link.
    fn keeps_no_more(&mut self, run: u64, unseen: usize) {
        let many = self.told.range(of_run(run)).count() + unseen;
        if many + self.book.len() <= ANSWERS_KEPT_MAX {
            return;
        }
        let row = |asked: &Asked| {
            let at = ("requests".to_string(), json(&asked.id));
            self.store.get(&at).or(self.gone.get(&at))
        };
        let before = self.book.iter().filter(|asked| asked.id.client == run && asked.serial.is_none() && !asked.is_let_go());
        let mut before: Vec<_> = before.filter_map(|asked| Some((!row(asked)?.contains(r#""interrupted""#), asked.id))).collect();
        before.sort();
        let over = (many + before.len()).saturating_sub(ANSWERS_KEPT_MAX);
        let last = self.told.range(of_run(run)).take(over.saturating_sub(before.len())).last().map(|((_, serial), _)| *serial);
        before.truncate(over);
        if over > 0 {
            self.reached("a client had too many answers kept");
            self.lets_go(run, &Was::LetGo, |asked| before.iter().any(|(_, id)| *id == asked.id) || asked.end().is_some() && asked.serial.is_some_and(|serial| Some(serial) <= last));
            self.told.retain(|(client, serial), _| *client != run || Some(*serial) > last);
        }
    }

    // ---- the judge
    /// After every step: what the core did, and what everybody was told.
    pub fn look(&mut self) {
        self.sees();
        if !self.is_dead() {
            let before = self.desk.shown_anew;
            (0..self.people.len()).for_each(|who| self.hears(who));
            if self.desk.shown_anew > before {
                self.reached("a slow reader was shown everything anew");
            }
        }
        if self.is_dead() {
            self.restart();
        }
        self.sees();
    }
    pub fn begins_step(&mut self) {
        self.just_left.clear();
        self.heard.clear();
    }
    /// All that the core did since, each thing judged by what was before it. Whoever writes something into the book calls this
    /// first, so that everything in it is in its order.
    fn sees(&mut self) {
        let saw = {
            let mut world = self.desk.there.0.borrow_mut();
            let ran = |at: &At| matches!(at, At::Holder(key) if world.holder.ran.iter().any(|it| it.key == *key));
            let run: Vec<_> = self.out.keys().filter(|at| ran(at)).copied().collect();
            (run, std::mem::take(&mut world.seen.as_mut().expect("`new` wants it").saw))
        };
        saw.0.into_iter().for_each(|at| _ = self.came(at, true, true));
        for it in saw.1 {
            match it {
                Saw::Left(left) => {
                    let is_expected = left.effect == Effect::Looks || self.expected.iter().any(|does| does.is(&left.what)) || self.is_a_program_of_ours(&left.what);
                    self.tells(|judge| {
                        if !judge.left(&left) && !is_expected {
                            breaks("whatever acts is somebody's", "job", format!("{:?} leaves, and nobody wants it", left.what));
                        }
                    });
                    self.left(*left);
                }
                Saw::Commit { when, changes, stored } => {
                    let its = changes.clone();
                    self.tells(|judge| judge.commits(when, its, stored));
                    self.commit(changes, stored);
                }
                Saw::Said(link, message) => {
                    if let CoreMessage::Result(ResultMessage { serial, .. }) | CoreMessage::Finished(Finished { serial, .. }) = &*message {
                        self.came.push((link, *serial));
                    }
                    self.tells(|judge| judge.said(&message));
                    self.said(link, *message);
                }
            }
        }
    }
    /// Whatever does something is wanted by a request that hasn't had it yet, or by a lane that said so. It leaves only from a
    /// store that the drive has, and that says that its request runs.
    fn left(&mut self, left: Left) {
        let Left { what, at, when, effect, is_on_drive, running, of } = left;
        if self.is_loud {
            println!("    {what:?} leaves ({effect:?})");
        }
        let kind = match what {
            Leaves::Call(_) => "call",
            Leaves::Save(_) => "save",
            Leaves::Start(_) => "start",
            Leaves::Job(_) => "job",
        };
        // (of two that want the same it is one that is known to run, and then the one that the core says, or that has waited longer)
        let wants = self.book.iter().enumerate().filter_map(|(n, asked)| Some(((!running.contains(&asked.id), of != Some(asked.id), asked.since.1), n, asked.wants(&what)?)));
        let whose = wants.min().map(|(_, n, nth)| (n, nth));
        if effect == Effect::Acts && !is_on_drive {
            breaks("whatever acts leaves once the drive has what led to it", kind, format!("{what:?} leaves before that"));
        }
        if effect > Effect::Looks {
            self.just_left.push(what.clone());
        }
        let Some((n, nth)) = whose else {
            if self.is_a_program_of_ours(&what) {
                return;
            }
            if let Some(at) = self.expected.iter().position(|does| does.is(&what)) {
                if effect == Effect::Acts {
                    self.expected.remove(at);
                }
                return;
            }
            let whose = self.book.iter().find_map(|asked| Some((asked, asked.why_not(&what)?)));
            match whose {
                Some((asked, rule)) => breaks(rule, kind, format!("{what:?} leaves, and it is of {asked}: {rule}")),
                None if effect > Effect::Looks => breaks("whatever acts is somebody's", kind, format!("{what:?} leaves, and nobody wants it")),
                None => return,
            }
        };
        let asked = &self.book[n];
        if matches!(asked.does[nth].what, What::Acts(_) | What::Runs(_) | What::File { .. }) {
            if effect == Effect::Looks {
                breaks("whatever acts says so", kind, format!("{what:?} leaves as if it only looked"));
            }
            if !running.contains(&asked.id) {
                breaks("the store knows that it runs before anything of it acts", kind, format!("{what:?} leaves, and the store doesn't have {asked}"));
            }
        }
        asked.begins(nth, &self.store).unwrap_or_else(|breach| std::panic::panic_any(breach));
        self.book[n].notes(Was::Left(nth));
        self.moves += 1;
        self.book[n].since = (when, self.moves);
        self.out.insert(at, Out { n, nth, time: self.book[n].times() });
    }
    /// The core ends a program that the holder ran once: whatever became of the holder, nobody else's is ended.
    fn is_a_program_of_ours(&self, what: &Leaves) -> bool {
        let ends = |it: &Ran| *what == Leaves::Job(format!("End({:?})", it.id()));
        self.desk.there.0.borrow().holder.ran.iter().any(ends)
    }
    fn commit(&mut self, changes: Vec<Change>, stored: bool) {
        if self.is_loud {
            println!("    {} {}", if stored { "stored:" } else { "can't be stored:" }, changes.iter().map(|it| format!("{} {}", it.table, it.key)).collect::<Vec<_>>().join(", "));
        }
        // Whose word is in it, and whether that is only that nobody can tell any more.
        let mut says = BTreeMap::new();
        for change in &changes {
            let own = |id: RequestId| self.ids.get(&id).copied();
            let read = |text: &str| serde_json::from_str::<Value>(text).expect("JSON");
            match change.table {
                "requests" => {
                    let n = own(serde_json::from_str(&change.key).expect("a request's id"));
                    n.into_iter().for_each(|n| _ = says.entry(n).and_modify(|it| *it |= change.row.is_some()).or_insert(change.row.is_some()));
                }
                "let_go" => {
                    let (client, up_to) = (read(&change.key), change.row.as_ref().map(|row| read(row)["up_to"].as_u64()));
                    let theirs = self.book.iter().enumerate().filter(|(_, asked)| Some(asked.id.client) == client.as_u64() && Some(Some(asked.id.seq.get())) <= up_to);
                    theirs.for_each(|(n, _)| _ = says.entry(n).or_insert(false));
                }
                _ => {}
            }
        }
        for n in std::mem::take(&mut self.owed).into_iter().filter(|n| !says.contains_key(n)) {
            self.book[n].notes(Was::NotOwed);
        }
        for (n, has_word) in &says {
            let asked = &mut self.book[*n];
            if stored {
                asked.notes(Was::Written);
            } else {
                // (the same is tried again and again)
                let was = if *has_word { Was::NotWritten } else { Was::NotLetGo };
                if !asked.owes(&was) {
                    asked.notes(was);
                }
                self.owed.insert(*n);
            }
        }
        if !stored {
            return;
        }
        for change in changes {
            let at = (change.table.to_string(), change.key);
            let Some(row) = change.row else {
                self.gone.extend(self.store.remove(&at).map(|row| (at, row)));
                continue;
            };
            self.is_written(&at, &row, |n| says.contains_key(&n));
            self.store.insert(at, row);
        }
    }
    /// A row that a request was to write. If others change it too, it is of one that this commit speaks of.
    fn is_written(&mut self, at: &(String, String), row: &str, is_said: impl Fn(usize) -> bool) {
        let whose = self.rows.get(at).into_iter().flatten().copied();
        let whose = whose.filter(|(n, nth)| self.book[*n].does[*nth].fits(row));
        let whose = whose.filter(|(n, nth)| is_said(*n) || !matches!(self.book[*n].does[*nth].what, What::Row { shared: true, .. }));
        // (the same can have been asked twice)
        let Some((n, nth)) = whose.min_by_key(|(n, _)| (!is_said(*n), !self.book[*n].lives())) else { return };
        if !self.book[n].has_made(nth) {
            self.book[n].begins(nth, &self.store).unwrap_or_else(|breach| std::panic::panic_any(breach));
            self.book[n].notes(Was::Came(nth, true));
            self.book[n].since = self.moves();
        }
    }
    fn said(&mut self, link: LinkId, message: CoreMessage) {
        let (CoreMessage::Result(ResultMessage { id, serial, .. }) | CoreMessage::Finished(Finished { id, serial, .. })) = &message else { return };
        let (id, serial) = (*id, *serial);
        let Some(n) = self.ids.get(&id).copied() else { breaks("an answer is to something that was asked", "answer", format!("nobody asked {id}: {message:?}")) };
        self.last.insert(link, serial);
        if let Some(before) = self.told.get(&(id.client, serial)) {
            if *before != message {
                breaks("an answer that comes again is the same", "answer", format!("{serial:?} was {before:?}, and now it is {message:?}"));
            }
            return;
        }
        self.told.insert((id.client, serial), message.clone());
        let (is_result, answer) = match message {
            CoreMessage::Result(ResultMessage { result: Said::Final(Finally { answer }), .. }) => (true, Some(answer)),
            CoreMessage::Result(ResultMessage { result: Said::NeedsConfirmation(_), .. }) => {
                self.book[n].notes(Was::Asks);
                (true, None)
            }
            CoreMessage::Finished(Finished { answer, .. }) => (false, Some(answer)),
            _ => (true, None),
        };
        self.book[n].serial = Some(serial);
        self.book[n].is_told(is_result, answer.is_some()).unwrap_or_else(|breach| std::panic::panic_any(breach));
        if let Some(answer) = answer {
            self.is_over(n, &answer);
        }
        self.keeps_no_more(id.client, 0);
    }
    /// Somebody says how a request ended, and what that means for another one.
    fn is_over(&mut self, n: usize, answer: &Final) {
        let end = End::from(answer);
        // (if something of it was done before that, that is said instead)
        if matches!(end.code(), Some(ErrorCode::QueueFull | ErrorCode::Interrupted))
            && let Some(what) = self.has_too_many(n)
        {
            self.reached(what);
            self.book[n].reaches(ErrorCode::QueueFull);
        }
        let (is_done, is_first) = (matches!(end, End::Done(_)), self.is_said(n, Says::End(end)));
        match self.book[n].about.clone().filter(|_| is_first) {
            Some(About::Became(other)) if is_done => {
                let said = Says::from(&answer.clone().read::<RequestOutcome>().expect("an outcome"));
                self.reached(match said {
                    Says::Runs => "it still runs",
                    Says::NeverRan => "it never ran",
                    Says::NobodyKnows => "nobody knows",
                    Says::End(End::Done(_)) => "it was done",
                    Says::End(End::Refused(_)) => "it was refused",
                });
                self.is_said(other, said);
            }
            Some(About::Unwants(other, code)) if is_done => {
                self.reached(if code == ErrorCode::Declined { "the user said no" } else { "a request was cancelled" });
                if self.book[other].lives() {
                    self.book[other].notes(Was::Unwanted { by_rights: false });
                }
            }
            // (unless another one was accepted before)
            Some(About::Unwants(other, code)) if self.book[other].unwanted().is_none() => self.book[other].is_not(code),
            Some(About::Agrees(other, words)) if is_done => {
                self.reached("the user said yes");
                self.book[other].since = self.moves();
                self.book[other].is_agreed(words, &self.store);
            }
            _ => {}
        }
    }
    /// The one place that judges a word about a request, whoever says it. Whether it is the first one of its end.
    fn is_said(&mut self, n: usize, says: Says) -> bool {
        let asked = &mut self.book[n];
        asked.may(&says, &self.store).unwrap_or_else(|breach| std::panic::panic_any(breach));
        let was = match says {
            Says::End(_) if asked.end().is_some() => return false,
            Says::End(end) => Was::End(end),
            Says::NeverRan => Was::NeverRan,
            Says::NobodyKnows => Was::Unknown,
            Says::Runs => return false,
        };
        asked.notes(was);
        true
    }
    /// Its caller has as many questions open as they may, or its client as many requests: counted as the core counts them.
    fn has_too_many(&self, n: usize) -> Option<&'static str> {
        let Asked { who, id, .. } = &self.book[n];
        let others = |which: &dyn Fn(&Asked) -> bool| self.book.iter().filter(|asked| asked.id != *id && which(asked)).count();
        let is_user = matches!(self.people[*who].kind, Kind::Window | Kind::Browser);
        match () {
            () if !is_user && others(&|asked| asked.who == *who && asked.may_ask()) >= ASKS_PER_CALLER_MAX => Some("somebody had too many questions open"),
            () if others(&|asked| asked.id.client == id.client && asked.lives()) >= PENDING_PER_CLIENT_MAX => Some("a client had too many requests open"),
            () => None,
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
        match message {
            CoreMessage::Result(ResultMessage { id, result: Said::Final(Finally { answer }), .. }) | CoreMessage::Finished(Finished { id, answer, .. }) => {
                let n = self.ids[&id];
                // (unless they have sent it again since, and that has still to end)
                self.book[n].is_heard = !self.book[n].lives();
                if let (Some(About::Became(other)), Final::Ok(_)) = (&self.book[n].about, &answer) {
                    let other = *other;
                    let is_over = !matches!(answer.read::<RequestOutcome>().expect("an outcome"), RequestOutcomeReply::Running(_));
                    self.book[other].is_heard |= is_over && !self.book[other].lives();
                }
            }
            CoreMessage::Result(_) => {}
            CoreMessage::Call(call) => self.calls.push(Called { who, call: call.call }),
            other => self.heard.push((who, other)),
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
        let is_over = self.open().is_empty() && !self.book.iter().any(Asked::lives);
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
        for n in 0..self.book.len() {
            let asked = &self.book[n];
            assert!(!asked.awaits.0 || asked.is_alone, "{asked} has no result");
            if asked.about.is_none() {
                self.asks_what_became_of(n);
            }
        }
        assert!(self.open().is_empty(), "somebody asked what became of these, and heard nothing");
        for who in 0..3 {
            let n = self.next_request();
            self.asks(who, a_script("set last 1"), vec![Does::shared("probe", &"last", json!("1"))]);
            self.look();
            assert!(matches!(self.book[n].end(), Some(End::Done(_))), "{who} isn't served any more: {:?}", self.book[n].end());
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
                    Is::Away => 1,
                    Is::Over => 2,
                },
                it.reads as u8,
                it.level.map_or(9, |level| level as u8),
            ]
        });
        let whole = [self.calls.len(), self.jobs().len(), self.troubles.len(), self.desk.there.0.borrow().holder.unread()].map(|it| it as u8);
        let open = self.book.iter().filter(|asked| asked.lives()).flat_map(Asked::shape);
        people.chain(whole).chain(open).fold(0xcbf2_9ce4_8422_2325, |hash, byte| of(byte, hash))
    }
}
fn may(cx: &mut Cx<'_>, agent: u64, level: Level) {
    testing::may(cx, agent, level, (agent == 1).then_some(Reach::AllLocal));
}
#[cfg(test)]
mod tests;

/// All answers to a run of a client, in `Run::told`.
fn of_run(run: u64) -> RangeInclusive<(u64, Count)> {
    (run, Count::default())..=(run, Count::MAX)
}
