//! **The one door for text into an agent's terminal.** Whatever Deckhand types there for somebody goes through here: a prompt, the line
//! that says that there are comments or a message, `/model` after a restart. No other file does.
//!
//! | Who | Calls |
//! |---|---|
//! | an adapter whose harness runs in a terminal, for `Do::Prompt` | `give`, and `until_taken` for its `On` |
//! | `comments`, `mail`: a fixed line of Deckhand's own | `may`, to say at once why not; then `give` with `within` |
//! | an adapter, for `/model` | `give` with `What::Command` |
//! | whoever gave one and doesn't want it any more | `take_back` |
//! | whoever has the command `agent.held` | `send_first`, `drop_all`, each with the revision that the user saw |
//! | whoever shows the tab | `in_tab` |
//! | whoever waits until an agent is idle | `until_idle` |
//! | whoever gave one | hears `News::Composed` |
//!
//! That the user types in a terminal this domain hears itself.
//!
//! **A text is on its way for one agent at a time, and three things about it are never taken for one another:** it is in the line, Enter
//! was typed, the agent has it (a turn began). `Stage` says which, and is stored before the next one is done:
//!
//! | Stage | Then | If the core ends there, the next one goes by how much the holder has |
//! |---|---|---|
//! | none: it waits | once `ready`: `Pastes` is stored | it waits |
//! | `Pastes` | asks `ready` again, and types it. Once the program has read that, and rested: asks again, and `Enters` is stored | nothing of it: it waits. Else `MaybeThere` |
//! | `Enters` | asks again, and types Enter. Once a turn began: `Taken` | no Enter: `MaybeThere`. Else it goes on waiting for the turn |
//! | `MaybeThere` | nothing by itself. The user sends it again or drops them all, or a turn begins with it | the same |
//!
//! **Whoever types in between keeps the text in their line,** and Enter never comes later. **A text is for one program and one
//! conversation:** with either it goes, and whoever gave it and the user are told.
//!
//! What stands in the line isn't known, only that somebody typed (`Draft`): it is empty again once they sent it off and a turn began.

use std::time::Duration;

use deckhand_files::secrets;
use deckhand_holder_wire::{ChildKey, Moment};
use deckhand_protocol::{
    activity::{ActivityState, Seen, TURN_WAIT_MS},
    agent::Fact,
    caller::Caller,
    command::desk::NoticeKind,
    error::{ErrorCode, Refusal},
    id::AgentId,
    limits::FRAME_BYTES_MAX,
    number::Count,
    text::{self, Text, Wall},
    view::{AgentTab, HeldText, HeldWhy, ReportedState},
};
use serde::{Deserialize, Serialize};

use super::{Do, Harnesses, News, Types, adapter, can, started};
use crate::{
    activity::{self, Notice},
    engine::{Cx, Now, On, on},
    launch::{self, MayRun},
    limits::{HELD_TEXT_BYTES_MAX, HELD_TEXTS_MAX, holder},
    model::{self, Model, place::Words},
    tables::TO_COME,
    terminal,
    views::See,
};

/// An agent is idle once it has been for so long. (As v1.)
const IDLE_FOR: Duration = Duration::from_millis(300);
const TURN_WAIT: Duration = Duration::from_millis(TURN_WAIT_MS as u64);
// All of a tab's stand in one frame with much else, each sign written as two at most; and each goes to the holder in one piece, with what
// stands around it: so there is never half of one.
const _: () = assert!(4 * HELD_TEXTS_MAX * HELD_TEXT_BYTES_MAX <= FRAME_BYTES_MAX as usize);
const AROUND_MAX: usize = 32;
const _: () = assert!(HELD_TEXT_BYTES_MAX + AROUND_MAX <= holder::PIECE_MAX);

/// One text for one agent. No other ever has this name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct HeldId(pub AgentId, pub Count);
impl std::fmt::Display for HeldId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "text {} for {}", self.1, self.0)
    }
}

/// What somebody wants typed.
#[derive(Debug, Clone, PartialEq)]
pub struct Give {
    pub what: What,
    /// `None`: it waits for as long as it has to. Else it is dropped if it couldn't go within this time. With none at all it goes now, or
    /// `give` refuses it and says why. (If something comes in between the two, `Dropped` is said at once.)
    pub within: Option<Duration>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum What {
    /// It begins a turn. It is refused if the harness would take it for anything else than words.
    Prompt(Text),
    /// One of the harness's own, which begins no turn. Only an adapter makes one, and never of what somebody else wrote. It can open
    /// something in which the user chooses. So what waits behind it goes on waiting until they have sent something off.
    Command(Text),
}
/// What became of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum How {
    /// The agent has it: a turn began with it. (A command: Enter was typed.)
    Taken,
    /// It never got there, and never will.
    Dropped,
    /// It was typed, and nobody knows whether the agent has it. It is never typed again unless the user says so. **This can still be
    /// followed by `Taken`,** or by whatever a second time comes to.
    Unsure,
}

