//! What Claude Code's hooks say. Its words are those of its hooks' documentation, and v1's recorded ones.

use deckhand_protocol::{
    agent::{
        CompactionFact, ConversationFact, DialogOpenedFact, Fact, SubagentAskedFact, TaskBeganFact, TaskEndedFact, TaskKind, TaskOutputFact, TasksFact, Todo, TodoFact, TodoState, TodosFact, TurnEnd,
        WaitsFor,
    },
    id::ConversationId,
    text::Line,
};

use super::{
    Saw,
    input::{Input, ended, over, plain, task, words},
    skills,
};

pub fn saw(word: &str, input: Input<'_>, _: Option<&str>) -> Option<Saw> {
    let conversation = conversation(input.text("session_id")).map(|it| ConversationFact { file: input.path("transcript_path"), permission_mode: mode(input), ..it });
    let tool = |is: &[&str]| input.text("tool_name").is_some_and(|name| is.contains(&name));
    let facts = match word {
        "session-start" => {
            let (conversation, mut facts) = starts(input, conversation, "model");
            // (after a compaction or a fork it can be in the middle of a turn)
            facts.extend(input.text("source").filter(|source| ["startup", "resume", "clear"].contains(source)).map(|_| over(None)));
            return Saw::report(conversation, facts);
        }
        "prompt-submit" => vec![input.turn()],
        "stop" => running(input).into_iter().chain([input.end()]).collect(),
        "stop-failure" => vec![over(Some(TurnEnd::Failed))],
        "notification" => vec![notification(input.text("notification_type")?)?],
        "model" => vec![input.model("to_model")?],
        "todos" if tool(&["TodoWrite"]) => vec![todos(input)?],
        "task-created" => vec![todo(input.id("task_id")?, input.said("task_subject"), None, Some(TodoState::Pending))],
        "task-completed" => vec![todo(input.id("task_id")?, input.said("task_subject"), None, Some(TodoState::Done))],
        "task-update" if tool(&["TaskUpdate"]) => vec![changed(input.at("tool_input"))?],
        // (Task was its name before)
        "agent-launch" if tool(&["Agent", "Task"]) => vec![asked(input.at("tool_input"))],
        "subagent-start" => vec![subagent(input)?],
        "subagent-stop" => {
            let end = Fact::TaskEnded(TaskEndedFact { file: input.path("agent_transcript_path"), ..ended(input.id("agent_id")?) });
            [end].into_iter().chain(running(input)).collect()
        }
        // (the agent's own calls say nothing new)
        "agent-tool" => vec![Fact::TaskOutput(TaskOutputFact { task: input.id("agent_id")?, tool: Some(input.said("tool_name")?), matched: None, more_matched: None })],
        "bash-bg" if tool(&["Bash"]) => vec![Fact::TaskBegan(background(input.at("tool_response").text("backgroundTaskId")?, "shell", input.at("tool_input"))?)],
        "skill-use" if !input.is("is_error") && !input.at("tool_response").is("is_error") => return skill(input),
        _ => return None,
    };
    Saw::report(conversation, facts)
}

pub fn conversation(id: Option<&str>) -> Option<ConversationFact> {
    Some(ConversationFact { conversation: ConversationId::named(id?).ok()?, file: None, folder: None, resumed: None, permission_mode: None, position: None })
}
/// One begins or goes on. After a compaction it is still the same, and its turn too.
pub fn starts(input: Input<'_>, conversation: Option<ConversationFact>, model: &str) -> (Option<ConversationFact>, Vec<Fact>) {
    let source = input.text("source");
    let is_compacted = source == Some("compact");
    let resumed = (!is_compacted).then_some(source == Some("resume"));
    // (its hook doesn't say whether the user wanted it)
    let compacted = is_compacted.then_some(Fact::Compacted(CompactionFact { automatic: None }));
    (conversation.map(|it| ConversationFact { folder: input.path("cwd"), resumed, ..it }), input.model(model).into_iter().chain(compacted).collect())
}
/// `plan`, `acceptEdits`: a word of letters.
fn mode(input: Input<'_>) -> Option<Line> {
    let mode = input.text("permission_mode").filter(|mode| mode.len() <= 32 && mode.bytes().all(|b| b.is_ascii_alphabetic()));
    mode.map(words)
}

/// It stands at a question, or has been waiting for its user for a while. That is no end of a turn: how the last one ended stays.
pub fn notification(kind: &str) -> Option<Fact> {
    let (question, waits_for) = match kind {
        "permission_prompt" => ("It asks for permission.", WaitsFor::Permission),
        "elicitation_dialog" | "elicitation_url_dialog" | "agent_needs_input" => ("It has a question.", WaitsFor::Question),
        "idle_prompt" => return Some(over(None)),
        _ => return None,
    };
    Some(Fact::DialogOpened(DialogOpenedFact { dialog: words(kind), question: words(question), waits_for: Some(waits_for) }))
}

// ---- its lists

