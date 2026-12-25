//! What an agent is told: the results of what it started, messages, answers. Each one reaches it by `wait` **or** as a
//! notice, never both, and never is lost on the way (`docs/plans/rust-core-rewrite.md` §3.14 D).
//!
//! 1. What happens goes into its agent's [`Queue`], with a number that counts up.
//! 2. While a turn runs or a `wait` is open no notice is sent: only `wait` takes from the queue.
//! 3. When the turn ends, what is left goes out as one batch. While that is on its way, a `wait` gets the same batch, with
//!    the same numbers, instead of "nothing".
//! 4. Whoever shows a batch to the agent says up to which number it did. Only then it leaves the queue.
//!
//! **What is quiet** begins no turn, and ends no `wait` but one that is for it. It goes along with whatever goes next. **What isn't
//! wanted any more** can be taken back until it was given to somebody (`withdraw`), and not after that.
//!
//! A batch has as much as there is room for, whole pieces and one at least. The rest stays in the queue, and nobody can say that it
//! was shown.
//!
//! A batch whose way broke comes again, each event with the number it had. **It can be longer by then:** what happened
//! meanwhile comes along. So whoever shows it goes by the numbers, and leaves out those that it has shown. A program that
//! dies between showing and saying so repeats an event, and never loses one.
//!
//! A `wait` belongs to the request that opened it. Another one takes its place, since a harness that broke off a tool call
//! doesn't always say so. The answer to the first is in [`Closing`], as it is when a hook ends one.

use std::{collections::VecDeque, sync::Arc};

use crate::{
    agent::{News, NewsItem, TaskRow},
    command::agents::WaitReply,
    error::{ErrorCode, Refusal},
    id::RequestId,
    number::Count,
    text::Wall,
};

/// So many of the last ones are kept for a `wait` that finds nothing new and nothing that runs.
pub const LAST_MAX: usize = 10;

/// What one agent has to be told. (A copy of it shares the texts.)
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Queue {
    /// The number of the last event there was.
    last: u64,
    waiting: VecDeque<Arc<News>>,
    /// A batch is on its way: everything up to this number.
    under_way: Option<u64>,
    /// The agent has been given everything up to here at least once. It can't have seen more.
    given: u64,
    turn: bool,
    wait: Option<Wait>,
    shown: VecDeque<Arc<News>>,
}

/// The `wait` that is open.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Wait {
    request: RequestId,
    /// It can be answered: something came, or nothing can.
    over: bool,
    /// What it is for can still happen, as far as was known when it was opened.
    may_come: bool,
}

/// What a call `gives` that can end a `wait`.
#[derive(Debug, Clone, PartialEq)]
#[must_use = "the `wait` that it closed needs its answer"]
pub struct Closing<T> {
    pub closed: Option<Closed>,
    pub gives: T,
}
/// A `wait` that nobody listens to any more. Its request gets this as its answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Closed(pub RequestId, &'static str);
impl From<Closed> for Refusal {
    fn from(closed: Closed) -> Self {
        Self::new(ErrorCode::Cancelled, closed.1)
    }
}

/// A number that the agent was never given.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NeverGiven;

impl Queue {
    /// One that goes on after a run before: `last` is the number of its last event, so that none is used twice, and `given` that of the
    /// last one that it was given. `waiting`: what the agent never said it was shown. `shown`: the last ones that it was shown, the oldest
    /// first, for a `wait` that finds nothing. More than `LAST_MAX` are no use.
    pub fn again(last: Count, given: Count, waiting: Vec<News>, shown: Vec<News>) -> Self {
        let shared = |all: Vec<News>| all.into_iter().map(Arc::new).collect();
        let mut again = Self { last: last.get(), given: given.get(), waiting: shared(waiting), shown: shared(shown), ..Self::default() };
        again.keep_last();
        again
    }

    /// `quiet`: see above. `ends_wait`: an open `wait` is for this (`WaitFor::is_ended_by`; without any, for all that isn't quiet).
    /// **A message that expects a reply ends every `wait`:** whoever sent it waits, too, and perhaps for longer than it is
    /// worth. So it is never quiet.
    pub fn happened(&mut self, at: Wall, news: NewsItem, quiet: bool, ends_wait: bool) -> Count {
        self.last += 1;
        let asked = matches!(&news, NewsItem::Mail(mail) if mail.expects_reply);
        assert!(!(quiet && asked), "whoever asks something waits for the answer");
        if let Some(wait) = &mut self.wait {
            wait.over |= ends_wait || asked;
        }
        let seq = self.last();
        self.waiting.push_back(Arc::new(News { seq, at, news, quiet: quiet.then_some(true) }));
        seq
    }