/// A text that waits.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Held {
    what: What,
    from: Caller,
    at: Wall,
    until: Option<Wall>,
    /// The program that it is for.
    child: ChildKey,
    /// The conversation that this had then was known. (The first one that a program names is the one that it was started with.)
    #[serde(default)]
    known: bool,
}
/// One of each agent that ever had a text, or whose user has typed. **It stays for as long as the agent,** since it counts the texts, and
/// no agent's id is used again. If a newer core wrote it, nobody knows here what stands in that line, so nothing is typed there.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Line {
    /// Goes up with every change of its list, and names the texts.
    revision: Count,
    /// Whose line `draft` and `way` are about.
    child: ChildKey,
    #[serde(default)]
    draft: Draft,
    /// The text that is on its way, or may be there: the first one, unless a later one is all that can go.
    #[serde(default)]
    way: Option<Way>,
}
/// What the user has typed there.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
enum Draft {
    #[default]
    None,
    Begun,
    /// It ended with Enter. That can have been an answer to a dialog, or have begun a new line.
    SentOff,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Way {
    held: Count,
    /// So much was typed for its program before it.
    from: u64,
    /// The user wanted it sent, whatever they have typed there.
    forced: bool,
    /// It may have been there before, and the user wanted it sent again.
    #[serde(default)]
    again: bool,
    is: Stage,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum Stage {
    Pastes,
    /// `after`: so much was typed before Enter. `clock`: when, by the clock that hooks have, too.
    Enters {
        after: u64,
        clock: u64,
    },
    /// `clock`: when Enter was typed, if it was.
    MaybeThere {
        clock: Option<u64>,
    },
}
/// What this core knows beside a `Way`. A core that has none was started in the middle of it.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Hand {
    /// What its stage says is done.
    did: bool,
    /// How often the user had typed something when the text was typed.
    keys: u64,
    /// When the next step is due.
    at: Option<Moment>,
}
#[cfg(test)]
impl Held {
    pub(super) fn is_for(&self, child: ChildKey) -> bool {
        self.child == child
    }
}
#[cfg(test)]
impl Hand {
    /// All of it that can matter for what comes.
    pub(super) fn ahead(&self, now: u64) -> (bool, u64, Option<u64>) {
        (self.did, self.keys, self.at.map(|at| at.0.saturating_sub(now)))
    }
}
/// Whoever waits until an agent is idle.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Rest {
    child: ChildKey,
    since: Option<Moment>,
}

// ---- whether a text can go

/// How one is typed for this agent, if one is.
fn types_for(model: &Model, agent: AgentId) -> Option<&'static Types> {
    let its = started(model, agent).filter(|its| its.terminal)?;
    adapter::of(&its.harness).ok()?.facts().types
}
/// A newer core wrote some of it.
fn is_unread(model: &Model, agent: AgentId) -> bool {
    matches!(model.harness.lines.find(&agent), Some(Err(_))) || model.harness.held.unread().any(|it| it.0 == agent)
}
/// **Whether something may be typed for this program now, by all that is known.** It is asked before each thing that is typed, and nothing
/// else decides that. `draft`: it matters what the user has begun to type.
fn ready(model: &Model, agent: AgentId, child: ChildKey, draft: bool) -> Result<(), HeldWhy> {
    let its = started(model, agent).filter(|its| its.child == child && launch::runs_now(model, child)).ok_or(HeldWhy::NotRunning)?;
    let types = types_for(model, agent).ok_or(HeldWhy::NotRunning)?;
    if is_unread(model, agent) {
        return Err(HeldWhy::Unknown);
    }
    let stands = terminal::stands(model, child).ok_or(HeldWhy::NoPaste)?;
    // Its own word on its screen is the newest that says that it does something. That it is idle there proves nothing: it can be asking
    // for something before its first hook.
    if stands.says == Some(ReportedState::Working) {
        return Err(HeldWhy::Working);
    }
    match activity::does(model, agent).ok_or(HeldWhy::NotRunning)?.0 {
        // (what runs in the background doesn't have the line)
        ActivityState::Idle(_) | ActivityState::WaitingOnBackground(_) => {}
        ActivityState::Unknown(_) if types.begins_silent && !its.reported && stands.says == Some(ReportedState::Idle) => {}
        ActivityState::Unknown(_) if !its.reported => return Err(HeldWhy::Starting),
        ActivityState::Unknown(_) => return Err(HeldWhy::Unknown),
        ActivityState::Working(_) => return Err(HeldWhy::Working),
        ActivityState::NeedsUser(_) => return Err(HeldWhy::WaitingForUser),
        ActivityState::Parked(_) => return Err(HeldWhy::Parked),
        ActivityState::NotStarted(_) | ActivityState::Exited(_) => return Err(HeldWhy::NotRunning),
    }
    if stands.says == Some(ReportedState::Waiting) {
        return Err(HeldWhy::WaitingForUser);
    }
    let has_draft = |line: &Line| line.child == child && line.draft != Draft::None;
    if draft && model.harness.lines.get(&agent).is_some_and(has_draft) {
        return Err(HeldWhy::UserTyping);
    }
    if stands.takes_pastes && stands.is_read { Ok(()) } else { Err(HeldWhy::NoPaste) }
}
/// Whether one could go now, by all that is known: also that none waits before it. A text that is given then can still have to wait.
pub fn may(model: &Model, agent: AgentId) -> Result<(), HeldWhy> {
    let child = started(model, agent).ok_or(HeldWhy::NotRunning)?.child;
    if is_unread(model, agent) {
        return Err(HeldWhy::Unknown);
    }
    match model.harness.lines.get(&agent).and_then(|line| line.way.as_ref()) {
        Some(Way { is: Stage::MaybeThere { .. }, .. }) => Err(HeldWhy::MaybeThere),
        Some(_) => Err(HeldWhy::Sending),
        None => ready(model, agent, child, true).and_then(|()| if held(&model.harness, agent).next().is_some() { Err(HeldWhy::Sending) } else { Ok(()) }),
    }
}
/// What the first one waits for.
fn why(model: &Model, agent: AgentId) -> Option<HeldWhy> {
    let child = started(model, agent)?.child;
    let is_on_its_way = model.harness.lines.get(&agent).is_some_and(|line| line.way.is_some());
    if is_on_its_way { may(model, agent) } else { ready(model, agent, child, true) }.err()
}
fn held(its: &Harnesses, agent: AgentId) -> impl Iterator<Item = (HeldId, &Held)> {
    its.held.range(HeldId(agent, Count::default())..=HeldId(agent, Count::MAX)).map(|(id, held)| (*id, held))
}

