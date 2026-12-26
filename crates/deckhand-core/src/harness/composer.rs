//! **The one door for text into an agent's terminal.** Whatever Deckhand types there for somebody goes through here: a prompt, the line
//! that says that there are comments or a message, `/model` after a restart. No other file does. Who calls what stands in `mod.rs`. That
//! the user types in a terminal this domain hears itself.
//!
//! **What is typed leaves in the very unit in which `ready` was asked, or not at all,** and that unit is on the drive first. So a text is on
//! its way for one agent at a time, and what is known of it is never more than what was done:
//!
//! | `Stage` | Then | After a new link to the holder, or in a new core |
//! |---|---|---|
//! | `Waits` | once `ready`, it is typed as one paste | the same |
//! | `Pastes` | once the program has read that, and rested, Enter is typed, if nobody has typed there and all is as it was | the holder has nothing of it: it waits. Else `MaybeThere` |
//! | `Enters` | the agent has it once a turn began. If none does: `MaybeThere` | the holder hasn't got Enter: `MaybeThere`. Else the same |
//! | `MaybeThere` | nothing by itself. The user has it sent again or drops it, or a turn begins with it | the same |
//!
//! **After an older store was put back** any text in it can have been typed already: `MaybeThere`, each of them.
//!
//! **A text is for one program and one conversation:** with either it goes, and whoever gave it and the user are told. What stands in the
//! line isn't known, only whose it is (`Draft`). It is empty again once somebody sent it off and a turn began.

use std::time::Duration;

use deckhand_files::secrets;
use deckhand_holder_wire::{ChildKey, Moment};
use deckhand_protocol::{
    activity::{ActivityState, Seen, TURN_WAIT_MS},
    agent::{Fact, TurnBeganFact},
    caller::Caller,
    command::desk::NoticeKind,
    error::{ErrorCode, Refusal},
    id::{AgentId, StoreEpoch},
    limits::FRAME_BYTES_MAX,
    number::Count,
    text::{Text, Wall},
    view::{AgentTab, HeldText, HeldWhy},
};
use serde::{Deserialize, Serialize};

use super::{Do, Harnesses, News, Types, adapter, can, started};
use crate::{
    activity::{self, Notice},
    engine::{Cx, Now, On, on},
    launch::{self, MayRun},
    limits::{HELD_TEXT_BYTES_MAX, HELD_TEXTS_MAX, holder},
    model::{self, Model, place::Words},
    terminal,
    views::See,
};

const TURN_WAIT: Duration = Duration::from_millis(TURN_WAIT_MS as u64);
/// So long after the holder had no room it is tried again, and all is asked again.
const AGAIN: Duration = Duration::from_millis(250);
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
    /// `give` refuses it and says why.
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
    /// The agent has it: a turn began with it. (A command: its program has Enter.)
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
    pub(super) is: Stage,
}
/// `from`, `after`: so much the holder had for its program before it. `clock`: when Enter was typed, by the clock that hooks have, too.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Stage {
    Waits,
    /// `again`: it may have been there before, and the user wanted it sent again.
    Pastes {
        from: u64,
        again: bool,
    },
    Enters {
        after: u64,
        clock: u64,
    },
    MaybeThere {
        clock: Option<u64>,
    },
}
/// One of each agent that ever had a text, or whose user has typed: what is so of its program's line. If a newer core wrote it, or one of
/// the texts, nobody knows here what stands in that line, so nothing is typed there.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Line {
    /// Goes up with every change of its list, and names the texts. **It is never less than the time:** so not even an older store that was
    /// put back has another text under an old name.
    revision: Count,
    /// The program that all this is about, and all the texts are for.
    pub(super) child: ChildKey,
    /// Of the store in which that was so.
    epoch: StoreEpoch,
    pub(super) draft: Draft,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Draft {
    None,
    /// The user has begun something.
    Begun,
    /// That ended with Enter. A turn that begins now can be of what stood there.
    SentOff,
    /// Deckhand has pasted something, and nobody has typed since. `over`: something stood there before.
    Ours {
        over: bool,
    },
    /// A command was sent off, and the user can be choosing something that it has opened.
    Chooses,
}
/// When the next step for its first text is due. Whatever was sent, `breaks` is how often the holder had stopped listening before
/// (`terminal::Stands`). If it has done so since, or another core sent it, only the holder knows what has arrived.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Hand {
    pub(super) breaks: u64,
    pub(super) at: Option<Moment>,
}

