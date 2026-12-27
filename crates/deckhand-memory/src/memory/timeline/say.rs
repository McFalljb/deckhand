//! To add an entry, to read a timeline, and to sum up a block of it.

use std::cmp::Reverse;

use deckhand_protocol::{
    authority::{Is, Target},
    caller::{AgentRole, Caller},
    command::library::{LogReply, MemoryLog, MemoryNap, MemoryTimeline, NapReply, NoteOwner, OwnedByProject, TimelineLine, TimelineReply, TimelineWaiting},
    error::{ErrorCode, Refusal},
    id::{ProjectId, TimelineId},
    memory::BlockRef,
    policy::Level,
    text::Wall,
};

use super::{Block, Entry, Open, Span, Timeline, find, find_mine, is_full, key, read_block, read_entry, span_of, tree};
use crate::{
    engine::{Cx, Handle, Outcome},
    limits::{ENTRIES_A_DAY, ENTRIES_A_DAY_STRICT, ENTRIES_MAX},
    memory::{
        Act, Memory, Owner, Sees, Those, Whose, a_text, asked,
        forget::may_be_saved,
        note::{Source, about, by_whom, level_of, meant, told},
        own_project,
    },
    model::Model,
};

/// In bytes, as it is given. (As in v1.)
const LINE_BYTES_MAX: usize = 280;
/// What stands beside a line where somebody reads it: its name, and what sets it apart.
const BESIDE: usize = 50;
/// So many timelines are told with the halves of what is next.
const TASKS: usize = 20;

/// The text of an entry or a summary. (`a_text` makes one line of several, so this is asked before.)
fn a_line(model: &Model, whose: &Whose, text: &str) -> Result<String, Refusal> {
    if text.len() > LINE_BYTES_MAX || text.contains(['\n', '\r']) {
        let why = format!("This has to be one line of at most {LINE_BYTES_MAX} bytes, and it has {} in {}. Say it in fewer words.", text.len(), text.lines().count());
        return Err(Refusal::new(ErrorCode::TooLarge, why));
    }
    let line = a_text(text)?;
    may_be_saved(model, whose, &line).map(|()| line)
}
/// Whose timeline is meant, if they may do this with it. Whoever may not hears the same of every other project, there or not.
fn whose(cx: &Cx<'_>, sees: &Sees, act: Act, project: Option<ProjectId>) -> Result<Whose, Refusal> {
    let of = match (project, cx.caller) {
        (Some(project), _) => meant(cx, &NoteOwner::Project(OwnedByProject { project })).map(Whose::Of),
        (None, Caller::Agent { agent, role }) if *role != AgentRole::Atlas => {
            own_project(cx.model, agent).map(|at| Whose::Of(Owner::Project(at))).ok_or_else(|| Refusal::new(ErrorCode::UserOnly, "You aren't in a project, so you have no timeline."))
        }
        (None, _) => Ok(Whose::Atlas),
    };
    match of {
        Ok(of) if sees.may_timeline(act, &of) => Ok(of),
        Err(why) if project.is_none() || sees.timelines == Those::All => Err(why),
        _ if act == Act::See => Err(Refusal::new(ErrorCode::UserOnly, "You can only read the timelines of your own project and of those that the user linked to it.")),
        _ => Err(Refusal::new(ErrorCode::UserOnly, "You can only add to your own project's timeline.")),
    }
}
/// All that are theirs: the one that goes on, and older ones.
fn of<'a>(model: &'a Model, whose: &Whose) -> Result<Vec<(&'a TimelineId, &'a Timeline)>, Refusal> {
    let all = &model[Memory].is_readable()?.timelines;
    if all.has_unread() {
        return Err(Refusal::new(ErrorCode::CoreOutdated, "A newer Deckhand wrote a timeline that this one can't read. So nobody knows whose it is, and which one goes on."));
    }
    let mut its: Vec<_> = all.iter().filter(|(_, it)| it.owner == *whose).collect();
    its.sort_by_key(|(_, it)| Reverse(it.last));
    Ok(its)
}
/// How many entries agents add to one timeline within a day. What the user says there isn't counted, nor what was brought in.
fn is_within_the_day(cx: &Cx<'_>, id: &TimelineId, it: &Timeline) -> Result<(), Refusal> {
    let Some(level) = level_of(cx) else { return Ok(()) };
    let most = if level == Level::Strict { ENTRIES_A_DAY_STRICT } else { ENTRIES_A_DAY };
    let since = Wall::at(cx.now().wall.ms() - 86_400_000);
    // (one read, as a rule: the entry so many back is from yesterday)
    let Some(far) = it.length.checked_sub(most).filter(|far| *far >= it.brought) else { return Ok(()) };
    let mut agents = 0;
    if read_entry(cx, id, far)?.at >= since {
        // (the user's between them make it longer, and there is an end to that)
        for number in (it.brought.max(it.length.saturating_sub(2 * most))..it.length).rev() {
            let entry = read_entry(cx, id, number)?;
            if entry.at < since {
                break;
            }
            agents += u32::from(entry.by.source != Source::User);
        }
    }
    if agents < most {
        return Ok(());
    }
    Err(Refusal::new(ErrorCode::RateLimited, format!("Agents have added {most} entries to this timeline within a day, which is the most that they may.")))
}