/// Whether this harness takes it for what it is.
fn fits(types: &Types, name: &str, what: &What) -> Result<(), Refusal> {
    let (What::Prompt(text) | What::Command(text)) = what;
    let (text, bad) = (text.as_str(), |why: String| Err(Refusal::new(ErrorCode::BadArguments, why)));
    if text.is_empty() {
        return bad("There is no text.".into());
    }
    if text.len() > HELD_TEXT_BYTES_MAX {
        return Err(Refusal::new(ErrorCode::TooLarge, format!("This text is longer than {} KB.", HELD_TEXT_BYTES_MAX >> 10)));
    }
    if text.chars().any(|sign| sign.is_control() && sign != '\n' && sign != '\t') {
        return bad("This text has control characters. Only a tab and a new line can go into a terminal.".into());
    }
    if let What::Command(_) = what {
        return Ok(());
    }
    if let Some(sign) = text.trim_start().chars().next().filter(|sign| types.commands.contains(sign)) {
        return bad(format!("{name} takes a text that begins with {sign} for a command. Deckhand sends only messages."));
    }
    let after = |word: &str, begins: &str| word.strip_prefix(begins).and_then(|rest| rest.chars().next());
    let does_more = |word: &str| types.words.iter().find(|(begins, signs)| after(word, begins).is_some_and(|sign| signs.is_none_or(|signs| signs.contains(&sign))));
    match text.split_whitespace().find_map(does_more) {
        Some((begins, _)) => bad(format!("{name} does more than read a word that begins like this: {begins}. Send it without that.")),
        None => Ok(()),
    }
}

// ---- for the domains above

/// Has it typed once the agent can take it, behind those that wait already.
pub fn give(cx: &mut Cx<'_>, agent: AgentId, it: Give) -> Result<HeldId, Refusal> {
    let what = match it.what {
        What::Prompt(text) => What::Prompt(Text::new(text.as_str().trim_end()).expect("it was one")),
        command => command,
    };
    if let What::Prompt(text) = &what {
        can(cx.model, agent, &Do::Prompt(text.clone())).or_refused()?;
    }
    let its = started(cx.model, agent).filter(|its| launch::runs_now(cx.model, its.child)).ok_or_else(|| Refusal::new(ErrorCode::NotNow, "It doesn't run now."))?;
    let (child, known, name) = (its.child, its.reported, adapter::of(&its.harness)?.facts().name);
    let types = types_for(cx.model, agent).ok_or_else(|| Refusal::new(ErrorCode::Unsupported, format!("Deckhand types nothing for {name}.")))?;
    fits(types, name, &what)?;
    if is_unread(cx.model, agent) {
        return Err(Refusal::new(ErrorCode::CoreOutdated, "A newer Deckhand wrote what waits for this agent, and this one can't read it."));
    }
    if it.within == Some(Duration::ZERO) {
        may(cx.model, agent).map_err(|why| Refusal::new(ErrorCode::NotNow, words(why)))?;
    }
    if held(&cx.model.harness, agent).count() >= HELD_TEXTS_MAX {
        return Err(Refusal::new(ErrorCode::QueueFull, format!("{HELD_TEXTS_MAX} texts wait for this agent already.")));
    }
    let at = cx.now().wall;
    let until = it.within.map(|within| Wall::at(at.ms().saturating_add_unsigned(within.as_millis() as u64)));
    let id = HeldId(agent, changes(cx, agent, child));
    cx.model.harness.held.insert(id, Held { what, from: cx.caller.clone(), at, until, child, known });
    if it.within == Some(Duration::ZERO) {
        begins(cx, id, child, false);
    }
    Ok(id)
}
/// Ends when the agent has it. An error: it was dropped, or nobody knows.
pub fn until_taken(held: HeldId, at_most: Duration) -> On<()> {
    on::end_of(&held, at_most)
}
/// Whoever gave it doesn't want it any more. `false`: it is too late, for it was typed already, or it is gone.
pub fn take_back(cx: &mut Cx<'_>, held: HeldId) -> bool {
    let was_there = cx.model.harness.held.get(&held).is_some() && !was_typed(&cx.model.harness, held);
    if was_there {
        is_over(cx, held, How::Dropped);
    }
    was_there
}
/// The user has the first one typed now, whatever they have typed there themselves. Nothing else is passed over. One that may be there
/// already is typed again.
pub fn send_first(cx: &mut Cx<'_>, agent: AgentId, revision: Count) -> Result<(), Refusal> {
    is_current(cx.model, agent, revision)?;
    let its = &cx.model.harness;
    let (first, child) = held(its, agent).next().map(|(id, held)| (id, held.child)).ok_or_else(|| Refusal::new(ErrorCode::NotNow, "No text waits for this agent."))?;
    let way = its.lines.get(&agent).and_then(|line| line.way.as_ref());
    if way.is_some_and(|way| !matches!(way.is, Stage::MaybeThere { .. })) {
        return Err(Refusal::new(ErrorCode::NotNow, words(HeldWhy::Sending)));
    }
    ready(cx.model, agent, child, false).map_err(|why| Refusal::new(ErrorCode::NotNow, words(why)))?;
    changes(cx, agent, child);
    begins(cx, first, child, true);
    Ok(())
}
/// The user wants none of them.
pub fn drop_all(cx: &mut Cx<'_>, agent: AgentId, revision: Count) -> Result<(), Refusal> {
    is_current(cx.model, agent, revision)?;
    let all: Vec<_> = held(&cx.model.harness, agent).map(|(id, _)| id).collect();
    all.into_iter().for_each(|id| is_let_go(cx, id));
    Ok(())
}
fn is_current(model: &Model, agent: AgentId, revision: Count) -> Result<(), Refusal> {
    let is = model.harness.lines.get(&agent).map_or(Count::default(), |line| line.revision);
    if is == revision { Ok(()) } else { Err(Refusal::new(ErrorCode::Stale, "These aren't the texts that wait there now.")) }
}
/// Why one can't go, for whoever asked for it.
pub fn words(why: HeldWhy) -> &'static str {
    match why {
        HeldWhy::NotRunning => "This agent doesn't run now.",
        HeldWhy::Starting => "This agent is still starting.",
        HeldWhy::Sending => "Another text is on its way to this agent.",
        HeldWhy::Working => "This agent is working. Wait until its turn is over.",
        HeldWhy::WaitingForUser => "This agent asks the user something in its terminal. That has to be answered first.",
        HeldWhy::UserTyping => "The user has begun to type a message there. It has to be sent off or cleared first.",
        HeldWhy::NoPaste => "This agent's program takes no pasted text now.",
        HeldWhy::Unknown => "Nobody can tell what this agent does now.",
        HeldWhy::MaybeThere => "A text may be in this agent's terminal already. The user has to look, and then send it again or drop it.",
        HeldWhy::Parked => "This agent's account has nothing left for now.",
    }
}
/// `held`, `held_why` and `held_revision`. The texts are only for the user.
pub fn in_tab(see: &See<'_>, tab: &mut AgentTab) {
    if is_unread(see.model, tab.agent) {
        tab.held_why = Some(HeldWhy::Unknown);
    }
    let Some(line) = see.model.harness.lines.get(&tab.agent) else { return };
    let maybe = line.way.as_ref().filter(|way| matches!(way.is, Stage::MaybeThere { .. })).map(|way| way.held);
    let shows = |(id, held): (HeldId, &Held)| {
        let (What::Prompt(text) | What::Command(text)) = &held.what;
        HeldText { text: text.clone(), at: held.at, from: held.from.clone(), maybe_there: maybe == Some(id.1) }
    };
    let all: Vec<_> = held(&see.model.harness, tab.agent).map(shows).collect();
    tab.held_why = why(see.model, tab.agent);
    if see.who.is_user() && !all.is_empty() {
        (tab.held, tab.held_revision) = (Some(all), Some(line.revision));
    }
}

