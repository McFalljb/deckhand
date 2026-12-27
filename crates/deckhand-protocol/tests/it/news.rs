//! What an agent is told reaches it once by one way, whatever breaks (docs/plans/rust-core-rewrite.md §3.14 D). Every
//! order of what can happen up to a length, with somebody at the other end who keeps count.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use deckhand_protocol::{
    agent::{News, NewsItem, TaskRow, WaitFor},
    command::agents::WaitReply,
    error::{ErrorCode, Refusal},
    id::RequestId,
    news::{Closed, Closing, Is, LAST_MAX, NeverGiven, Piece, Pieces, Queue, Says, WAITING_MAX},
    number::Count,
    text::Wall,
};
use serde_json::{Value, json};

fn item(news: Value) -> NewsItem {
    serde_json::from_value(news).unwrap()
}
fn time() -> NewsItem {
    item(json!({ "kind": "time" }))
}
fn mail(expects_reply: bool) -> NewsItem {
    item(json!({ "kind": "mail", "mail": "mail_1", "from": { "agent": "agt_2", "harness": "pi", "title": "a" }, "text": "b", "expects_reply": expects_reply }))
}
/// What a `wait` is for. (About as long as the others: `TWO`.)
fn wanted() -> NewsItem {
    item(json!({ "kind": "reply", "mail": "mail_1", "from": "agt_2", "text": "c".repeat(70) }))
}
fn runs() -> Vec<TaskRow> {
    vec![serde_json::from_value(json!({ "task": "task_1", "kind": "command", "title": "a build", "started": 0 })).unwrap()]
}
fn request(n: u8) -> RequestId {
    format!("req_{:016x}_{:016x}_{n}", 1, 1).parse().unwrap()
}
/// Which `wait` was closed, by a refusal that says why.
fn closed(closed: Option<Closed>, why: &str) -> Option<RequestId> {
    closed.map(|closed| {
        let refusal = Refusal::from(closed);
        assert_eq!((refusal.code(), refusal.message()), (ErrorCode::Cancelled, why));
        closed.0
    })
}
fn numbers(news: &[News]) -> Vec<u64> {
    news.iter().map(|news| news.seq.get()).collect()
}

/// As a store has them. Of some this build knows only that there is a row.
#[derive(Debug, Clone, Default)]
struct Store {
    all: BTreeMap<Count, Piece>,
    unread: BTreeSet<Count>,
    /// What the run before couldn't read, as the store has it.
    missed: BTreeSet<Count>,
}
impl Pieces for Store {
    fn all(&self) -> impl DoubleEndedIterator<Item = &Piece> + Clone {
        self.all.values().filter(|piece| !self.unread.contains(&piece.news.seq))
    }
    fn put(&mut self, piece: Piece) {
        assert!(!self.unread.contains(&piece.news.seq), "written over a row that nobody can read");
        self.all.insert(piece.news.seq, piece);
    }
    fn take(&mut self, seq: Count) -> Option<Piece> {
        self.all.remove(&seq)
    }
}

/// Who takes some along: one that is sent it, and another beside it.
type By = u8;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Step {
    /// Something that a `wait` is for, or something else. `quiet`: it begins nothing.
    Happens {
        is_for: bool,
        quiet: bool,
    },
    /// Somebody asks something, and waits for it. They say that it is quiet, which it never is.
    Asks,
    /// Whoever told the first thing that a `wait` is for takes it back.
    Withdraws,
    /// All that a `wait` is for was for where the agent was, and it is elsewhere now.
    Revokes,
    Turn(bool),
    /// The first request has room for everything, the second only for one piece. `comes`: something of what it is for can still happen.
    Waits {
        request: u8,
        comes: bool,
    },
    TimesOut(u8),
    /// The first or the second of its requests: the one that is open or not.
    Dropped(u8),
    NoticeGoes {
        by: By,
        room: usize,
    },
    Hook,
    /// Whoever could take it there is told that there is something, if they have to be.
    Offers,
    /// What was given last is shown, all of it or only the first, and that is said.
    Shown {
        part: bool,
    },
    /// Whoever was given some gives up. `shown`: they had shown it, and say so later.
    Breaks {
        shown: bool,
    },
    SaysLate,
    /// Its program ends, and another one goes on with the same conversation.
    Ends,
    /// Another conversation begins.
    Anew,
    /// Another run of the core. One that isn't `new` can't read the first that is held.
    Restarts {
        new: bool,
    },
}
const STEPS: &[Step] = &[
    Step::Happens { is_for: true, quiet: false },
    Step::Happens { is_for: false, quiet: false },
    Step::Happens { is_for: true, quiet: true },
    Step::Happens { is_for: false, quiet: true },
    Step::Asks,
    Step::Withdraws,
    Step::Revokes,
    Step::Turn(true),
    Step::Turn(false),
    Step::Waits { request: 1, comes: true },
    Step::Waits { request: 2, comes: true },
    Step::Waits { request: 1, comes: false },
    Step::TimesOut(1),
    Step::TimesOut(2),
    Step::Dropped(1),
    Step::Dropped(2),
    Step::NoticeGoes { by: SENT, room: ALL },
    Step::NoticeGoes { by: SENT, room: 0 },
    Step::NoticeGoes { by: SENT, room: TWO },
    Step::NoticeGoes { by: ANOTHER, room: ALL },
    Step::Hook,
    Step::Offers,
    Step::Shown { part: false },
    Step::Shown { part: true },
    Step::Breaks { shown: true },
    Step::Breaks { shown: false },
    Step::SaysLate,
    Step::Ends,
    Step::Anew,
    Step::Restarts { new: false },
    Step::Restarts { new: true },
];
/// What a full batch leaves behind takes more steps than there can be of all kinds.
const ABOUT_ROOMS: &[Step] = &[
    Step::Happens { is_for: false, quiet: false },
    Step::Happens { is_for: false, quiet: true },
    Step::Turn(false),
    Step::NoticeGoes { by: SENT, room: 0 },
    Step::NoticeGoes { by: SENT, room: TWO },
    Step::NoticeGoes { by: SENT, room: ALL },
    Step::Shown { part: false },
    Step::Shown { part: true },
];
const ALL: usize = 1 << 20;
/// Room for two, whatever they are.
const TWO: usize = 400;
const LATER: u64 = 5;
const SENT: By = 1;
const ANOTHER: By = 2;
const ITSELF: By = 3;
const HOOK: By = 4;
fn room(request: u8) -> usize {
    if request == 1 { ALL } else { 0 }
}