// ---- whether a text can go

/// How one is typed for this agent, if one is.
fn types_for(model: &Model, agent: AgentId) -> Option<&'static Types> {
    let its = started(model, agent).filter(|its| its.terminal)?;
    adapter::of(&its.harness).ok()?.facts().types
}
fn is_unread(model: &Model, agent: AgentId) -> bool {
    matches!(model.harness.lines.find(&agent), Some(Err(_))) || model.harness.held.unread().any(|it| it.0 == agent)
}
/// **Whether something may be typed for this agent now, by all that is known.** It is asked in the unit in which each thing is typed, and
/// nothing else decides that. `draft`: it matters what the user has begun to type.
fn ready(model: &Model, agent: AgentId, draft: bool) -> Result<(), HeldWhy> {
    let its = started(model, agent).filter(|its| launch::runs_now(model, its.child)).ok_or(HeldWhy::NotRunning)?;
    let types = types_for(model, agent).ok_or(HeldWhy::NotRunning)?;
    let stands = terminal::stands(model, its.child).filter(|_| !is_unread(model, agent)).ok_or(HeldWhy::Unknown)?;
    // Its own word on its screen is the newest that says that it does something. That it is idle there proves nothing: it can be asking
    // for something before its first hook.
    if stands.works {
        return Err(HeldWhy::Working);
    }
    match activity::does(model, agent).ok_or(HeldWhy::NotRunning)?.0 {
        // (what runs in the background doesn't have the line)
        ActivityState::Idle(_) | ActivityState::WaitingOnBackground(_) => {}
        ActivityState::Unknown(_) if types.begins_silent && !its.reported && stands.is_idle => {}
        ActivityState::Unknown(_) if !its.reported => return Err(HeldWhy::Starting),
        ActivityState::Unknown(_) => return Err(HeldWhy::Unknown),
        ActivityState::Working(_) => return Err(HeldWhy::Working),
        ActivityState::NeedsUser(_) => return Err(HeldWhy::WaitingForUser),
        ActivityState::Parked(_) => return Err(HeldWhy::Parked),
        ActivityState::NotStarted(_) | ActivityState::Exited(_) => return Err(HeldWhy::NotRunning),
    }
    match model.harness.lines.get(&agent).filter(|line| line.child == its.child).map_or(Draft::None, |line| line.draft) {
        _ if stands.waits => Err(HeldWhy::WaitingForUser),
        Draft::Chooses => Err(HeldWhy::WaitingForUser),
        it if draft && it != Draft::None => Err(HeldWhy::UserTyping),
        _ if stands.takes_pastes && stands.is_read => Ok(()),
        _ => Err(HeldWhy::NoPaste),
    }
}
/// Whether one could go now, by all that is known: also that none waits before it. A text that is given then can still have to wait.
pub fn may(model: &Model, agent: AgentId) -> Result<(), HeldWhy> {
    match first(&model.harness, agent).filter(|_| !is_unread(model, agent)).map(|(_, held)| held.is) {
        None => ready(model, agent, true),
        Some(Stage::Waits) => ready(model, agent, true).and(Err(HeldWhy::Sending)),
        Some(Stage::Pastes { .. } | Stage::Enters { .. }) => Err(HeldWhy::Sending),
        Some(Stage::MaybeThere { .. }) => Err(HeldWhy::MaybeThere),
    }
}
fn held(its: &Harnesses, agent: AgentId) -> impl Iterator<Item = (HeldId, &Held)> {
    its.held.range(HeldId(agent, Count::default())..=HeldId(agent, Count::MAX)).map(|(id, held)| (*id, held))
}
fn first(its: &Harnesses, agent: AgentId) -> Option<(HeldId, &Held)> {
    held(its, agent).next()
}

