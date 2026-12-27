//! What an agent has to be told, and which way it gets there. The rules of one [`Queue`] are the protocol crate's and are proved there:
//! each thing arrives by one way, and none is lost. Here it gets a store, a clock, links and the requests that wait.
//!
//! | Who | gets it |
//! |---|---|
//! | one that waits, if its `wait` is for it | with the answer (`wait`) |
//! | one whose integration can show a notice, once no turn runs and it doesn't wait | over that link |
//! | one in a turn whose integration can put something into that | over that link, but only what somebody says to it ([`is_word`]). Whatever else there is waits for the end of the turn |
//! | one with a hook that can show it a text | with the answer to the hook's report |
//! | any other, once it sits idle | from a domain above: `News::Untold` says so. Whoever speaks with its harness gives it to it (`takes`), and whoever has only its terminal can type a line there |
//!
//! **How far each piece is stands in its own row, and nowhere else** (`deckhand_protocol::news::Is`): that it waits, that somebody was given
//! it, that it was shown. The [`Queue`] of an agent has beside that only what ends with the core: who takes some along now ([`By`]), and
//! which `wait` is open. Whatever else one could ask follows from these, and is worked out when it is asked.
//!
//! **Which way it goes is decided in `due`, in a unit of its own.** So all that one report brings is there by then, and a batch has all of
//! it. What couldn't be stored or sent now is due still.
//!
//! **An attempt has an owner and an end.** It ends when some of it was shown, when its owner says that it couldn't be, and when that owner is
//! gone or another one took its place. What is left is then offered again, after a failure not before [`REST`] is over.
//!
//! **What a task gave has a row of its own,** whole, as long as a piece of news names that task. The piece itself has as much of it as fits
//! into an answer, and `agent.status` the rest.

use std::{collections::BTreeSet, time::Duration};

use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    activity::ActivityState,
    agent::{MatchedNews, News, NewsItem, TaskNews},
    catalogue::ANSWER_BYTES,
    command::CommandName,
    error::{ErrorCode, Refusal},
    id::{AgentId, ConversationId, MailId, TaskId},
    limits::MATCHED_MAX,
    message::{CoreMessage, NewsMessage, NewsSeen},
    news::{Is, NeverGiven, Piece, Pieces, Queue, WAITING_MAX, wakes},
    number::Count,
    text::Line,
};
use serde::{Deserialize, Serialize};

use super::{
    Activity, News as Tells,
    agents::{self, Said},
    fits, wait,
    wait::Reader,
    watch,
};
use crate::{
    engine::{Cx, LinkId, Now},
    model::{Model, rows::Kept},
};

/// Whether it begins a turn, and ends a `wait` that is for nothing in particular. (A message that expects a reply does both, whatever is
/// said here.)
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Voice {
    Wakes,
    /// It goes along with whatever goes next.
    Quiet,
}
/// Who takes news to an agent now, and says then that it was shown them.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum By {
    /// Whoever is at the other end: an integration, a hook, a `wait`.
    Link(LinkId),
    /// A domain above, which speaks with its harness itself.
    Above,
}
/// The numbers of the last piece that there was, and of the last one for a conversation that is over. It stays as long as the agent, also
/// when there is nothing to tell: so no number is used twice.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct Numbers {
    last: Count,
    #[serde(default)]
    before: Count,
    /// The pieces that this run can't read, the newest `WAITING_MAX` of them. The next one that can has to know.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    missed: BTreeSet<Count>,
}
/// So long nobody is told again of what they couldn't show: else both would go round in a circle.
const REST: Duration = Duration::from_secs(5);
/// How many bytes are given at once, whichever way they go.
pub(super) fn room() -> usize {
    CommandName::Wait.entry().map_or(ANSWER_BYTES, |entry| entry.budget) as usize
}

// ---- the door

