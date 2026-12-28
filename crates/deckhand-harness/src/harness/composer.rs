//! **The one door for text into an agent's terminal.** Whatever Deckhand types there for somebody goes through here: a prompt, the line
//! that says that there are comments or a message, `/model` after a restart. No other file does. Who calls what stands in `mod.rs`. That
//! the user types in a terminal this domain hears itself.
//!
//! **What is typed leaves in the very unit in which `ready` was asked, or not at all,** and that unit is on the drive first. So a text is on
//! its way for one agent at a time.
//!
//! **Sent isn't there.** Whether the holder has it, only the holder says, and what follows from that is decided in one place, in the unit in
//! which its word comes: `settles`. Nothing else goes by what has left.
//!
//! | `Stage` | Then | After a new link to the holder, or in a new core |
//! |---|---|---|
//! | `Waits` | once `ready`, it is typed as one paste | the same |
//! | `Pastes` | once the program has read that, and rested, Enter is typed, if all is as it was. If the user types there: `MaybeThere` | the holder has nothing of it: it waits. Else `MaybeThere` |
//! | `Enters` | the holder has it: `Sent`. (With a command that is all.) | the same. If it was lost: `MaybeThere`, and the text stands in the line |
//! | `Sent` | the agent has it once a turn began since. If none does: `MaybeThere` | the same |
//! | `MaybeThere` | nothing by itself. The user has it sent again or drops it, or a turn begins with it | the same |
//!
//! **After an older store was put back** any text in it can have been typed already: `MaybeThere`, each of them.
//!
//! **A text is for one program and one conversation:** with either it goes, and whoever gave it and the user are told. What stands in the
//! line isn't known, only whose it is (`Draft`). **It is never taken for empty unless that is certain:** with its program it is, and once
//! the holder has the Enter that sent it off, and a turn began since.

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
    text::{HarnessId, Text, Wall},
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
/// `from`, `after`: so much the holder had for its program before it. `clock`, and `since` below: when Enter was typed, by the clock that
/// hooks have, too.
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
    Sent {
        clock: u64,
    },
    MaybeThere {
        clock: Option<u64>,
    },
}
/// One of each agent in a terminal: what is so of its program's line. If a newer core wrote it, or one of the texts, nobody knows here
/// what stands in that line, so nothing is typed there.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Line {
    /// Goes up with every change of its list, and names the texts: `next_revision`.
    revision: Count,
    /// The program that all this is about, and all the texts are for.
    pub(super) child: ChildKey,
    harness: HarnessId,
    /// Of the store in which that was so.
    epoch: StoreEpoch,
    pub(super) draft: Draft,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Draft {
    None,
    /// The user has begun something. Or nobody knows.
    Begun,
    /// The holder has the Enter that sent it off. A turn that begins now can be of what stood there.
    SentOff {
        since: u64,
    },
    /// Deckhand has pasted something, and nobody has typed since. `over`: something stood there before.
    Ours {
        over: bool,
    },
    /// A command was sent off, and the user can be choosing something that it has opened.
    Chooses,
}

// ---- whether a text can go