/// Whether this harness takes it for what it is.
fn fits(types: &Types, name: &str, what: &What) -> Result<(), Refusal> {
    let (What::Prompt(text) | What::Command(text)) = what;
    let (text, bad) = (text.as_str(), |why: String| Err(Refusal::new(ErrorCode::BadArguments, why)));
    if text.is_empty() {
        return bad("There is no text.".into());
    }
    if text.len() > HELD_TEXT_BYTES_MAX {
        return Err(Refusal::new(ErrorCode::TooLarge, format!("This text is longer than {HELD_TEXT_BYTES_MAX} bytes.")));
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
    let its = started(cx.model, agent).filter(|its| launch::runs_now(cx.model, its.child)).ok_or_else(|| not_now(HeldWhy::NotRunning))?;
    let (child, name) = (its.child, adapter::of(&its.harness)?.facts().name);
    let types = types_for(cx.model, agent).ok_or_else(|| Refusal::new(ErrorCode::Unsupported, format!("Deckhand types nothing for {name}.")))?;
    fits(types, name, &what)?;
    if is_unread(cx.model, agent) {
        return Err(Refusal::new(ErrorCode::CoreOutdated, "A newer Deckhand wrote what waits for this agent, and this one can't read it."));
    }
    if it.within == Some(Duration::ZERO) {
        may(cx.model, agent).map_err(not_now)?;
    }
    if held(&cx.model.harness, agent).count() >= HELD_TEXTS_MAX {
        return Err(Refusal::new(ErrorCode::QueueFull, format!("{HELD_TEXTS_MAX} texts wait for this agent already.")));
    }
    let at = cx.now().wall;
    let until = it.within.map(|within| Wall::at(at.ms().saturating_add_unsigned(within.as_millis().max(1) as u64)));
    let id = HeldId(agent, changes(cx, agent, child));
    cx.model.harness.held.insert(id, Held { what, from: cx.caller.clone(), at, until, is: Stage::Waits });
    if it.within == Some(Duration::ZERO)
        && let Err(why) = begins(cx, id, true)
    {
        goes(cx, id);
        return Err(why);
    }
    comes(cx, agent);
    Ok(id)
}
/// Ends when the agent has it. An error: it was dropped, or nobody knows.
pub fn until_taken(held: HeldId, at_most: Duration) -> On<()> {
    on::end_of(&held, at_most)
}
/// Whoever gave it doesn't want it any more. `false`: it is too late, for it was typed already, or it is gone.
pub fn take_back(cx: &mut Cx<'_>, held: HeldId) -> bool {
    let waits = cx.model.harness.held.get(&held).is_some_and(|it| it.is == Stage::Waits);
    if waits {
        is_let_go(cx, held);
    }
    waits
}
/// The user has the first one typed now, whatever they have typed there themselves. Nothing else is passed over. One that may be there
/// already is pasted again, behind whatever stands in the line.
pub fn send_first(cx: &mut Cx<'_>, agent: AgentId, revision: Count) -> Result<(), Refusal> {
    is_current(cx.model, agent, revision)?;
    let (id, held) = first(&cx.model.harness, agent).ok_or_else(|| Refusal::new(ErrorCode::NotNow, "No text waits for this agent."))?;
    if matches!(held.is, Stage::Pastes { .. } | Stage::Enters { .. }) {
        return Err(not_now(HeldWhy::Sending));
    }
    begins(cx, id, false)?;
    let child = cx.model.harness.lines.get(&agent).expect("it has one").child;
    changes(cx, agent, child);
    Ok(())
}
/// The user wants none of them.
pub fn drop_all(cx: &mut Cx<'_>, agent: AgentId, revision: Count) -> Result<(), Refusal> {
    is_current(cx.model, agent, revision)?;
    all_go(cx, agent);
    Ok(())
}
fn is_current(model: &Model, agent: AgentId, revision: Count) -> Result<(), Refusal> {
    let is = model.harness.lines.get(&agent).map_or(Count::default(), |line| line.revision);
    if is == revision { Ok(()) } else { Err(Refusal::new(ErrorCode::Stale, "These aren't the texts that wait there now.")) }
}
fn not_now(why: HeldWhy) -> Refusal {
    Refusal::new(ErrorCode::NotNow, words(why))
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
        HeldWhy::MaybeThere => "A text may be in this agent's terminal already. The user has to look, and then paste it again or drop it.",
        HeldWhy::Parked => "This agent's account has nothing left for now.",
    }
}
/// `held`, `held_why` and `held_revision`. The texts are only for the user, without their secrets.
pub fn in_tab(see: &See<'_>, tab: &mut AgentTab) {
    tab.held_why = may(see.model, tab.agent).err();
    let shows = |(_, held): (HeldId, &Held)| {
        let (What::Prompt(text) | What::Command(text)) = &held.what;
        let text = see.words(&Words::new(&secrets::hidden_in_a_prompt(text.as_str())));
        HeldText { text: Text::new(text).expect("it was one"), at: held.at, from: held.from.clone(), maybe_there: matches!(held.is, Stage::MaybeThere { .. }) }
    };
    if see.who.is_user()
        && let Some(line) = see.model.harness.lines.get(&tab.agent)
    {
        let all: Vec<_> = held(&see.model.harness, tab.agent).map(shows).collect();
        (tab.held, tab.held_revision) = if all.is_empty() { (None, None) } else { (Some(all), Some(line.revision)) };
    }
}