/// **Whoever has something to tell an agent does it with this,** and knows nothing of how it gets there: in the unit in which it
/// happened. To somebody who isn't there nothing is told.
pub fn tell(cx: &mut Cx<'_>, agent: AgentId, what: NewsItem, voice: Voice) {
    let at = cx.now().wall;
    let was_told = changes(cx, agent, |queue, its| {
        if let NewsItem::Task(TaskNews { task }) = &what
            && let Some(all) = &task.last_output
        {
            its.gave.insert((agent, task.task), all.as_str().to_string().into());
        }
        let what = with_those_before(queue, its, what);
        fits::pieces_of(what.clone()).into_iter().for_each(|piece| _ = queue.happened(its, at, piece, voice == Voice::Quiet));
        what
    });
    if let Some(what) = was_told {
        wait::is_said(cx, Reader::Agent(agent), &what);
    }
}
/// Whether any stored news or queue row of `agent` (or one with an unreadable key) couldn't be read by this build.
pub fn has_unread_news(model: &Model, agent: AgentId) -> bool {
    let its = &model[Activity];
    its.news.has_unread_key() || its.told.has_unread_key() || its.news.unread().any(|(of, _)| of == agent) || its.told.unread().any(|of| of == agent)
}
/// Whether this build can add news to `agent`'s queue: `CoreOutdated` if a newer build wrote its queue row.
pub fn can_tell(model: &Model, agent: AgentId) -> Result<(), Refusal> {
    if model[Activity].queues.get(&agent).is_none() && agents::is_there(model, agent) {
        return Err(Refusal::new(ErrorCode::CoreOutdated, "A newer Deckhand has written what that agent was told, and this one can't read it. So it can't tell it anything."));
    }
    Ok(())
}
/// **Whoever says something to another agent does it with this,** whether that is a message, a question or an answer. An error: that one is
/// over, or has given what it was started for, or this core can't keep anything for it, so nobody would ever hear it. `held_up` says whether
/// it waits.
pub fn says(cx: &mut Cx<'_>, agent: AgentId, word: NewsItem, voice: Voice) -> Result<(), Refusal> {
    can_tell(cx.model, agent)?;
    let is_over = |doing: &agents::Doing| matches!(doing.is, ActivityState::Exited(_)) || doing.activity.answers() && doing.activity.has_result() && !doing.activity.in_turn();
    if cx.model[Activity].doing.get(&agent).is_none_or(is_over) {
        return Err(Refusal::new(ErrorCode::Gone, "It has ended, so this came too late. With agent.resume it goes on, and can be told."));
    }
    tell(cx, agent, word, voice);
    Ok(())
}
/// What the first such piece waits for, for whoever sent it. `None`: it was given to its agent, or is in a moment.
pub fn held_up(model: &Model, agent: AgentId, which: impl Fn(&NewsItem) -> bool) -> Option<&'static str> {
    let its = &model[Activity];
    let piece = its.news_of(agent).find(|piece| piece.is == Is::Waits && which(&piece.news.news))?;
    let (doing, queue) = (its.doing.get(&agent)?, its.queues.get(&agent)?);
    let goes = match way(its, agent, queue) {
        Some((Way::Notice(_), _)) => true,
        Some((Way::IntoTurn(_), _)) => is_word(its, agent, &piece.news.news),
        Some((Way::Nobodys, _)) | None => queue.waits().is_some() && wait::is_over(model, Reader::Agent(agent)),
    };
    (!goes).then_some(match &doing.is {
        ActivityState::NotStarted(_) | ActivityState::Unknown(_) => "It waits until that agent says how it is.",
        ActivityState::Parked(_) => "It waits until there is room in that agent's account again.",
        _ if queue.is_under_way() => "It waits until that agent was shown what came before it.",
        _ if its.in_turn(agent) => "It waits for the end of that agent's turn, or for its next hook.",
        _ => "It waits for that agent's next turn.",
    })
}
/// Whether such a piece is still to come, or was given to somebody and nobody has said that it was shown: then it can come again.
pub fn is_held(model: &Model, agent: AgentId, which: impl Fn(&NewsItem) -> bool) -> bool {
    model[Activity].news_of(agent).any(|piece| piece.is != Is::Shown && which(&piece.news.news))
}
/// Fill in the sender's first conversation on the same piece. Never change what may already have been seen.
pub fn bind_sender(cx: &mut Cx<'_>, agent: AgentId, mail: MailId, conversation: &ConversationId) {
    let its = &mut cx.model[Activity];
    let seq = its.news_of(agent).find_map(|piece| {
        let waiting = piece.is == Is::Waits && !piece.was_given;
        (waiting && matches!(&piece.news.news, NewsItem::Mail(m) if m.mail == mail && m.from.conversation.is_none())).then_some(piece.news.seq)
    });
    if let Some(seq) = seq
        && let NewsItem::Mail(m) = &mut its.news.change(&(agent, seq)).expect("just seen").news.news
    {
        m.from.conversation = Some(conversation.clone());
    }
}
/// It isn't to be told any more. Whether nobody has been given it: then nobody ever will be. Else it counts as told.
pub fn withdraw(cx: &mut Cx<'_>, agent: AgentId, which: impl Fn(&NewsItem) -> bool) -> bool {
    let was_there = changes(cx, agent, |queue, its| queue.withdraw(its, which)).flatten().is_some();
    // (now it can be one that has nothing left to do)
    cx.tell(Tells::TakenBack(agent));
    was_there
}
/// None of these is for where the agent is now in its conversation. Nobody is told them there, over whichever link, nor by a `wait` among the
/// last ones. They come back as they were: whoever told them says them again once the agent is where they are for (`Follows`).
pub fn revoke(cx: &mut Cx<'_>, agent: AgentId, which: impl Fn(&NewsItem) -> bool) -> Vec<Piece> {
    let gone = changes(cx, agent, |queue, its| queue.revoke(its, which)).unwrap_or_default();
    cx.tell(Tells::TakenBack(agent));
    gone
}
/// The agent at the other end of this link was shown its news. (A number that it was never given says nothing, and nobody waits for an
/// answer.)
pub fn seen(cx: &mut Cx<'_>, agent: AgentId, link: LinkId, it: NewsSeen) {
    let _ = is_shown(cx, agent, By::Link(link), it.seq);
}
/// **For whoever speaks with a harness themselves,** when they hear `News::Untold`: what its agent is to be told now. Once it was, they
/// say so with `was_shown`, also if it was only some of it. If it couldn't be, `wasnt_shown`: then all of it comes again.
pub fn takes(cx: &mut Cx<'_>, agent: AgentId) -> Vec<News> {
    let in_turn = cx.model[Activity].in_turn(agent);
    changes(cx, agent, |queue, its| queue.notice(its, in_turn, By::Above, room())).flatten().unwrap_or_default()
}
pub fn was_shown(cx: &mut Cx<'_>, agent: AgentId, upto: Count) -> Result<(), NeverGiven> {
    is_shown(cx, agent, By::Above, upto)
}
pub fn wasnt_shown(cx: &mut Cx<'_>, agent: AgentId) {
    broke(cx, agent, By::Above);
}

