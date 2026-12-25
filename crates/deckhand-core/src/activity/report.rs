//! `agent.report`: what an integration saw, and what its agent hears in return.

use std::{
    borrow::Cow,
    collections::{BTreeMap, BTreeSet},
};

use deckhand_files::secrets::{self, Begins};
use deckhand_holder_wire::ChildKey;
use deckhand_protocol::{
    activity::{Odd, Report, Seen},
    agent::{Fact, TaskBeganFact},
    caller::Caller,
    command::agents::{AgentReport, AgentStart, ReportReply, TaskNamed},
    error::{ErrorCode, Refusal},
    id::{AgentId, TaskId},
    text::{Line, Text},
};

use super::{News, agents, news, shown};
use crate::{
    engine::{Cx, Handle, Outcome},
    model::Model,
    policy,
    tables::TOLD_AT_START,
};

impl Handle for AgentReport {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<ReportReply> {
        let Self { facts, conversation, began, takes_news } = self;
        let who = if let Caller::Agent { agent, .. } = cx.caller { cx.model.activity.agents.get(agent).map(|row| (*agent, row.child())) } else { None };
        // (its token says which program speaks. If another one took its place, it isn't the agent any more)
        let who = who.filter(|(_, child)| cx.child().is_none_or(|speaks| Some(speaks) == *child));
        let (agent, child) = who.ok_or_else(|| Refusal::new(ErrorCode::NotFound, "Deckhand doesn't know this agent any more."))?;
        agents::may_speak(cx, agent, matches!(facts.first(), Some(Fact::Now(_))))?;
        // (then nobody listens to a `wait` of its last turn any more)
        let at_an_edge = conversation.as_ref().is_some_and(|it| it.resumed.is_some()) || facts.iter().any(|fact| matches!(fact, Fact::Now(_) | Fact::TurnBegan(_) | Fact::TurnEnded(_)));
        let (names, before) = (begun(&facts), all_tasks(cx.model, agent));
        let said = child.map_or(Ok(None), |child| saw(cx, agent, child, Seen { began, conversation, facts }));
        if said == Err(Odd::Before) {
            // (whoever speaks is of a conversation that is over: what there is to say is for the one that runs)
            return Ok(ReportReply { title: None, status_line: None, news: None, context: None, tasks: None }.into());
        }
        let context = said.unwrap_or_default();
        let title = cx.model.activity.agents.get(&agent).and_then(|row| row.title_for_its_harness());
        let news = (takes_news == Some(true)).then(|| news::for_hook(cx, agent, at_an_edge)).filter(|news| !news.is_empty());
        let tasks = cx.model.activity.doing.get(&agent).map(|doing| {
            let named = names.into_iter().filter_map(|(name, is_told_again)| Some((doing.activity.task(&name)?, name, is_told_again)));
            named.filter(|(task, _, again)| *again || !before.contains(task)).map(|(task, name, _)| TaskNamed { name, task }).collect::<Vec<_>>()
        });
        Ok(ReportReply { title, status_line: None, news, context, tasks: tasks.filter(|tasks| !tasks.is_empty()) }.into())
    }
}
/// The tasks that a report says begin or run, by the harness's names, and whether it says how everything is.
fn begun(facts: &[Fact]) -> BTreeMap<Line, bool> {
    let mut names = BTreeMap::new();
    for fact in facts {
        let (tasks, is_all) = match fact {
            Fact::Now(it) => (&*it.running, true),
            Fact::Tasks(it) => (&*it.running, false),
            Fact::TaskBegan(it) => (std::slice::from_ref(it), false),
            _ => continue,
        };
        tasks.iter().for_each(|task| *names.entry(task.task.clone()).or_default() |= is_all);
    }
    names
}
fn all_tasks(model: &Model, agent: AgentId) -> BTreeSet<TaskId> {
    model.activity.doing.get(&agent).into_iter().flat_map(|doing| doing.activity.tasks()).map(|row| row.task).collect()
}
/// What whoever speaks with its harness saw: an integration, or a domain above that reads what a program without a terminal
/// prints. `child`: the program whose words these are. If that isn't its own any more, they count for nothing. **What comes back the
/// agent is to be told now,** for its conversation begins or goes on, or was compacted.
///
/// All of it is one unit: first everything that was seen, then what follows from it. So nobody is told of the end of a turn in
/// whose last report three tasks end, too, before those are there.
pub fn saw(cx: &mut Cx<'_>, agent: AgentId, child: ChildKey, seen: Seen) -> Result<Option<Text>, Odd> {
    if cx.model.activity.agents.get(&agent).and_then(|row| row.child()) != Some(child) {
        return Err(Odd::Over);
    }
    let seen = Seen { facts: seen.facts.into_iter().map(as_it_is_kept).collect(), ..seen };
    agents::hears(cx, agent, Report::Saw(seen.clone()))?;
    let begins = seen.conversation.as_ref().is_some_and(|it| it.resumed.is_some()) || seen.facts.iter().any(|fact| matches!(fact, Fact::Compacted(_)));
    cx.tell(News::Saw { agent, seen });
    Ok(if begins { put_together(cx.model, agent, TOLD_AT_START) } else { None })
}

