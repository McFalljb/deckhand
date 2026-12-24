//! Calls of every tool, for a validator that isn't Deckhand's (`tests/formal/smt/tool_calls.mjs`). A harness checks a call
//! against the tool's schema before Deckhand sees it, so whatever Deckhand takes has to pass.

use std::collections::BTreeMap;

use serde_json::{Map, Value, json};

use crate::{
    catalogue::{
        Arg, Entry, Many, Need, Takes,
        given::{self, ALIASES, Given, Named},
        names,
        tools::{self, Local, Profile, Tool},
    },
    command::{Command, CommandName},
    r#gen::catalogue::{Nowhere, cached},
};

/// The same arguments in the two ways in which an agent gives them.
#[derive(Debug, Clone, PartialEq)]
pub struct Call {
    /// Behind `deckhand`, and typed.
    pub line: String,
    /// For the tool of that name.
    pub given: Map<String, Value>,
}

/// The file: for each tool its calls, and for each command that agents have, its example as the core takes it.
pub(in crate::r#gen) fn calls() -> String {
    let tools: BTreeMap<_, _> = Profile::all().flat_map(Profile::tools).map(|tool| (tool.name(), tool)).collect();
    let lines = tools.iter().map(|(name, tool)| format!("{}: {}", json!(name), json!(of_tool(*tool))));
    let examples = commands().map(|(command, entry)| {
        let sent = sent(command, &example(&entry)).expect("held by `problems`");
        let mut sent = serde_json::to_value(sent).expect("it is JSON");
        // (its name, which stands before it in the file)
        sent.as_object_mut().expect("a command is an object").remove("type");
        format!("{}: {sent}", json!(command.as_str()))
    });
    let object = |lines: Vec<String>| format!("{{\n{}\n}}", lines.join(",\n"));
    format!("{{\n\"calls\": {},\n\"examples\": {}\n}}\n", object(lines.collect()), object(examples.collect()))
}

fn commands() -> impl Iterator<Item = (CommandName, Entry)> {
    CommandName::ALL.iter().filter_map(|command| Some((*command, command.entry()?)))
}

fn of_tool(tool: Tool) -> Vec<Map<String, Value>> {
    let object = |call: Value| serde_json::from_value(call).expect("an object");
    let mut calls: Vec<Map<_, _>> = match tool {
        Tool::Command(command) => of(command).into_iter().map(|call| call.given).collect(),
        // Every command that the tool takes, by its example.
        Tool::Read | Tool::Run => {
            let lines = commands().map(|(command, entry)| names::line(Named::Command(command), entry.example));
            lines.filter(|line| tools::line(tool, line, Some("a text"), &Nowhere).is_ok()).map(|line| object(json!({ "command": line, "input": "a text" }))).collect()
        }
        Tool::Local(Local::BgShell) => [
            json!({ "command": "cargo test", "watch": "error", "folder": "web", "timeout_ms": 600_000 }),
            json!({ "command": "docker build .", "detached": true, "elsewhere": true }),
            json!({ "id": "task_3", "watch": "error" }),
            json!({ "after_ms": 60_000, "prompt": "Look again." }),
        ]
        .map(object)
        .into(),
        Tool::Local(Local::BgControl) => [json!({ "action": "list" }), json!({ "action": "stop", "id": "task_3", "watch_only": true })].map(object).into(),
        Tool::Local(Local::Workflow) => {
            let review = json!({ "agent": "reviewer", "prompt": "Review {task}." });
            [json!({ "steps": [review, [review, review]], "prompt": "the last commit", "folder": "web", "worktrees": true })].map(object).into()
        }
    };
    for (alias, of) in ALIASES {
        let renamed =
            calls.iter().find(|call| call.contains_key(*of)).map(|call| call.iter().map(|(name, value)| (if name == of { alias } else { name.as_str() }.to_string(), value.clone())).collect());
        calls.extend(renamed);
    }
    calls
}

/// The example of a command, and more calls, so that every argument is in one of them, with each of the words it can be.
///
/// # Panics
/// If nothing is known that can be given for one.
pub fn of(command: CommandName) -> Vec<Call> {
    let entry = command.entry().expect("agents get this command");
    let first = example(&entry);
    let mut calls = vec![first.clone()];
    let with = |rest: &Map<String, Value>, arg: &Arg, value: Value| {
        let mut call = rest.clone();
        call.insert(arg.name.into(), value);
        call
    };
    for arg in entry.args {
        let few = |keep: &dyn Fn(&Arg) -> bool| {
            first.iter().filter(|(name, _)| entry.args.iter().any(|other| other.name == *name && keep(other))).map(|(name, value)| (name.clone(), value.clone())).collect::<Map<_, _>>()
        };
        // With as much of the example as goes with it, or with what is needed. Then with one more, which it may need beside it.
        let all_but = entry.args.iter().map(|gone| few(&|other| other.name != gone.name && !given::exclude(other, arg)));
        let mut rests: Vec<_> = [few(&|other| !given::exclude(other, arg))].into_iter().chain(all_but).chain([few(&|other| other.need == Need::Must)]).collect();
        rests.dedup();
        // (first the one that says of which kind something is, like `place`)
        let (kinds, others): (Vec<_>, Vec<_>) = entry.args.iter().filter(|more| more.name != arg.name).partition(|more| !words(command, more).is_empty());
        let more = kinds.into_iter().chain(others).flat_map(|more| values(command, more).into_iter().map(move |value| (more, value)));
        let more = more.flat_map(|(more, value)| rests.iter().map(move |rest| with(rest, more, value.clone())));
        let all = values(command, arg);
        let taken = rests.iter().cloned().chain(more).find_map(|rest| {
            let calls = all.iter().map(|value| with(&rest, arg, value.clone()));
            Some(calls.filter(|call| sent(command, call).is_ok()).collect::<Vec<_>>()).filter(|calls| !calls.is_empty())
        });
        // (texts are all alike, and one of them is enough)
        let several = !words(command, arg).is_empty() || matches!(arg.takes, Takes::Word(_) | Takes::TextOr(_));
        for call in taken.into_iter().flatten().take(if several { usize::MAX } else { 1 }) {
            if !calls.contains(&call) {
                calls.push(call);
            }
        }
    }
    let missing: Vec<_> = entry.args.iter().map(|arg| arg.name).filter(|name| !calls.iter().any(|call| call.contains_key(*name))).collect();
    assert!(missing.is_empty(), "{command}: no call has {missing:?}");
    calls.into_iter().map(|given| Call { line: line(command, entry.args, &given), given }).collect()
}