// ---- the way of one text

/// Its list is another one from here on: the new revision.
fn changes(cx: &mut Cx<'_>, agent: AgentId, child: ChildKey) -> Count {
    let (now, epoch, lines) = (cx.now().wall, cx.model.engine.epoch(), &mut cx.model.harness.lines);
    let before = lines.get(&agent);
    let revision = before.map_or(Count::default(), |line| line.revision).plus(1).max(Count::new(now.ms().max(0).unsigned_abs()).unwrap_or(Count::MAX));
    // (nothing is known of what stands in the line of another program)
    let draft = before.filter(|line| line.child == child).map_or(Draft::None, |line| line.draft);
    lines.insert(agent, Line { revision, child, epoch, draft });
    revision
}
/// `activity` hears whether something is still to come for this agent. (Not what only the user can send on.)
fn comes(cx: &mut Cx<'_>, agent: AgentId) {
    let comes = first(&cx.model.harness, agent).is_some_and(|(_, held)| !matches!(held.is, Stage::MaybeThere { .. }));
    activity::more_comes(cx, agent, "texts", comes);
}
fn line<'a>(cx: &'a mut Cx<'_>, agent: AgentId) -> &'a mut Line {
    cx.model.harness.lines.change(&agent).expect("whoever has a text has a line")
}
/// **The one way in for a text:** all is asked, and it is typed. An error: nothing was, and it stands where it stood.
fn begins(cx: &mut Cx<'_>, id: HeldId, draft: bool) -> Result<(), Refusal> {
    let (agent, now) = (id.0, cx.now().wall);
    ready(cx.model, agent, draft).map_err(not_now)?;
    let its = started(cx.model, agent).expect("it is ready");
    let (child, facts) = (its.child, adapter::of(&its.harness)?.facts());
    let types = facts.types.expect("it is ready");
    let held = cx.model.harness.held.get(&id).expect("it waits");
    // (a rule can be newer than a text)
    fits(types, facts.name, &held.what)?;
    if held.until.is_some_and(|until| until <= now) {
        return Err(Refusal::new(ErrorCode::NotNow, "It is too late for this text."));
    }
    let (What::Prompt(text) | What::Command(text)) = &held.what;
    let (paste, again) = ([types.paste[0], text.as_str(), types.paste[1]].concat(), held.is != Stage::Waits);
    let from = sends(cx, agent, child, &paste, None).ok_or_else(|| not_now(HeldWhy::NoPaste))?;
    is_at(cx, id, Stage::Pastes { from, again });
    let line = line(cx, agent);
    line.draft = Draft::Ours { over: line.draft != Draft::None };
    comes(cx, agent);
    Ok(())
}
fn is_at(cx: &mut Cx<'_>, id: HeldId, is: Stage) {
    cx.model.harness.held.change(&id).expect("just seen").is = is;
}
/// Types it. What the holder had before that. `None`: nothing was typed, for the holder has no room.
fn sends(cx: &mut Cx<'_>, agent: AgentId, child: ChildKey, text: &str, at: Option<Moment>) -> Option<u64> {
    let stands = terminal::stands(cx.model, child)?;
    terminal::types(cx, child, text).then(|| {
        cx.model.harness.hands.insert(agent, Hand { breaks: stands.breaks, at });
        stands.accepted
    })
}
fn enters(cx: &mut Cx<'_>, id: HeldId) {
    let (agent, now) = (id.0, cx.now().mono);
    let (child, is_ours) = (line(cx, agent).child, matches!(line(cx, agent).draft, Draft::Ours { .. }));
    // (whoever has typed there since has the text in their line)
    if !is_ours || ready(cx.model, agent, false).is_err() {
        return is_uncertain(cx, id, None);
    }
    let enter = types_for(cx.model, agent).expect("it is ready").enter;
    let Some(after) = sends(cx, agent, child, enter, Some(now.after(TURN_WAIT))) else { return waits_until(cx, agent, now.after(AGAIN)) };
    is_at(cx, id, Stage::Enters { after, clock: now.0 });
    // (whatever stood in the line goes along)
    let is_prompt = matches!(cx.model.harness.held.get(&id).expect("just seen").what, What::Prompt(_));
    line(cx, agent).draft = if is_prompt { Draft::None } else { Draft::Chooses };
    if is_prompt {
        activity::prompted(cx, agent);
    }
}
fn waits_until(cx: &mut Cx<'_>, agent: AgentId, at: Moment) {
    let breaks = cx.model.harness.hands.get(&agent).map_or(0, |hand| hand.breaks);
    cx.model.harness.hands.insert(agent, Hand { breaks, at: Some(at) });
}
/// It was typed, and nobody can say what becomes of it.
fn is_uncertain(cx: &mut Cx<'_>, id: HeldId, clock: Option<u64>) {
    is_at(cx, id, Stage::MaybeThere { clock });
    cx.model.harness.hands.remove(&id.0);
    let child = line(cx, id.0).child;
    changes(cx, id.0, child);
    is_said(cx, id, How::Unsure);
    comes(cx, id.0);
}
/// There is nothing of it here any more.
fn is_over(cx: &mut Cx<'_>, held: HeldId, how: How) {
    goes(cx, held);
    is_said(cx, held, how);
}
fn goes(cx: &mut Cx<'_>, id: HeldId) {
    if first(&cx.model.harness, id.0).is_some_and(|(first, _)| first == id) {
        cx.model.harness.hands.remove(&id.0);
    }
    cx.model.harness.held.remove(&id);
    // (one that can't be read is left as it is)
    if let Some(child) = cx.model.harness.lines.get(&id.0).map(|line| line.child) {
        changes(cx, id.0, child);
    }
    comes(cx, id.0);
}
fn is_said(cx: &mut Cx<'_>, held: HeldId, how: How) {
    let came = match how {
        How::Taken => Ok(()),
        How::Dropped => Err(Refusal::new(ErrorCode::Cancelled, "This text was dropped before it was sent.")),
        How::Unsure => Err(Refusal::new(ErrorCode::Interrupted, "This text was typed into the agent's terminal, and nobody can tell whether the agent has it.")),
    };
    cx.end_of(&held, &came);
    cx.tell(News::Composed { held, how });
}
/// It isn't wanted any more, or can't go any more. What was typed of it stays in the line.
fn is_let_go(cx: &mut Cx<'_>, id: HeldId) {
    match cx.model.harness.held.get(&id).expect("just seen").is {
        Stage::Waits => is_over(cx, id, How::Dropped),
        // (that was said)
        Stage::MaybeThere { .. } => goes(cx, id),
        Stage::Pastes { .. } | Stage::Enters { .. } => is_over(cx, id, How::Unsure),
    }
}
/// How many of them were never typed, and how many may have been.
fn all_go(cx: &mut Cx<'_>, agent: AgentId) -> (usize, usize) {
    let all: Vec<_> = held(&cx.model.harness, agent).map(|(id, held)| (id, held.is == Stage::Waits)).collect();
    all.iter().for_each(|(id, _)| is_let_go(cx, *id));
    let never = all.iter().filter(|(_, waits)| *waits).count();
    (never, all.len() - never)
}
/// The program that these are for is gone, or the conversation in it, or the agent. Whoever gave them hears it, and so does the user.
fn are_lost(cx: &mut Cx<'_>, agent: AgentId) {
    let harness = started(cx.model, agent).map(|its| its.harness.clone());
    let (never, maybe) = all_go(cx, agent);
    if never + maybe == 0 {
        return;
    }
    let texts = |count: usize| if count == 1 { "1 text".into() } else { format!("{count} texts") };
    let title = if maybe == 0 { "What waited for an agent wasn't sent" } else { "Nobody knows whether an agent has what was sent to it" };
    let summary = match (never, maybe) {
        (never, 0) => format!("Its program ended, or another conversation began there. {} can't be sent any more.", texts(never)),
        (0, maybe) => format!("Its program ended, or another conversation began there, right after {}.", texts(maybe)),
        (never, maybe) => format!("Its program ended, or another conversation began there, right after {}. {} more can't be sent any more.", texts(maybe), texts(never)),
    };
    let mut notice = Notice { harness, summary: Some(Words::new(&summary)), ..Notice::new(NoticeKind::Agent, title) };
    activity::known(cx, agent, |its| (notice.tab, notice.session) = (its.tab, its.session));
    activity::ring(cx, notice);
}

