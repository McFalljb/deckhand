//! What an agent has to be told, and which way it gets there. The rules of one [`Queue`] are the protocol crate's and are proved there:
//! each thing arrives by one way, and none is lost. Here it gets a store, a clock, links and the requests that wait.
//!
//! | Who | gets it |
//! |---|---|
//! | one that waits, if its `wait` is for it | with the answer (`wait`) |
//! | one whose integration can show a notice, once no turn runs and it doesn't wait | over that link |
//! | one with a hook that can show it a text | with the answer to the hook's report |
//! | any other, once it sits idle | from a domain above: `News::Untold` says so once. Whoever speaks with its harness gives it to it (`takes`), and whoever has only its terminal can type a line there |
//!
//! **Which way it goes is decided in `due`, in a unit of its own.** So all that one report brings is there by then, and a batch has all of
//! it. What is due stands in the queues alone: what couldn't be stored or sent now is due still.
//!
//! **Stored is each thing by itself, in the unit in which it happened,** and up to which number an agent was told. Not whether a turn runs,
//! who waits or what is on its way: that ends with the core, and then the same comes again with the same numbers.

use std::collections::BTreeSet;

use deckhand_protocol::{
    activity::ActivityState,
    agent::{AgentNews, MatchedNews, News, NewsItem, TaskNews, WatchNews},
    caller::Caller,
    catalogue::ANSWER_BYTES,
    id::{AgentId, RequestId},
    limits::MATCHED_MAX,
    message::{CoreMessage, NewsMessage, NewsSeen},
    news::{NeverGiven, Queue},
    number::Count,
    text::{Line, Text},
};
use serde::{Deserialize, Serialize};

use super::{Activity, News as Tells, wait, watch};
use crate::{
    engine::{Cx, LinkId},
    model::Model,
};

/// Whether it begins a turn, and ends a `wait` that is for nothing in particular.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Voice {
    Wakes,
    /// It goes along with whatever goes next.
    Quiet,
}
/// Whose news it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Reader {
    Agent(AgentId),
    /// Somebody else who waits, like a script: for as long as that lasts.
    Request(RequestId),
}
/// It stays as long as the agent, also when there is nothing to tell: so no number is used twice.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct HowFar {
    /// The number of the last thing there was, of the last that it was given, and of the last that it said it was shown.
    last: Count,
    given: Count,
    seen: Count,
}

// ---- the door

/// **Whoever has something to tell an agent does it with this,** and knows nothing of how it gets there: in the unit in which it
/// happened. To somebody who isn't there nothing is told.
pub fn tell(cx: &mut Cx<'_>, agent: AgentId, what: NewsItem, voice: Voice) {
    puts(cx, Reader::Agent(agent), what, voice);
}
/// It isn't to be told any more. Whether nobody has been given it: then nobody ever will be. Else it counts as told.
pub fn withdraw(cx: &mut Cx<'_>, agent: AgentId, which: impl Fn(&NewsItem) -> bool) -> bool {
    changes(cx, Reader::Agent(agent), |queue| queue.withdraw(which)).flatten().is_some()
}
/// The agent whose link this is was shown its news. (A number that it was never given says nothing, and nobody waits for an answer.)
pub fn seen(cx: &mut Cx<'_>, it: NewsSeen) {
    if let Caller::Agent { agent, .. } = *cx.caller {
        let _ = was_shown(cx, agent, it.seq);
    }
}
/// **For whoever speaks with a harness themselves,** when they hear `News::Untold`: what its agent is to be told now. Once it was, they
/// say so with `was_shown`. If it couldn't be, `wasnt_shown`: then all of it comes again.
pub fn takes(cx: &mut Cx<'_>, agent: AgentId) -> Vec<News> {
    let news = changes(cx, Reader::Agent(agent), |queue| queue.notice(ANSWER_BYTES as usize)).flatten().unwrap_or_default();
    if !news.is_empty() {
        cx.model.activity.carriers.insert(agent, None);
    }
    news
}
pub fn was_shown(cx: &mut Cx<'_>, agent: AgentId, upto: Count) -> Result<(), NeverGiven> {
    changes(cx, Reader::Agent(agent), |queue| queue.seen(upto)).unwrap_or(Err(NeverGiven))
}
pub fn wasnt_shown(cx: &mut Cx<'_>, agent: AgentId) {
    changes(cx, Reader::Agent(agent), Queue::way_broke);
}

// ---- what becomes of an agent