/// Ends when the agent has been idle for 300 ms without a break, and nothing waits for it, neither here nor above (`tables::TO_COME`).
/// An error: `gone`, when another program took its place or none runs; `cancelled`, when `held` was dropped, whose answer it is about, or
/// nobody knows what became of that.
pub fn until_idle(cx: &mut Cx<'_>, agent: AgentId, held: Option<HeldId>, at_most: Duration) -> Result<On<()>, Refusal> {
    let its = started(cx.model, agent).filter(|its| launch::runs_now(cx.model, its.child)).ok_or_else(is_gone)?;
    let (child, key) = (its.child, (agent, held));
    if cx.model.harness.rests.get(&key).is_none() {
        cx.model.harness.rests.insert(key, Rest { child, since: None });
    }
    Ok(on::end_of(&idle(key), at_most))
}
fn idle((agent, held): (AgentId, Option<HeldId>)) -> String {
    held.map_or_else(|| format!("{agent} is idle"), |held| format!("{agent} is idle after {held}"))
}
fn is_gone() -> Refusal {
    Refusal::new(ErrorCode::Gone, "This agent's program has ended, or another one took its place.")
}
/// Whoever stands above `harness` and has something for an agent that it will hear of by itself, like `mail`.
pub trait ToCome: Sync {
    fn is_to_come(&self, model: &Model, agent: AgentId) -> bool;
}
fn is_idle(model: &Model, agent: AgentId, child: ChildKey) -> bool {
    matches!(activity::does(model, agent), Some((ActivityState::Idle(_), _)))
        && matches!(ready(model, agent, child, true), Ok(()) | Err(HeldWhy::NoPaste))
        && held(&model.harness, agent).next().is_none()
        && !TO_COME.iter().any(|above| above.is_to_come(model, agent))
}

// ---- the way of one text