/// Something that the agent hasn't said yet that it saw. `at`: what it is, whatever number it gets.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Held {
    seq: u64,
    at: i64,
    is_for: bool,
    quiet: bool,
    asks: bool,
    given: bool,
    unread: bool,
    /// The run before couldn't read it.
    missed: bool,
    /// It was given before it got the number it has.
    was_given: bool,
}
/// What is true, as whoever reads it keeps it beside the queue.
#[derive(Debug, Clone, Default)]
struct Truth {
    last: u64,
    held: Vec<Held>,
    /// The last ones that it said it saw, and whether a `wait` is for them.
    said: Vec<(u64, bool)>,
    /// Who takes some to it now, from which on and up to which.
    goes: Option<(By, u64, u64)>,
    /// What there was when something that begins a turn last went, if no turn has begun or ended since: whoever has that says that it was
    /// shown, and then the rest goes.
    knew: u64,
    /// Who gave up, and had shown it.
    late: Option<(By, u64)>,
    /// Up to where somebody was told that there is something, and whether they have to wait.
    knows: Option<u64>,
    rests: bool,
    turn: bool,
    /// Which request, whether anything can come, and what there was when it was opened.
    waits: Option<(u8, bool, u64)>,
}

impl Truth {
    fn there(&self) -> impl DoubleEndedIterator<Item = &Held> {
        self.held.iter().filter(|held| !held.unread)
    }
    fn is_over(&self) -> bool {
        self.waits.is_some_and(|(_, comes, after)| !comes || self.there().any(|held| held.is_for || held.asks || !held.quiet && held.seq <= after))
    }
    /// Up to which one all is on its way.
    fn sent(&self) -> u64 {
        self.goes.map_or(0, |(.., upto)| upto)
    }
    /// Something that begins a turn isn't on its way, and could go. `by`: over which link. Nobody else has a batch then.
    fn can_go(&self, by: Option<By>) -> bool {
        self.begins_one_after(by, self.sent())
    }
    /// And nothing that begins one is on its way before it. So nobody would come and ask for it.
    fn has_to_go(&self, by: By) -> bool {
        self.begins_one_after(Some(by), self.goes.map_or(0, |_| self.sent().max(self.knew)))
    }
    fn begins_one_after(&self, by: Option<By>, after: u64) -> bool {
        let is_free = self.goes.is_none_or(|(owner, ..)| Some(owner) == by);
        is_free && !self.turn && self.waits.is_none() && self.there().any(|held| !held.quiet && held.seq > after)
    }
    /// It is given these: the oldest that it holds, as many as there is room for, and the very batch that is on its way.
    fn takes(&mut self, by: By, news: &[News], room: usize, path: &[Step]) {
        self.takes_upto(by, news, room, self.goes.map_or(self.last, |(.., upto)| upto), path);
    }
    fn takes_upto(&mut self, by: By, news: &[News], room: usize, upto: u64, path: &[Step]) {
        let sent = self.sent();
        let from = |after: u64| -> Vec<Held> {
            let there = self.there().filter(|held| after < held.seq && held.seq <= upto);
            there
                .take(if room == 0 {
                    1
                } else if room == TWO {
                    2
                } else {
                    usize::MAX
                })
                .copied()
                .collect()
        };
        // (nobody is sent only what they have, if there is more)
        let has_it_all = |there: &Vec<Held>| there.last().is_some_and(|last| last.seq <= sent);
        let there = Some(from(0)).filter(|there| !has_it_all(there) || from(sent).is_empty()).unwrap_or_else(|| from(sent));
        assert_eq!(news.iter().map(|it| (it.seq.get(), it.at.ms())).collect::<Vec<_>>(), there.iter().map(|held| (held.seq, held.at)).collect::<Vec<_>>(), "{path:?}");
        assert!(news.iter().zip(&there).all(|(news, held)| news.quiet == held.quiet.then_some(true)), "{path:?}");
        if there.iter().any(|held| !held.quiet && held.seq > sent) {
            self.knew = self.last;
        }
        if let (Some(first), Some(last)) = (there.first(), there.last()) {
            (self.goes, self.knows, self.rests) = (Some((by, first.seq, last.seq)), None, false);
            self.held.iter_mut().filter(|held| !held.unread && held.seq <= last.seq).for_each(|held| held.given = true);
        }
    }
    fn answers(&mut self, reply: &WaitReply, says: &Says, path: &[Step]) {
        let (request, comes, _) = self.waits.take().expect("it is open");
        let was_there = self.there().count();
        self.takes(ITSELF, &reply.news, room(request), path);
        assert_eq!(reply.timed_out, (!says.is_over).then_some(true), "{path:?}");
        assert_eq!(reply.news.is_empty(), was_there == 0, "{path:?}: it said nothing, and there was something");
        assert_eq!(reply.more, (was_there > reply.news.len()).then_some(true), "{path:?}");
        let last = if request == 1 { self.said.iter().map(|(seq, _)| *seq).collect() } else { vec![] };
        assert_eq!(reply.last.as_deref().map(numbers), (reply.news.is_empty() && (says.running.is_empty() || !comes)).then_some(last), "{path:?}");
        let all = if request == 1 { says.running.len() } else { 0 };
        assert_eq!((reply.running.len(), reply.more_running.unwrap_or_default() as usize), (all, says.running.len() - all), "{path:?}");
    }
    /// Everything given up to there. Whether that was any.
    fn sees(&mut self, by: By, upto: u64) {
        let seen: Vec<_> = self.held.extract_if(.., |held| !held.unread && held.seq <= upto).map(|held| (held.seq, held.is_for)).collect();
        self.goes = self.goes.filter(|(owner, from, goes)| *goes > upto && (*owner != by || *from > upto));
        self.rests &= seen.is_empty();
        self.said.extend(seen);
        self.said.drain(..self.said.len().saturating_sub(LAST_MAX));
    }
}