/// It is there from now on, and nothing was ever told it.
pub(super) fn comes(cx: &mut Cx<'_>, agent: AgentId) {
    cx.model.activity.queues.insert(Reader::Agent(agent), Queue::default());
}
/// A turn of it began or ended.
pub(super) fn turn(cx: &mut Cx<'_>, agent: AgentId, runs: bool) {
    changes(cx, Reader::Agent(agent), |queue| queue.turn(runs));
}
/// Another conversation runs in it now: what the one before wasn't told isn't for this one, nor what that has watched.
pub(super) fn dropped(cx: &mut Cx<'_>, agent: AgentId) {
    let closed = changes(cx, Reader::Agent(agent), Queue::begins_anew);
    wait::closed(cx, Reader::Agent(agent), closed.flatten());
    watch::ends(cx, agent);
}
/// Its program is over, or another one takes its place. What it wasn't told is for the next one.
pub(super) fn program_ended(cx: &mut Cx<'_>, agent: AgentId) {
    let closed = changes(cx, Reader::Agent(agent), Queue::program_ended);
    wait::closed(cx, Reader::Agent(agent), closed.flatten());
}
/// Its record goes.
pub(super) fn forgotten(cx: &mut Cx<'_>, agent: AgentId) {
    program_ended(cx, agent);
    watch::ends(cx, agent);
    let its = &mut cx.model.activity;
    its.queues.remove(&Reader::Agent(agent));
    its.told.remove(&agent);
    its.untold.remove(&agent);
    its.news.remove_each(|(of, _), _| *of == agent);
}
/// Whoever was sent something over this link won't say any more that they were shown it.
pub(super) fn went(cx: &mut Cx<'_>, link: LinkId) {
    let over_it: Vec<_> = cx.model.activity.carriers.iter().filter(|(_, by)| **by == Some(link)).map(|(agent, _)| *agent).collect();
    over_it.into_iter().for_each(|agent| wasnt_shown(cx, agent));
}

// ---- a queue

pub(super) fn puts(cx: &mut Cx<'_>, reader: Reader, what: NewsItem, voice: Voice) {
    let (at, what, quiet) = (cx.now().wall, as_long_as_it_fits(what), voice == Voice::Quiet);
    let ends_wait = wait::is_for(&cx.model.activity, reader, &what, quiet);
    changes(cx, reader, |queue| {
        let what = with_those_before(queue, what);
        queue.happened(at, what, quiet, ends_wait);
    });
}
/// **The only place where a queue changes:** its rows change with it, and a batch that isn't on its way any more is carried by nobody.
/// `None`: there is no such reader.
pub(super) fn changes<T>(cx: &mut Cx<'_>, reader: Reader, change: impl FnOnce(&mut Queue) -> T) -> Option<T> {
    let its = &mut cx.model.activity;
    let mut queue = its.queues.get(&reader)?.clone();
    let came = change(&mut queue);
    if let Reader::Agent(agent) = reader {
        its.stores(agent, &queue);
        if !queue.is_under_way() {
            its.carriers.remove(&agent);
        }
    }
    if its.queues.get(&reader) != Some(&queue) {
        its.queues.insert(reader, queue);
    }
    Some(came)
}
/// What this reader was given now goes over this link, and over that they say what they were shown. `None`: they aren't there, so
/// nobody will.
pub(super) fn goes_over(cx: &mut Cx<'_>, reader: Reader, link: Option<LinkId>) {
    let Reader::Agent(agent) = reader else { return };
    let its = &mut cx.model.activity;
    if link.is_none() {
        wasnt_shown(cx, agent);
    } else if its.queues.get(&reader).is_some_and(Queue::is_under_way) {
        its.carriers.insert(agent, link);
    }
}
impl Activity {
    fn stores(&mut self, agent: AgentId, queue: &Queue) {
        let before_next = |next: &News| Count::new(next.seq.get() - 1).expect("one less");
        let how_far = HowFar { last: queue.last(), given: queue.given(), seen: queue.waiting().next().map_or(queue.last(), before_next) };
        if how_far.last == Count::default() || self.told.get(&agent) == Some(&how_far) && self.rows(agent).count() == all_of(queue).count() {
            return;
        }
        self.told.insert(agent, how_far);
        let there: BTreeSet<_> = self.rows(agent).map(|news| news.seq).collect();
        let now: BTreeSet<_> = all_of(queue).map(|news| news.seq).collect();
        there.difference(&now).for_each(|gone| _ = self.news.remove(&(agent, *gone)));
        for news in all_of(queue).filter(|news| !there.contains(&news.seq)) {
            self.news.insert((agent, news.seq), news.clone());
        }
    }
    /// What the store has for it, the oldest first.
    fn rows(&self, agent: AgentId) -> impl Iterator<Item = &News> {
        self.news.iter().filter(move |((of, _), _)| *of == agent).map(|(_, news)| news)
    }
    /// Whether something waits for it that begins a turn. So it goes on, whatever it does now.
    pub(super) fn is_woken(&self, agent: AgentId) -> bool {
        self.queues.get(&Reader::Agent(agent)).is_some_and(Queue::wakes)
    }
}
fn all_of(queue: &Queue) -> impl Iterator<Item = &News> {
    queue.shown().chain(queue.waiting())
}

