//! Whether the core does what it promises. It is told only facts, each when it happens: what somebody sent, and said that they
//! have; what left the core, what it stored and what it said; when a link was lost, and when the core ended. Nothing in it is
//! the core's word. (Only of two requests that want the very same does the core say which one it did something for, and which
//! one its question is about.)
//!
//! What a request may still do stands in `asked`, and what is stored, and so what may be said, in `store`. Here is all that
//! concerns more than one request: whose it is what leaves, what each answer means, and what is known of a client.
//!
//! **What left the core is never set back.** So nothing that acts leaves twice, and nobody is told that it never ran, whatever
//! became of the store.

mod asked;
mod store;
#[cfg(test)]
mod tests;

use std::collections::BTreeMap;

use deckhand_core::{
    engine::{
        io::Effect,
        testing::{At, Ends, Left, What as Leaves},
    },
    limits::{ANSWERS_KEPT_MAX, ASKS_PER_CALLER_MAX, CALL_WAIT, CLIENT_WAIT, PENDING_PER_CLIENT_MAX},
};
use deckhand_protocol::{
    command::desk::{RequestOutcome, RequestOutcomeReply},
    error::ErrorCode,
    hello::Again,
    id::RequestId,
    message::{CoreMessage, Final, Finally, Finished, ResultMessage, Said},
    number::Count,
};

pub use asked::{About, Asked, code};
pub use store::{Rows, Word};

use crate::{
    lane::What,
    run::{BROWSER, WINDOW},
};
use store::{Commit, Stored};

/// A rule that was broken, and by what kind of thing: the same two are the same mistake.
#[derive(Debug, Clone, PartialEq)]
pub struct Breach {
    pub rule: &'static str,
    pub about: &'static str,
    pub why: String,
}
pub fn breaks(rule: &'static str, about: &'static str, why: impl Into<String>) -> ! {
    std::panic::panic_any(Breach { rule, about, why: why.into() })
}

/// Why a record may go. The runs of a pull request need each of them once, or a rule that lets everything go would stay
/// unnoticed.
pub const LET_GO: [&str; 3] = ["a record went that its client has the end of", "a record went that nobody came for", "a record went that was one of too many"];

/// What is known of one run of a client.
#[derive(Default)]
struct Client {
    /// This core has let it in: it goes by what that one says it has.
    is_known: bool,
    /// Since when it has no link.
    away: Option<u64>,
    /// Up to which answer it has said that it has them, as this core counts.
    received: Count,
    /// The answers after that.
    said: BTreeMap<Count, CoreMessage>,
    /// It was away for too long. What it had asked for isn't wanted any more.
    is_forgotten: bool,
}
impl Client {
    fn is_away_too_long(&self, when: u64) -> bool {
        self.away.is_some_and(|since| when >= since + CLIENT_WAIT.as_millis() as u64)
    }
}

/// Which request's, as the how manieth thing that it does, and since the how manieth time that it began.
struct Out {
    n: usize,
    nth: usize,
    time: usize,
}

pub struct Judge {
    pub book: Vec<Asked>,
    ids: BTreeMap<RequestId, usize>,
    /// Which requests write a row, and as the how manieth thing that they do.
    rows: BTreeMap<(String, String), Vec<(usize, usize)>>,
    stored: Stored,
    /// The last commit that failed, if none was stored since.
    tried: Option<Commit>,
    /// Nothing was stored since the store was put back, or the power went.
    may_lack: bool,
    /// By the id of their run.
    clients: BTreeMap<u64, Client>,
    /// What has left for a request, and isn't over.
    out: BTreeMap<At, Out>,
    /// How many things have left, or come back.
    moves: u64,
    /// Why anybody's request may be refused just now.
    troubles: Vec<ErrorCode>,
    pub reached: BTreeMap<String, u64>,
}