// ---- what happens, and when

pub(super) fn hear(cx: &mut Cx<'_>, news: &model::News) {
    match news {
        model::News::Terminals(terminal::News::Typed { child, sent_off, .. }) => user_types(cx, *child, *sent_off),
        model::News::Activity(activity::News::Saw { agent, seen }) => saw(cx, *agent, seen),
        // (what was given before the program has named its first conversation is for that one)
        model::News::Activity(activity::News::Apart(agent)) if started(cx.model, *agent).is_some_and(|its| its.reported) => are_lost(cx, *agent),
        model::News::Activity(activity::News::Gone(agent)) => {
            are_lost(cx, *agent);
            cx.model.harness.lines.remove(agent);
        }
        model::News::Launches(launch::News::Over { child, .. } | launch::News::Failed { child, .. } | launch::News::Gone(child)) => {
            let whose = cx.model.harness.lines.iter().find(|(_, line)| line.child == *child).map(|(agent, _)| *agent);
            whose.into_iter().for_each(|agent| are_lost(cx, agent));
        }
        _ => {}
    }
}
fn user_types(cx: &mut Cx<'_>, child: ChildKey, sent_off: bool) {
    let whose = cx.model.harness.started.iter().find(|(_, row)| row.runs.as_ref().is_some_and(|its| its.child == child)).map(|(agent, _)| *agent);
    let Some(agent) = whose.filter(|agent| types_for(cx.model, *agent).is_some() && !is_unread(cx.model, *agent)) else { return };
    let is = cx.model.harness.lines.get(&agent).filter(|line| line.child == child).map(|line| line.draft);
    let draft = match is {
        Some(Draft::Chooses) => {
            if sent_off {
                Draft::SentOff
            } else {
                Draft::Chooses
            }
        }
        // (an answer to its question sends nothing off that stands in the line)
        _ if sent_off && ready(cx.model, agent, false) != Err(HeldWhy::WaitingForUser) => Draft::SentOff,
        _ => Draft::Begun,
    };
    if is.is_none() {
        changes(cx, agent, child);
    }
    if is != Some(draft) {
        line(cx, agent).draft = draft;
    }
}
/// Its hooks say something: whether a turn began with what was typed, and whether its line is empty again.
fn saw(cx: &mut Cx<'_>, agent: AgentId, seen: &Seen) {
    let Some((draft, child)) = cx.model.harness.lines.get(&agent).filter(|_| !is_unread(cx.model, agent)).map(|line| (line.draft, line.child)) else { return };
    let begins = seen.facts.iter().any(|fact| matches!(fact, Fact::TurnBegan(_)));
    // (while their Enter is still here, that is another turn)
    if draft == Draft::SentOff && terminal::is_all_told(cx.model, child) && (begins || seen.conversation.as_ref().is_some_and(|it| it.resumed.is_some())) {
        line(cx, agent).draft = Draft::None;
    }
    let Some((id, held)) = first(&cx.model.harness, agent) else { return };
    let (What::Prompt(text) | What::Command(text)) = &held.what;
    let ours = TurnBeganFact::of(text.as_str());
    let has_words = ours.prompt.is_some() && seen.facts.contains(&activity::as_it_is_kept(Fact::TurnBegan(ours)));
    let ends = || seen.facts.iter().any(|fact| matches!(fact, Fact::TurnEnded(it) if it.how.is_some()));
    // (whatever stood in the line before went along, so its words can be others)
    let is_its = |clock: u64| has_words && seen.began.is_none_or(|began| began.get() >= clock);
    let is_since = |clock: u64| seen.began.is_some_and(|began| began.get() >= clock) && (begins || ends());
    let is_taken = match held.is {
        Stage::Waits => false,
        Stage::Pastes { .. } | Stage::MaybeThere { clock: None } => has_words && draft == Draft::SentOff,
        Stage::Enters { clock, .. } => is_its(clock) || is_since(clock) && has_arrived(cx.model, agent),
        Stage::MaybeThere { clock: Some(clock) } => is_its(clock) || is_since(clock),
    };
    if is_taken {
        is_over(cx, id, How::Taken);
    }
}
/// The link over which it was sent is still there: so far nothing was lost.
fn has_arrived(model: &Model, agent: AgentId) -> bool {
    let stands = model.harness.lines.get(&agent).and_then(|line| terminal::stands(model, line.child));
    stands.zip(model.harness.hands.get(&agent)).is_some_and(|(stands, hand)| stands.breaks == hand.breaks)
}

