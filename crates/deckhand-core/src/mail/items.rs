//! What an agent asks its user without waiting for it: it leaves the question, goes on, and hears the answer once there is one.
//!
//! | What happens | The question | Its agent |
//! |---|---|---|
//! | the agent asks | is open, with a revision that none has had | |
//! | it asks the same again, by the same name | stays, with its answer | |
//! | it asks something else by that name | is another one, and open | |
//! | the same, and the answer is on its way | stays | is refused: `already_answered` |
//! | it asks one more than may wait | the oldest open one from elsewhere goes for it | is refused if there is none: `queue_full` |
//! | it takes it back | is withdrawn, or `already_answered` | |
//! | the user answers, or changes an answer that nobody was given yet | has an answer, with a revision of its own | is told |
//! | the agent goes elsewhere in the tree of its conversation | isn't shown there. An answer of which it hasn't said that it was shown is held, and the user sees that | is told once it is back, and nothing of it elsewhere |
//! | it says that it was shown the answer | is over, as one that was withdrawn is. The last of those are kept | |
//! | it says for the first time where in its conversation it is | was asked there | |
//! | another conversation begins in it, or it is gone for good | goes | |
//!
//! **An answer is for one question:** whoever gives it says the revision that they saw. And whoever changes one says which.
//!
//! **What the agent wrote and what the user answered are two things,** also in what the agent is told: its own words stand in `asked`, and the
//! user's in `state`. Nobody but the two is told what the answer is.
//!
//! **An answer is on its way until somebody says that the agent was shown it.** Until then it can come again, so its question stays as it is.
//!
//! **A question waits until it is over, wherever its agent is.** So many may wait in all the places together: the user can answer any of them
//! at any time, and no answer goes before its agent was shown it. Where the agent is only decides what it is told and shown.
//!
//! How far an answer is on its way, `activity` knows, and nobody writes that down here a second time: only whether it stands among the
//! news of its agent at all, and of one that was taken from there again, whether somebody had been given it.

use std::collections::BTreeSet;

use deckhand_protocol::{
    agent::{ItemNews, NewsItem},
    caller::Caller,
    command::{
        agents::{
            ActionItem, ActionItemAnswer, ActionItemList, ActionItemListReply, ActionItemSet, ActionItemState, ActionItemWithdraw, ItemAnswered, ItemOpen, ItemWithdrawn, OPTIONS_MAX, may_write,
        },
        desk::Done,
    },
    error::{ErrorCode, Refusal},
    id::AgentId,
    news::Is,
    number::Count,
    text::{Line, Text},
};
use serde::{Deserialize, Serialize};