/// Its list is another one from here on: the new revision.
fn changes(cx: &mut Cx<'_>, agent: AgentId, child: ChildKey) -> Count {
    let lines = &mut cx.model.harness.lines;
    let line = lines.get(&agent).cloned().unwrap_or(Line { revision: Count::default(), child, draft: Draft::None, way: None });
    let revision = line.revision.plus(1);
    // (nothing is known of what stands in the line of another program)
    let line = if line.child == child { Line { revision, ..line } } else { Line { revision, child, draft: Draft::None, way: None } };
    lines.insert(agent, line);
    revision
}
fn way(its: &Harnesses, held: HeldId) -> Option<&Way> {
    its.lines.get(&held.0)?.way.as_ref().filter(|way| way.held == held.1)
}
/// Some of it can be in the line, or was.
fn was_typed(its: &Harnesses, held: HeldId) -> bool {
    way(its, held).is_some_and(|way| way.again || way.is != Stage::Pastes || its.hands.get(&held.0).is_none_or(|hand| hand.did))
}
fn steps(cx: &mut Cx<'_>, agent: AgentId, change: impl FnOnce(&mut Line, &mut Way)) {
    let line = cx.model.harness.lines.change(&agent).expect("one is on its way there");
    let mut way = line.way.take().expect("one is on its way");
    change(line, &mut way);
    line.way = Some(way);
}
/// It is to be typed: first that is stored.
fn begins(cx: &mut Cx<'_>, held: HeldId, child: ChildKey, forced: bool) {
    let from = terminal::stands(cx.model, child).expect("it is ready").end;
    let line = cx.model.harness.lines.change(&held.0).expect("it has one");
    line.way = Some(Way { held: held.1, from, forced, again: line.way.is_some(), is: Stage::Pastes });
    waits_to_type(cx, held.0, child, 0);
}
fn waits_to_type(cx: &mut Cx<'_>, agent: AgentId, child: ChildKey, keys: u64) {
    cx.model.harness.hands.insert(agent, Hand { did: false, keys, at: None });
    terminal::wants_to_type(cx, child);
}
/// What is to be typed next is stored now. All is asked once more, and then it is typed.
fn types(cx: &mut Cx<'_>, child: ChildKey) {
    let line = cx.model.harness.lines.iter().find(|(_, line)| line.child == child).map(|(agent, line)| (*agent, line.way.clone()));
    let Some((agent, Some(way))) = line else { return };
    let Some(hand) = cx.model.harness.hands.get(&agent).filter(|hand| !hand.did).cloned() else { return };
    let (Some(stands), Some(types)) = (terminal::stands(cx.model, child), types_for(cx.model, agent)) else {
        return if way.is == Stage::Pastes { goes_no_further(cx, agent) } else { is_uncertain(cx, agent) };
    };
    let (id, now) = (HeldId(agent, way.held), cx.now().mono);
    match way.is {
        Stage::Pastes => {
            let is_ready = ready(cx.model, agent, child, !way.forced).is_ok() && stands.end == way.from;
            let (What::Prompt(text) | What::Command(text)) = &cx.model.harness.held.get(&id).expect("it is on its way").what;
            let paste = [types.paste[0], text.as_str(), types.paste[1]].concat();
            if is_ready && terminal::types(cx, child, &paste) {
                cx.model.harness.hands.insert(agent, Hand { did: true, keys: stands.keys, at: None });
            } else {
                // (nothing of it was typed)
                goes_no_further(cx, agent);
            }
        }
        Stage::Enters { after, .. } => {
            if !may_enter(cx.model, agent, child, hand.keys) {
                return is_uncertain(cx, agent);
            }
            // (the terminal has answered something meanwhile: what is stored has to be so)
            if stands.end != after {
                steps(cx, agent, |_, way| way.is = Stage::Pastes);
                cx.model.harness.hands.insert(agent, Hand { did: true, keys: hand.keys, at: Some(now) });
                return;
            }
            terminal::types(cx, child, types.enter);
            let is_prompt = matches!(cx.model.harness.held.get(&id).expect("it is on its way").what, What::Prompt(_));
            // (whatever stood in the line went along)
            steps(cx, agent, |line, _| line.draft = if is_prompt { Draft::None } else { Draft::Begun });
            cx.model.harness.hands.insert(agent, Hand { did: true, keys: hand.keys, at: Some(now.after(TURN_WAIT)) });
            if is_prompt { activity::prompted(cx, agent) } else { is_over(cx, id, How::Taken) }
        }
        Stage::MaybeThere { .. } => {}
    }
}
/// Nobody has typed there since the text was, and all else is as it was then.
fn may_enter(model: &Model, agent: AgentId, child: ChildKey, keys: u64) -> bool {
    ready(model, agent, child, false).is_ok() && terminal::stands(model, child).is_some_and(|stands| stands.keys == keys)
}
/// It waits as before.
fn goes_no_further(cx: &mut Cx<'_>, agent: AgentId) {
    steps(cx, agent, |_, way| way.is = Stage::MaybeThere { clock: None });
    let line = cx.model.harness.lines.change(&agent).expect("just there");
    let way = line.way.clone().expect("just there");
    line.way = line.way.take().filter(|way| way.again);
    cx.model.harness.hands.remove(&agent);
    let (id, now) = (HeldId(agent, way.held), cx.now().wall);
    if !way.again && cx.model.harness.held.get(&id).is_some_and(|held| held.until.is_some_and(|until| until <= now)) {
        is_over(cx, id, How::Dropped);
    }
}
/// It was typed, and nobody can say what becomes of it.
fn is_uncertain(cx: &mut Cx<'_>, agent: AgentId) {
    let entered = cx.model.harness.hands.get(&agent).is_some_and(|hand| hand.did);
    let mut id = HeldId(agent, Count::default());
    steps(cx, agent, |line, way| {
        let clock = if let Stage::Enters { clock, .. } = way.is { entered.then_some(clock) } else { None };
        if clock.is_none() {
            // (it stands in the line, like something that the user has begun)
            line.draft = Draft::Begun;
        }
        line.revision = line.revision.plus(1);
        way.is = Stage::MaybeThere { clock };
        id.1 = way.held;
    });
    cx.model.harness.hands.remove(&agent);
    is_said(cx, id, How::Unsure);
}
/// There is nothing of it here any more.
fn is_over(cx: &mut Cx<'_>, held: HeldId, how: How) {
    goes(cx, held);
    is_said(cx, held, how);
}
fn goes(cx: &mut Cx<'_>, held: HeldId) {
    cx.model.harness.held.remove(&held);
    // (one that can't be read is left as it is)
    let Some(line) = cx.model.harness.lines.change(&held.0) else { return };
    line.revision = line.revision.plus(1);
    if line.way.as_ref().is_some_and(|way| way.held == held.1) {
        line.way = None;
        cx.model.harness.hands.remove(&held.0);
    }
}
fn is_said(cx: &mut Cx<'_>, held: HeldId, how: How) {
    let came = match how {
        How::Taken => Ok(()),
        How::Dropped => Err(Refusal::new(ErrorCode::Cancelled, "This text was dropped before it was sent.")),
        How::Unsure => Err(Refusal::new(ErrorCode::Interrupted, "This text was typed into the agent's terminal, and nobody can tell whether the agent has it.")),
    };
    cx.end_of(&held, &came);
    let key = (held.0, Some(held));
    if let Err(why) = &came
        && cx.model.harness.rests.get(&key).is_some()
    {
        cx.model.harness.rests.remove(&key);
        cx.end_of::<()>(&idle(key), &Err(why.clone()));
    }
    cx.tell(News::Composed { held, how });
}
/// It isn't wanted any more, or can't go any more. What was typed of it stays in the line.
fn is_let_go(cx: &mut Cx<'_>, held: HeldId) {
    let its = &cx.model.harness;
    let entered = |is: Stage| matches!(is, Stage::MaybeThere { clock: Some(_) }) || matches!(is, Stage::Enters { .. }) && its.hands.get(&held.0).is_some_and(|hand| hand.did);
    let stage = way(its, held).filter(|_| was_typed(its, held)).map(|way| way.is);
    if matches!(stage, Some(is) if is != (Stage::MaybeThere { clock: None }) && !entered(is)) {
        cx.model.harness.lines.change(&held.0).expect("just seen").draft = Draft::Begun;
    }
    match stage {
        None => is_over(cx, held, How::Dropped),
        // (that was said)
        Some(Stage::MaybeThere { .. }) => goes(cx, held),
        Some(_) => is_over(cx, held, How::Unsure),
    }
}
/// The program that these are for is gone, or the conversation in it. Whoever gave them hears it, and so does the user.
fn are_lost(cx: &mut Cx<'_>, agent: AgentId, which: impl Fn(&Held) -> bool) {
    let all: Vec<_> = held(&cx.model.harness, agent).filter(|(_, held)| which(held)).map(|(id, _)| id).collect();
    if all.is_empty() {
        return;
    }
    let count = all.len();
    all.into_iter().for_each(|id| is_let_go(cx, id));
    let summary = format!("Its program ended, or another conversation began there. {count} {}.", if count == 1 { "text is gone" } else { "texts are gone" });
    let mut notice = Notice { summary: Some(Words::new(&summary)), ..Notice::new(NoticeKind::Agent, "What waited for an agent wasn't sent") };
    activity::known(cx, agent, |its| (notice.tab, notice.session) = (its.tab, its.session));
    activity::ring(cx, notice);
}