fn state(status: Option<&str>) -> Option<TodoState> {
    match status? {
        "pending" => Some(TodoState::Pending),
        "in_progress" => Some(TodoState::Working),
        "completed" => Some(TodoState::Done),
        _ => None,
    }
}
/// A subagent's list is its own. Of one that can't be named nothing is said: it would be taken for its agent's.
fn todos(input: Input<'_>) -> Option<Fact> {
    const MOST: usize = 100;
    let subagent = input.id("agent_id");
    if subagent.is_none() && input.has("agent_id") {
        return None;
    }
    let one = |todo: Input<'_>| Some(Todo { text: todo.said("content")?, state: state(todo.text("status")).unwrap_or(TodoState::Pending), doing: todo.said("activeForm") });
    let todos = input.at("tool_input").each("todos")?.filter_map(one).take(MOST).collect();
    Some(Fact::Todos(TodosFact { todos, subagent }))
}
fn todo(todo: Line, text: Option<Line>, doing: Option<Line>, state: Option<TodoState>) -> Fact {
    Fact::Todo(TodoFact { todo, text, doing, state, removed: None })
}
fn changed(todo: Input<'_>) -> Option<Fact> {
    let id = todo.id("taskId").or_else(|| todo.id("task_id"))?;
    let status = todo.text("status");
    let removed = (status == Some("deleted")).then_some(true);
    Some(Fact::Todo(TodoFact { todo: id, text: todo.said("subject"), doing: todo.said("activeForm"), state: state(status), removed }))
}

// ---- what it runs

fn asked(asks: Input<'_>) -> Fact {
    let agent_type = asks.said("subagent_type").unwrap_or_else(|| words("general-purpose"));
    let title = asks.said("description").unwrap_or_else(|| agent_type.clone());
    Fact::SubagentAsked(SubagentAskedFact { agent_type, title, model: asks.said("model") })
}
fn subagent(input: Input<'_>) -> Option<Fact> {
    let agent_type = input.said("agent_type");
    let title = agent_type.clone().unwrap_or_else(|| words("subagent"));
    Some(Fact::TaskBegan(TaskBeganFact { agent_type, model: input.said("model"), ..task(input.id("agent_id")?, TaskKind::Subagent, title) }))
}
/// What still runs in the background, and what is to wake it. `None`: its Claude Code doesn't say.
fn running(input: Input<'_>) -> Option<Fact> {
    let tasks = input.each("background_tasks")?;
    let mut running = vec![];
    let mut cut = false;
    for task in tasks {
        match task.text("status") {
            Some("running" | "pending" | "in_progress" | "queued" | "starting") => {}
            Some(_) => continue,
            None => {
                cut = true;
                continue;
            }
        }
        match task.text("id").and_then(|id| background(id, task.text("type").unwrap_or("task"), task)) {
            Some(task) => running.push(task),
            None => cut = true,
        }
    }
    for cron in input.each("session_crons").into_iter().flatten() {
        match timer(cron) {
            Some(timer) => running.push(timer),
            None => cut = true,
        }
    }
    // Never tell the core that what didn't fit has finished.
    if running.len() > deckhand_protocol::activity::RUNNING_MAX {
        running.truncate(deckhand_protocol::activity::RUNNING_MAX);
        cut = true;
    }
    Some(Fact::Tasks(TasksFact { running, background: Some(true), cut: cut.then_some(true) }))
}
/// `says`: where its title and its command are.
fn background(id: &str, kind: &str, says: Input<'_>) -> Option<TaskBeganFact> {
    // The adapter alone knows which launch this could be, if any.
    let id = Line::new(id).ok().filter(|id| !id.as_str().is_empty() && id.as_str() != "task-")?;
    let title = ["description", "name", "agent_type", "tool"].into_iter().find_map(|name| says.said(name));
    // (never its command: that has a place of its own, and a title goes to more people)
    let title = title.unwrap_or_else(|| Line::cleaned(&format!("{kind} #{}", id.as_str())));
    let kind = match kind {
        "monitor" => TaskKind::Watch,
        "subagent" => TaskKind::Subagent,
        _ => TaskKind::Command,
    };
    Some(TaskBeganFact { command: says.said("command").as_ref().map(plain), agent_type: says.said("agent_type"), ..task(id, kind, title) })
}
fn timer(cron: Input<'_>) -> Option<TaskBeganFact> {
    let prompt = cron.said("prompt");
    let title = words("wakeup");
    Some(TaskBeganFact { command: prompt.as_ref().map(plain), schedule: cron.said("schedule"), recurring: Some(cron.is("recurring")), ..task(cron.id("id")?, TaskKind::Timer, title) })
}

fn skill(input: Input<'_>) -> Option<Saw> {
    let asks = input.at("tool_input");
    match input.text("tool_name")? {
        "Skill" => skills::called(asks.text("skill")?).map(Saw::Uses),
        "Read" => Some(Saw::Reads(asks.text("file_path")?.into())),
        _ => None,
    }
}