/// Of one task that prints line after line while nobody is given any, there is one piece of news: as many lines as go in one, and how
/// many more there were.
fn with_those_before(queue: &mut Queue, what: NewsItem) -> NewsItem {
    let NewsItem::Matched(mut new) = what else { return what };
    let task = new.task.task;
    let is_of_it = |news: &NewsItem| matches!(news, NewsItem::Matched(it) if it.task.task == task);
    if let Some(NewsItem::Matched(MatchedNews { mut lines, more, .. })) = queue.withdraw(is_of_it) {
        lines.append(&mut new.lines);
        let left_out = lines.len().saturating_sub(MATCHED_MAX);
        // (the last ones say how it stands now)
        lines.drain(..left_out);
        let count = |more: Option<Count>| more.map_or(0, Count::get);
        let more = count(more) + count(new.more) + left_out as u64;
        (new.lines, new.more) = (lines, (more > 0).then(|| Count::new(more).expect("nobody prints so many")));
    }
    NewsItem::Matched(new)
}
/// So much of a text that Deckhand itself has whole, in bytes as it is sent: so a piece of news fits into an answer, with what runs.
const TEXT_BYTES_MAX: usize = 6 << 10;
/// Of a line that somebody watches for.
const MATCHED_CHARS_MAX: usize = 300;
/// **What is too long alone stands there with its beginning,** and says where all of it is. What somebody wrote to it stays whole.
fn as_long_as_it_fits(mut what: NewsItem) -> NewsItem {
    let (text, more) = match &mut what {
        NewsItem::Task(TaskNews { task }) => (&mut task.last_output, "agent.status of yourself has all that Deckhand keeps"),
        NewsItem::Agent(AgentNews { result, .. }) | NewsItem::Watch(WatchNews { result, .. }) => (result, "agent.status has all of it"),
        NewsItem::Matched(MatchedNews { lines, .. }) => {
            for line in lines {
                if let Some((end, _)) = line.as_str().char_indices().nth(MATCHED_CHARS_MAX) {
                    *line = Line::cleaned(&format!("{}…", &line.as_str()[..end]));
                }
            }
            return what;
        }
        _ => return what,
    };
    if let Some(text) = text {
        *text = beginning(text, TEXT_BYTES_MAX, more);
    }
    what
}
fn beginning(all: &Text, most: usize, more: &str) -> Text {
    let as_sent = |c: char| match c {
        '"' | '\\' | '\n' | '\r' | '\t' | '\u{8}' | '\u{c}' => 2,
        '\0'..='\u{1f}' => 6,
        _ => c.len_utf8(),
    };
    let ends = all.as_str().chars().scan(0, |bytes, c| {
        *bytes += as_sent(c);
        Some(*bytes)
    });
    let fits = ends.take_while(|end| *end <= most).count();
    super::shown::shortened(all, fits, more)
}

// ---- the ways