use super::{Mail, cleaned, find, in_its_tab, is_name, line, next, refuse};
use crate::{
    activity::{self, Voice},
    engine::{Cx, Handle, Outcome},
    limits::{ANSWER_BYTES_MAX, ITEM_ABOUT_BYTES_MAX, ITEM_CONTEXT_BYTES_MAX, ITEM_LINE_BYTES_MAX, ITEM_NAME_BYTES_MAX, ITEMS_KEPT_MAX, ITEMS_MAX},
    model::Model,
    views::See,
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Item {
    /// Its state never says `held`: that is worked out for whoever looks.
    it: ActionItem,
    /// Where in its conversation the agent was when it asked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    position: Option<Line>,
    /// The answer that there is stands among the agent's news, or was shown it.
    #[serde(default)]
    told: bool,
    /// Somebody was given it, and then the agent went elsewhere. It can have read it, so it isn't changed any more.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    given: bool,
    /// The order in which it became over (withdrawn, or shown to its agent): the oldest-finished go first, not the oldest-asked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    over: Option<Count>,
}
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub(super) struct Asker {
    /// The revision of its last question. It stays when that goes, so that none is used twice.
    last: Count,
    /// Where in its conversation it is now.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    position: Option<Line>,
}
impl Item {
    fn answer(&self) -> Option<&ItemAnswered> {
        if let ActionItemState::Answered(it) = &self.it.state { Some(it) } else { None }
    }
    /// Nobody has to do anything about it any more: it was withdrawn, or its agent was shown the answer. Where that is changes nothing about it.
    fn is_over(&self, model: &Model, agent: AgentId) -> bool {
        match self.it.state {
            ActionItemState::Open(_) => false,
            ActionItemState::Withdrawn(_) => true,
            ActionItemState::Answered(_) => self.over.is_some() || self.told && !activity::has_unread_news(model, agent) && !activity::is_held(model, agent, is(self.it.rev)),
        }
    }
}
fn is(rev: Count) -> impl Fn(&NewsItem) -> bool {
    move |news| matches!(news, NewsItem::Item(it) if it.item.rev == rev)
}
/// All of an agent's, the oldest first.
fn all(model: &Model, agent: AgentId) -> impl DoubleEndedIterator<Item = (Count, &Item)> {
    model[Mail].items.range((agent, Count::default())..=(agent, Count::MAX)).map(|((_, rev), item)| (*rev, item))
}
fn position(model: &Model, agent: AgentId) -> Option<&Line> {
    model[Mail].askers.get(&agent)?.position.as_ref()
}
/// Those of the place where it is now.
fn here(model: &Model, agent: AgentId) -> impl DoubleEndedIterator<Item = (Count, &Item)> {
    all(model, agent).filter(move |(_, item)| item.position.as_ref() == position(model, agent))
}
fn named(model: &Model, agent: AgentId, name: &Line) -> Option<(Count, Item)> {
    here(model, agent).find(|(_, item)| item.it.asked.item == *name).map(|(rev, item)| (rev, item.clone()))
}

/// Only an open question where the agent is now counts towards its tab's dot or a reply in a banner.
pub(super) fn mark(cx: &mut Cx<'_>, agent: AgentId) {
    let open = here(cx.model, agent).any(|(_, item)| matches!(item.it.state, ActionItemState::Open(_)));
    crate::sessions::asks_by(cx, agent, open);
}

// ---- its agent

/// What it asks, as it is kept. It is told what is too long, and nothing of it is cut: the user would answer half a question.
fn checked(mut it: ActionItemSet) -> Result<ActionItemSet, Refusal> {
    let fits = |what: &str, text: &str, most: usize| if text.len() > most { refuse(format!("{what} is too long: {most} bytes at most.")) } else { Ok(()) };
    let says = |what: &str, it: &mut Line, most: usize| {
        fits(what, it.as_str(), most)?;
        *it = line(it);
        if it.as_str().is_empty() { refuse(format!("{what} says nothing.")) } else { Ok(()) }
    };
    if !is_name(&it.item, ITEM_NAME_BYTES_MAX, "-_") {
        return refuse(format!("`item` is a short name for the question: at most {ITEM_NAME_BYTES_MAX} letters, digits, - and _."));
    }
    says("The question", &mut it.question, ITEM_LINE_BYTES_MAX)?;
    if it.options.as_ref().is_some_and(|options| options.len() > OPTIONS_MAX) {
        return refuse(format!("A question has at most {OPTIONS_MAX} options."));
    }
    for option in it.options.iter_mut().flatten() {
        says("An option's label", &mut option.label, ITEM_LINE_BYTES_MAX)?;
        option.about.iter_mut().try_for_each(|about| fits("What is said about an option", about.as_str(), ITEM_ABOUT_BYTES_MAX).map(|()| *about = line(about)))?;
    }
    for (what, text, most) in [("`context`", &mut it.context, ITEM_CONTEXT_BYTES_MAX), ("`otherwise`", &mut it.otherwise, ITEM_ABOUT_BYTES_MAX)] {
        text.iter_mut().try_for_each(|text| fits(what, text.as_str(), most).map(|()| *text = Text::new(cleaned(text.as_str())).expect("it is short")))?;
    }
    Ok(it)
}
fn is_answered() -> Refusal {
    Refusal::new(ErrorCode::AlreadyAnswered, "The user has answered this already, and you are told the answer. Go by that first.")
}
impl Handle<Mail> for ActionItemSet {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let (agent, asked) = (in_its_tab(cx)?, checked(self)?);
        activity::can_tell(cx.model, agent)?;
        let before = named(cx.model, agent, &asked.item);
        if let Some((_, item)) = &before {
            if item.it.asked == asked && !matches!(item.it.state, ActionItemState::Withdrawn(_)) {
                return Ok(Done {}.into());
            }
            if item.answer().is_some() && !item.is_over(cx.model, agent) {
                return Err(is_answered());
            }
        }
        let before = before.map(|(rev, _)| rev);
        let waits: Vec<_> = all(cx.model, agent).filter(|(rev, item)| Some(*rev) != before && !item.is_over(cx.model, agent)).collect();
        let too_many = (waits.len() + 1).saturating_sub(ITEMS_MAX);
        let is_from_elsewhere = |item: &Item| matches!(item.it.state, ActionItemState::Open(_)) && item.position.as_ref() != position(cx.model, agent);
        let give_way: Vec<_> = waits.into_iter().filter(|(_, item)| is_from_elsewhere(item)).map(|(rev, _)| rev).take(too_many).collect();
        if give_way.len() < too_many {
            let why =
                format!("The user has {ITEMS_MAX} of your questions already, those included whose answer you haven't been told. Take back what isn't needed any more, with action_item.withdraw.");
            return Err(Refusal::new(ErrorCode::QueueFull, why));
        }
        let now = cx.now();
        let its = &mut cx.model[Mail];
        let mut asker = its.askers.get(&agent).cloned().unwrap_or_default();
        asker.last = next(asker.last, now);
        let free_text = may_write(asked.options.as_deref(), asked.only_options);
        let it = ActionItem { asked, rev: asker.last, state: ActionItemState::Open(ItemOpen {}), free_text };
        before.iter().chain(&give_way).for_each(|rev| _ = its.items.remove(&(agent, *rev)));
        its.items.insert((agent, asker.last), Item { it, position: asker.position.clone(), told: false, given: false, over: None });
        its.askers.insert(agent, asker);
        mark(cx, agent);
        Ok(Done {}.into())
    }
}
impl Handle<Mail> for ActionItemWithdraw {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let agent = in_its_tab(cx)?;
        activity::can_tell(cx.model, agent)?;
        let (rev, item) = named(cx.model, agent, &self.item).ok_or_else(|| Refusal::new(ErrorCode::NotFound, "You haven't asked anything by this name."))?;
        if item.answer().is_some() {
            return Err(is_answered());
        }
        change(cx, agent, rev, |item| item.it.state = ActionItemState::Withdrawn(ItemWithdrawn {}));
        tidies(cx, agent, &[rev]);
        mark(cx, agent);
        Ok(Done {}.into())
    }
}
impl Handle<Mail> for ActionItemList {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<ActionItemListReply> {
        let agent = in_its_tab(cx)?;
        activity::can_tell(cx.model, agent)?;
        let see = cx.see();
        Ok(ActionItemListReply { items: here(see.model, agent).filter_map(|(_, item)| for_reader(&see, agent, item)).collect() }.into())
    }
}