impl Judge {
    pub fn new(rows: Rows) -> Self {
        let (book, ids, its_rows, tried, may_lack, clients, out, moves, troubles, reached) = Default::default();
        Self { book, ids, rows: its_rows, stored: Stored::of(rows), tried, may_lack, clients, out, moves, troubles, reached }
    }
    pub fn reached(&mut self, what: impl Into<String>) {
        *self.reached.entry(what.into()).or_default() += 1;
    }
    /// Now, and which thing of all that have happened this is.
    fn moves(&mut self, when: u64) -> (u64, u64) {
        self.moves += 1;
        (when, self.moves)
    }
    pub fn of(&self, id: RequestId, about: &'static str) -> usize {
        self.ids.get(&id).copied().unwrap_or_else(|| breaks("whatever is said of a request is of one that was sent", about, format!("nobody asked {id}")))
    }
    /// A browser hears refusals without the folders in them.
    fn is_told_all(&self, n: usize) -> bool {
        self.book[n].who != BROWSER
    }
    fn live(&mut self, which: impl Fn(&Asked) -> bool) -> impl Iterator<Item = &mut Asked> {
        self.book.iter_mut().filter(move |asked| asked.lives() && which(asked))
    }

    // ---- what is sent
    /// For the first time.
    pub fn asks(&mut self, asked: Asked) -> usize {
        let n = self.book.len();
        asked.writes().for_each(|(nth, at)| self.rows.entry(at).or_default().push((n, nth)));
        assert!(self.ids.insert(asked.id, n).is_none(), "{asked} has an id of its own");
        self.book.push(asked);
        n
    }
    /// It is on its way. That can begin it, if it may never have run. `refusals`: what this client can always hear.
    pub fn is_sent(&mut self, n: usize, when: u64, refusals: &[ErrorCode]) {
        let since = self.moves(when);
        let (is_new, about) = (self.book[n].times == 0, self.book[n].about.clone());
        if let Some(About::Unwants(other, code)) = about {
            self.book[other].reaches(code);
        }
        // (what is over can't be cancelled, and a question is answered once. This can be the second time that it is sent.)
        let is_there = about.is_none_or(|about| match about {
            About::Became(_) => true,
            About::Unwants(other, ErrorCode::Cancelled) => self.book[other].surely_lives(),
            About::Unwants(other, _) | About::Agrees(other, _) => is_new && self.book[other].surely_lives() && self.book[other].may_ask(),
        });
        let may_begin = !self.book[n].surely_lives() && self.words(n).contains(&Word::NeverRan);
        let asked = &mut self.book[n];
        if !asked.surely_lives() {
            // (one whose client was forgotten can still be at its work: then its end is the only answer)
            asked.awaits = (true, asked.lives());
        }
        if may_begin {
            asked.begins_anew(since);
            self.troubles.iter().for_each(|code| asked.may_be(*code));
        }
        refusals.iter().for_each(|code| asked.reaches(*code));
        if !is_there {
            [ErrorCode::NotFound, ErrorCode::AlreadyAnswered].into_iter().for_each(|code| asked.reaches(code));
        }
        // (the same twice is one question, for the one that comes to it later)
        let (who, command) = (self.book[n].who, self.book[n].command.clone());
        let same: Vec<_> = (0..self.book.len()).filter(|n| self.book[*n].who == who && self.book[*n].may_ask() && self.book[*n].command == command).collect();
        if same.len() > 1 {
            same.into_iter().for_each(|n| self.book[n].reaches(ErrorCode::Cancelled));
        }
    }
    /// It is sent again, and the question that it answers is by now about another request, which asked for the same.
    pub fn is_about(&mut self, n: usize, of: RequestId) {
        let now = self.of(of, "question");
        if let Some(About::Agrees(other, _) | About::Unwants(other, _)) = &mut self.book[n].about {
            *other = now;
        }
    }
    /// Whatever they have asked for and that isn't over can be refused with one of these.
    pub fn may_hear(&mut self, who: usize, refusals: &[ErrorCode]) {
        self.live(|asked| asked.who == who).for_each(|asked| refusals.iter().for_each(|code| asked.reaches(*code)));
    }
    /// Whoever asked may do nothing any more, so nothing that still comes counts.
    pub fn loses_its_rights(&mut self, who: usize) {
        self.live(|asked| asked.who == who).for_each(|asked| asked.is_unwanted(true));
    }
    /// From now on everybody's request can be refused with this, those that aren't over included.
    pub fn trouble(&mut self, code: ErrorCode) {
        if !self.troubles.contains(&code) {
            self.troubles.push(code);
        }
        self.live(|_| true).for_each(|asked| asked.may_be(code));
    }
    /// It is over: requests that come after this can't, nor those that go on.
    pub fn no_trouble(&mut self, code: ErrorCode) {
        self.troubles.retain(|it| *it != code);
        self.live(|_| true).for_each(|asked| asked.is_not(code));
    }