/// So much of what a task gave is kept. It is in memory for each of an agent's last tasks.
const TASK_RESULT_CHARS_MAX: usize = 64 << 10;
/// **The one way in for every text of a conversation:** what a program printed, what somebody wrote or was asked, what came of it.
/// None of its secrets stays, and of what is long only as much as is kept.
pub(super) fn as_it_is_kept(mut fact: Fact) -> Fact {
    let some_line = |it: &mut Option<Line>| it.iter_mut().for_each(line);
    let some_text = |it: &mut Option<Text>| it.iter_mut().for_each(text);
    let began = |it: &mut TaskBeganFact| {
        line(&mut it.title);
        some_text(&mut it.command);
    };
    match &mut fact {
        Fact::Now(it) => {
            it.running.iter_mut().for_each(began);
            it.dialogs.iter_mut().for_each(|dialog| line(&mut dialog.question));
        }
        Fact::TurnBegan(it) => some_line(&mut it.prompt),
        Fact::TurnEnded(it) => {
            some_line(&mut it.message);
            some_text(&mut it.result);
        }
        Fact::SubagentAsked(it) => line(&mut it.title),
        Fact::TaskBegan(it) => began(it),
        Fact::TaskOutput(it) => it.matched = it.matched.take().map(|lines| all_lines(&lines)),
        Fact::TaskEnded(it) => {
            some_line(&mut it.message);
            it.warnings.iter_mut().flatten().for_each(line);
            it.output = it.output.take().and_then(|output| last_lines(output.as_str()));
            it.result = it.result.take().map(|result| beginning(result.as_str()));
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
        Fact::Model(_) | Fact::DialogClosed(_) | Fact::Context(_) | Fact::Compacted(_) | Fact::Usage(_) | Fact::QuotaExhausted(_) | Fact::CommentsTaken(_) => {}
    }
    fact
}
pub(super) fn line(it: &mut Line) {
    if let Cow::Owned(hidden) = secrets::hidden(it.as_str()) {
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
    if let Cow::Owned(hidden) = secrets::hidden(it.as_str()) {
        *it = Text::new(hidden).expect("it is hardly longer than what it is from");
    }
}
/// How what a task gave begins. (It is hidden first and cut then: half a secret looks like none.)
fn beginning(result: &str) -> Text {
    let near = &result[..result.floor_char_boundary(secrets::MOST)];
    let hidden = Text::new(secrets::hidden(near).into_owned()).expect("it is short");
    shown::shortened(&hidden, TASK_RESULT_CHARS_MAX, "Deckhand keeps no more of what a task gave")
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

// ---- what it is told at its start

/// Whoever stands above `activity` and has something to tell an agent when its conversation begins or goes on, and after each
/// compaction. `tables::TOLD_AT_START` names them, in the order in which it is said.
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
/// 2. What the domains above have, in the order of `TOLD_AT_START`. What doesn't fit any more they leave out themselves. Who says more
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
