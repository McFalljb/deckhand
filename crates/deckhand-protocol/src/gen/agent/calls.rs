//! Calls of every tool, for a validator that isn't Deckhand's (`tests/formal/smt/tool_calls.mjs`), and what Deckhand says to
//! each. A harness checks a call against the tool's schema before Deckhand sees it, so the two have to mean the same. The
//! calls are made without asking what Deckhand takes: right ones, and each of their arguments in every other way that a
//! model could write it.
//!
//! The same file has a typed example of each command (`examples`), as the core takes it: its own help shows them (W2-H).

use std::collections::BTreeMap;

use serde_json::{Map, Value, json};

use crate::{
    catalogue::{
        Arg, Entry, Many, Need, Takes, commands,
        given::{self, ALIASES, Given, Named},
        names,
        tools::{self, Local, Tool},
    },
    command::{Command, CommandName},
    error::Refusal,
    r#gen::catalogue::{CALLED, TYPED, cached},
};

/// The arguments of one call, as a model writes them.
type Args = Map<String, Value>;

/// The same arguments in the two ways in which an agent gives them.
#[derive(Debug, Clone, PartialEq)]
pub struct Call {
    /// Behind `deckhand`, and typed.
    pub line: String,
    /// For the tool of that name.
    pub given: Args,
}

/// The file: for each tool its calls, with what was done to them and why Deckhand refuses one; and the examples.
pub(in crate::r#gen) fn calls() -> String {
    let tools: BTreeMap<_, _> = Tool::all().into_iter().map(|tool| (tool.name(), tool)).collect();
    let calls = tools.iter().map(|(name, tool)| {
        let calls = of_tool(*tool).into_iter().map(|(how, call)| {
            let refused = taken(*tool, &call).err().map(|why| why.message().to_string());
            json!({ "how": how, "call": call, "refused": refused }).to_string()
        });
        format!("{}: [\n{}\n]", json!(name), calls.collect::<Vec<_>>().join(",\n"))
    });
    let examples = commands().map(|(command, entry)| {
        let sent = sent(command, &example(&entry)).expect("held by `problems`");
        let mut sent = serde_json::to_value(sent).expect("it is JSON");
        // (its name, which stands before it in the file)
        sent.as_object_mut().expect("a command is an object").remove("type");
        format!("{}: {sent}", json!(command.as_str()))
    });
    let object = |lines: Vec<String>| format!("{{\n{}\n}}", lines.join(",\n"));
    format!("{{\n\"calls\": {},\n\"examples\": {}\n}}\n", object(calls.collect()), object(examples.collect()))
}

/// What Deckhand says to a call. A tool of the harness's own is asked only for its arguments.
fn taken(tool: Tool, call: &Args) -> Result<(), Refusal> {
    if let Tool::Local(_) = tool { given::values(tool.args(), as_given(call), &CALLED).map(drop) } else { tools::call(tool, as_given(call), &CALLED).map(drop) }
}