    /// A turn began or ended.
    pub fn turn(&mut self, runs: bool) {
        self.turn = runs;
    }
    pub fn in_turn(&self) -> bool {
        self.turn
    }

    /// It isn't wanted any more: the first such one that has never been given to anybody is taken out, and nobody will ever be told it. None:
    /// it isn't here, or counts as told, whether they have looked at it or not.
    pub fn withdraw(&mut self, which: impl Fn(&NewsItem) -> bool) -> Option<NewsItem> {
        let at = self.waiting.iter().position(|news| news.seq.get() > self.given && which(&news.news))?;
        self.waiting.remove(at).map(|news| Arc::unwrap_or_clone(news).news)
    }

    /// The agent waits. The one before is closed, if there is one. `is_for`: what it waits for. `may_come`: whether any of that still can
    /// happen. Whether it is `over` at once is to be looked at now, and after everything that `happened`: something that isn't quiet, or
    /// that it is for, hasn't been told yet, or nothing can come any more.
    #[must_use = "the `wait` that it closed needs its answer"]
    pub fn open_wait(&mut self, request: RequestId, is_for: impl Fn(&NewsItem) -> bool, may_come: bool) -> Option<Closed> {
        let there = self.wakes() || self.waiting.iter().any(|news| is_for(&news.news));
        let before = self.wait.replace(Wait { request, over: there || !may_come, may_come });
        before.filter(|before| before.request != request).map(|before| Closed(before.request, "Another `wait` took its place."))
    }
    /// The `wait` that is open.
    pub fn waits(&self) -> Option<RequestId> {
        self.wait.map(|wait| wait.request)
    }
    /// The one that is to be answered now.
    pub fn over(&self) -> Option<RequestId> {
        self.wait.filter(|wait| wait.over).map(|wait| wait.request)
    }
    /// The answer to this one, if it is still open. If it isn't `over`, it lasted as long as it was allowed to, and says what there is all
    /// the same. `running`: the agent's tasks. `room`: for the news, in bytes.
    pub fn answer(&mut self, request: RequestId, running: Vec<TaskRow>, room: usize) -> Option<WaitReply> {
        let wait = self.wait.take_if(|wait| wait.request == request)?;
        let news = self.batch(room);
        let more = self.waiting.back().is_some_and(|last| Some(last.seq.get()) > self.under_way);
        // Nothing new, and nothing to wait for: whoever asks has missed how it ended.
        let last = (news.is_empty() && (running.is_empty() || !wait.may_come)).then(|| self.last_shown(room));
        Some(WaitReply { news, running, last, timed_out: (!wait.over).then_some(true), more: more.then_some(true) })
    }
    /// Nobody waits for the answer to this one any more. Whether it was still open.
    pub fn wait_dropped(&mut self, request: RequestId) -> bool {
        self.wait.take_if(|wait| wait.request == request).is_some()
    }

    /// What to send the agent as a notice now, if anything. To look at after everything that `happened`, and whenever a
    /// turn or a `wait` ended.
    pub fn notice(&mut self, room: usize) -> Option<Vec<News>> {
        self.may_go().then(|| self.batch(room))
    }
    /// Whether there would be a notice: something waits that isn't quiet, and no other way is open for it.
    pub fn may_go(&self) -> bool {
        let is_free = !self.turn && self.wait.is_none() && self.under_way.is_none();
        is_free && self.wakes()
    }
    /// Whether something waits that begins a turn.
    pub fn wakes(&self) -> bool {
        self.waiting.iter().any(|news| news.quiet != Some(true))
    }
    /// What a hook takes along: at the next prompt, or when a turn ends. For a harness that can't be sent anything. A `wait`
    /// that is still open then has nobody listening.
    pub fn for_hook(&mut self, room: usize) -> Closing<Vec<News>> {
        let closed = self.wait.take().map(|wait| Closed(wait.request, "Its turn is over."));
        Closing { closed, gives: self.batch(room) }
    }