/// How one is typed for this agent, if one is.
pub(super) fn types_for(model: &Model, agent: AgentId) -> Option<&'static Types> {
    let its = started(model, agent).filter(|its| its.terminal)?;
    let adapter = adapter::of(model, &its.harness).ok()?;
    let way = super::start::way(adapter.facts(), true, its.program.version)?;
    if adapter.plain_terminal(way).is_some() {
        return None;
    }
    adapter.facts().types
}
fn is_unread(model: &Model, agent: AgentId) -> bool {
    let its = &model[Harnesses];
    matches!(its.lines.find(&agent), Some(Err(_))) || matches!(its.started.find(&agent), Some(Err(_))) || its.held.unread().any(|it| it.0 == agent)
}
/// What stands in the line of this program. Without a word on it nobody knows.
pub(super) fn draft_of(model: &Model, agent: AgentId, child: ChildKey) -> Draft {
    model[Harnesses].lines.get(&agent).filter(|line| line.child == child).map_or(Draft::Begun, |line| line.draft)
}
/// **Whether something may be typed for this agent now, by all that is known.** It is asked in the unit in which each thing is typed, and
/// nothing else decides that. `draft`: it matters what the user has begun to type.
fn ready(model: &Model, agent: AgentId, draft: bool) -> Result<(), HeldWhy> {
    if is_unread(model, agent) {
        return Err(HeldWhy::Unknown);
    }
    let its = started(model, agent).filter(|its| launch::runs_now(model, its.child)).ok_or(HeldWhy::NotRunning)?;
    let types = types_for(model, agent).ok_or(HeldWhy::NotRunning)?;
    let stands = terminal::stands(model, its.child).ok_or(HeldWhy::Unknown)?;
    match activity::does(model, agent).ok_or(HeldWhy::NotRunning)?.0 {
        _ if stands.is_behind => return Err(HeldWhy::Unknown),
        // Its own word on its screen is the newest that says that it does something. That it is idle there proves nothing: it can be asking
        // for something before its first hook.
        _ if stands.works => return Err(HeldWhy::Working),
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
    match draft_of(model, agent, its.child) {
        it if stands.waits || it == Draft::Chooses => Err(HeldWhy::WaitingForUser),
        Draft::Begun if draft => Err(HeldWhy::UserTyping),
        // (nobody types there: something was left, or no turn has begun with what was sent off)
        Draft::Ours { .. } | Draft::SentOff { .. } if draft => Err(HeldWhy::MaybeThere),
        _ if stands.takes_pastes && stands.is_read => Ok(()),
        _ => Err(HeldWhy::NoPaste),
    }
}
/// Nothing stands in its line, or was just sent off, and no text waits: so nothing of that goes with its program.
pub fn line_is_free(model: &Model, agent: AgentId) -> bool {
    model[Harnesses].lines.get(&agent).is_none_or(|line| line.draft == Draft::None) && first(&model[Harnesses], agent).is_none() && !is_unread(model, agent)
}
/// Whether one could go now, by all that is known: also that none waits before it. A text that is given then can still have to wait.
pub fn may(model: &Model, agent: AgentId) -> Result<(), HeldWhy> {
    match first(&model[Harnesses], agent).filter(|_| !is_unread(model, agent)).map(|(_, held)| held.is) {
        None => ready(model, agent, true),
        Some(Stage::Waits) => ready(model, agent, true).and(Err(HeldWhy::Sending)),
        Some(Stage::Pastes { .. } | Stage::Enters { .. } | Stage::Sent { .. }) => Err(HeldWhy::Sending),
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
    if is_unread(cx.model, agent) {
        return Err(Refusal::new(ErrorCode::CoreOutdated, "A newer Deckhand wrote what waits for this agent, and this one can't read it."));
    }
    if let What::Prompt(text) = &what {
        can(cx.model, agent, &Do::Prompt(text.clone())).or_refused()?;
    }
    let its = started(cx.model, agent).filter(|its| launch::runs_now(cx.model, its.child)).ok_or_else(|| not_now(HeldWhy::NotRunning))?;
    let name = adapter::of(cx.model, &its.harness)?.facts().name;
    let types = types_for(cx.model, agent).ok_or_else(|| Refusal::new(ErrorCode::Unsupported, format!("Deckhand types nothing for {name}.")))?;
    fits(types, name, &what)?;
    if it.within == Some(Duration::ZERO) {
        may(cx.model, agent).map_err(not_now)?;
    }
    if held(&cx.model[Harnesses], agent).count() >= HELD_TEXTS_MAX {
        return Err(Refusal::new(ErrorCode::QueueFull, format!("{HELD_TEXTS_MAX} texts wait for this agent already.")));
    }
    let at = cx.now().wall;
    let until = it.within.map(|within| Wall::at(at.ms().saturating_add_unsigned(within.as_millis().max(1) as u64)));
    let id = HeldId(agent, changes(cx, agent));
    cx.model[Harnesses].held.insert(id, Held { what, from: cx.caller.clone(), at, until, is: Stage::Waits });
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
    let waits = cx.model[Harnesses].held.get(&held).is_some_and(|it| it.is == Stage::Waits);
    if waits {
        is_let_go(cx, held);
    }
    waits
}
/// The user has the first one typed now, whatever they have typed there themselves. Nothing else is passed over. One that may be there
/// already is pasted again, behind whatever stands in the line.
pub fn send_first(cx: &mut Cx<'_>, agent: AgentId, revision: Count) -> Result<(), Refusal> {
    is_current(cx.model, agent, revision)?;
    let (id, held) = first(&cx.model[Harnesses], agent).ok_or_else(|| Refusal::new(ErrorCode::NotNow, "No text waits for this agent."))?;
    if !matches!(held.is, Stage::Waits | Stage::MaybeThere { .. }) {
        return Err(not_now(HeldWhy::Sending));
    }
    begins(cx, id, false)?;
    changes(cx, agent);
    Ok(())
}
/// The user wants none of them.
pub fn drop_all(cx: &mut Cx<'_>, agent: AgentId, revision: Count) -> Result<(), Refusal> {
    is_current(cx.model, agent, revision)?;
    all_go(cx, agent);
    Ok(())
}
fn is_current(model: &Model, agent: AgentId, revision: Count) -> Result<(), Refusal> {
    let is = model[Harnesses].lines.get(&agent).map_or(Count::default(), |line| line.revision);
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
        HeldWhy::MaybeThere => "Something may stand in this agent's terminal already, or no turn began with what was sent there. The user has to look.",
        HeldWhy::Parked => "This agent's account has nothing left for now.",
    }
}
/// `held`, `held_why` and `held_revision`. The texts are only for the user, without their secrets.
/// How many unsent texts wait in this agent's composer.
pub fn held_count(model: &Model, agent: AgentId) -> usize {
    model[Harnesses].held.iter().filter(|(id, _)| id.0 == agent).count()
}
/// Revision of this agent's composer queue (bumps on every addition, removal, or send).
pub fn held_revision(model: &Model, agent: AgentId) -> Count {
    model[Harnesses].lines.get(&agent).map_or(Count::default(), |line| line.revision)
}

pub fn in_tab(see: &See<'_>, mut tab: AgentTab) -> AgentTab {
    tab.held_why = may(see.model, tab.agent).err();
    let shows = |(_, held): (HeldId, &Held)| {
        let (What::Prompt(text) | What::Command(text)) = &held.what;
        let text = see.words(&Words::new(&secrets::hidden_in_a_prompt(text.as_str())));
        HeldText { text: Text::new(text).expect("it was one"), at: held.at, from: held.from.clone(), maybe_there: matches!(held.is, Stage::MaybeThere { .. }) }
    };
    if see.who.is_user()
        && let Some(line) = see.model[Harnesses].lines.get(&tab.agent)
    {
        let all: Vec<_> = held(&see.model[Harnesses], tab.agent).map(shows).collect();
        (tab.held, tab.held_revision) = if all.is_empty() { (None, None) } else { (Some(all), Some(line.revision)) };
    }
    tab
}

// ---- the way of one text

/// Its list is another one from here on: the new revision. The first one in each epoch of the store jumps by a number that belongs to that
/// epoch. So no older store that was put back ever has another list or another text under a name that somebody still knows, whatever the
/// clock says.
fn changes(cx: &mut Cx<'_>, agent: AgentId) -> Count {
    let (epoch, line) = (cx.model.engine.epoch(), line(cx, agent));
    let next = line.revision.plus(if line.epoch == epoch { 1 } else { epoch.0 % (1 << 32) + 1 });
    assert!(line.revision < next && next < Count::MAX, "there is always another name");
    (line.revision, line.epoch) = (next, epoch);
    next
}
/// It is started with this program, whose line is empty.
pub(super) fn is_new(cx: &mut Cx<'_>, agent: AgentId, child: ChildKey, harness: &HarnessId) {
    are_lost(cx, agent);
    cx.model[Harnesses].enters.remove(&agent);
    let (revision, epoch) = cx.model[Harnesses].lines.get(&agent).map_or((Count::default(), StoreEpoch(0)), |line| (line.revision, line.epoch));
    cx.model[Harnesses].lines.insert(agent, Line { revision, child, harness: harness.clone(), epoch, draft: Draft::None });
    changes(cx, agent);
}
/// `activity` hears whether something is still to come for this agent. (Not what only the user can send on.)
fn comes(cx: &mut Cx<'_>, agent: AgentId) {
    let comes = first(&cx.model[Harnesses], agent).is_some_and(|(_, held)| !matches!(held.is, Stage::MaybeThere { .. }));
    activity::more_comes(cx, agent, "texts", comes);
}
fn line<'a>(cx: &'a mut Cx<'_>, agent: AgentId) -> &'a mut Line {
    cx.model[Harnesses].lines.change(&agent).expect("whoever has a text has a line")
}
/// **The one way in for a text:** all is asked, and it is typed. An error: nothing was, and it stands where it stood.
fn begins(cx: &mut Cx<'_>, id: HeldId, draft: bool) -> Result<(), Refusal> {
    let (agent, now) = (id.0, cx.now().wall);
    ready(cx.model, agent, draft).map_err(not_now)?;
    let its = started(cx.model, agent).expect("it is ready");
    let (child, facts) = (its.child, adapter::of(cx.model, &its.harness)?.facts());
    let types = facts.types.expect("it is ready");
    let held = cx.model[Harnesses].held.get(&id).expect("it waits");
    // (a rule can be newer than a text)
    fits(types, facts.name, &held.what)?;
    if held.until.is_some_and(|until| until <= now) {
        return Err(Refusal::new(ErrorCode::NotNow, "It is too late for this text."));
    }
    let (What::Prompt(text) | What::Command(text)) = &held.what;
    let (paste, again) = ([types.paste[0], text.as_str(), types.paste[1]].concat(), held.is != Stage::Waits);
    let from = sends(cx, agent, child, &paste).ok_or_else(|| not_now(HeldWhy::NoPaste))?;
    is_at(cx, id, Stage::Pastes { from, again });
    let line = line(cx, agent);
    line.draft = Draft::Ours { over: line.draft != Draft::None };
    comes(cx, agent);
    Ok(())
}
fn is_at(cx: &mut Cx<'_>, id: HeldId, is: Stage) {
    cx.model[Harnesses].held.change(&id).expect("just seen").is = is;
}
/// Types it. What the holder had before that. `None`: nothing was typed, for the holder has no room.
fn sends(cx: &mut Cx<'_>, agent: AgentId, child: ChildKey, text: &str) -> Option<u64> {
    let stands = terminal::stands(cx.model, child)?;
    terminal::types(cx, child, text).then(|| {
        cx.model[Harnesses].hands.insert(agent, None);
        stands.accepted
    })
}
fn enters(cx: &mut Cx<'_>, id: HeldId) {
    let (agent, now) = (id.0, cx.now().mono);
    if ready(cx.model, agent, false).is_err() {
        return is_uncertain(cx, id, None);
    }
    let (child, enter) = (line(cx, agent).child, types_for(cx.model, agent).expect("it is ready").enter);
    match sends(cx, agent, child, enter) {
        Some(after) => is_at(cx, id, Stage::Enters { after, clock: now.0 }),
        None => waits_for(cx, agent, AGAIN),
    }
}
fn waits_for(cx: &mut Cx<'_>, agent: AgentId, time: Duration) {
    let at = cx.now().mono.after(time);
    cx.model[Harnesses].hands.insert(agent, Some(at));
}
/// It was typed, and nobody can say what becomes of it.
fn is_uncertain(cx: &mut Cx<'_>, id: HeldId, clock: Option<u64>) {
    is_at(cx, id, Stage::MaybeThere { clock });
    cx.model[Harnesses].hands.remove(&id.0);
    changes(cx, id.0);
    is_said(cx, id, How::Unsure);
    comes(cx, id.0);
}
/// There is nothing of it here any more.
fn is_over(cx: &mut Cx<'_>, held: HeldId, how: How) {
    goes(cx, held);
    is_said(cx, held, how);
}
fn goes(cx: &mut Cx<'_>, id: HeldId) {
    if first(&cx.model[Harnesses], id.0).is_some_and(|(first, _)| first == id) {
        cx.model[Harnesses].hands.remove(&id.0);
    }
    cx.model[Harnesses].held.remove(&id);
    // (one that can't be read is left as it is)
    if cx.model[Harnesses].lines.get(&id.0).is_some() {
        changes(cx, id.0);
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
    match cx.model[Harnesses].held.get(&id).expect("just seen").is {
        Stage::Waits => is_over(cx, id, How::Dropped),
        // (that was said)
        Stage::MaybeThere { .. } => goes(cx, id),
        Stage::Pastes { .. } | Stage::Enters { .. } | Stage::Sent { .. } => is_over(cx, id, How::Unsure),
    }
}
/// How many of them were never typed, and how many may have been.
fn all_go(cx: &mut Cx<'_>, agent: AgentId) -> (usize, usize) {
    let all: Vec<_> = held(&cx.model[Harnesses], agent).map(|(id, held)| (id, held.is == Stage::Waits)).collect();
    all.iter().for_each(|(id, _)| is_let_go(cx, *id));
    let never = all.iter().filter(|(_, waits)| *waits).count();
    (never, all.len() - never)
}
/// The program that these are for is gone, or the conversation in it, or the agent. Whoever gave them hears it, and so does the user.
fn are_lost(cx: &mut Cx<'_>, agent: AgentId) {
    let harness = cx.model[Harnesses].lines.get(&agent).map(|line| line.harness.clone());
    let (never, maybe) = all_go(cx, agent);
    if never + maybe == 0 {
        return;
    }
    let title = if maybe == 0 { "What waited for an agent wasn't sent" } else { "Nobody knows whether an agent has what was sent to it" };
    let what = [(maybe, "may have been sent"), (never, "can't be sent any more")].into_iter().filter(|(count, _)| *count > 0);
    let what: Vec<_> = what.map(|(count, what)| format!("{count} text{} {what}", if count == 1 { "" } else { "s" })).collect();
    let summary = format!("Its program ended, or another conversation began there. {}.", what.join(", and "));
    let mut notice = Notice { harness, summary: Some(Words::new(&summary)), ..Notice::new(NoticeKind::Agent, title) };
    activity::known(cx, agent, |its| (notice.tab, notice.session) = (its.tab, its.session));
    activity::ring(cx, notice);
}

// ---- what happens, and when

pub(super) fn hear(cx: &mut Cx<'_>, news: &model::News) {
    let now = cx.now().mono;
    match news.of() {
        Some(terminal::News::Typed { child, sent_off, .. }) => user_types(cx, *child, *sent_off),
        Some(terminal::News::Accepted(child)) => settles(cx, *child),
        Some(terminal::News::Attached { .. }) => _ = cx.model[Harnesses].quiet.insert((), now.after(AGAIN)),
        Some(terminal::News::HolderGone) => cx.model[Harnesses].hands.remove_each(|_, _| true).clear(),
        _ => {}
    }
    match news.of() {
        Some(activity::News::Saw { agent, seen }) => saw(cx, *agent, seen),
        // (what was given before the program has named its first conversation is for that one)
        Some(activity::News::Apart(agent)) if started(cx.model, *agent).is_some_and(|its| its.reported) => are_lost(cx, *agent),
        Some(activity::News::Gone(agent)) => {
            are_lost(cx, *agent);
            cx.model[Harnesses].lines.remove(agent);
            cx.model[Harnesses].enters.remove(agent);
        }
        _ => {}
    }
    if let Some(launch::News::Over { child, .. } | launch::News::Failed { child, .. } | launch::News::Gone(child)) = news.of() {
        whose(cx.model, *child).into_iter().for_each(|agent| are_lost(cx, agent));
    }
}
fn whose(model: &Model, child: ChildKey) -> Option<AgentId> {
    model[Harnesses].lines.iter().find(|(_, line)| line.child == child).map(|(agent, _)| *agent)
}
/// Whether an Enter answers a question there now, and sends nothing off.
fn asks_there(model: &Model, agent: AgentId, child: ChildKey) -> bool {
    activity::asks_there(model, agent) || terminal::stands(model, child).is_some_and(|it| it.waits)
}
/// Whatever they type, from now on it stands in the line, or did. Only the holder's word on their Enter can say that it went off.
fn user_types(cx: &mut Cx<'_>, child: ChildKey, sent_off: Option<u64>) {
    let Some(agent) = whose(cx.model, child).filter(|agent| !is_unread(cx.model, *agent)) else { return };
    let now = cx.now().mono;
    // (what it asks can stand in what isn't read here yet)
    match sent_off.filter(|_| terminal::stands(cx.model, child).is_some_and(|it| !it.is_behind) && !asks_there(cx.model, agent, child)) {
        Some(end) => _ = cx.model[Harnesses].enters.insert(agent, (end, now)),
        None => _ = cx.model[Harnesses].enters.remove(&agent),
    }
    if !matches!(draft_of(cx.model, agent, child), Draft::Begun | Draft::Chooses) {
        line(cx, agent).draft = Draft::Begun;
    }
    if let Some((id, Stage::Pastes { .. })) = first(&cx.model[Harnesses], agent).map(|(id, held)| (id, held.is)) {
        is_uncertain(cx, id, None);
    }
}
/// **The holder says how much it has. This alone moves what was sent:** a paste, Deckhand's Enter, and the user's.
fn settles(cx: &mut Cx<'_>, child: ChildKey) {
    let Some(agent) = whose(cx.model, child).filter(|agent| !is_unread(cx.model, *agent)) else { return };
    let Some(stands) = terminal::stands(cx.model, child) else { return };
    // (a question that is open now can have opened while Enter was on its way, and that answered it)
    let (hand, asks) = (cx.model[Harnesses].hands.get(&agent).copied(), asks_there(cx.model, agent, child));
    let its = first(&cx.model[Harnesses], agent).filter(|_| !stands.sends).map(|(id, held)| (id, held.is, matches!(held.what, What::Command(_))));
    match its {
        Some((id, Stage::Pastes { from, again }, _)) if stands.accepted <= from => {
            line(cx, agent).draft = if line(cx, agent).draft == (Draft::Ours { over: true }) { Draft::Begun } else { Draft::None };
            cx.model[Harnesses].hands.remove(&agent);
            is_at(cx, id, Stage::Waits);
            if again {
                is_uncertain(cx, id, None);
            }
        }
        Some((id, Stage::Pastes { .. }, _)) => match hand {
            None => is_uncertain(cx, id, None),
            Some(None) if stands.is_read => waits_for(cx, agent, types_for(cx.model, agent).map_or(Duration::ZERO, |types| types.rests)),
            Some(_) => {}
        },
        Some((id, Stage::Enters { after, .. }, _)) if stands.accepted <= after || asks => is_uncertain(cx, id, None),
        Some((id, Stage::Enters { .. }, true)) => {
            line(cx, agent).draft = Draft::Chooses;
            is_over(cx, id, How::Taken);
        }
        Some((id, Stage::Enters { clock, .. }, false)) => {
            is_at(cx, id, Stage::Sent { clock });
            waits_for(cx, agent, TURN_WAIT);
            if let Draft::Ours { .. } = line(cx, agent).draft {
                line(cx, agent).draft = Draft::SentOff { since: clock };
            }
            // (if this core stood still for a whole turn, that is over by now, and the agent looks busy until `TURN_WAIT` is over)
            activity::prompted(cx, agent);
        }
        Some((_, Stage::Sent { .. }, _)) if hand.is_none() => waits_for(cx, agent, TURN_WAIT),
        _ => {}
    }
    if let Some((_, at)) = cx.model[Harnesses].enters.get(&agent).copied().filter(|(end, _)| *end <= stands.accepted) {
        cx.model[Harnesses].enters.remove(&agent);
        if !asks {
            line(cx, agent).draft = Draft::SentOff { since: at.0 };
        }
    }
}
/// Its hooks say something: whether a turn began with what was typed, and whether its line is empty again.
fn saw(cx: &mut Cx<'_>, agent: AgentId, seen: &Seen) {
    let Some(draft) = cx.model[Harnesses].lines.get(&agent).filter(|_| !is_unread(cx.model, agent)).map(|line| line.draft) else { return };
    let is_after = |clock: u64| seen.began.is_none_or(|began| began.get() >= clock);
    let begins = seen.facts.iter().any(|fact| matches!(fact, Fact::TurnBegan(_)));
    let ends = seen.facts.iter().any(|fact| matches!(fact, Fact::TurnEnded(it) if it.how.is_some()));
    let is_turn = |clock: u64| seen.began.is_some() && is_after(clock) && (begins || ends);
    if let Draft::SentOff { since } = draft
        && (is_turn(since) || is_after(since) && (begins || seen.conversation.as_ref().is_some_and(|it| it.resumed.is_some())))
    {
        line(cx, agent).draft = Draft::None;
    }
    let Some((id, held)) = first(&cx.model[Harnesses], agent) else { return };
    let (What::Prompt(text) | What::Command(text)) = &held.what;
    let ours = TurnBeganFact::of(text.as_str());
    let has_words = ours.prompt.is_some() && seen.facts.contains(&activity::as_it_is_kept(Fact::TurnBegan(ours)));
    let is_taken = match (held.is, draft) {
        // (whatever stood in the line before went along, so its words can be others)
        (Stage::Sent { clock } | Stage::MaybeThere { clock: Some(clock) }, _) => is_turn(clock) || has_words && is_after(clock),
        (Stage::MaybeThere { clock: None }, Draft::SentOff { since }) => has_words && is_after(since),
        _ => false,
    };
    if is_taken {
        is_over(cx, id, How::Taken);
    }
}

/// When something is due next for the texts of one agent, and for which. `true`: that is too late now, and such go first. Else it is the next
/// step of its stage.
fn next_for(model: &Model, agent: AgentId, now: Now) -> Option<(Moment, HeldId, bool)> {
    if is_unread(model, agent) {
        return None;
    }
    let from_now = |at: Wall| now.mono.after(Duration::from_millis(at.ms().saturating_sub(now.wall.ms()).max(0).unsigned_abs()));
    let late = held(&model[Harnesses], agent).filter(|(_, held)| held.is == Stage::Waits).filter_map(|(id, held)| Some((from_now(held.until?), id, true)));
    let on_its_way = || {
        let (id, held) = first(&model[Harnesses], agent)?;
        let (hand, quiet) = (model[Harnesses].hands.get(&agent).copied().flatten(), model[Harnesses].quiet.get(&()).copied());
        match held.is {
            Stage::Waits => ready(model, agent, true).is_ok().then(|| (hand.or(quiet).unwrap_or(now.mono), id, false)),
            // (its terminal can have answered something meanwhile, and the holder's word on that comes)
            Stage::Pastes { .. } if terminal::stands(model, model[Harnesses].lines.get(&agent)?.child).is_none_or(|it| !it.is_read || it.is_behind) => None,
            Stage::Pastes { .. } | Stage::Sent { .. } => Some((hand?, id, false)),
            Stage::Enters { .. } | Stage::MaybeThere { .. } => None,
        }
    };
    late.chain(on_its_way()).min_by_key(|it| it.0)
}
pub(super) fn next(model: &Model, now: Now) -> Option<Moment> {
    model[Harnesses].lines.iter().filter_map(|(agent, _)| Some(next_for(model, *agent, now)?.0)).min()
}
pub(super) fn due(cx: &mut Cx<'_>) {
    let now = cx.now();
    let all: Vec<_> = cx.model[Harnesses].lines.iter().map(|(agent, _)| *agent).collect();
    for agent in all {
        // (several can be late)
        for _ in 0..=HELD_TEXTS_MAX {
            let Some((_, id, is_late)) = next_for(cx.model, agent, now).filter(|(at, ..)| *at <= now.mono) else { break };
            match cx.model[Harnesses].held.get(&id).expect("just seen").is {
                _ if is_late => is_let_go(cx, id),
                Stage::Waits => match begins(cx, id, true) {
                    Err(why) if why.code() == ErrorCode::NotNow => waits_for(cx, agent, AGAIN),
                    Err(_) => is_let_go(cx, id),
                    Ok(()) => {}
                },
                Stage::Pastes { .. } => enters(cx, id),
                // (no turn began)
                Stage::Sent { clock } => is_uncertain(cx, id, Some(clock)),
                is => unreachable!("only the holder's word or the user moves {is:?}"),
            }
        }
    }
}
/// What ended while no core was there, or an older store that was put back: any of its texts can have been typed, and the user can have
/// typed there. (Only here: a store begins a new epoch also while a core runs, and lacks nothing then.)
pub(super) fn start(cx: &mut Cx<'_>) {
    let epoch = cx.model.engine.epoch();
    let all: Vec<_> = cx.model[Harnesses].lines.iter().map(|(agent, line)| (*agent, line.clone())).collect();
    for (agent, before) in all {
        if before.epoch != epoch {
            changes(cx, agent);
            line(cx, agent).draft = if before.draft == Draft::Chooses { Draft::Chooses } else { Draft::Begun };
            let all: Vec<_> = held(&cx.model[Harnesses], agent).filter(|(_, held)| !matches!(held.is, Stage::MaybeThere { .. })).map(|(id, _)| id).collect();
            all.into_iter().for_each(|id| is_uncertain(cx, id, None));
        }
        if launch::may_run(cx.model, before.child) == MayRun::No {
            are_lost(cx, agent);
        }
        comes(cx, agent);
    }
}
pub(super) fn check(model: &Model) {
    let its = &model[Harnesses];
    for (id, it) in its.held.iter().filter(|(id, _)| !is_unread(model, id.0)) {
        let line = its.lines.get(&id.0).expect("whoever has a text has a line");
        assert!(id.1 <= line.revision, "a text is named by a revision that was");
        assert_ne!(launch::may_run(model, line.child), MayRun::No, "a text is for a program that is gone");
        assert!(matches!(it.is, Stage::Waits | Stage::MaybeThere { .. }) || first(its, id.0).is_some_and(|(first, _)| first == *id), "one is on its way at a time");
    }
    for (agent, line) in its.lines.iter().filter(|(agent, _)| !is_unread(model, **agent)) {
        assert!(held(its, *agent).count() <= HELD_TEXTS_MAX);
        let is_sent = first(its, *agent).is_some_and(|(_, held)| matches!(held.is, Stage::Pastes { .. } | Stage::Enters { .. }));
        assert!(line.draft != Draft::None || !is_sent && its.enters.get(agent).is_none(), "something was sent there, and nobody has said yet what became of it");
    }
    assert!(its.hands.iter().all(|(agent, _)| first(its, *agent).is_some()), "nothing is on its way there");
}