// ---- what happens, and when

pub(super) fn hear(cx: &mut Cx<'_>, news: &model::News) {
    match news {
        model::News::Terminals(terminal::News::MayType { child }) => types(cx, *child),
        model::News::Terminals(terminal::News::Typed { child, sent_off, .. }) => {
            let whose = cx.model.harness.started.iter().find(|(_, row)| row.runs.as_ref().is_some_and(|its| its.child == *child)).map(|(agent, _)| *agent);
            if let Some(agent) = whose.filter(|agent| types_for(cx.model, *agent).is_some()) {
                // (an answer to its question sends nothing off that stands in the line)
                let is_asked = ready(cx.model, agent, *child, false) == Err(HeldWhy::WaitingForUser);
                user_types(cx, agent, *child, if *sent_off && !is_asked { Draft::SentOff } else { Draft::Begun });
            }
        }
        model::News::Activity(activity::News::Saw { agent, seen }) => saw(cx, *agent, seen),
        model::News::Activity(activity::News::Apart(agent)) => are_lost(cx, *agent, |held| held.known),
        model::News::Activity(activity::News::Gone(agent)) => {
            let all: Vec<_> = held(&cx.model.harness, *agent).map(|(id, _)| id).collect();
            all.into_iter().for_each(|id| is_let_go(cx, id));
            cx.model.harness.lines.remove(agent);
        }
        model::News::Launches(launch::News::Over { child, .. } | launch::News::Failed { child, .. } | launch::News::Gone(child)) => ended(cx, *child),
        _ => {}
    }
}
fn ended(cx: &mut Cx<'_>, child: ChildKey) {
    let whose: Vec<_> = cx.model.harness.held.iter().filter(|(_, held)| held.child == child).map(|(id, _)| id.0).collect();
    whose.into_iter().for_each(|agent| are_lost(cx, agent, |held| held.child == child));
}
fn user_types(cx: &mut Cx<'_>, agent: AgentId, child: ChildKey, draft: Draft) {
    let is = cx.model.harness.lines.get(&agent).filter(|line| line.child == child).map(|line| line.draft);
    if is == Some(draft) || is_unread(cx.model, agent) {
        return;
    }
    if is.is_none() {
        changes(cx, agent, child);
    }
    cx.model.harness.lines.change(&agent).expect("just there").draft = draft;
}
/// Its hooks say something: whether a turn began with what was typed, and whether its line is empty again.
fn saw(cx: &mut Cx<'_>, agent: AgentId, seen: &Seen) {
    if seen.conversation.is_some() && held(&cx.model.harness, agent).any(|(_, held)| !held.known) {
        cx.model.harness.held.change_each(|id, held| held.known |= id.0 == agent);
    }
    let Some(line) = cx.model.harness.lines.get(&agent).filter(|_| !is_unread(cx.model, agent)).cloned() else { return };
    let turn = seen.facts.iter().find_map(|fact| if let Fact::TurnBegan(it) = fact { Some(it.prompt.as_ref()) } else { None });
    let starts_anew = seen.conversation.as_ref().is_some_and(|it| it.resumed.is_some());
    if line.draft == Draft::SentOff && (turn.is_some() || starts_anew) {
        cx.model.harness.lines.change(&agent).expect("just there").draft = Draft::None;
    }
    let Some(way) = line.way else { return };
    let id = HeldId(agent, way.held);
    let is_since = |clock: u64| seen.began.is_none_or(|began| began.get() >= clock);
    let has_turn = turn.is_some() || seen.facts.iter().any(|fact| matches!(fact, Fact::TurnEnded(_)));
    let is_taken = match way.is {
        Stage::Enters { clock, .. } | Stage::MaybeThere { clock: Some(clock) } if was_entered(cx.model, agent, way.is) => has_turn && is_since(clock),
        // (the user has sent it off themselves)
        _ => was_typed(&cx.model.harness, id) && turn.flatten().is_some_and(|prompt| begins_with(prompt, &cx.model.harness.held.get(&id).expect("it is on its way").what)),
    };
    if is_taken {
        is_over(cx, id, How::Taken);
    }
}
fn was_entered(model: &Model, agent: AgentId, is: Stage) -> bool {
    matches!(is, Stage::MaybeThere { .. }) || model.harness.hands.get(&agent).is_some_and(|hand| hand.did)
}
/// A hook has only the first line of a prompt, without its secrets.
fn begins_with(prompt: &text::Line, what: &What) -> bool {
    let (What::Prompt(text) | What::Command(text)) = what;
    let first = text.as_str().lines().next().unwrap_or_default();
    prompt.as_str().starts_with(text::Line::cleaned(&secrets::hidden_in_a_prompt(first)).as_str())
}