// ---- what becomes of an agent

/// It is there from now on, and nothing was ever told it.
pub(super) fn comes(cx: &mut Cx<'_>, agent: AgentId) {
    cx.model[Activity].queues.insert(agent, Queue::default());
}
/// A turn of it began or ended.
pub(super) fn stirs(cx: &mut Cx<'_>, agent: AgentId) {
    changes(cx, agent, |queue, _| queue.stirs());
}
/// Another conversation runs in it now: what the one before wasn't told isn't for this one, nor what that has watched.
pub(super) fn dropped(cx: &mut Cx<'_>, agent: AgentId) {
    let closed = changes(cx, agent, |queue, its| queue.begins_anew(its));
    wait::closed(cx, agent, closed.flatten());
    watch::ends(cx, agent);
}
/// It has ended. What whoever started it has said to it, and nobody said that it was shown, came too late, and they are told so. It is there for
/// its next program.
pub(super) fn unheard(its: &Activity, agent: AgentId, starter: AgentId) -> Option<Line> {
    let of = |piece: &Piece| match &piece.news.news {
        NewsItem::Mail(it) => Some((it.mail, it.from.agent)),
        NewsItem::Reply(it) => Some((it.mail, it.from)),
        _ => None,
    };
    let all: BTreeSet<_> = its.news_of(agent).filter(|piece| piece.is != Is::Shown).filter_map(of).filter(|(_, from)| *from == starter).map(|(mail, _)| mail.to_string()).collect();
    let (n, names) = (all.len(), all.into_iter().collect::<Vec<_>>().join(", "));
    // (a long line is cut at its end, and what to do has to be left)
    (n > 0).then(|| Line::cleaned(&format!("Of what you sent it {n} came too late, for it ended first. With agent.resume it goes on, and hears that: {names}")))
}
/// Its program is over, or another one takes its place. What it wasn't told is for the next one.
pub(super) fn program_ended(cx: &mut Cx<'_>, agent: AgentId) {
    let closed = changes(cx, agent, |queue, _| queue.program_ended());
    wait::closed(cx, agent, closed.flatten());
}
/// Its record goes, and with it what this core can't read of what it was to be told.
pub(super) fn forgotten(cx: &mut Cx<'_>, agent: AgentId) {
    dropped(cx, agent);
    let its = &mut cx.model[Activity];
    its.queues.remove(&agent);
    its.told.remove(&agent);
    its.told.let_go_of(|of| of == Some(&agent));
    its.news.let_go_of(|key| key.is_some_and(|(of, _)| *of == agent));
    its.gave.let_go_of(|key| key.is_some_and(|(of, _)| *of == agent));
}
/// Whoever was to take it there won't: they are gone, another one speaks for the agent now, or they say so.
pub(super) fn broke(cx: &mut Cx<'_>, agent: AgentId, by: By) {
    let again_at = cx.now().mono.after(REST).0;
    changes(cx, agent, |queue, _| queue.broke(&by, again_at));
}
pub(super) fn went(cx: &mut Cx<'_>, link: LinkId) {
    let all: Vec<_> = cx.model[Activity].queues.iter().map(|(agent, _)| *agent).collect();
    all.into_iter().for_each(|agent| broke(cx, agent, By::Link(link)));
}
pub(super) fn is_shown(cx: &mut Cx<'_>, agent: AgentId, by: By, upto: Count) -> Result<(), NeverGiven> {
    let mut was_held: Vec<Count> =
        cx.model[Activity].news_of(agent).filter(|piece| piece.is != Is::Shown).filter_map(|piece| if let NewsItem::Item(it) = &piece.news.news { Some(it.item.rev) } else { None }).collect();
    was_held.sort_unstable();
    was_held.dedup();
    let mail: BTreeSet<_> = cx.model[Activity]
        .news_of(agent)
        .filter(|piece| piece.is != Is::Shown)
        .filter_map(|piece| match &piece.news.news {
            NewsItem::Mail(m) => Some(m.mail),
            _ => None,
        })
        .collect();
    changes(cx, agent, |queue, its| queue.seen(its, &by, upto)).unwrap_or(Err(NeverGiven))?;
    let mail: Vec<_> = mail.into_iter().filter(|&id| !is_held(cx.model, agent, |news| matches!(news, NewsItem::Mail(m) if m.mail == id))).collect();
    let shown = was_held.into_iter().filter(|rev| !is_held(cx.model, agent, |news| matches!(news, NewsItem::Item(it) if it.item.rev == *rev))).collect();
    // (nobody looks whether it is done now: the turn that begins with that can be said to begin only after this)
    if !mail.is_empty() {
        cx.tell(Tells::MailShown(agent, mail));
    }
    cx.tell(Tells::Shown(agent, shown));
    Ok(())
}