enum Way {
    Answer(RequestId),
    Notice(LinkId),
    /// It is idle, and nothing takes it there.
    Nobodys,
}
/// Where to with what a reader has to be told, if it goes now.
fn way(its: &Activity, reader: Reader, queue: &Queue) -> Option<Way> {
    if let Some(request) = queue.over() {
        return its.waits.get(&reader).is_some_and(|open| !open.was_called).then_some(Way::Answer(request));
    }
    let Reader::Agent(agent) = reader else { return None };
    let doing = its.doing.get(&agent).filter(|_| queue.may_go())?;
    if let Some(link) = doing.link.filter(|_| doing.shows_notices) {
        // (a prompt is on its way to it, or a turn would fail at once: its account has nothing left)
        return (!matches!(doing.is, ActivityState::Working(_) | ActivityState::Parked(_))).then_some(Way::Notice(link));
    }
    let last = queue.waiting().rfind(|news| news.quiet != Some(true)).map(|news| news.seq);
    let sits_there = matches!(doing.is, ActivityState::Idle(_) | ActivityState::WaitingOnBackground(_));
    (sits_there && its.untold.get(&agent).copied() < last).then_some(Way::Nobodys)
}
pub(super) fn is_due(its: &Activity) -> bool {
    its.queues.iter().any(|(reader, queue)| way(its, *reader, queue).is_some())
}
pub(super) fn due(cx: &mut Cx<'_>) {
    let its = &cx.model.activity;
    let all: Vec<_> = its.queues.iter().filter_map(|(reader, queue)| Some((*reader, way(its, *reader, queue)?))).collect();
    for (reader, way) in all {
        match (way, reader) {
            (Way::Answer(request), _) => wait::calls(cx, reader, request),
            (Way::Notice(link), _) => {
                let news = changes(cx, reader, |queue| queue.notice(ANSWER_BYTES as usize)).flatten().expect("it may go");
                goes_over(cx, reader, Some(link));
                cx.send(link, CoreMessage::News(NewsMessage { news }));
            }
            (Way::Nobodys, Reader::Agent(agent)) => {
                let its = &mut cx.model.activity;
                let last = its.queues.get(&reader).expect("just seen").last();
                its.untold.insert(agent, last);
                cx.tell(Tells::Untold(agent));
            }
            (Way::Nobodys, Reader::Request(_)) => unreachable!("only an agent sits there"),
        }
    }
}
/// What a report takes along whose hook can show its agent a text. A `wait` that is open has nobody listening once a turn begins or is
/// over (`at_an_edge`). In the middle of one it is a tool beside another, and takes the news itself.
pub(super) fn for_hook(cx: &mut Cx<'_>, agent: AgentId, at_an_edge: bool) -> Vec<News> {
    let reader = Reader::Agent(agent);
    if !at_an_edge && cx.model.activity.waits.get(&reader).is_some() {
        return vec![];
    }
    let Some(closing) = changes(cx, reader, |queue| queue.for_hook(ANSWER_BYTES as usize)) else { return vec![] };
    wait::closed(cx, reader, closing.closed);
    let link = cx.link();
    goes_over(cx, reader, link);
    closing.gives
}

/// (Of one whose numbers this core can't read it says nothing, and tells it nothing: it would use one twice.)
pub(super) fn start(cx: &mut Cx<'_>) {
    let its = &mut cx.model.activity;
    let unread: BTreeSet<_> = its.told.unread().collect();
    let all: Vec<_> = its.doing.iter().filter(|(agent, _)| !unread.contains(agent)).map(|(agent, doing)| (*agent, doing.runs() && doing.activity.in_turn())).collect();
    for (agent, runs) in all {
        let HowFar { last, given, seen } = its.told.get(&agent).copied().unwrap_or_default();
        let (shown, waiting) = its.rows(agent).cloned().partition(|news| news.seq <= seen);
        let mut queue = Queue::again(last, given, waiting, shown);
        queue.turn(runs);
        its.queues.insert(Reader::Agent(agent), queue);
    }
}
pub(super) fn check(model: &Model) {
    let its = &model.activity;
    for (reader, queue) in its.queues.iter() {
        assert_eq!(queue.check(), Ok(()), "{reader:?}");
        assert_eq!(queue.waits(), its.waits.get(reader).map(|open| open.request), "{reader:?} waits, or doesn't");
        let Reader::Agent(agent) = reader else {
            assert!(queue.waits().is_some(), "{reader:?} waits no more, and is kept");
            continue;
        };
        let doing = its.doing.get(agent).unwrap_or_else(|| panic!("{agent} is gone, and there is something to tell it"));
        assert_eq!(queue.in_turn(), doing.runs() && doing.activity.in_turn(), "whether a turn of {agent} runs");
        assert!(its.rows(*agent).eq(all_of(queue)), "the store has something else to tell {agent}");
        let HowFar { last, given, .. } = its.told.get(agent).copied().unwrap_or_default();
        assert_eq!((last, given), (queue.last(), queue.given()), "the store counts otherwise for {agent}");
        assert_eq!(queue.is_under_way(), its.carriers.get(agent).is_some(), "who takes its news to {agent}?");
    }
    let is_there = |agent: &AgentId| its.queues.get(&Reader::Agent(*agent)).is_some();
    assert!(its.waits.iter().all(|(reader, _)| its.queues.get(reader).is_some()), "somebody waits, and nothing is ever told them");
    assert!(its.doing.iter().all(|(agent, _)| is_there(agent)) || its.told.has_unread(), "an agent is never told anything");
    // (that of an agent whose row this core can't read stays, for one that can)
    let is_kept = |agent: &AgentId| is_there(agent) || its.agents.has_unread() || its.told.has_unread();
    assert!(its.news.iter().all(|((agent, _), _)| is_kept(agent)) && its.told.iter().all(|(agent, _)| is_kept(agent)), "there is news for nobody");
}