impl Handle<Memory> for MemoryLog {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        about::<Self>(cx, Is::Shared, |sees| a_line(cx.model, &whose(cx, sees, Act::Change, self.project)?, self.text.as_str()).map(drop))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<LogReply> {
        let sees = asked(cx);
        let owner = whose(cx, &sees, Act::Change, self.project)?;
        let text = a_line(cx.model, &owner, self.text.as_str())?;
        let last = of(cx.model, &owner)?.first().map(|(id, it)| ((*id).clone(), (*it).clone()));
        let (id, mut it) = last.unwrap_or_else(|| (TimelineId::named(&cx.nonce()[..12]).expect("letters and digits"), Timeline::new(cx, owner)));
        if it.length >= ENTRIES_MAX {
            return Err(is_full());
        }
        is_within_the_day(cx, &id, &it)?;
        let (by, mut chats) = by_whom(cx, None);
        let (number, entry) = (it.length, Entry::new(cx.now().wall, by, chats.pop(), text));
        (it.length, it.last) = (number + 1, cx.new_id());
        Span::entry(number).above(it.length).for_each(|block| it.waits.add(block));
        let memory = &mut cx.model[Memory];
        memory.entries.insert(key(&id, Span::entry(number)), entry.clone());
        memory.timelines.insert(id.clone(), it.clone());
        // (so that no other one ever gets the number that somebody was told)
        cx.lasts();
        let open = Open::new(cx, &id, &it);
        Ok(LogReply { entry: open.entry_name(number, &entry), nap: open.task(&sees)? }.into())
    }
}

/// The block to sum up, as somebody has seen it, if that can be done now.
fn waiting<'a>(cx: &'a Cx<'_>, sees: &Sees, seen: &BlockRef) -> Result<(&'a Timeline, Span, Block), Refusal> {
    let it = find_mine(cx.model, sees, &seen.timeline)?;
    let (span, open) = (span_of(seen, it)?, Open::new(cx, &seen.timeline, it));
    if it.is_changing() {
        return Err(Refusal::new(
            ErrorCode::NotNow,
            "Something was forgotten or brought back, and Deckhand is still looking for it in this timeline. Nothing is summed up until that is over: try again in some minutes.",
        ));
    }
    let block = read_block(cx, &seen.timeline, &it.waits, span)?;
    if block.rev != seen.rev || !it.waits.has(span) {
        let next = open.next()?.map_or("Nothing waits now.".into(), |(_, next)| format!("Now {next} is next."));
        return Err(Refusal::new(ErrorCode::Stale, format!("This block was summed up meanwhile, or something in it has changed. {next}")));
    }
    if span.halves().into_iter().any(|half| it.waits.has(half)) {
        return Err(Refusal::new(ErrorCode::NotNow, "A half of this block waits for a summary itself. That one comes first."));
    }
    Ok((it, span, block))
}
impl Handle<Memory> for MemoryNap {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        about::<Self>(cx, Is::Shared, |sees| waiting(cx, sees, &self.block).and_then(|(it, ..)| a_line(cx.model, &it.owner, self.summary.as_str())).map(drop))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<NapReply> {
        let (sees, id) = (asked(cx), &self.block.timeline);
        let (it, span, block) = waiting(cx, &sees, &self.block)?;
        let (mut it, summary) = (it.clone(), Some(a_line(cx.model, &it.owner, self.summary.as_str())?));
        it.waits.take(span);
        cx.model[Memory].blocks.insert(key(id, span), Block { summary, ..block });
        cx.model[Memory].timelines.insert(id.clone(), it.clone());
        Ok(NapReply { nap: Open::new(cx, id, &it).task(&sees)? }.into())
    }
}