/// Right calls that together have every argument, and then each argument in every other way, wrong ones included.
fn of_tool(tool: Tool) -> Vec<(&'static str, Args)> {
    let object = |call: Value| serde_json::from_value(call).expect("an object");
    let right: Vec<Args> = match tool {
        Tool::Command(command) => right(command),
        // Every command there is, by its example, whether the tool takes it or not.
        Tool::Read | Tool::Run => commands().map(|(command, entry)| object(json!({ "command": names::line(Named::Command(command), entry.example), "input": "a text" }))).collect(),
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
    let mut calls: Vec<_> = right.iter().map(|call| ("as it is", call.clone())).collect();
    for arg in tool.args() {
        let call = right.iter().find(|call| call.contains_key(arg.name)).unwrap_or_else(|| panic!("{}: no call has `{}`", tool.name(), arg.name));
        let with = |value: Value| call.iter().map(|(name, there)| (name.clone(), if name == arg.name { value.clone() } else { there.clone() })).collect::<Args>();
        calls.push(("left out", call.iter().filter(|(name, _)| *name != arg.name).map(|(name, value)| (name.clone(), value.clone())).collect()));
        calls.extend(others(arg, &call[arg.name]).into_iter().map(|(how, value)| (how, with(value))));
        for (alias, _) in ALIASES.iter().filter(|(_, name)| *name == arg.name) {
            let renamed: Args = call.iter().map(|(name, value)| (if name == arg.name { alias } else { name.as_str() }.to_string(), value.clone())).collect();
            let beside = |value: Value| call.clone().into_iter().chain([(alias.to_string(), value)]).collect();
            calls.extend([("by another name", renamed), ("by both names", beside(call[arg.name].clone())), ("by both names, and they differ", beside(json!("another")))]);
        }
    }
    let strange = right[0].clone().into_iter().chain([("nobody_has_this".to_string(), json!(1))]);
    calls.push(("with a name that nobody has", strange.collect()));
    calls
}

/// The numbers at which a type can end, and one that isn't whole.
const NUMBERS: [&str; 11] = ["-1", "0", "1", "1.0", "0.5", "255", "256", "4294967295", "4294967296", "9007199254740991", "9007199254740992"];

/// Everything else that a model could write for an argument that is `right`.
fn others(arg: &Arg, right: &Value) -> Vec<(&'static str, Value)> {
    let one = right.as_array().and_then(|several| several.first()).filter(|_| matches!(arg.many, Many::Commas | Many::Again)).unwrap_or(right);
    let mut of_one = vec![("nothing", Value::Null), ("something else", json!({ "no": [] }))];
    of_one.extend(match arg.takes {
        Takes::Number => {
            let numbers = NUMBERS.map(|number| ("another number", serde_json::from_str(number).expect("a number")));
            numbers.into_iter().chain([("a number as a text", json!(one.to_string())), ("a text", json!("soon")), ("a yes", json!(true))]).collect()
        }
        Takes::Truth | Takes::Mark(_) => vec![
            ("a yes", json!(true)),
            ("a no", json!(false)),
            ("a yes or no as a text", json!("true")),
            ("a yes or no as a text", json!("false")),
            ("a text", json!("maybe")),
            ("a number", json!(1)),
        ],
        Takes::TextOr(field) => vec![
            ("a text", json!("Here")),
            ("a text that begins like JSON", json!("{rust}")),
            ("a text that begins like JSON", json!("{\"rust\": 1}")),
            ("an object as a text", json!(json!({ field: "Here" }).to_string())),
            ("an object", json!({ field: "Here" })),
            ("an object with more in it", json!({ field: "Here", "about": "There" })),
            ("an object with nothing in it", json!({ field: "Here", "about": null })),
            ("an object without what it needs", json!({ "about": "There" })),
            ("an object with a name that nobody has", json!({ field: "Here", "nobody_has_this": 1 })),
            ("a number", json!(5)),
        ],
        Takes::Numbers(names) => {
            let numbers = names.iter().map(|_| json!(40)).collect::<Vec<_>>();
            vec![
                ("a text", json!("here")),
                ("numbers in a list", json!(numbers)),
                ("numbers by their names", names.iter().map(|name| (name.to_string(), json!(40))).collect::<Args>().into()),
                ("a number", json!(5)),
            ]
        }
        Takes::Json => vec![("an empty list", json!([])), ("an empty object", json!({})), ("a text", json!("a text"))],
        Takes::Text | Takes::Long | Takes::Path | Takes::Time | Takes::Picture | Takes::Folder | Takes::Word(_) => {
            vec![("a text", json!("a text")), ("a text that begins like JSON", json!("{rust}")), ("an empty text", json!("")), ("a number", json!(5)), ("a yes", json!(true))]
        }
    });
    if !matches!(arg.many, Many::Commas | Many::Again) {
        return of_one;
    }
    // Each of them in a list, and what a list can be besides.
    let mut all: Vec<_> = of_one.into_iter().map(|(how, value)| (how, json!([value]))).collect();
    all.extend([("nothing", Value::Null), ("an empty list", json!([])), ("the same twice", json!([one, one])), ("one that isn't in a list", one.clone()), ("something else", json!({ "no": [] }))]);
    if arg.many == Many::Commas {
        all.push(("several in one text", json!(format!("{0},{0}", one.as_str().expect("ids and words are texts")))));
    }
    all
}

/// The example of a command, and more calls, so that every argument is in one of them, with each of the words it can be,
/// and as a yes and as a no.
pub fn of(command: CommandName) -> Vec<Call> {
    let args = command.entry().expect("agents get this command").args;
    right(command).into_iter().map(|given| Call { line: line(command, args, &given), given }).collect()
}

/// # Panics
/// If nothing is known that can be given for one.
fn right(command: CommandName) -> Vec<Args> {
    let entry = command.entry().expect("agents get this command");
    let first = example(&entry);
    let mut calls = vec![first.clone()];
    let with = |rest: &Args, arg: &Arg, value: Value| {
        let mut call = rest.clone();
        call.insert(arg.name.into(), value);
        call
    };
    for arg in entry.args {
        let few = |keep: &dyn Fn(&Arg) -> bool| {
            first.iter().filter(|(name, _)| entry.args.iter().any(|other| other.name == *name && keep(other))).map(|(name, value)| (name.clone(), value.clone())).collect::<Args>()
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
        let mut taken: Vec<_> = taken.into_iter().flatten().take(if several { usize::MAX } else { 1 }).collect();
        // A no is said as clearly as a yes, whether it is taken or not.
        if arg.takes == Takes::Truth {
            taken.extend(taken.first().map(|yes| with(yes, arg, json!(false))));
        }
        for call in taken {
            if !calls.contains(&call) {
                calls.push(call);
            }
        }
    }
    let missing: Vec<_> = entry.args.iter().map(|arg| arg.name).filter(|name| !calls.iter().any(|call| call.contains_key(*name))).collect();
    assert!(missing.is_empty(), "{command}: no call has {missing:?}");
    calls
}

fn sent(command: CommandName, call: &Args) -> Result<Command, Refusal> {
    given::command(command, as_given(call), &TYPED)
}

fn as_given(call: &Args) -> Given {
    serde_json::from_str(&Value::Object(call.clone()).to_string()).expect("an object is one")
}

/// Its example, as a model writes the call.
fn example(entry: &Entry) -> Args {
    let given = given::split(entry.example).and_then(|typed| given::words(entry.args, &typed, &TYPED)).expect("held by `problems`");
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
fn line(command: CommandName, args: &[Arg], call: &Args) -> String {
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