#[derive(Debug, Clone, Copy)]
enum Next {
    Drops,
    Pastes,
    /// The program has read it.
    Rests,
    Enters,
    /// The holder has Enter of a command, and no turn follows.
    Arrives,
    /// No turn began.
    GivesUp,
    /// Only the holder knows what it has of what was sent.
    Asks,
}
/// What is due next for the texts of one agent, and when. What is too late goes first.
fn next_for(model: &Model, agent: AgentId, now: Now) -> Option<(Moment, HeldId, Next)> {
    if is_unread(model, agent) {
        return None;
    }
    let from_now = |at: Wall| now.mono.after(Duration::from_millis(at.ms().saturating_sub(now.wall.ms()).max(0).unsigned_abs()));
    let late = held(&model.harness, agent).filter(|(_, held)| held.is == Stage::Waits).filter_map(|(id, held)| Some((from_now(held.until?), id, Next::Drops)));
    let on_its_way = || {
        let (id, held) = first(&model.harness, agent)?;
        let hand = model.harness.hands.get(&agent);
        let (at, next) = match held.is {
            Stage::MaybeThere { .. } => return None,
            Stage::Waits if ready(model, agent, true).is_err() => return None,
            Stage::Waits => (hand.and_then(|hand| hand.at).unwrap_or(now.mono), Next::Pastes),
            Stage::Pastes { .. } | Stage::Enters { .. } => {
                let stands = terminal::stands(model, model.harness.lines.get(&agent)?.child)?;
                match (held.is, hand.filter(|hand| hand.breaks == stands.breaks)) {
                    (_, None) => (now.mono, Next::Asks),
                    (Stage::Enters { after, .. }, Some(_)) if stands.accepted > after && matches!(held.what, What::Command(_)) => (now.mono, Next::Arrives),
                    (Stage::Enters { .. }, Some(hand)) => (hand.at?, Next::GivesUp),
                    (_, Some(_)) if !stands.is_read => return None,
                    (_, Some(hand)) => hand.at.map_or((now.mono, Next::Rests), |at| (at, Next::Enters)),
                }
            }
        };
        Some((at, id, next))
    };
    late.chain(on_its_way()).min_by_key(|it| it.0)
}
pub(super) fn next(model: &Model, now: Now) -> Option<Moment> {
    model.harness.lines.iter().filter_map(|(agent, _)| Some(next_for(model, *agent, now)?.0)).min()
}
pub(super) fn due(cx: &mut Cx<'_>) {
    let now = cx.now();
    let all: Vec<_> = cx.model.harness.lines.iter().map(|(agent, _)| *agent).collect();
    for agent in all {
        // (several can be late)
        for _ in 0..=HELD_TEXTS_MAX {
            let Some((_, id, next)) = next_for(cx.model, agent, now).filter(|(at, ..)| *at <= now.mono) else { break };
            does(cx, id, next);
        }
    }
}
fn does(cx: &mut Cx<'_>, id: HeldId, next: Next) {
    let (agent, now) = (id.0, cx.now().mono);
    let is = cx.model.harness.held.get(&id).expect("just seen").is;
    match next {
        Next::Drops => is_let_go(cx, id),
        Next::Pastes => match begins(cx, id, true) {
            Err(why) if why.code() == ErrorCode::NotNow => waits_until(cx, agent, now.after(AGAIN)),
            Err(_) => is_let_go(cx, id),
            Ok(()) => {}
        },
        Next::Rests => waits_until(cx, agent, now.after(types_for(cx.model, agent).map_or(Duration::ZERO, |types| types.rests))),
        Next::Enters => enters(cx, id),
        Next::Arrives => is_over(cx, id, How::Taken),
        Next::GivesUp => is_uncertain(cx, id, if let Stage::Enters { clock, .. } = is { Some(clock) } else { None }),
        Next::Asks => {
            let child = line(cx, agent).child;
            let Some(stands) = terminal::stands(cx.model, child) else { return };
            match is {
                Stage::Pastes { from, again } if stands.accepted <= from => {
                    is_at(cx, id, if again { Stage::MaybeThere { clock: None } } else { Stage::Waits });
                    cx.model.harness.hands.remove(&agent);
                    let line = line(cx, agent);
                    line.draft = if let Draft::Ours { over } = line.draft { if over { Draft::Begun } else { Draft::None } } else { line.draft };
                    comes(cx, agent);
                }
                // (what the user has typed since then can have got there without Enter)
                Stage::Enters { after, .. } if stands.accepted > after && matches!(line(cx, agent).draft, Draft::None | Draft::Chooses) => {
                    cx.model.harness.hands.insert(agent, Hand { breaks: stands.breaks, at: Some(now.after(TURN_WAIT)) });
                }
                _ => is_uncertain(cx, id, None),
            }
        }
    }
}
/// What ended while no core was there, or an older store that was put back: any of its texts can have been typed, and the user can have
/// typed there.
pub(super) fn start(cx: &mut Cx<'_>) {
    let epoch = cx.model.engine.epoch();
    let all: Vec<_> = cx.model.harness.lines.iter().map(|(agent, line)| (*agent, line.clone())).collect();
    for (agent, before) in all {
        if before.epoch != epoch {
            changes(cx, agent, before.child);
            if before.draft != Draft::Chooses {
                line(cx, agent).draft = Draft::Begun;
            }
            let all: Vec<_> = held(&cx.model.harness, agent).filter(|(_, held)| !matches!(held.is, Stage::MaybeThere { .. })).map(|(id, _)| id).collect();
            all.into_iter().for_each(|id| is_uncertain(cx, id, None));
        }
        if launch::may_run(cx.model, before.child) == MayRun::No {
            are_lost(cx, agent);
        }
        comes(cx, agent);
    }
}
pub(super) fn check(model: &Model) {
    let its = &model.harness;
    for (id, it) in its.held.iter().filter(|(id, _)| !is_unread(model, id.0)) {
        let line = its.lines.get(&id.0).expect("whoever has a text has a line");
        assert!(id.1 <= line.revision, "a text is named by a revision that was");
        assert_ne!(launch::may_run(model, line.child), MayRun::No, "a text is for a program that is gone");
        assert!(matches!(it.is, Stage::Waits | Stage::MaybeThere { .. }) || first(its, id.0).is_some_and(|(first, _)| first == *id), "one is on its way at a time");
    }
    for (agent, line) in its.lines.iter().filter(|(agent, _)| !is_unread(model, **agent)) {
        assert!(held(its, *agent).count() <= HELD_TEXTS_MAX);
        assert!(line.epoch == model.engine.epoch() || held(its, *agent).next().is_none(), "an older store's texts aren't what they were");
        let is = first(its, *agent).map(|(_, held)| held.is);
        assert!(!matches!((is, line.draft), (Some(Stage::Enters { .. }), Draft::Ours { .. })), "what was pasted went along with Enter");
    }
    assert!(its.hands.iter().all(|(agent, _)| first(its, *agent).is_some()), "nothing is on its way there");
}