/// A timeline as it is read, the oldest line first.
pub struct Cover {
    pub timeline: TimelineId,
    pub lines: Vec<TimelineLine>,
    /// So many of the oldest entries had no room.
    pub left_out: u32,
    /// Others of the same owner, from before two folders became one.
    pub older: Vec<TimelineId>,
}
/// Theirs that goes on, in lines that take so many bytes in all, with their names. The newest line is there in any case.
pub fn cover(cx: &Cx<'_>, sees: &Sees, whose: &Whose, bytes: usize) -> Result<Option<Cover>, Refusal> {
    if !sees.may_timeline(Act::See, whose) {
        return Ok(None);
    }
    let its = of(cx.model, whose)?;
    let Some((id, it)) = its.first() else { return Ok(None) };
    covers(cx, id, it, bytes).map(|cover| Some(Cover { older: its[1..].iter().map(|(id, _)| (*id).clone()).collect(), ..cover }))
}
fn covers(cx: &Cx<'_>, id: &TimelineId, it: &Timeline, bytes: usize) -> Result<Cover, Refusal> {
    let open = Open::new(cx, id, it);
    let (mut lines, mut left, mut left_out) = (vec![], bytes, it.length);
    for span in tree::cover(it.length) {
        let line = open.line(span)?;
        let takes = line.text.len() + BESIDE;
        if takes > left && !lines.is_empty() {
            break;
        }
        (left, left_out) = (left.saturating_sub(takes), span.first);
        lines.push(line);
    }
    lines.reverse();
    Ok(Cover { timeline: id.clone(), lines, left_out, older: vec![] })
}
impl Handle<Memory> for MemoryTimeline {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        about::<Self>(cx, Is::Shared, |sees| match (&self.block, &self.timeline) {
            (Some(block), _) => find(cx.model, sees, &block.timeline).and_then(|it| span_of(block, it)).map(drop),
            (_, Some(id)) => find(cx.model, sees, id).map(drop),
            _ if self.pending == Some(true) => Ok(()),
            _ => whose(cx, sees, Act::See, self.project).map(drop),
        })
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<TimelineReply> {
        let (sees, none) = (asked(cx), TimelineReply { lines: vec![], timeline: None, owner: None, nap: None, older: None, waiting: None });
        let owner = |it: &Timeline| if let Whose::Of(owner) = &it.owner { Some(told(&cx.see(), owner)) } else { None };
        if self.pending == Some(true) {
            let all = super::timelines(cx.model, &sees)?.filter(|(_, it)| it.waits.count() > 0 && sees.may_timeline(Act::Change, &it.owner));
            let waiting = all.enumerate().map(|(n, (id, it))| {
                let nap = if n < TASKS { Open::new(cx, id, it).task(&sees)? } else { None };
                Ok(TimelineWaiting { timeline: id.clone(), blocks: it.waits.count(), owner: owner(it), nap })
            });
            return Ok(TimelineReply { waiting: Some(waiting.collect::<Result<_, Refusal>>()?), ..none }.into());
        }
        let cover = match (&self.block, &self.timeline) {
            (Some(of), _) => Some(Cover { timeline: of.timeline.clone(), lines: super::block(cx, &sees, of)?, left_out: 0, older: vec![] }),
            (_, Some(id)) => Some(covers(cx, id, find(cx.model, &sees, id)?, usize::MAX)?),
            _ => cover(cx, &sees, &whose(cx, &sees, Act::See, self.project)?, usize::MAX)?,
        };
        let Some(Cover { timeline, lines, older, .. }) = cover else { return Ok(none.into()) };
        let it = find(cx.model, &sees, &timeline)?;
        let nap = Open::new(cx, &timeline, it).task(&sees)?;
        Ok(TimelineReply { lines, owner: owner(it), nap, older: Some(older).filter(|all| !all.is_empty()), timeline: Some(timeline), ..none }.into())
    }
}
