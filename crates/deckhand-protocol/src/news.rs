//! What an agent is told: the results of what it started, messages, answers. Each one reaches it by `wait` **or** as a
//! notice, never both, and never is lost on the way (`docs/plans/rust-core-rewrite.md` §3.14 D).
//!
//! 1. What happens goes into its agent's [`Queue`], with a number that counts up.
//! 2. While a turn runs or a `wait` is open no notice is sent: only `wait` takes from the queue.
//! 3. When the turn ends, what is left goes out as one batch. While that is on its way, a `wait` gets the same batch, with
//!    the same numbers, instead of "nothing".
//! 4. Whoever shows a batch to the agent says up to which number it did. Only then it leaves the queue.
//!
//! A batch whose way broke comes again, each event with the number it had. **It can be longer by then:** what happened
//! meanwhile comes along. So whoever shows it goes by the numbers, and leaves out those that it has shown. A program that
//! dies between showing and saying so repeats an event, and never loses one.
//!
//! A `wait` belongs to the request that opened it. Another one takes its place, since a harness that broke off a tool call
//! doesn't always say so. The answer to the first is in [`Closing`], as it is when a hook ends one.

use std::collections::VecDeque;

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

/// What one agent has to be told.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Queue {
    /// The number of the last event there was.
    last: u64,
    waiting: VecDeque<News>,
    /// A batch is on its way: everything up to this number.
    under_way: Option<u64>,
    /// The agent has been given everything up to here at least once. It can't have seen more.
    given: u64,
    turn: bool,
    wait: Option<Wait>,
    shown: VecDeque<News>,
}

/// The `wait` that is open.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Wait {
    request: RequestId,
    /// What it is for has happened.
    over: bool,
}

/// What a call `gives` that can end somebody else's `wait`.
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
    /// One that goes on after a run before: `last` is the number of its last event, so that none is used twice, and
    /// `waiting` what the agent never said it was shown. All of it counts as given: the run before may have sent it, and
    /// what an honest program says it has shown, it was given. `shown`: the last ones that it was shown, the oldest first,
    /// for a `wait` that finds nothing. More than `LAST_MAX` are no use.
    pub fn again(last: Count, waiting: Vec<News>, shown: Vec<News>) -> Self {
        let mut again = Self { last: last.get(), given: last.get(), waiting: waiting.into(), shown: shown.into(), ..Self::default() };
        again.keep_last();
        again
    }

    /// `ends_wait`: an open `wait` is for this (`WaitFor::is_ended_by`; without any, for everything the agent started).
    /// **A message that expects a reply ends every `wait`:** whoever sent it waits, too, and perhaps for longer than it is
    /// worth.
    pub fn happened(&mut self, at: Wall, news: NewsItem, ends_wait: bool) -> Count {
        self.last += 1;
        let asked = matches!(&news, NewsItem::Mail(mail) if mail.expects_reply);
        if let Some(wait) = &mut self.wait {
            wait.over |= ends_wait || asked;
        }
        let seq = Count::new(self.last).expect("nobody counts that far");
        self.waiting.push_back(News { seq, at, news, quiet: None });
        seq
    }

    /// A turn began or ended.
    pub fn turn(&mut self, runs: bool) {
        self.turn = runs;
    }

    /// The agent waits. The answer, if there is one at once: something it hasn't been told, or that nothing can come any
    /// more. `running`: its tasks. `may_come`: whether anything it waits for still can happen.
    pub fn open_wait(&mut self, request: RequestId, running: &[TaskRow], may_come: bool) -> Closing<Option<WaitReply>> {
        let before = self.wait.replace(Wait { request, over: !self.waiting.is_empty() || !may_come });
        let closed = before.filter(|before| before.request != request).map(|before| Closed(before.request, "Another `wait` took its place."));
        Closing { closed, gives: self.wait_reply(running).map(|(_, reply)| reply) }
    }
    /// The answer to the open `wait`, as soon as there is one. To look at after everything that `happened`.
    pub fn wait_reply(&mut self, running: &[TaskRow]) -> Option<(RequestId, WaitReply)> {
        let wait = self.wait.take_if(|wait| wait.over)?;
        Some((wait.request, self.reply(running, false)))
    }
    /// This `wait` lasted as long as it was allowed to. It says what there is all the same.
    pub fn wait_timed_out(&mut self, request: RequestId, running: &[TaskRow]) -> Option<WaitReply> {
        self.wait_dropped(request).then(|| self.reply(running, true))
    }
    /// Nobody waits for the answer to this one any more. Whether it was still open.
    pub fn wait_dropped(&mut self, request: RequestId) -> bool {
        self.wait.take_if(|wait| wait.request == request).is_some()
    }
    fn reply(&mut self, running: &[TaskRow], timed_out: bool) -> WaitReply {
        let news = self.batch();
        // Nothing new and nothing that runs: whoever asks has missed how it ended.
        let last = (news.is_empty() && running.is_empty()).then(|| self.shown.iter().cloned().collect());
        WaitReply { timed_out: timed_out.then_some(true), news, running: running.to_vec(), last, more: None }
    }

    /// What to send the agent as a notice now, if anything. To look at after everything that `happened`, and whenever a
    /// turn or a `wait` ended.
    pub fn notice(&mut self) -> Option<Vec<News>> {
        let free = !self.turn && self.wait.is_none() && self.under_way.is_none() && !self.waiting.is_empty();
        free.then(|| self.batch())
    }
    /// What a hook takes along: at the next prompt, or when a turn ends. For a harness that can't be sent anything. A `wait`
    /// that is still open then has nobody listening.
    pub fn for_hook(&mut self) -> Closing<Vec<News>> {
        let closed = self.wait.take().map(|wait| Closed(wait.request, "Its turn is over."));
        Closing { closed, gives: self.batch() }
    }

    /// The batch that is on its way, or a new one of all there is.
    fn batch(&mut self) -> Vec<News> {
        if !self.waiting.is_empty() {
            let upto = *self.under_way.get_or_insert(self.last);
            self.given = self.given.max(upto);
        }
        self.waiting.iter().take_while(|news| Some(news.seq.get()) <= self.under_way).cloned().collect()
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
}