    // ---- clients, and the time
    /// A client says that it has all answers up to this one, in a message or with its hello.
    pub fn has(&mut self, run: u64, received: Count) {
        // (another core counted otherwise)
        if let Some(client) = self.clients.get_mut(&run).filter(|client| client.is_known) {
            client.received = client.received.max(received);
            client.said.retain(|serial, _| *serial > received);
        }
    }
    /// Its link is lost. `by_them`: they have ended, and what waits for somebody else ends with it. (Only a call leaves
    /// something to see that by.)
    pub fn goes(&mut self, run: u64, when: u64, by_them: bool) {
        self.clients.entry(run).or_default().away = Some(when);
        for asked in self.book.iter_mut().filter(|asked| asked.id.client == run) {
            asked.is_alone(true);
            if by_them && asked.lives() {
                asked.reaches(ErrorCode::Cancelled);
                if asked.waits_for(|what| matches!(what, What::Acts(Leaves::Call(_)) | What::Looks(Leaves::Call(_)))) {
                    asked.is_unwanted(false);
                }
            }
        }
    }
    pub fn window_goes(&mut self) {
        self.out.retain(|at, _| !matches!(at, At::Client(_)));
        self.trouble(ErrorCode::NoWindow);
        self.live(|_| true).for_each(|asked| asked.may_be(ErrorCode::Gone));
    }
    /// It was let in: this is what its welcome says, and `came` are the numbers of the answers behind it. What it says is what
    /// comes: every answer after `after` and up to `up_to`. Between the last one that the client has and those some are missing
    /// only if as many as are kept come after them.
    pub fn comes(&mut self, run: u64, received: Count, again: Option<Again>, came: &[Count]) {
        let last = self.clients.get(&run).and_then(|client| client.said.keys().next_back().copied()).unwrap_or_default();
        if let Some(again) = again {
            let all: Vec<_> = (again.after.get() + 1..=again.up_to.get().max(last.get())).collect();
            let is_whole = came.iter().map(|it| it.get()).eq(all) && again.after >= received;
            let is_full = again.after == received || again.up_to.get() - again.after.get() >= ANSWERS_KEPT_MAX as u64;
            if !is_whole || !is_full {
                breaks("a welcome says which answers come again, and they do", "welcome", format!("{again:?} for whoever has {received:?}, and {came:?} came of up to {last:?}"));
            }
        }
        let client = self.clients.entry(run).or_default();
        let is_missed = client.is_known && !client.is_forgotten && (!client.said.is_empty() || self.book.iter().any(|asked| asked.id.client == run && asked.lives()));
        match again {
            None if is_missed => breaks("whoever comes back within the hour finds all that is theirs", "welcome", format!("client {run} is welcomed as if nothing were known of it")),
            None => *client = Client::default(),
            Some(_) if !client.is_known || client.is_forgotten => breaks("a client goes on only with the core that knows it", "welcome", format!("client {run} is told {again:?}")),
            Some(_) => {}
        }
        (client.is_known, client.away) = (true, None);
        for asked in self.book.iter_mut().filter(|asked| asked.id.client == run) {
            // (what it had no answer to at all never came there)
            asked.is_alone(again.is_none() || asked.awaits.0);
        }
    }
    /// The time goes on until then. Whatever waits for something in the world by then, and doesn't get it, can be told that it
    /// was too late.
    pub fn waits(&mut self, until: u64) {
        for asked in self.live(|asked| asked.waits_for(|_| true) || asked.waits_for_a_worker()) {
            if until - asked.since().0 >= CALL_WAIT.as_millis() as u64 {
                asked.reaches(ErrorCode::Timeout);
            }
        }
    }
    /// It is that late now: nobody waits any longer for whoever was away for an hour.
    pub fn passes(&mut self, when: u64) {
        let gone: Vec<_> = self.clients.iter_mut().filter(|(_, client)| !client.is_forgotten && client.is_away_too_long(when)).collect();
        let mut runs = vec![];
        for (run, client) in gone {
            (client.is_forgotten, client.said) = (true, BTreeMap::new());
            runs.push(*run);
        }
        if !runs.is_empty() {
            self.reached("somebody was away for too long");
        }
        for asked in self.live(|asked| runs.contains(&asked.id.client)) {
            asked.reaches(ErrorCode::Cancelled);
            asked.is_unwanted(false);
        }
    }