// ---- the user

/// What they say to it, if it can be said to this. (An option that they name twice counts once.)
fn takes(it: &ActionItem, chosen: Vec<u32>, text: Option<Text>) -> Result<(Vec<Line>, Option<Text>), Refusal> {
    let options = it.asked.options.as_deref().unwrap_or_default();
    let places: BTreeSet<_> = chosen.into_iter().collect();
    // (in the words of whoever asked, and in their order)
    let Some(chosen) = places.into_iter().map(|place| Some(options.get(place as usize)?.label.clone())).collect::<Option<Vec<_>>>() else {
        return refuse("That isn't the place of one of the options.");
    };
    let text = text.filter(|text| !text.as_str().trim().is_empty());
    match (chosen.len(), &text) {
        (0, None) => refuse("Choose an option, or write an answer."),
        (2.., _) if it.asked.several != Some(true) => refuse("Only one of the options can be chosen."),
        (_, Some(_)) if !it.free_text => refuse("The agent wants one of its options."),
        (_, Some(text)) if text.as_str().len() > ANSWER_BYTES_MAX => refuse(format!("The answer is too long: {ANSWER_BYTES_MAX} bytes at most.")),
        _ => Ok((chosen, text)),
    }
}
impl Handle<Mail> for ActionItemAnswer {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let Self { agent, item: name, rev, changes, chosen, text } = self;
        let agent = find(cx, agent)?;
        let is_as_seen = |item: &&Item| item.it.asked.item == name && !matches!(item.it.state, ActionItemState::Withdrawn(_));
        let item = cx.model[Mail].items.get(&(agent, rev)).filter(is_as_seen);
        let item = item.ok_or_else(|| Refusal::new(ErrorCode::Stale, "The agent has changed this question or taken it back, so your answer wasn't sent."))?;
        let before = item.answer().map(|it| it.rev);
        if changes != before {
            return Err(match changes {
                None => Refusal::new(ErrorCode::AlreadyAnswered, "This was answered already."),
                Some(_) => Refusal::new(ErrorCode::Stale, "The answer that this one was to change is another by now."),
            });
        }
        let (chosen, text) = takes(&item.it, chosen.unwrap_or_default(), text)?;
        activity::can_tell(cx.model, agent)?;
        if item.given || item.told && !activity::withdraw(cx, agent, is(rev)) {
            return Err(Refusal::new(ErrorCode::AlreadyAnswered, "The agent was given your answer already, so it can't be changed any more."));
        }
        let state = ActionItemState::Answered(ItemAnswered { chosen, rev: before.unwrap_or_default().plus(1), text, shortened: None, held: None });
        change(cx, agent, rev, |item| (item.it.state, item.told) = (state, false));
        tells(cx, agent);
        mark(cx, agent);
        Ok(Done {}.into())
    }
}