struct Now<'a> {
    queue: &'a mut Queue<By>,
    store: &'a mut Store,
    truth: &'a mut Truth,
    running: &'a [TaskRow],
    path: &'a [Step],
}
impl Now<'_> {
    fn answers(&mut self, id: u8) -> Option<(WaitReply, Says)> {
        let (comes, is_over) = (self.truth.waits.is_some_and(|(_, comes, _)| comes), self.truth.is_over());
        let says = Says { running: self.running.to_vec(), comes, is_over };
        self.queue.answer(self.store, ITSELF, request(id), says.clone(), room(id)).map(|reply| (reply, says))
    }
    fn tells(&mut self, news: NewsItem, held: Held, quiet: bool) {
        let truth = &mut *self.truth;
        truth.last += 1;
        truth.held.push(Held { seq: truth.last, at: truth.last as i64, ..held });
        assert_eq!(self.queue.happened(self.store, Wall::at(truth.last as i64), news, quiet).get(), truth.last);
    }
    /// One more step. What was reached by it is counted.
    fn goes(&mut self, step: Step, count: &mut impl FnMut(&'static str)) {
        let path = self.path;
        let new = Held { seq: 0, at: 0, is_for: false, quiet: false, asks: false, given: false, unread: false, missed: false, was_given: false };
        match step {
            Step::Happens { is_for, quiet } => {
                count(if quiet && self.truth.waits.is_some() && !is_for { "something quiet lets it wait" } else { "something happens" });
                self.tells(if is_for { wanted() } else { mail(false) }, Held { is_for, quiet, ..new }, quiet);
            }
            Step::Asks => self.tells(mail(true), Held { asks: true, ..new }, true),
            Step::Withdraws => {
                let held = self.truth.held.iter().position(|held| held.is_for && !held.unread && !held.given && !held.was_given);
                let is_there = self.truth.there().any(|held| held.is_for);
                assert_eq!(self.queue.withdraw(self.store, |news| *news == wanted()).is_some(), held.is_some(), "{path:?}");
                count(if held.is_some() {
                    "taken back"
                } else if is_there {
                    "too late to take it back"
                } else {
                    "nothing to take back"
                });
                held.map(|at| self.truth.held.remove(at));
            }
            Step::Revokes => {
                let gone: Vec<_> = self.truth.held.extract_if(.., |held| held.is_for && !held.unread).collect();
                let said: Vec<_> = self.truth.said.extract_if(.., |(_, is_for)| *is_for).map(|(seq, _)| seq).collect();
                let came: Vec<_> = self.queue.revoke(self.store, |news| *news == wanted()).into_iter().map(|piece| (piece.news.seq.get(), piece.is)).collect();
                let wants = said.into_iter().map(|seq| (seq, Is::Shown)).chain(gone.iter().map(|held| (held.seq, if held.given { Is::Given } else { Is::Waits })));
                assert_eq!(came, wants.collect::<Vec<_>>(), "{path:?}: each comes back as it was");
                if gone.iter().any(|held| held.given)
                    && let Some((by, from, upto)) = self.truth.goes
                {
                    let left: Vec<_> = self.truth.there().filter(|held| held.given && (from..=upto).contains(&held.seq)).map(|held| held.seq).collect();
                    self.truth.goes = left.first().zip(left.last()).map(|(first, last)| (by, *first, *last));
                    self.truth.knew = 0;
                    count(if left.is_empty() { "all that was on its way isn't for there any more" } else { "some that was on its way isn't for there any more" });
                }
            }
            Step::Turn(runs) => {
                self.queue.stirs();
                (self.truth.turn, self.truth.knows, self.truth.knew) = (runs, None, 0);
            }
            Step::Waits { request: id, comes } => {
                let before = self.truth.waits.replace((id, comes, self.truth.last)).map(|(before, ..)| before).filter(|before| *before != id);
                self.truth.knows = None;
                assert_eq!(closed(self.queue.open_wait(request(id)), "Another `wait` took its place."), before.map(request), "{path:?}: each is answered");
                if before.is_some() {
                    count("a wait takes the place of another");
                }
                if self.truth.is_over() {
                    count(if self.truth.goes.is_some() { "a wait gets the batch that is on its way" } else { "a wait is answered at once" });
                }
            }
            Step::TimesOut(id) => {
                let is_open = self.truth.waits.is_some_and(|(open, ..)| open == id);
                let reply = self.answers(id);
                assert_eq!(reply.is_some(), is_open, "{path:?}");
                if let Some((reply, says)) = reply {
                    count("a wait times out");
                    self.truth.answers(&reply, &says, path);
                }
            }
            Step::Dropped(id) => {
                assert_eq!(self.queue.wait_dropped(request(id)), self.truth.waits.is_some_and(|(open, ..)| open == id), "{path:?}");
                self.truth.waits = self.truth.waits.filter(|(open, ..)| *open != id);
            }
            Step::NoticeGoes { by, room } => {
                let notice = self.queue.notice(self.store, self.truth.turn, by, room);
                assert!(notice.is_none() || self.truth.can_go(Some(by)), "{path:?}: it is woken by what it was woken by before, or by nothing");
                assert!(notice.is_some() || !self.truth.has_to_go(by), "{path:?}: something that begins a turn stays, and nobody would come for it");
                if let Some(news) = notice {
                    if self.truth.goes.is_some() {
                        count("what nobody confirmed goes once more, with something newer");
                    }
                    count(if news.len() < self.truth.there().count() { "a notice goes with what there is room for" } else { "a notice goes" });
                    self.truth.takes_upto(by, &news, room, self.truth.last, path);
                }
            }
            Step::Offers => {
                let newest = self.truth.there().rfind(|held| !held.quiet).filter(|_| self.truth.can_go(None)).map(|held| held.seq);
                let wanted = newest.filter(|newest| self.truth.knows < Some(*newest)).map(|_| if self.truth.rests { LATER } else { 0 });
                assert_eq!(self.queue.is_to_be_offered(self.store.all(), self.truth.turn), wanted, "{path:?}");
                if let Some(at) = wanted {
                    count(if at > 0 { "after a failure it is offered later" } else { "it is offered" });
                    self.queue.offered();
                    (self.truth.knows, self.truth.rests) = (Some(self.truth.last), false);
                }
            }
            Step::Hook => {
                let Closing { closed: over, gives: news } = self.queue.for_hook(self.store, HOOK, ALL);
                assert_eq!(closed(over, "Its turn is over."), self.truth.waits.take().map(|(open, ..)| request(open)), "{path:?}: nobody listens to it any more");
                count(if over.is_some() { "a hook ends a wait" } else { "a hook" });
                self.truth.takes(HOOK, &news, ALL, path);
            }
            Step::Shown { part } => {
                let Some((by, _, upto)) = self.truth.goes else { return };
                let first = self.truth.there().next().expect("something is on its way").seq;
                let upto = if part { first } else { upto };
                self.queue.seen(self.store, &by, Count::new(upto).unwrap()).unwrap();
                self.truth.sees(by, upto);
                count(if self.truth.there().any(|held| held.given) { "a part is shown" } else { "shown" });
                // (unless that was of what went before something newer)
                assert!(self.truth.goes.is_none_or(|(_, from, _)| upto < from), "{path:?}");
            }
            Step::Breaks { shown } => {
                self.queue.broke(&0, LATER);
                if let Some((by, _, upto)) = self.truth.goes.take() {
                    self.queue.broke(&by, LATER);
                    (self.truth.rests, self.truth.late) = (true, shown.then_some((by, upto)));
                }
            }
            Step::SaysLate => {
                let Some((by, upto)) = self.truth.late.take() else { return };
                // (of another conversation it changes nothing)
                self.queue.seen(self.store, &by, Count::new(upto).unwrap()).unwrap();
                count(if self.truth.goes.is_some() { "an earlier one says that it was shown, while another takes it" } else { "somebody says late that it was shown" });
                self.truth.sees(by, upto);
            }
            Step::Ends => {
                let open = self.truth.waits.take().map(|(open, ..)| request(open));
                assert_eq!(closed(self.queue.program_ended(), "The agent that waited has ended."), open, "{path:?}");
                (self.truth.goes, self.truth.turn, self.truth.knows, self.truth.rests) = (None, false, None, false);
            }
            Step::Anew => {
                let open = self.truth.waits.take().map(|(open, ..)| request(open));
                assert_eq!(closed(self.queue.begins_anew(self.store), "Another conversation runs here now."), open, "{path:?}");
                count(if self.truth.held.is_empty() { "another conversation" } else { "another conversation, and something was left" });
                // (what this build can't read stays, for one that can)
                *self.truth = Truth { last: self.truth.last, turn: self.truth.turn, late: self.truth.late, held: vec![], ..Truth::default() };
            }
            Step::Restarts { new } => {
                let first = self.truth.held.first().map(|held| held.seq).filter(|_| !new);
                self.store.unread = first.into_iter().map(|seq| Count::new(seq).unwrap()).collect();
                self.truth.held.iter_mut().for_each(|held| held.unread = Some(held.seq) == first);
                if restarts(self.queue, self.store, self.truth) {
                    count("what nobody could read is told once somebody can");
                }
            }
        }
        assert_eq!(self.queue.waits(), self.truth.waits.map(|(open, ..)| request(open)), "{path:?}");
        let ends = self.queue.ends_wait(self.store.all(), |news| news.news == wanted());
        assert_eq!(ends || self.truth.waits.is_some_and(|(_, comes, _)| !comes), self.truth.is_over(), "{path:?}");
        if let Some((id, ..)) = self.truth.waits.filter(|_| self.truth.is_over()) {
            let (reply, says) = self.answers(id).expect("it is open");
            count("a wait ends");
            self.truth.answers(&reply, &says, path);
        }
    }
}
/// The next run of the core. Whether something got another number: the run before couldn't read it.
fn restarts(queue: &mut Queue<By>, store: &mut Store, truth: &mut Truth) -> bool {
    let (last, before) = queue.numbers();
    *queue = Queue::again(last, before, &store.missed.clone(), store);
    store.missed = store.unread.clone();
    (truth.goes, truth.knows, truth.rests, truth.waits) = (None, None, false, None);
    let mut late: Vec<_> = truth.held.extract_if(.., |held| held.missed && !held.unread).collect();
    for held in &mut late {
        truth.last += 1;
        held.was_given |= held.given;
        (held.seq, held.given) = (truth.last, false);
    }
    let any = !late.is_empty();
    truth.held.extend(late);
    truth.held.iter_mut().for_each(|held| held.missed = held.unread);
    any
}
/// Whatever has happened: a number that it was never given changes nothing, and a core that can read all of it tells everything that wasn't
/// shown, once and in the order in which it happened, but for what nobody could read until then.
fn nothing_is_lost(queue: &Queue<By>, store: &Store, truth: &Truth, path: &[Step]) {
    assert_eq!(queue.check(store.all()), Ok(()), "{path:?}");
    let (mut left, mut kept) = (queue.clone(), store.clone());
    for never in [Some(truth.last + 1), truth.there().find(|held| !held.given).map(|held| held.seq)].into_iter().flatten() {
        assert_eq!(left.seen(&mut kept, &SENT, Count::new(never).unwrap()), Err(NeverGiven), "{path:?}");
    }
    assert!(left == *queue && kept.all == store.all, "{path:?}");
    let mut truth = truth.clone();
    kept.unread.clear();
    truth.held.iter_mut().for_each(|held| held.unread = false);
    restarts(&mut left, &mut kept, &mut truth);
    assert_eq!(left.check(kept.all()), Ok(()), "{path:?}");
    let news = left.for_hook(&mut kept, HOOK, ALL).gives;
    truth.takes(HOOK, &news, ALL, path);
    assert_eq!(news.len(), truth.held.len(), "{path:?}: lost, or told again after it was seen");
}

