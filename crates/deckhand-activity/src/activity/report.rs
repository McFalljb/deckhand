//! `agent.report`: what an integration saw, and what its agent hears in return.

use std::borrow::Cow;

use deckhand_files::secrets::{self, Begins};
use deckhand_holder_wire::ChildKey;
use deckhand_protocol::{
    activity::{self, Odd, Report, Screen, Seen},
    agent::{Fact, TaskBeganFact, TaskKind},
    caller::Caller,
    command::agents::{AgentReport, AgentStart, ReportReply, TaskNamed},
    error::{ErrorCode, Refusal},
    id::AgentId,
    limits::TEXT_BYTES_MAX,
    text::{Line, Text},
};

use super::{
    Activity, above,
    agents::{self, Did},
    fits::both_ends,
    news, shown, stall,
};
use crate::{
    engine::{Cx, Handle, Outcome},
    limits::TASK_RESULT_BYTES_MAX,
    model::Model,
    policy,
};

/// An adapter can name a task it recognised under another name and report the terminal's independent evidence.
/// It sees a copy: a rejected report changes nothing, including what the adapter recognised.
pub trait Hooks: Sync {
    fn prepare(&self, model: &Model, child: ChildKey, current: &mut activity::Activity, seen: &mut Seen) -> Option<Screen>;
    /// Only once the whole report was accepted: what it said before `prepare` withheld anything.
    fn accepted(&self, _cx: &mut Cx<'_>, _agent: AgentId, _child: ChildKey, _seen: &Seen) {}
}
/// What the adapter knows of its tasks and conversation. Use `is_shown` and `See` before showing any of it.
pub fn record(model: &Model, agent: AgentId) -> Option<&activity::Activity> {
    Some(&model[Activity].doing.get(&agent)?.activity)
}
/// Which agent's terminal changed, if any.
pub fn screen(cx: &mut Cx<'_>, child: ChildKey, read: impl FnOnce(&Model, AgentId) -> Option<Screen>) -> Option<AgentId> {
    let (agent, _) = cx.model[Activity].agents.iter().find(|(_, row)| row.child() == Some(child))?;
    let agent = *agent;
    let word = read(cx.model, agent)?;
    agents::hears(cx, agent, Report::Screen(word)).ok()?;
    Some(agent)
}

impl Handle<Activity> for AgentReport {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<ReportReply> {
        let Self { facts, conversation, began, takes_news, delivery_digest } = self;
        let who = if let Caller::Agent { agent, .. } = cx.caller { cx.model[Activity].agents.get(agent).map(|row| (*agent, row.child())) } else { None };
        // (its token says which program speaks. If another one took its place, it isn't the agent any more)
        let who = who.filter(|(_, child)| cx.child().is_none_or(|speaks| Some(speaks) == *child));
        let (agent, child) = who.ok_or_else(|| Refusal::new(ErrorCode::NotFound, "Deckhand doesn't know this agent any more."))?;
        agents::may_speak(cx, agent, matches!(facts.first(), Some(Fact::Now(_))))?;
        let all_that_run: Vec<_> = facts.iter().filter_map(|fact| if let Fact::Now(it) = fact { Some(&it.running) } else { None }).flatten().map(|task| task.task.clone()).collect();
        let said = child.map_or(Err(Odd::Over), |child| sees(cx, agent, child, Seen { began, conversation, facts }));
        // An ordinary hook may have no child identity. A load acknowledgement must
        // come from this exact running child, in a report accepted in its entirety.
        if let Some(digest) = delivery_digest {
            let child = cx.child().filter(|_| said.is_ok()).ok_or_else(|| Refusal::new(ErrorCode::Stale, "This report is not from the current child."))?;
            let note_loaded = above(cx.model).note_loaded.ok_or_else(|| Refusal::new(ErrorCode::Unsupported, "There is no managed library here."))?;
            note_loaded(cx, agent, child, digest)?;
        }
        if let Err(Odd::Before) = said {
            // (whoever speaks is of a conversation that is over: what there is to say is for the one that runs)
            return Ok(ReportReply { title: None, status_line: None, news: None, context: None, tasks: None }.into());
        }
        let (Did { is_edge, mut tasks }, context) = said.unwrap_or_default();
        let title = cx.model[Activity].agents.get(&agent).and_then(|row| row.title_for_its_harness());
        let news = (takes_news == Some(true)).then(|| news::for_hook(cx, agent, is_edge)).filter(|news| !news.is_empty());
        // (whoever says how everything is hears the ids of all that run, whether they are new or not)
        let doing = cx.model[Activity].doing.get(&agent);
        for name in all_that_run {
            let task = doing.and_then(|doing| doing.activity.task(&name)).filter(|task| tasks.iter().all(|it| it.task != *task));
            tasks.extend(task.map(|task| TaskNamed { name, task }));
        }
        Ok(ReportReply { title, status_line: None, news, context, tasks: (!tasks.is_empty()).then_some(tasks) }.into())
    }
}
/// What whoever speaks with its harness saw: an integration, or a domain above that reads what a program without a terminal
/// prints. `child`: the program whose words these are. If that isn't its own any more, they count for nothing. **What comes back the
/// agent is to be told now,** for its conversation begins or goes on, or was compacted.
///
/// All of it is one unit: first everything that was seen, then what follows from it. So nobody is told of the end of a turn in
/// whose last report three tasks end, too, before those are there.
pub fn saw(cx: &mut Cx<'_>, agent: AgentId, child: ChildKey, seen: Seen) -> Result<Option<Text>, Odd> {
    sees(cx, agent, child, seen).map(|(_, told)| told)
}
fn sees(cx: &mut Cx<'_>, agent: AgentId, child: ChildKey, seen: Seen) -> Result<(Did, Option<Text>), Odd> {
    if cx.model[Activity].agents.get(&agent).and_then(|row| row.child()) != Some(child) {
        return Err(Odd::Over);
    }
    let mut seen = Seen { facts: seen.facts.into_iter().map(as_it_is_kept).collect(), ..seen };
    seen.conversation.iter_mut().filter_map(|it| it.permission_mode.as_mut()).for_each(line);
    let did = agents::hears(cx, agent, Report::Saw(seen.clone()))?;
    for hook in above(cx.model).hooks {
        hook.accepted(cx, agent, child, &seen);
    }
    stall::saw(cx, agent, &seen.facts);
    let begins = seen.conversation.as_ref().is_some_and(|it| it.resumed.is_some()) || seen.facts.iter().any(|fact| matches!(fact, Fact::Compacted(_)));
    Ok((did, if begins { put_together(cx.model, agent, above(cx.model).told_at_start) } else { None }))
}

/// **The one way in for every text of a conversation:** what a program printed, what somebody wrote or was asked, what came of it.
/// None of its secrets stays, and of what is long only as much as is kept. Names are texts, too: somebody can type a key where one
/// belongs. **Only ids and paths stay as they are:** something is found by them.
pub fn as_it_is_kept(mut fact: Fact) -> Fact {
    let some_line = |it: &mut Option<Line>| it.iter_mut().for_each(line);
    let some_text = |it: &mut Option<Text>| it.iter_mut().for_each(text);
    let began = |it: &mut TaskBeganFact| {
        // (both are what somebody typed for its agent)
        let hides = if it.kind == TaskKind::Timer { secrets::hidden_in_a_prompt } else { secrets::hidden };
        line_by(&mut it.title, hides);
        it.command.iter_mut().for_each(|command| text_by(command, hides));
        [&mut it.agent_type, &mut it.model, &mut it.schedule].into_iter().for_each(some_line);
    };
    match &mut fact {
        Fact::Now(it) => {
            it.running.iter_mut().for_each(began);
            it.dialogs.iter_mut().for_each(|dialog| line(&mut dialog.question));
        }
        Fact::TurnBegan(it) => it.prompt.iter_mut().for_each(|prompt| line_by(prompt, secrets::hidden_in_a_prompt)),
        Fact::TurnEnded(it) => {
            some_line(&mut it.message);
            some_text(&mut it.result);
        }
        Fact::SubagentAsked(it) => {
            line(&mut it.title);
            line(&mut it.agent_type);
            some_line(&mut it.model);
        }
        Fact::TaskBegan(it) => began(it),
        Fact::TaskOutput(it) => {
            some_line(&mut it.tool);
            it.matched = it.matched.take().map(|lines| all_lines(&lines));
        }
        Fact::TaskEnded(it) => {
            some_line(&mut it.message);
            it.warnings.iter_mut().flatten().for_each(line);
            it.output = it.output.take().and_then(|output| last_lines(output.as_str()));
            it.result = it.result.take().map(|result| both_ends(&secrets::hidden(result.as_str()), TASK_RESULT_BYTES_MAX));
        }
        Fact::Tasks(it) => it.running.iter_mut().for_each(began),
        Fact::DialogOpened(it) => line(&mut it.question),
        Fact::Todos(it) => it.todos.iter_mut().for_each(|todo| {
            line(&mut todo.text);
            some_line(&mut todo.doing);
        }),
        Fact::Todo(it) => {
            some_line(&mut it.text);
            some_line(&mut it.doing);
        }
        Fact::Model(it) => {
            line(&mut it.model);
            [&mut it.provider, &mut it.thinking].into_iter().for_each(some_line);
            // (a model is known by both, and one that names its provider already isn't told it twice)
            if let Some(provider) = it.provider.as_ref().map(|it| it.as_str().trim()).filter(|it| !it.is_empty())
                && !it.model.as_str().to_lowercase().starts_with(&format!("{}/", provider.to_lowercase()))
            {
                it.model = Line::cleaned(&format!("{provider}/{}", it.model));
            }
        }
        Fact::DialogClosed(_) | Fact::Context(_) | Fact::Compacted(_) | Fact::Usage(_) | Fact::QuotaExhausted(_) | Fact::CommentsTaken(_) => {}
    }
    fact
}
type Hides = fn(&str) -> Cow<'_, str>;
pub(super) fn line(it: &mut Line) {
    line_by(it, secrets::hidden);
}
fn line_by(it: &mut Line, hides: Hides) {
    if let Cow::Owned(hidden) = hides(it.as_str()) {
        *it = Line::cleaned(&hidden);
    }
}
/// Lines that came one after the other: a secret can be longer than one of them, or say only in the one before that it is one.
fn all_lines(lines: &[Line]) -> Vec<Line> {
    let all = lines.iter().map(Line::as_str).collect::<Vec<_>>().join("\n");
    match secrets::hidden(&all) {
        Cow::Borrowed(_) => lines.to_vec(),
        Cow::Owned(hidden) => hidden.lines().map(Line::cleaned).collect(),
    }
}
pub(super) fn text(it: &mut Text) {
    text_by(it, secrets::hidden);
}
fn text_by(it: &mut Text, hides: Hides) {
    if let Cow::Owned(hidden) = hides(it.as_str()) {
        // (what stands for a secret can be longer than that was)
        *it = both_ends(&hidden, TEXT_BYTES_MAX);
    }
}
/// The last lines that say something of what a command printed. Whoever sent it said that it is the end of it, and of whole lines:
/// only what is cut here is known to be cut.
fn last_lines(output: &str) -> Option<Text> {
    const LINES: usize = 10;
    const BYTES: usize = 64 << 10;
    let from = output.ceil_char_boundary(output.len().saturating_sub(secrets::MOST));
    let begins = if from == 0 { Begins::There } else { Begins::Cut };
    let last = secrets::last_lines(&output[from..], begins, LINES, BYTES);
    (!last.is_empty()).then(|| Text::new(last).expect("it is short"))
}

// ---- where in its conversation it is

/// Whoever stands above `activity` and has something for an agent that is only for one place in its conversation, like `mail`. `AllAbove` names
/// them. **They hear it while the report is done,** and not as news of it afterwards: the answer to that report takes news along.
pub trait Follows: Sync {
    /// It is there now. `None`: another conversation begins in it, and nobody has said yet where in that it is.
    fn is_at(&self, cx: &mut Cx<'_>, agent: AgentId, position: Option<&Line>);
}
pub(super) fn is_at(cx: &mut Cx<'_>, agent: AgentId, position: Option<&Line>) {
    above(cx.model).follow.iter().for_each(|it| it.is_at(cx, agent, position));
}

// ---- what it is told at its start

/// Whoever stands above `activity` and has something to tell an agent when its conversation begins or goes on, and after each
/// compaction. `AllAbove` names them, in the order in which it is said.
pub trait AtItsStart: Sync {
    /// Empty if there is nothing, or if no whole piece of it fits. `room`: so many UTF-16 units, since harnesses count in those.
    fn told(&self, model: &Model, agent: AgentId, room: usize) -> String;
}
/// So much is told at once, in UTF-16 units. Claude Code takes 10,000 from a hook, and the comments and news that come along with
/// it need some of that.
const CONTEXT_MAX: usize = 8_000;

/// **All that an agent is told at its start is put together here, and nowhere else.** In this order, and each gets the room that
/// those before it have left, for whole pieces only:
///
/// 1. What the user approves of in its project, and of how many there wasn't room for more.
/// 2. What the domains above have, in the order of `AllAbove`. What doesn't fit any more they leave out themselves. Who says more
///    than there is room for isn't heard.
pub(super) fn put_together(model: &Model, agent: AgentId, above: &[&dyn AtItsStart]) -> Option<Text> {
    let mut all = approvals(model, agent);
    for it in above {
        let room = CONTEXT_MAX.saturating_sub(units(&all) + 2);
        let told = it.told(model, agent, room);
        if !told.is_empty() && units(&told) <= room {
            all += if all.is_empty() { "" } else { "\n\n" };
            all += &told;
        }
    }
    (!all.is_empty()).then(|| Text::new(all).expect("it is short"))
}
fn units(text: &str) -> usize {
    text.encode_utf16().count()
}
fn approvals(model: &Model, agent: AgentId) -> String {
    let role = policy::rights_of(model, &agent).map(|rights| rights.role);
    let Some((project, role)) = shown::project_of(model, agent).zip(role) else { return String::new() };
    let each: Vec<_> = policy::standing(model, &project, role).map(|it| format!("\n- {}", it.text.as_str())).collect();
    if each.is_empty() {
        return String::new();
    }
    let more = |left_out: usize| format!("\n(There isn't room here for {left_out} more.)");
    let mut all = String::from("The user approves of this in every session of this project. It is no permission: what is refused stays refused.");
    let mut room = CONTEXT_MAX - units(&all) - units(&more(each.len()));
    let mut left_out = 0;
    for one in each {
        match room.checked_sub(units(&one)) {
            Some(rest) => (room, all) = (rest, all + &one),
            None => left_out += 1,
        }
    }
    if left_out > 0 { all + &more(left_out) } else { all }
}

/// With its flags a harness starts other programs and asks less, which would undo a shell that is switched off. So only the user
/// and their scripts give any.
pub fn flags_are_the_users(start: &AgentStart, who: &Caller) -> Result<(), Refusal> {
    let gives_any = start.flags.as_ref().is_some_and(|flags| !flags.is_empty());
    if gives_any && !who.is_user() && *who != (Caller::Script {}) {
        return Err(Refusal::new(ErrorCode::UserOnly, "Only the user gives a harness flags of its own. Start it without `flags`."));
    }
    Ok(())
}