/// **What somebody says to this agent itself:** a word of whoever started it, a question of one that it started, or what came of a question of
/// its own. That goes into a turn that runs, and ends every `wait`. It goes by what is known here, and not by what whoever sent it says.
pub(super) fn is_word(its: &Activity, agent: AgentId, news: &NewsItem) -> bool {
    match news {
        NewsItem::Mail(it) => its.parent(agent) == Some(it.from.agent) || it.expects_reply && its.parent(it.from.agent) == Some(agent),
        NewsItem::Reply(_) | NewsItem::Answer(_) => true,
        _ => false,
    }
}

// ---- a queue

/// The rows of one agent.
pub(super) struct Its<'a> {
    agent: AgentId,
    news: &'a mut Kept<(AgentId, Count), Piece>,
    gave: &'a mut Kept<(AgentId, TaskId), Said>,
    /// Tasks of which a piece went.
    went: BTreeSet<TaskId>,
}
fn task_of(news: &News) -> Option<TaskId> {
    if let NewsItem::Task(it) = &news.news { Some(it.task.task) } else { None }
}
fn rows_of(all: &Kept<(AgentId, Count), Piece>, agent: AgentId) -> impl DoubleEndedIterator<Item = &Piece> + Clone {
    all.range((agent, Count::default())..=(agent, Count::MAX)).map(|(_, piece)| piece)
}
impl Pieces for Its<'_> {
    fn all(&self) -> impl DoubleEndedIterator<Item = &Piece> + Clone {
        rows_of(self.news, self.agent)
    }
    fn put(&mut self, mut piece: Piece) {
        if piece.is == Is::Shown
            && let NewsItem::Answer(it) = &mut piece.news.news
        {
            // (its agent has it as the user typed it, and nobody else needs it. Hiding what is secret in it wouldn't do: a part can end
            // in the middle of that)
            it.text_gone = it.text.take().map(|_| true).or(it.text_gone);
        }
        self.news.insert((self.agent, piece.news.seq), piece);
    }
    fn take(&mut self, seq: Count) -> Option<Piece> {
        let piece = self.news.remove(&(self.agent, seq))?;
        self.went.extend(task_of(&piece.news));
        Some(piece)
    }
}
impl Its<'_> {
    /// What a task gave goes with the last piece that names it.
    fn tidy(&mut self) {
        for task in std::mem::take(&mut self.went) {
            if !self.all().any(|piece| task_of(&piece.news) == Some(task)) {
                self.gave.remove(&(self.agent, task));
            }
        }
    }
}
/// **The only place where a queue changes,** and its rows with it. `None`: there is no such agent.
pub(super) fn changes<T>(cx: &mut Cx<'_>, agent: AgentId, change: impl FnOnce(&mut Queue<By>, &mut Its<'_>) -> T) -> Option<T> {
    let all = &mut cx.model[Activity];
    let mut queue = all.queues.get(&agent)?.clone();
    let mut its = Its { agent, news: &mut all.news, gave: &mut all.gave, went: BTreeSet::new() };
    let came = change(&mut queue, &mut its);
    its.tidy();
    let (last, before) = queue.numbers();
    let was = all.told.get(&agent).cloned().unwrap_or_default();
    if (was.last, was.before) != (last, before) {
        all.told.insert(agent, Numbers { last, before, ..was });
    }
    if all.queues.get(&agent) != Some(&queue) {
        all.queues.insert(agent, queue);
    }
    Some(came)
}
/// What `gives` gives goes with the answer to this request, over its link. If nobody is there any more, nobody will say that it was shown.
pub(super) fn with_the_answer<T>(cx: &mut Cx<'_>, agent: AgentId, gives: impl FnOnce(&mut Queue<By>, &mut Its<'_>, By) -> T) -> Option<T> {
    let link = cx.link();
    let by = link.map_or(By::Above, By::Link);
    let given = changes(cx, agent, |queue, its| gives(queue, its, by));
    if link.is_none() {
        broke(cx, agent, by);
    }
    given
}
impl Activity {
    pub(super) fn news_of(&self, agent: AgentId) -> impl DoubleEndedIterator<Item = &Piece> + Clone {
        rows_of(&self.news, agent)
    }
    /// Whether something waits for it that begins a turn. So it goes on, whatever it does now.
    pub(super) fn is_woken(&self, agent: AgentId) -> bool {
        wakes(self.news_of(agent))
    }
    /// All that a task of this agent gave, as long as a piece of news names it.
    pub(super) fn gave(&self, agent: AgentId, task: TaskId) -> Option<&Said> {
        self.gave.get(&(agent, task))
    }
}