/// Each order of so many `steps`, with so many things at a time that aren't shown. How often each thing was reached.
fn in_every_order(steps: &[Step], long: usize, held: usize) -> BTreeMap<&'static str, usize> {
    let mut counts = BTreeMap::new();
    let mut now = vec![(Queue::default(), Store::default(), Truth::default(), vec![])];
    let mut seen = HashSet::new();
    for _ in 0..long {
        let mut next = vec![];
        for (queue, store, truth, path) in &now {
            for step in steps {
                for running in [vec![], runs()] {
                    let (mut queue, mut store, mut truth, mut path) = (queue.clone(), store.clone(), truth.clone(), Vec::clone(path));
                    path.push(*step);
                    Now { queue: &mut queue, store: &mut store, truth: &mut truth, running: &running, path: &path }.goes(*step, &mut |what| *counts.entry(what).or_default() += 1);
                    nothing_is_lost(&queue, &store, &truth, &path);
                    if truth.held.len() <= held && truth.last <= held as u64 + 2 && seen.insert(format!("{queue:?} {truth:?}")) {
                        next.push((queue, store, truth, path));
                    }
                }
            }
        }
        now = next;
    }
    println!("{counts:?}, {} states", seen.len());
    counts
}
#[test]
fn what_a_full_batch_leaves_behind_goes_too() {
    a_full_batch_leaves(8, 200);
}
#[test]
#[ignore = "the same for long: with one step more"]
fn what_a_full_batch_leaves_behind_goes_too_with_one_step_more() {
    a_full_batch_leaves(9, 1_000);
}
/// Every order of `long` steps, and what it is about comes up more than so often.
fn a_full_batch_leaves(long: usize, often: usize) {
    let counts = in_every_order(ABOUT_ROOMS, long, 4);
    assert!(["a notice goes with what there is room for", "what nobody confirmed goes once more, with something newer"].iter().all(|it| counts[it] > often), "{counts:?}");
}
#[test]
fn each_event_arrives_and_by_one_way() {
    each_event_arrives(4, &["an earlier one says that it was shown, while another takes it"]);
}
#[test]
#[ignore = "the same for long: with one step more"]
fn each_event_arrives_and_by_one_way_with_one_step_more_too() {
    each_event_arrives(5, &[]);
}
/// Every order of `long` steps. `never`: what takes more.
fn each_event_arrives(long: usize, never: &[&str]) {
    let counts = in_every_order(STEPS, long, 3);
    let all = [
        "a hook",
        "a hook ends a wait",
        "a notice goes",
        "a notice goes with what there is room for",
        "a part is shown",
        "a wait ends",
        "a wait gets the batch that is on its way",
        "a wait is answered at once",
        "a wait takes the place of another",
        "a wait times out",
        "after a failure it is offered later",
        "all that was on its way isn't for there any more",
        "an earlier one says that it was shown, while another takes it",
        "another conversation",
        "another conversation, and something was left",
        "it is offered",
        "nothing to take back",
        "shown",
        "some that was on its way isn't for there any more",
        "somebody says late that it was shown",
        "something happens",
        "something quiet lets it wait",
        "taken back",
        "too late to take it back",
        "what nobody confirmed goes once more, with something newer",
        "what nobody could read is told once somebody can",
    ];
    assert_eq!(counts.keys().copied().collect::<Vec<_>>(), all.into_iter().filter(|it| !never.contains(it)).collect::<Vec<_>>());
}