    /// The batch that is on its way, or a new one of all there is: as much as there is room for, and one piece at least.
    fn batch(&mut self, room: usize) -> Vec<News> {
        let upto = self.under_way.unwrap_or(self.last);
        let (mut batch, mut left) = (vec![], Some(room));
        for news in self.waiting.iter().take_while(|news| news.seq.get() <= upto) {
            left = left.and_then(|left| left.checked_sub(bytes(news)));
            if left.is_none() && !batch.is_empty() {
                break;
            }
            batch.push(News::clone(news));
        }
        if let Some(last) = batch.last() {
            self.under_way = Some(last.seq.get());
            self.given = self.given.max(last.seq.get());
        }
        batch
    }
    /// The newest of what it was shown that there is room for, the oldest of them first.
    fn last_shown(&self, room: usize) -> Vec<News> {
        let mut left = Some(room);
        let fits = |news: &&Arc<News>| {
            left = left.and_then(|left| left.checked_sub(bytes(news)));
            left.is_some()
        };
        let mut last: Vec<_> = self.shown.iter().rev().take_while(fits).map(|news| News::clone(news)).collect();
        last.reverse();
        last
    }

    /// The agent was shown everything up to this one. A number that it was never given changes nothing.
    pub fn seen(&mut self, seq: Count) -> Result<(), NeverGiven> {
        let upto = seq.get();
        if upto > self.given {
            return Err(NeverGiven);
        }
        while self.waiting.front().is_some_and(|news| news.seq.get() <= upto) {
            self.shown.extend(self.waiting.pop_front());
        }
        self.keep_last();
        self.under_way = self.under_way.filter(|under_way| *under_way > upto);
        Ok(())
    }

    fn keep_last(&mut self) {
        self.shown.drain(..self.shown.len().saturating_sub(LAST_MAX));
    }

    /// Nobody will say any more that the batch was shown: the link, or the program that asked for it, is gone.
    pub fn way_broke(&mut self) {
        self.under_way = None;
    }
    /// Its program is over, or another one takes its place. What it wasn't told is there for the next one.
    #[must_use = "the `wait` that it closed needs its answer"]
    pub fn program_ended(&mut self) -> Option<Closed> {
        (self.under_way, self.turn) = (None, false);
        self.wait.take().map(|wait| Closed(wait.request, "The agent that waited has ended."))
    }

    /// Another conversation begins. What the one before wasn't told, and what it was, isn't for this one, and its `wait` is over. The numbers
    /// go on, and what still says that it was shown changes nothing.
    #[must_use = "the `wait` that it closed needs its answer"]
    pub fn begins_anew(&mut self) -> Option<Closed> {
        (self.given, self.under_way) = (self.last, None);
        self.waiting.clear();
        self.shown.clear();
        self.wait.take().map(|wait| Closed(wait.request, "Another conversation runs here now."))
    }

    /// Whether a batch is on its way that nobody has confirmed yet.
    pub fn is_under_way(&self) -> bool {
        self.under_way.is_some()
    }
    /// Its invariants.
    pub fn check(&self) -> Result<(), &'static str> {
        let numbers = || self.shown.iter().chain(&self.waiting).map(|news| news.seq.get());
        let is_waiting = |seq| self.waiting.iter().any(|news| news.seq.get() == seq);
        let rules = [
            (numbers().zip(numbers().skip(1)).all(|(one, next)| one < next), "its numbers don't count up"),
            (numbers().all(|seq| seq <= self.last) && self.given <= self.last, "a number is higher than the last one"),
            (self.shown.iter().all(|news| news.seq.get() <= self.given), "it was shown something that it was never given"),
            (self.under_way.is_none_or(|upto| upto <= self.given && is_waiting(upto)), "something is on its way that nobody was given, or that doesn't wait"),
            (self.shown.len() <= LAST_MAX, "too many of the last ones are kept"),
        ];
        rules.into_iter().find(|(holds, _)| !holds).map_or(Ok(()), |(_, what)| Err(what))
    }
    /// The number of the last one that it was given.
    pub fn given(&self) -> Count {
        Count::new(self.given).expect("nobody counts that far")
    }
    /// The number of the last event there was.
    pub fn last(&self) -> Count {
        Count::new(self.last).expect("nobody counts that far")
    }
    /// What the agent hasn't said yet that it was shown, the oldest first.
    pub fn waiting(&self) -> impl DoubleEndedIterator<Item = &News> {
        self.waiting.iter().map(Arc::as_ref)
    }
    /// The last ones that it was shown.
    pub fn shown(&self) -> impl DoubleEndedIterator<Item = &News> {
        self.shown.iter().map(Arc::as_ref)
    }
}
/// As it is sent, with every escape, and the comma behind it.
fn bytes(news: &News) -> usize {
    serde_json::to_vec(news).expect("it is JSON").len() + 1
}