// ---- what becomes of them

fn change(cx: &mut Cx<'_>, agent: AgentId, rev: Count, change: impl FnOnce(&mut Item)) {
    change(cx.model[Mail].items.change(&(agent, rev)).expect("just seen"));
}
/// Whatever was answered where it is now, and it wasn't told yet.
fn tells(cx: &mut Cx<'_>, agent: AgentId) {
    if activity::can_tell(cx.model, agent).is_err() {
        return;
    }
    let new: Vec<_> = here(cx.model, agent).filter(|(_, item)| item.answer().is_some() && !item.told).map(|(rev, item)| (rev, item.it.clone())).collect();
    for (rev, item) in new {
        change(cx, agent, rev, |item| item.told = true);
        activity::tell(cx, agent, NewsItem::Item(ItemNews { item }), Voice::Wakes);
    }
}
/// Its integration says where in the conversation it is. **Nothing that was asked elsewhere is told here,** also if somebody was given it
/// there.
pub(super) fn is_at(cx: &mut Cx<'_>, agent: AgentId, position: &Line) {
    // (of one whose row or queue this core can't read nothing is known, and nothing is written over it)
    if activity::can_tell(cx.model, agent).is_err() {
        return;
    }
    let mut asker = match cx.model[Mail].askers.find(&agent) {
        Some(Ok(asker)) => asker.clone(),
        Some(Err(_)) => return,
        None => Asker::default(),
    };
    if asker.position.as_ref() == Some(position) {
        return;
    }
    if asker.position.is_none() {
        // (nobody had said that before, so whatever it has asked it asked here)
        let its: Vec<_> = here(cx.model, agent).map(|(rev, _)| rev).collect();
        its.into_iter().for_each(|rev| change(cx, agent, rev, |item| item.position = Some(position.clone())));
    } else {
        for piece in activity::revoke(cx, agent, |news| matches!(news, NewsItem::Item(_))) {
            // (one that it was shown it has, and it isn't told that again)
            if let NewsItem::Item(it) = piece.news.news
                && piece.is != Is::Shown
                && let Some(item) = cx.model[Mail].items.change(&(agent, it.item.rev))
            {
                (item.told, item.given) = (false, item.given || piece.is == Is::Given || piece.was_given);
            }
        }
    }
    asker.position = Some(position.clone());
    cx.model[Mail].askers.insert(agent, asker);
    tells(cx, agent);
    mark(cx, agent);
}
/// Another conversation runs in it: nobody there has asked any of this. (Its news went with the one before.)
pub(super) fn ends(cx: &mut Cx<'_>, agent: AgentId) {
    let its = &mut cx.model[Mail];
    its.items.remove_each(|(whose, _), _| *whose == agent);
    if its.askers.get(&agent).is_some_and(|asker| asker.position.is_some()) {
        its.askers.change(&agent).expect("just seen").position = None;
    }
    mark(cx, agent);
}
pub(super) fn forgotten(cx: &mut Cx<'_>, agent: AgentId) {
    ends(cx, agent);
    let its = &mut cx.model[Mail];
    its.askers.remove(&agent);
    its.askers.let_go_of(|of| of == Some(&agent));
    its.items.let_go_of(|key| key.is_some_and(|(of, _)| *of == agent));
}
/// Of those that are over the oldest-finished go. **Whenever one is over by now:** it was withdrawn, or its agent was shown news.
pub(super) fn tidies(cx: &mut Cx<'_>, agent: AgentId, finished: &[Count]) {
    let model = &*cx.model;
    let mut next_over = all(model, agent).filter_map(|(_, item)| item.over).max().unwrap_or_default();
    for &rev in finished {
        if cx.model[Mail].items.get(&(agent, rev)).is_some_and(|item| item.over.is_none()) {
            next_over = next_over.plus(1);
            change(cx, agent, rev, |item| item.over = Some(next_over));
        }
    }
    let model = &*cx.model;
    let mut over: Vec<_> = all(model, agent).filter(|(_, item)| item.is_over(model, agent)).map(|(rev, item)| (item.over, rev)).collect();
    over.sort_unstable();
    let too_many = over.len().saturating_sub(ITEMS_KEPT_MAX);
    over.into_iter().take(too_many).for_each(|(_, rev)| _ = cx.model[Mail].items.remove(&(agent, rev)));
}

