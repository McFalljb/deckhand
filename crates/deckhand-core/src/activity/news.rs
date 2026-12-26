//! What an agent has to be told. **This is the door and no more: part 2 of W2-H builds what is behind it** (`Queue` in the store, how
//! news reaches its agent, `wait`, watches). Until then it is kept for as long as the core runs, and nobody is shown it.

use deckhand_protocol::{
    agent::{News, NewsItem},
    id::AgentId,
    message::NewsSeen,
    news::Queue,
};

use crate::engine::Cx;

/// **Whoever has something to tell an agent does it with this,** and knows nothing of how it gets there: in the unit in which it
/// happened. To somebody who isn't there nothing is told.
pub fn tell(cx: &mut Cx<'_>, agent: AgentId, what: NewsItem) {
    let at = cx.now().wall;
    // (part 2: whether it ends an open `wait`, and which way it takes, once the whole unit has said what it has to say)
    changes(cx, agent, |queue| _ = queue.happened(at, what, false));
}
/// A turn of it began or ended.
pub(super) fn turn(cx: &mut Cx<'_>, agent: AgentId, runs: bool) {
    changes(cx, agent, |queue| queue.turn(runs));
}
/// Another conversation runs in it now: what the one before wasn't told isn't for this one. (Part 2: its numbers go on, its
/// `wait` ends, and what is on its way counts for nothing.)
pub(super) fn dropped(cx: &mut Cx<'_>, agent: AgentId) {
    cx.model.activity.news.remove(&agent);
}
/// Its record went.
pub(super) fn forgotten(cx: &mut Cx<'_>, agent: AgentId) {
    cx.model.activity.news.remove(&agent);
}
/// What a hook takes along that can show its agent a text. (Part 2: `Queue::for_hook`, as much as fits the command's budget.)
pub(super) fn for_hook(_: &mut Cx<'_>, _: AgentId) -> Vec<News> {
    vec![]
}
/// The agent whose link this is was shown its news. (Part 2)
pub fn seen(_: &mut Cx<'_>, _: NewsSeen) {}

fn changes(cx: &mut Cx<'_>, agent: AgentId, change: impl FnOnce(&mut Queue)) {
    let its = &mut cx.model.activity;
    if its.agents.get(&agent).is_some() {
        let mut queue = its.news.get(&agent).cloned().unwrap_or_default();
        change(&mut queue);
        its.news.insert(agent, queue);
    }
}