fn sent(command: CommandName, call: &Map<String, Value>) -> Result<Command, crate::error::Refusal> {
    given::command(command, as_given(call), &Nowhere)
}

pub fn as_given(call: &Map<String, Value>) -> Given {
    serde_json::from_str(&Value::Object(call.clone()).to_string()).expect("an object is one")
}

/// Its example, as a model writes the call.
fn example(entry: &Entry) -> Map<String, Value> {
    let given = given::split(entry.example).and_then(|typed| given::words(entry.args, &typed, &Nowhere)).expect("held by `problems`");
    let of = |name: &str| entry.args.iter().find(|arg| arg.name == name).expect("held by `problems`");
    let call = given.into_iter().map(|(name, value)| {
        let value: Value = value.read().expect("it was written here");
        let value = match (of(&name).many, of(&name).takes, value.as_str()) {
            (Many::Commas, _, Some(several)) => several.split(',').collect(),
            (_, Takes::Number, Some(number)) => serde_json::from_str(number).expect("a number"),
            _ => value,
        };
        (name, value)
    });
    call.collect()
}

/// The words of its type.
fn words(command: CommandName, arg: &Arg) -> Vec<String> {
    cached().words(arg, &cached().at(cached().command(command), arg.into))
}

/// Of each kind that no text shows whole: a hash, a machine, a note, a notice.
const TEXTS: &[&str] = &["a text", "2026-12-24", "docs/plan.md", "a", "9f3c01aa9f3c01aa9f3c01aa9f3c01aa9f3c01aa9f3c01aa9f3c01aa9f3c01aa", "9f3c01aa9f3c01aa", "note_k3x9#9f3c01aa", "ntc_3"];
const JSON: &[&str] = &[r#"[{"tool": "skill:deploy", "set": "on", "place": {"default": true}}]"#, r#"{"run": "3", "offset": 400}"#, "{}", "[]", "\"a text\"", "1"];

/// What could be given for an argument. Whether the command takes it is seen when it is tried.
fn values(command: CommandName, arg: &Arg) -> Vec<Value> {
    // What its own text shows, and then what the texts of others of its name do.
    let others = commands().flat_map(|(_, entry)| entry.args).filter(|other| other.name == arg.name);
    let shown = [arg].into_iter().chain(others).flat_map(|arg| arg.about.split('`').skip(1).step_by(2));
    let shown: Vec<String> = shown.map(|shown| if shown.ends_with('_') { format!("{shown}81a4") } else { shown.into() }).collect();
    let texts = || words(command, arg).into_iter().chain(shown.clone()).chain(TEXTS.iter().map(ToString::to_string)).map(Value::from);
    let one: Vec<Value> = match arg.takes {
        Takes::Text | Takes::Long | Takes::Path | Takes::Time | Takes::Folder | Takes::Picture => texts().collect(),
        Takes::Numbers(names) => vec![json!(vec!["40"; names.len()].join(","))],
        Takes::TextOr(_) => vec![json!("Here"), json!({ "label": "There", "about": "as before" })],
        Takes::Number => vec![json!(3), json!(400), json!(0.5)],
        Takes::Truth | Takes::Mark(_) => vec![json!(true)],
        Takes::Word(words) => words.iter().map(|word| json!(word)).collect(),
        Takes::Json => shown.iter().map(String::as_str).chain(JSON.iter().copied()).filter_map(|text| serde_json::from_str(text).ok()).collect(),
    };
    if matches!(arg.many, Many::Commas | Many::Again) { [json!(one)].into_iter().chain(one.iter().map(|value| json!([value]))).collect() } else { one }
}

/// The call as a line, each argument by its flag.
fn line(command: CommandName, args: &[Arg], call: &Map<String, Value>) -> String {
    let quoted = |text: &str| format!("'{}'", text.replace('\'', "'\\''"));
    let mut words = vec![];
    for (name, value) in call {
        let arg = args.iter().find(|arg| arg.name == name).expect("it is one of them");
        let text = |value: &Value| value.as_str().map_or(value.to_string(), Into::into);
        let texts = match (value.as_array(), arg.many) {
            (Some(several), Many::Again) => several.iter().map(text).collect(),
            (Some(several), Many::Commas) => vec![several.iter().map(text).collect::<Vec<_>>().join(",")],
            _ => vec![text(value)],
        };
        words.extend(texts.iter().map(|text| quoted(&format!("--{}={text}", name.replace('_', "-")))));
    }
    names::line(Named::Command(command), &words.join(" "))
}