    // ---- what leaves
    /// Whatever does something is wanted by a request that hasn't had it yet. It leaves only from a store that the drive has,
    /// and that says that its request runs. `false`: no request wants it.
    pub fn left(&mut self, left: &Left) -> bool {
        self.passes(left.when);
        let Left { what, effect, .. } = left;
        let kind = match what {
            Leaves::Call(_) => "call",
            Leaves::Save(_) => "save",
            Leaves::Start(_) => "start",
            Leaves::Job(_) => "job",
        };
        if *effect == Effect::Acts && !left.is_on_drive {
            breaks("whatever acts leaves once the drive has what led to it", kind, format!("{what:?} leaves before that"));
        }
        // (of two that want the same it is one that is known to run, and then the one that the core says, or that has waited longer)
        let wants = self.book.iter().enumerate().filter_map(|(n, asked)| Some(((!self.is_known_to_run(n), left.of != Some(asked.id), asked.since().1), n, asked.wants(what)?)));
        let Some((_, n, nth)) = wants.min() else {
            if let Some((asked, rule)) = self.book.iter().find_map(|asked| Some((asked, asked.why_not(what)?))) {
                breaks(rule, kind, format!("{what:?} leaves, and it is of {}", asked.breach(rule, kind).why));
            }
            return false;
        };
        let asked = &self.book[n];
        let does = &asked.does[nth];
        if matches!(does.what, What::Acts(_) | What::Runs(_) | What::File { .. }) {
            if *effect == Effect::Looks {
                breaks("whatever acts says so", kind, format!("{what:?} leaves as if it only looked"));
            }
            // (what it began beside itself can leave when it is over: that was stored when it began)
            if !does.beside && !self.is_known_to_run(n) {
                breaks("the store knows that it runs before anything of it acts", kind, format!("{what:?} leaves, and the store doesn't have {asked}"));
            }
        }
        asked.begins(nth, &self.view()).unwrap_or_else(|breach| std::panic::panic_any(breach));
        let since = self.moves(left.when);
        self.book[n].leaves(nth, since);
        self.out.insert(left.at, Out { n, nth, time: self.book[n].times });
        true
    }
    /// What has left, and isn't over.
    pub fn is_out(&self) -> impl Iterator<Item = At> {
        self.out.keys().copied()
    }
    /// It is over. `is_done`: all of it was done. Of a file: whether it is as it was to be. `in_time`: the core hadn't given it
    /// up. Whose it was, if they still wait for it.
    pub fn came(&mut self, at: At, when: u64, in_time: bool, is_done: impl FnOnce(&What) -> bool) -> Option<usize> {
        let Out { n, nth, time } = self.out.remove(&at)?;
        let since = self.moves(when);
        let asked = &mut self.book[n];
        if asked.times != time {
            // (only a look: it was given up, and the same was asked anew)
            return None;
        }
        let is_done = is_done(&asked.does[nth].what);
        asked.came(nth, is_done, since);
        // (something else that it waits for can be out, and late. What it began beside itself it doesn't wait for)
        if in_time && !self.out.values().any(|out| (out.n, out.time) == (n, time) && !asked.does[out.nth].beside) {
            asked.is_not(ErrorCode::Timeout);
        }
        Some(n)
    }