fn answers(queue: &mut Queue<By>, store: &mut Store, running: Vec<TaskRow>, comes: bool, is_over: bool, room: usize) -> WaitReply {
    assert_eq!(queue.open_wait(request(1)), None);
    queue.answer(store, ITSELF, request(1), Says { running, comes, is_over }, room).unwrap()
}

/// 1,859 waits of v1 were answered with "Nothing to wait for".
#[test]
fn a_wait_that_finds_nothing_says_how_it_ended() {
    let (mut queue, mut store) = (Queue::default(), Store::default());
    for _ in 0..LAST_MAX + 2 {
        queue.happened(&mut store, Wall::at(0), time(), false);
    }
    queue.notice(&mut store, false, SENT, ALL).unwrap();
    queue.seen(&mut store, &SENT, Count::from(LAST_MAX as u32 + 2)).unwrap();
    let reply = answers(&mut queue, &mut store, vec![], false, true, ALL);
    assert_eq!((reply.news, reply.timed_out), (vec![], None));
    assert_eq!(numbers(&reply.last.unwrap()), (3..=LAST_MAX as u64 + 2).collect::<Vec<_>>());
    // With something that runs, and that can come, it says that instead.
    let reply = answers(&mut queue, &mut store, runs(), true, false, ALL);
    assert_eq!(reply, WaitReply { news: vec![], running: runs(), last: None, timed_out: Some(true), more: None, more_running: None });
    // What runs isn't what it waits for: then it hears of both, of the last as many as there is room for.
    let reply = answers(&mut queue, &mut store, runs(), false, true, 500);
    assert_eq!((reply.running, reply.timed_out), (runs(), None));
    let last = numbers(&reply.last.unwrap());
    assert!(last.len() > 1 && last.len() < LAST_MAX && last.ends_with(&[LAST_MAX as u64 + 2]), "{last:?}");
}

