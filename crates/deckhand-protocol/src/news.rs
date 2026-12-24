//! What an agent is told: the results of what it started, messages, answers. Each one reaches it by `wait` **or** as a
//! notice, never both, and never is lost on the way (`docs/plans/rust-core-rewrite.md` §3.14 D).
//!
//! 1. What happens goes into its agent's [`Queue`], with a number that counts up.
//! 2. While a turn runs or a `wait` is open no notice is sent: only `wait` takes from the queue.
//! 3. When the turn ends, what is left goes out as one batch. While that is on its way, a `wait` gets the same batch, with
//!    the same numbers, instead of "nothing".
//! 4. Whoever shows a batch to the agent says up to which number it did. Only then it leaves the queue.
//!
//! A batch whose way broke comes again, with the same numbers, and whoever shows it leaves out what it has shown. So a
//! program that dies between showing and saying so repeats an event, and never loses one.

use std::collections::VecDeque;

use crate::{
    agent::{News, NewsItem, TaskRow},
    command::agents::WaitReply,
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
    /// A `wait` is open. `Some(true)`: what it is for has happened.
    wait: Option<bool>,
    shown: VecDeque<News>,
}

impl Queue {
    /// One that goes on after a run before: `last` is the number of its last event, so that none is used twice, and
    /// `waiting` what the agent never said it was shown.
    pub fn again(last: Count, waiting: Vec<News>) -> Self {
        Self { last: last.get(), given: last.get(), waiting: waiting.into(), ..Self::default() }
    }

    /// `ends_wait`: an open `wait` is for this (`WaitFor::is_ended_by`; without any, for everything the agent started).
    /// **A message that expects a reply ends every `wait`:** whoever sent it waits, too, and perhaps for longer than it is
    /// worth.
    pub fn happened(&mut self, at: Wall, news: NewsItem, ends_wait: bool) -> Count {
        self.last += 1;
        let asked = matches!(&news, NewsItem::Mail(mail) if mail.expects_reply);
        if let Some(over) = &mut self.wait {
            *over |= ends_wait || asked;
        }
        let seq = Count::new(self.last).expect("nobody counts that far");
        self.waiting.push_back(News { seq, at, news });
        seq
    }

    /// A turn began or ended.
    pub fn turn(&mut self, runs: bool) {
        self.turn = runs;
    }

    /// The agent waits. The answer, if there is one at once: something it hasn't been told, or that nothing can come any
    /// more. `running`: its tasks. `may_come`: whether anything it waits for still can happen.
    pub fn open_wait(&mut self, running: &[TaskRow], may_come: bool) -> Option<WaitReply> {
        self.wait = Some(!self.waiting.is_empty() || !may_come);
        self.wait_reply(running)
    }
    /// The answer to the open `wait`, as soon as there is one. To look at after everything that `happened`.
    pub fn wait_reply(&mut self, running: &[TaskRow]) -> Option<WaitReply> {
        (self.wait? && self.wait.take().is_some()).then(|| self.reply(running, false))
    }
    /// The open `wait` lasted as long as it was allowed to. It says what there is all the same.
    pub fn wait_timed_out(&mut self, running: &[TaskRow]) -> Option<WaitReply> {
        self.wait.take().map(|_| self.reply(running, true))
    }
    /// Nobody waits for the answer any more.
    pub fn wait_dropped(&mut self) {
        self.wait = None;
    }
    fn reply(&mut self, running: &[TaskRow], timed_out: bool) -> WaitReply {
        let news = self.batch();
        // Nothing new and nothing that runs: whoever asks has missed how it ended.
        let last = (news.is_empty() && running.is_empty()).then(|| self.shown.iter().cloned().collect());
        WaitReply { timed_out: timed_out.then_some(true), news, running: running.to_vec(), last }
    }

    /// What to send the agent as a notice now, if anything. To look at after everything that `happened`, and whenever a
    /// turn or a `wait` ended.
    pub fn notice(&mut self) -> Option<Vec<News>> {
        let free = !self.turn && self.wait.is_none() && self.under_way.is_none() && !self.waiting.is_empty();
        free.then(|| self.batch())
    }
    /// What a hook takes along: at the next prompt, or when a turn ends. For a harness that can't be sent anything.
    pub fn for_hook(&mut self) -> Vec<News> {
        self.batch()
    }

    /// The batch that is on its way, or a new one of all there is.
    fn batch(&mut self) -> Vec<News> {
        if !self.waiting.is_empty() {
            let upto = *self.under_way.get_or_insert(self.last);
            self.given = self.given.max(upto);
        }
        self.waiting.iter().take_while(|news| Some(news.seq.get()) <= self.under_way).cloned().collect()
    }

    /// The agent was shown everything up to this one. More than it was given can't be meant.
    pub fn seen(&mut self, seq: Count) {
        let upto = seq.get().min(self.given);
        while self.waiting.front().is_some_and(|news| news.seq.get() <= upto) {
            self.shown.extend(self.waiting.pop_front());
        }
        while self.shown.len() > LAST_MAX {
            self.shown.pop_front();
        }
        if self.under_way.is_some_and(|under_way| under_way <= upto) {
            self.under_way = None;
        }
    }

    /// Nobody will say any more that the batch was shown: the link, or the program that asked for it, is gone.
    pub fn way_broke(&mut self) {
        self.under_way = None;
    }
}