/// Of one task that prints line after line while nobody is given any, there is one piece of news: as many lines as go in one, and how
/// many more there were.
fn with_those_before(queue: &mut Queue<By>, its: &mut Its<'_>, what: NewsItem) -> NewsItem {
    let NewsItem::Matched(mut new) = what else { return what };
    let task = new.task.task;
    let is_of_it = |news: &NewsItem| matches!(news, NewsItem::Matched(it) if it.task.task == task);
    if let Some(NewsItem::Matched(MatchedNews { mut lines, more, .. })) = queue.withdraw(its, is_of_it) {
        lines.append(&mut new.lines);
        let left_out = lines.len().saturating_sub(MATCHED_MAX);
        // (the last ones say how it stands now)
        lines.drain(..left_out);
        let all = more.unwrap_or_default().plus(new.more.map_or(0, Count::get)).plus(left_out as u64);
        (new.lines, new.more) = (lines, Some(all).filter(|all| *all > Count::default()));
    }
    NewsItem::Matched(new)
}

// ---- the ways

#[derive(Clone, Copy)]
enum Way {
    Notice(LinkId),
    IntoTurn(LinkId),
    /// It is idle, and nothing takes it there.
    Nobodys,
}
/// Where to with what this agent has to be told, and from when on.
fn way(its: &Activity, agent: AgentId, queue: &Queue<By>) -> Option<(Way, Moment)> {
    let doing = its.doing.get(&agent)?;
    if let Some(link) = doing.link.filter(|_| doing.steers && its.in_turn(agent)) {
        let goes = !matches!(doing.is, ActivityState::Parked(_)) && queue.may_go_into_turn(its.news_of(agent), &By::Link(link), |news| is_word(its, agent, &news.news));
        return goes.then_some((Way::IntoTurn(link), Moment(0)));
    }
    if let Some(link) = doing.link.filter(|_| doing.shows_notices) {
        // (a prompt is on its way to it, or a turn would fail at once: its account has nothing left)
        let can_begin = !matches!(doing.is, ActivityState::Working(_) | ActivityState::Parked(_));
        return (can_begin && queue.may_go(its.news_of(agent), its.in_turn(agent), Some(&By::Link(link)))).then_some((Way::Notice(link), Moment(0)));
    }
    let sits_there = matches!(doing.is, ActivityState::Idle(_) | ActivityState::WaitingOnBackground(_));
    let from = sits_there.then(|| queue.is_to_be_offered(its.news_of(agent), false))??;
    Some((Way::Nobodys, Moment(from)))
}
pub(super) fn next(its: &Activity, now: Now) -> Option<Moment> {
    its.queues.iter().filter_map(|(agent, queue)| way(its, *agent, queue)).map(|(_, from)| from.max(now.mono)).min()
}
pub(super) fn due(cx: &mut Cx<'_>, now: Now) {
    let all: Vec<_> = cx.model[Activity].queues.iter().map(|(agent, _)| *agent).collect();
    for agent in all {
        goes(cx, agent, now);
    }
}
/// All that may go to this agent now: also what a batch had no room for, if that goes right after it.
fn goes(cx: &mut Cx<'_>, agent: AgentId, now: Now) {
    let goes = |its: &Activity| way(its, agent, its.queues.get(&agent)?).filter(|(_, from)| *from <= now.mono);
    while let Some((way, _)) = goes(&cx.model[Activity]) {
        match way {
            Way::Notice(link) => {
                let news = changes(cx, agent, |queue, its| queue.notice(its, false, By::Link(link), room())).flatten().expect("it may go");
                cx.send(link, CoreMessage::News(NewsMessage { news }));
            }
            Way::IntoTurn(link) => {
                let words: BTreeSet<_> = cx.model[Activity].news_of(agent).filter(|piece| is_word(&cx.model[Activity], agent, &piece.news.news)).map(|piece| piece.news.seq).collect();
                let news = changes(cx, agent, |queue, its| queue.into_turn(its, By::Link(link), room(), |news| words.contains(&news.seq))).flatten().expect("it may go");
                cx.send(link, CoreMessage::News(NewsMessage { news }));
            }
            Way::Nobodys => {
                changes(cx, agent, |queue, _| queue.offered());
                cx.tell(Tells::Untold(agent));
            }
        }
    }
}
/// What a report takes along whose hook can show its agent a text. A `wait` that is open has nobody listening once a turn begins or is
/// over (`is_edge`). In the middle of one it is a tool beside another, and takes the news itself.
pub(super) fn for_hook(cx: &mut Cx<'_>, agent: AgentId, is_edge: bool) -> Vec<News> {
    if !is_edge && cx.model[Activity].waits.get(&Reader::Agent(agent)).is_some() {
        return vec![];
    }
    let Some(closing) = with_the_answer(cx, agent, |queue, its, by| queue.for_hook(its, by, room())) else { return vec![] };
    wait::closed(cx, agent, closing.closed);
    closing.gives
}