/// As it is sent: with the escapes, which can be six times as long as the text. And all of an answer, whatever is in it.
#[test]
fn whatever_goes_is_as_large_as_there_is_room() {
    let news = |text: &str| item(json!({ "kind": "reply", "mail": "mail_1", "from": "agt_2", "text": text }));
    for text in ["plain", "\"\"\"\"\"", "\u{1}\u{1}\u{1}", "ääää"] {
        let (mut queue, mut store) = (Queue::default(), Store::default());
        (0..9).for_each(|_| _ = queue.happened(&mut store, Wall::at(0), news(text), false));
        let one = serde_json::to_vec(&store.all().next().unwrap().news).unwrap().len();
        for room in [0, 1, one + 1, 3 * (one + 1), 3 * (one + 1) - 1, 100 * one] {
            let sent = queue.clone().notice(&mut store.clone(), false, SENT, room).unwrap();
            let bytes = serde_json::to_vec(&sent).unwrap().len();
            assert_eq!(sent.len(), (room / (one + 1)).clamp(1, 9), "{text:?} in {room}");
            assert!(sent.len() == 1 || bytes <= room + 1, "{text:?}: {bytes} bytes in {room}");
        }
        let more = |it: &WaitReply| it.running.len() + it.more_running.unwrap_or_default() as usize;
        let mut full = 0;
        for tasks in [0, 1, 7, 30] {
            for shown in [false, true] {
                for room in (400..4_000).step_by(211) {
                    let (mut queue, mut store) = (queue.clone(), store.clone());
                    if shown {
                        _ = queue.notice(&mut store, false, SENT, ALL);
                        queue.seen(&mut store, &SENT, Count::from(9)).unwrap();
                    }
                    let reply = answers(&mut queue, &mut store, vec![runs().remove(0); tasks], !shown, true, room);
                    let bytes = serde_json::to_vec(&reply).unwrap().len();
                    assert!(bytes <= room, "{text:?}, {tasks} run: {bytes} bytes in {room}");
                    assert_eq!(more(&reply), tasks);
                    full += usize::from(bytes + 100 > room);
                    assert_eq!(reply.news.is_empty(), shown, "{text:?} in {room}");
                }
            }
        }
        assert!(full > 5, "there is room for more: {full}");
    }
}