    // ---- what is said
    /// To whoever sent it. The same answer can come again on each link.
    pub fn said(&mut self, message: &CoreMessage) {
        let (CoreMessage::Result(ResultMessage { id, serial, .. }) | CoreMessage::Finished(Finished { id, serial, .. })) = message else { return };
        let (id, serial) = (*id, *serial);
        let n = self.of(id, "answer");
        let said = &mut self.clients.entry(id.client).or_default().said;
        if let Some(before) = said.get(&serial) {
            if before != message {
                breaks("an answer that comes again is the same", "answer", format!("{serial:?} was {before:?}, and now it is {message:?}"));
            }
            return;
        }
        said.insert(serial, message.clone());
        let (is_result, answer) = match message {
            CoreMessage::Result(ResultMessage { result: Said::Final(Finally { answer }), .. }) => (true, Some(answer)),
            CoreMessage::Finished(Finished { answer, .. }) => (false, Some(answer)),
            CoreMessage::Result(ResultMessage { result, .. }) => {
                let is_asked = matches!(result, Said::NeedsConfirmation(_));
                if is_asked && self.is_known_to_run(n) {
                    breaks("nothing of it runs before the user has said yes", "question", format!("the store says that {} runs", self.book[n]));
                }
                (true, None)
            }
            _ => unreachable!("one of the two"),
        };
        self.book[n].is_told(is_result, answer.is_some()).unwrap_or_else(|breach| std::panic::panic_any(breach));
        if let Some(answer) = answer {
            self.is_answered(n, answer);
            self.book[n].serial = Some(serial);
        }
    }
    /// Its end is said: what the store has of it, or what this core owes the store. Only if nothing was done, it is written
    /// nowhere.
    fn is_answered(&mut self, n: usize, answer: &Final) {
        if !self.book[n].lives() {
            let words = self.words(n);
            // (what they heard before is heard again just so, also without the folders)
            let is_the_same = self.book[n].serial.is_none() || self.book[n].end.as_ref().is_none_or(|before| code(before) != code(answer) || before == answer);
            let is_right = |word: &Word| word.is_answer(answer, self.is_told_all(n)) && (is_the_same || !matches!(word, Word::Over(_)));
            if !words.iter().any(is_right) {
                self.says_wrongly(n, "what is said of its end is what is known of it", format!("{answer:?}, and it is {words:?}"));
            }
            self.book[n].end = Some(answer.clone());
            return;
        }
        self.may_be_too_many(n, code(answer));
        if !self.has_stored(n, answer) {
            // (of a row that others write, too, nobody can tell: it can have been like that before)
            let does_to_another = code(answer).is_none() && matches!(self.book[n].about, Some(About::Unwants(..) | About::Agrees(..)));
            if self.book[n].did() || does_to_another || self.is_known_to_run(n) {
                self.says_wrongly(n, "what did something is stored before its end is said", format!("{answer:?}"));
            }
            if let Err(rule) = self.book[n].may_end(answer, &self.view()) {
                self.says_wrongly(n, rule, format!("{answer:?}"));
            }
        }
        self.ends(n, answer.clone());
    }
    fn says_wrongly(&self, n: usize, rule: &'static str, said: String) -> ! {
        let breach = self.book[n].breach(rule, "answer");
        breaks(rule, "answer", format!("{said}, of {}", breach.why))
    }
    /// It is over, and so somebody says or has stored it: what that means for another one.
    fn ends(&mut self, n: usize, end: Final) {
        let is_done = code(&end).is_none();
        if matches!(code(&end), Some(ErrorCode::QueueFull | ErrorCode::Interrupted))
            && let Some(what) = self.has_too_many(n)
        {
            self.reached(what);
        }
        self.book[n].ends(end.clone());
        match self.book[n].about.clone() {
            Some(About::Became(other)) if is_done => self.became(n, other, &end.read::<RequestOutcome>().expect("an outcome")),
            Some(About::Unwants(other, code)) if is_done => {
                self.reached(if code == ErrorCode::Declined { "the user said no" } else { "a request was cancelled" });
                self.book[other].is_unwanted(false);
            }
            // (unless another one was accepted before)
            Some(About::Unwants(other, code)) if !self.book[other].unwanted() => self.book[other].is_not(code),
            Some(About::Agrees(other, words)) if is_done => {
                self.reached("the user said yes");
                let since = self.moves(self.book[other].since().0);
                self.book[other].moves(since);
                let view = store::View::of(&self.stored);
                self.book[other].is_agreed(words, &view);
            }
            _ => {}
        }
    }
    /// Somebody asked what became of it.
    fn became(&mut self, n: usize, other: usize, said: &RequestOutcomeReply) {
        self.reached(match said {
            RequestOutcomeReply::Running(_) => "it still runs",
            RequestOutcomeReply::NotRun(_) => "it never ran",
            RequestOutcomeReply::Unknown(_) => "nobody knows",
            RequestOutcomeReply::Done(_) => "it was done",
            RequestOutcomeReply::Refused(_) => "it was refused",
        });
        let (words, is_whole) = (self.words(other), self.is_told_all(n));
        let is_said = |word: &Word| word.is_outcome(self.book[other].command.name(), said, is_whole);
        match words.iter().find(|word| is_said(word)) {
            None => self.says_wrongly(other, "what is said of a request is what is known of it", format!("{said:?}, and it is {words:?}")),
            Some(Word::Runs) => {}
            // (it has ended without a word, for its client was away)
            Some(Word::Over(end)) if self.book[other].lives() => self.ends(other, end.clone()),
            Some(_) => self.book[other].is_over(),
        }
    }
    /// If it is refused for that, it has a reason now: its caller has as many questions open as they may, or its client as many
    /// requests.
    fn may_be_too_many(&mut self, n: usize, code: Option<ErrorCode>) {
        if matches!(code, Some(ErrorCode::QueueFull | ErrorCode::Interrupted)) && self.has_too_many(n).is_some() {
            self.book[n].reaches(ErrorCode::QueueFull);
        }
    }
    fn has_too_many(&self, n: usize) -> Option<&'static str> {
        let Asked { who, id, .. } = &self.book[n];
        let others = |which: &dyn Fn(&Asked) -> bool| self.book.iter().filter(|asked| asked.id != *id && which(asked)).count();
        match () {
            () if ![WINDOW, BROWSER].contains(who) && others(&|asked| asked.who == *who && asked.may_ask()) >= ASKS_PER_CALLER_MAX => Some("somebody had too many questions open"),
            () if others(&|asked| asked.id.client == id.client && asked.lives()) >= PENDING_PER_CLIENT_MAX => Some("a client had too many requests open"),
            () => None,
        }
    }

    /// How everything stands, without names: for the count of different situations.
    pub fn shape(&self) -> impl Iterator<Item = u8> {
        let open = self.book.iter().filter(|asked| asked.lives()).flat_map(Asked::shape);
        [self.troubles.len() as u8, u8::from(self.tried.is_some())].into_iter().chain(open)
    }

    // ---- the core ends
    /// The next one reads this store, and knows nobody who comes back. `runs`: of the clients that are there or can come.
    pub fn core_ends(&mut self, how: Ends, next: Rows, when: u64, runs: impl IntoIterator<Item = u64>) {
        self.may_lack |= how != Ends::Killed;
        (self.stored, self.tried, self.out) = (Stored::of(next), None, BTreeMap::new());
        self.book.iter_mut().for_each(Asked::core_ends);
        let away = || Client { away: Some(when), ..Client::default() };
        self.clients = self.book.iter().map(|asked| asked.id.client).chain(runs).map(|run| (run, away())).collect();
    }
}