/// (Of one whose numbers this core can't read it says nothing, and tells it nothing: it would use one twice.)
pub(super) fn start(cx: &mut Cx<'_>) {
    let its = &cx.model[Activity];
    let unread: BTreeSet<_> = its.told.unread().collect();
    let all: Vec<_> = its.doing.iter().map(|(agent, _)| *agent).filter(|agent| !unread.contains(agent)).collect();
    for agent in all {
        let Numbers { last, before, missed } = cx.model[Activity].told.get(&agent).cloned().unwrap_or_default();
        comes(cx, agent);
        changes(cx, agent, |queue, its| *queue = Queue::again(last, before, &missed, its));
        let its = &mut cx.model[Activity];
        let mut misses: BTreeSet<_> = its.news.unread().filter(|(of, _)| *of == agent).map(|(_, seq)| seq).collect();
        while misses.len() > WAITING_MAX {
            misses.pop_first();
        }
        if misses != missed {
            let was = its.told.get(&agent).cloned().unwrap_or_default();
            its.told.insert(agent, Numbers { missed: misses, ..was });
        }
    }
}
pub(super) fn check(model: &Model) {
    let its = &model[Activity];
    for (agent, queue) in its.queues.iter() {
        assert_eq!(queue.check(its.news_of(*agent)), Ok(()), "{agent}");
        assert_eq!(queue.waits(), its.waits.get(&Reader::Agent(*agent)).map(|open| open.request), "{agent} waits, or doesn't");
        assert!(its.doing.get(agent).is_some(), "{agent} is gone, and there is something to tell it");
        let Numbers { last, before, missed } = its.told.get(agent).cloned().unwrap_or_default();
        assert!(missed.len() <= WAITING_MAX, "{agent}: more is written down than can wait");
        assert_eq!((last, before), queue.numbers(), "the store counts otherwise for {agent}");
    }
    let is_there = |agent: &AgentId| its.queues.get(agent).is_some();
    assert!(its.doing.iter().all(|(agent, _)| is_there(agent)) || its.told.has_unread(), "an agent is never told anything");
    // (that of an agent whose row this core can't read stays, for one that can)
    let is_kept = |agent: &AgentId| is_there(agent) || its.agents.has_unread() || its.told.has_unread();
    assert!(its.news.iter().all(|((agent, _), _)| is_kept(agent)) && its.told.iter().all(|(agent, _)| is_kept(agent)), "there is news for nobody");
    let named: BTreeSet<_> = its.news.iter().filter_map(|((agent, _), piece)| Some((*agent, task_of(&piece.news)?))).collect();
    assert!(its.gave.iter().all(|(key, _)| named.contains(key)) || its.news.has_unread(), "it is kept what a task gave of which nobody is told");
}