/// Another one has confirmed all that somebody had, and they have more by now. What they still say of the first batch doesn't end the second.
#[test]
fn a_late_word_of_an_older_batch_lets_the_newer_one_go_on() {
    let (mut queue, mut store) = (Queue::<By>::default(), Store::default());
    let count = |n| Count::new(n).unwrap();
    for (n, others) in [(1, true), (2, false)] {
        queue.happened(&mut store, Wall::at(0), mail(false), false);
        assert_eq!(numbers(&queue.notice(&mut store, false, SENT, ALL).unwrap()), [n]);
        if others {
            queue.seen(&mut store, &ANOTHER, count(n)).unwrap();
            assert!(!queue.is_under_way(), "nothing is left of it");
        }
    }
    for (upto, goes_on) in [(1, true), (1, true), (2, false)] {
        queue.seen(&mut store, &SENT, count(upto)).unwrap();
        assert_eq!(queue.is_under_way(), goes_on, "{upto}");
    }
}
/// One more than there is room for: the oldest goes that owes nobody anything, and it is said how many did. Nothing that somebody wants goes,
/// nor what somebody was given.
#[test]
fn of_too_many_the_oldest_go_and_it_is_said_how_many() {
    let answer = || item(json!({ "kind": "answer", "ask": "ask_1", "question": "Go on?", "chosen": ["Yes"] }));
    let reply = || item(json!({ "kind": "reply", "mail": "mail_1", "from": "agt_2", "without": "gone" }));
    for given in [false, true] {
        let (mut queue, mut store) = (Queue::default(), Store::default());
        let mut wanted = vec![];
        for n in 0..3 * WAITING_MAX {
            let news = match n % 100 {
                3 => answer(),
                4 => reply(),
                5 => mail(true),
                _ => time(),
            };
            let seq = queue.happened(&mut store, Wall::at(n as i64), news.clone(), n % 2 == 0);
            if news != time() {
                wanted.push(seq);
            }
            if given && n == 2 {
                queue.notice(&mut store, false, SENT, ALL).unwrap();
                queue.broke(&SENT, 0);
            }
            assert_eq!(queue.check(store.all()), Ok(()));
        }
        let all: Vec<_> = store.all().collect();
        assert_eq!(all.len(), WAITING_MAX);
        // (behind those that were given come three that somebody wants)
        let first = if given { 6 } else { 0 };
        let NewsItem::LeftOut(out) = &all[first].news.news else { panic!("{:?}", all[first]) };
        assert_eq!((all[first].news.seq.get(), out.count.get() as usize), (first as u64 + 1, 2 * WAITING_MAX + 1));
        assert_eq!(all.iter().filter(|piece| matches!(piece.news.news, NewsItem::LeftOut(_))).count(), 1);
        assert_eq!(all.iter().filter(|piece| piece.is == Is::Given).count(), first / 2);
        assert!(wanted.iter().all(|seq| store.all.contains_key(seq)), "somebody waits for one of those that are gone");
    }
    // And if somebody wants every one of them, there are more.
    let (mut queue, mut store) = (Queue::<By>::default(), Store::default());
    (0..WAITING_MAX + 2).for_each(|_| _ = queue.happened(&mut store, Wall::at(0), answer(), false));
    assert_eq!((store.all().count(), queue.check(store.all())), (WAITING_MAX + 2, Ok(())));
}