// ---- who is told what

/// Those that are open where the agent is, and every answer that it doesn't have yet.
pub(super) fn shown(see: &See<'_>, agent: AgentId) -> Vec<ActionItem> {
    let is_here = |item: &Item| item.position.as_ref() == position(see.model, agent);
    let is_shown = |item: &Item| !item.is_over(see.model, agent) && (item.answer().is_some() || is_here(item));
    all(see.model, agent).filter(|(_, item)| is_shown(item)).filter_map(|(_, item)| for_reader(see, agent, item)).collect()
}
/// `None`: it is the agent itself that looks, and it asked that elsewhere. There it isn't told what the answer is, by whichever way.
fn for_reader(see: &See<'_>, agent: AgentId, item: &Item) -> Option<ActionItem> {
    let is_itself = matches!(see.who, Caller::Agent { agent: own, .. } if *own == agent);
    if is_itself && (item.position.as_ref() != position(see.model, agent) || activity::can_tell(see.model, agent).is_err()) {
        return None;
    }
    let is_told = see.who.is_user() || is_itself;
    let mut it = item.it.clone();
    if let ActionItemState::Answered(answer) = &mut it.state {
        answer.held = (!item.told).then_some(true);
        if !is_told {
            (answer.chosen, answer.text) = (vec![], None);
        }
    }
    let mut shown = see.all(it.clone());
    if let (ActionItemState::Answered(shown), ActionItemState::Answered(whole)) = (&mut shown.state, &it.state) {
        shown.shortened = (shown.text != whole.text).then_some(true);
    }
    Some(shown)
}

pub(super) fn check(model: &Model) {
    let its = &model[Mail];
    let mut names = BTreeSet::new();
    for ((agent, rev), item) in its.items.iter() {
        let Some(asker) = its.askers.get(agent) else {
            assert!(its.askers.has_unread(), "{agent} has asked something, and nobody knows of it");
            continue;
        };
        assert!(item.it.rev == *rev && *rev <= asker.last, "a question of {agent} has the revision {rev}, and its last one {}", asker.last);
        assert!(names.insert((agent, &item.position, &item.it.asked.item)), "{agent} has two questions of one name in one place");
        let is_here = item.position == asker.position;
        assert!(!item.told || item.answer().is_some(), "{agent} was told an answer that nobody gave");
        assert!(item.told || item.answer().is_none() || !is_here, "{agent} is where it asked, and isn't told the answer");
        assert!(is_here || !activity::is_held(model, *agent, is(*rev)), "{agent} isn't where it asked, and is told the answer");
        assert!(!item.given || item.answer().is_some(), "{agent} was given an answer that nobody gave");
    }
    for (agent, _) in its.askers.iter() {
        assert!(activity::is_there(model, *agent), "{agent} is gone, and what it asked is still there");
        let unread = activity::has_unread_news(model, *agent);
        let (over, waits): (Vec<_>, Vec<_>) = all(model, *agent).partition(|(_, item)| item.is_over(model, *agent));
        assert!(over.len() + waits.len() <= ITEMS_MAX + ITEMS_KEPT_MAX, "{agent} keeps too many questions");
        assert!(waits.len() <= ITEMS_MAX || unread, "{agent} asks too much at once");
        assert!(over.len() <= ITEMS_KEPT_MAX || unread, "there are more questions of {agent} that are over than are kept");
    }
}