#[derive(Debug, Clone, Copy)]
enum Next {
    /// A core before this one was in the middle of something.
    GoesOn,
    Pastes(HeldId),
    /// The program has read it.
    Rests,
    Enters,
    /// No turn began.
    GivesUp,
    Drops(HeldId),
}
/// What is due next for the texts of one agent, and when.
fn next_for(model: &Model, agent: AgentId, line: &Line, now: Now) -> Option<(Moment, Next)> {
    if is_unread(model, agent) {
        return None;
    }
    let its = &model.harness;
    let from_now = |at: Wall| now.mono.after(Duration::from_millis(at.ms().saturating_sub(now.wall.ms()).max(0).unsigned_abs()));
    let late = || held(its, agent).filter(|(id, _)| way(its, *id).is_none()).filter_map(|(id, held)| Some((from_now(held.until?), Next::Drops(id)))).min_by_key(|it| it.0);
    let on_its_way = match (&line.way, its.hands.get(&agent)) {
        (None, _) => held(its, agent).next().filter(|(_, held)| ready(model, agent, held.child, true).is_ok()).map(|(id, _)| (now.mono, Next::Pastes(id))),
        (Some(Way { is: Stage::MaybeThere { .. }, .. }), _) => None,
        (Some(_), None) => terminal::stands(model, line.child).map(|_| (now.mono, Next::GoesOn)),
        (Some(_), Some(Hand { did: false, .. })) => None,
        (Some(Way { is: Stage::Enters { .. }, .. }), Some(hand)) => hand.at.map(|at| (at, Next::GivesUp)),
        (Some(Way { is: Stage::Pastes, .. }), Some(hand)) => {
            let is_read = terminal::stands(model, line.child).is_some_and(|stands| stands.is_read);
            is_read.then(|| hand.at.map_or((now.mono, Next::Rests), |at| (at, Next::Enters)))
        }
    };
    // (what can go now isn't too late)
    on_its_way.into_iter().chain(late()).min_by_key(|it| it.0)
}
fn next_for_rest(model: &Model, agent: AgentId, rest: &Rest, now: Now) -> Option<Moment> {
    let runs = started(model, agent).is_some_and(|its| its.child == rest.child) && launch::runs_now(model, rest.child);
    match (rest.since, runs && is_idle(model, agent, rest.child)) {
        _ if !runs => Some(now.mono),
        (Some(since), true) => Some(since.after(IDLE_FOR)),
        (None, true) | (Some(_), false) => Some(now.mono),
        (None, false) => None,
    }
}
pub(super) fn next(model: &Model, now: Now) -> Option<Moment> {
    let texts = model.harness.lines.iter().filter_map(|(agent, line)| Some(next_for(model, *agent, line, now)?.0));
    texts.chain(model.harness.rests.iter().filter_map(|((agent, _), rest)| next_for_rest(model, *agent, rest, now))).min()
}
pub(super) fn due(cx: &mut Cx<'_>) {
    let now = cx.now();
    let all: Vec<_> = cx.model.harness.lines.iter().map(|(agent, _)| *agent).collect();
    for agent in all {
        // (several can be late)
        for _ in 0..=HELD_TEXTS_MAX {
            let line = cx.model.harness.lines.get(&agent).expect("just seen");
            let Some((_, next)) = next_for(cx.model, agent, line, now).filter(|(at, _)| *at <= now.mono) else { break };
            does(cx, agent, line.child, next);
        }
    }
    let rests = cx.model.harness.rests.iter();
    let all: Vec<_> = rests.filter(|((agent, _), rest)| next_for_rest(cx.model, *agent, rest, now).is_some_and(|at| at <= now.mono)).map(|(key, rest)| (*key, rest.clone())).collect();
    for (key, rest) in all {
        rests_on(cx, key, &rest, now.mono);
    }
}
fn does(cx: &mut Cx<'_>, agent: AgentId, child: ChildKey, next: Next) {
    let now = cx.now().mono;
    match next {
        Next::Drops(held) => is_let_go(cx, held),
        Next::Pastes(id) => {
            let held = cx.model.harness.held.get(&id).expect("just seen");
            let (child, types) = (held.child, types_for(cx.model, agent).expect("it is ready"));
            // (a rule can be newer than a text)
            if fits(types, "", &held.what).is_err() {
                return is_let_go(cx, id);
            }
            begins(cx, id, child, false);
        }
        Next::Rests => {
            let at = now.after(types_for(cx.model, agent).map_or(Duration::ZERO, |types| types.rests));
            cx.model.harness.hands.change(&agent).expect("just seen").at = Some(at);
        }
        Next::Enters => {
            let keys = cx.model.harness.hands.get(&agent).expect("just seen").keys;
            if !may_enter(cx.model, agent, child, keys) {
                return is_uncertain(cx, agent);
            }
            let after = terminal::stands(cx.model, child).expect("it is ready").end;
            steps(cx, agent, |_, way| way.is = Stage::Enters { after, clock: now.0 });
            waits_to_type(cx, agent, child, keys);
        }
        Next::GivesUp => is_uncertain(cx, agent),
        Next::GoesOn => {
            let accepted = terminal::stands(cx.model, child).expect("just seen").accepted;
            let way = cx.model.harness.lines.get(&agent).and_then(|line| line.way.clone()).expect("just seen");
            match way.is {
                Stage::Pastes if accepted <= way.from => goes_no_further(cx, agent),
                Stage::Enters { after, .. } if accepted > after => {
                    cx.model.harness.hands.insert(agent, Hand { did: true, keys: 0, at: Some(now.after(TURN_WAIT)) });
                }
                _ => is_uncertain(cx, agent),
            }
        }
    }
}
fn rests_on(cx: &mut Cx<'_>, key: (AgentId, Option<HeldId>), rest: &Rest, now: Moment) {
    let runs = started(cx.model, key.0).is_some_and(|its| its.child == rest.child) && launch::runs_now(cx.model, rest.child);
    let is_idle = runs && is_idle(cx.model, key.0, rest.child);
    let came = match rest.since {
        _ if !runs => Err(is_gone()),
        Some(since) if is_idle && now >= since.after(IDLE_FOR) => Ok(()),
        _ => {
            cx.model.harness.rests.change(&key).expect("just seen").since = is_idle.then_some(now);
            return;
        }
    };
    cx.model.harness.rests.remove(&key);
    cx.end_of(&idle(key), &came);
}

