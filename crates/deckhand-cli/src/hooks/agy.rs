//! What Antigravity's hooks say when it runs in a terminal: its subagents, and the skills that it reads. Of its turns they say nothing.

use deckhand_protocol::{
    agent::{ConversationFact, Fact, TaskBeganFact, TaskEndedFact, TaskKind, TasksFact},
    text::Line,
};

use super::{
    Saw,
    claude::{conversation, starts},
    input::{Input, ended, task, words},
};

pub fn saw(word: &str, input: Input<'_>, _: Option<&str>) -> Option<Saw> {
    let conversation = conversation(input.text("conversationId").or_else(|| input.text("session_id"))).map(|it| ConversationFact { file: input.path("transcriptPath"), ..it });
    let call = input.at("toolCall");
    let failed = input.is("is_error") || input.text("error").is_some();
    let facts = match word {
        "agy-session-start" => {
            let (conversation, facts) = starts(input, Some(conversation?), "modelName");
            return Saw::report(conversation, facts);
        }
        "agy-post-tool-use" if !failed => return Some(Saw::Reads(read(input, call.at("args"))?.into())),
        "agy-subagent-pre" => vec![Fact::TaskBegan(begins(input, call)?)],
        "agy-subagent-post" => ends(input, call, failed),
        "agy-stop" if input.is("fullyIdle") => vec![nothing_runs()],
        _ => vec![],
    };
    if facts.is_empty() { None } else { Saw::report(conversation, facts) }
}

fn read<'a>(input: Input<'a>, args: Input<'a>) -> Option<&'a str> {
    [args, input].into_iter().find_map(|it| ["Path", "AbsolutePath", "file_path"].into_iter().find_map(|name| it.text(name)))
}
/// By the call, or by the step that it is in. Both hooks of one say the same.
fn name(input: Input<'_>, call: Input<'_>) -> Option<Line> {
    call.id("id").or_else(|| Some(words(format!("step:{}", input.number("stepIdx")?))))
}
/// Its prompt is never told.
fn begins(input: Input<'_>, call: Input<'_>) -> Option<TaskBeganFact> {
    let args = call.at("args");
    let (agent_type, title, model) = match call.text("name")? {
        "invoke_subagent" => (args.said("TypeName"), args.said("Role"), args.said("Model").filter(|model| !model.as_str().eq_ignore_ascii_case("inherit"))),
        "run_workflow" => (Some(words("workflow")), args.first_line("Description"), None),
        _ => return None,
    };
    let title = title.or_else(|| agent_type.clone()).unwrap_or_else(|| words("subagent"));
    Some(TaskBeganFact { agent_type, model, ..task(name(input, call)?, TaskKind::Subagent, title) })
}
fn ends(input: Input<'_>, call: Input<'_>, failed: bool) -> Vec<Fact> {
    let args = call.at("args");
    match call.text("name") {
        // (that it was started is all that a good answer says)
        Some("invoke_subagent" | "run_workflow") if failed => name(input, call).map(|task| Fact::TaskEnded(TaskEndedFact { failed: Some(true), ..ended(task) })).into_iter().collect(),
        Some("manage_subagents") if !failed => match args.text("Action") {
            Some("kill_all") => vec![nothing_runs()],
            Some("kill") => {
                const MOST: usize = 16;
                let named = args.each("ConversationIds").into_iter().flatten().filter_map(|id| Line::new(id.itself()?.trim()).ok().filter(|id| !id.as_str().is_empty())).take(MOST);
                named.map(|task| Fact::TaskEnded(TaskEndedFact { stopped: Some(true), ..ended(task) })).collect()
            }
            _ => vec![],
        },
        _ => vec![],
    }
}
fn nothing_runs() -> Fact {
    Fact::Tasks(TasksFact { running: vec![], background: None, cut: None })
}