/// Two counts that are as large as there can be are no more than that.
#[test]
fn numbers_add_up_to_the_largest_there_is() {
    for (one, more, all) in [(0, 0, 0), (3, 4, 7), (Count::MAX.get(), 1, Count::MAX.get()), (Count::MAX.get(), u64::MAX, Count::MAX.get()), (1, Count::MAX.get() - 1, Count::MAX.get())] {
        assert_eq!(Count::new(one).unwrap().plus(more).get(), all);
    }
}

#[test]
fn a_wait_is_ended_by_what_it_is_for() {
    let wait = |wait: Value| serde_json::from_value::<WaitFor>(wait).unwrap();
    let task = |kind: &str, task: &str| {
        let mut news = json!({ "kind": kind, "task": { "task": task, "kind": "command", "title": "a", "started": 0 } });
        if kind == "stalled" {
            news["since"] = 0.into();
        }
        item(news)
    };
    let agent = |agent: &str| item(json!({ "kind": "agent", "agent": agent, "run": 1, "title": "a", "activity": { "state": "idle" } }));
    let watch = |what: Value| item(json!({ "kind": "watch", "what": what, "title": "a" }));
    // (the line of a child among its starter's tasks is that agent, and this one's own is of nobody else)
    let who = |wait: &WaitFor| match wait {
        WaitFor::Agent(_) => Some("agt_2".parse().unwrap()),
        WaitFor::Task(wait) if wait.task == "task_5".parse().unwrap() => Some("agt_5".parse().unwrap()),
        _ => None,
    };
    let matched = |task: &str| item(json!({ "kind": "matched", "task": { "task": task, "kind": "command", "title": "a", "started": 0 }, "lines": ["ready"] }));
    let gone = watch(json!({ "agent": "agt_5" }));
    let nobody = item(json!({ "kind": "reply", "mail": "mail_1", "from": "agt_2", "without": "expired" }));
    for (wait, ends, doesnt) in [
        (
            wait(json!({ "kind": "task", "task": "task_1" })),
            vec![task("task", "task_1"), task("stalled", "task_1"), matched("task_1")],
            vec![task("task", "task_2"), matched("task_2"), agent("agt_2"), time()],
        ),
        (wait(json!({ "kind": "task", "task": "task_5" })), vec![task("task", "task_5"), agent("agt_5"), gone], vec![task("task", "task_1"), agent("agt_2")]),
        (
            wait(json!({ "kind": "agent", "agent": "tab_7" })),
            vec![agent("agt_2"), watch(json!({ "agent": "agt_2" })), watch(json!({ "tab": "tab_7" }))],
            vec![agent("agt_3"), watch(json!({ "agent": "agt_3" })), watch(json!({ "tab": "tab_8" })), mail(false)],
        ),
        (
            wait(json!({ "kind": "reply", "mail": "mail_1" })),
            vec![item(json!({ "kind": "reply", "mail": "mail_1", "from": "agt_2", "text": "a" })), nobody],
            vec![mail(true), item(json!({ "kind": "reply", "mail": "mail_2", "from": "agt_2", "text": "a" }))],
        ),
        (wait(json!({ "kind": "time", "ms": 60_000 })), vec![time()], vec![task("task", "task_1")]),
    ] {
        assert!(ends.iter().all(|news| wait.is_ended_by(news, who)), "{wait:?}");
        assert!(!doesnt.iter().any(|news| wait.is_ended_by(news, who)), "{wait:?}");
    }
}