/// What was for a program that is gone since this core began. (Of the others `launch` says it.)
pub(super) fn start(cx: &mut Cx<'_>) {
    let gone: Vec<_> = cx.model.harness.held.iter().map(|(_, held)| held.child).filter(|child| launch::may_run(cx.model, *child) == MayRun::No).collect();
    gone.into_iter().for_each(|child| ended(cx, child));
}
pub(super) fn check(model: &Model) {
    let its = &model.harness;
    for (id, held) in its.held.iter().filter(|(id, _)| !is_unread(model, id.0)) {
        let line = its.lines.get(&id.0).expect("whoever has a text has a line");
        assert!(id.1 <= line.revision, "a text is named by a revision that was");
        assert_eq!(line.child, held.child, "all texts are for the program that runs");
        assert_ne!(launch::may_run(model, held.child), MayRun::No, "a text is for a program that is gone");
    }
    for (agent, line) in its.lines.iter().filter(|(agent, _)| !is_unread(model, **agent)) {
        let count = held(its, *agent).count();
        assert!(count <= HELD_TEXTS_MAX);
        let Some(way) = &line.way else { continue };
        assert!(its.held.get(&HeldId(*agent, way.held)).is_some(), "what is on its way is one of those that wait");
        assert!(!matches!(way.is, Stage::MaybeThere { .. }) || its.hands.get(agent).is_none());
        assert!(!matches!(way.is, Stage::Enters { after, .. } if after < way.from), "Enter comes behind the text");
    }
    assert!(its.hands.iter().all(|(agent, _)| its.lines.get(agent).is_some_and(|line| line.way.is_some())), "nothing is on its way there");
}
