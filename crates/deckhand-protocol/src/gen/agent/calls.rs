//! Calls of every tool, for a validator that isn't Deckhand's (`tests/formal/smt/tool_calls.mjs`), and what Deckhand says to
//! each. A harness checks a call against the tool's schema before Deckhand sees it, so the two have to mean the same. The
//! calls are made without asking what Deckhand takes, or they couldn't show where it differs: each argument with every value
//! that could be meant for it, in every other way that a model could write it, and with and without what it goes with.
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
    r#gen::{
        agent::pages,
        catalogue::{CALLED, TYPED, cached},
    },
    limits::{LINE_CHARS_MAX, PATH_BYTES_MAX},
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
    let shown = pages::calls();
    let calls = tools.iter().map(|(name, tool)| {
        let shown = shown.iter().filter(|(of, _)| of == tool).map(|(_, given)| ("shown in a text", serde_json::from_str(given).expect("held by `problems`")));
        let calls = of_tool(*tool).into_iter().chain(shown).map(|(how, call)| {
            let refused = taken(*tool, as_given(&call)).err().map(|why| why.message().to_string());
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
pub(super) fn taken(tool: Tool, given: Given) -> Result<(), Refusal> {
    if let Tool::Local(_) = tool { given::values(tool.args(), given, &CALLED).map(drop) } else { tools::call(tool, given, &CALLED).map(drop) }
}

/// Calls with every argument, and then each argument in every other way, wrong ones included.
fn of_tool(tool: Tool) -> Vec<(&'static str, Args)> {
    let object = |call: Value| serde_json::from_value(call).expect("an object");
    let whole: Vec<Args> = match tool {
        Tool::Command(command) => tried(command),
        // Every command there is, by its example, whether the tool takes it or not. And what goes only with something else.
        Tool::Read | Tool::Run => {
            let examples = commands().map(|(command, entry)| names::line(Named::Command(command), entry.example));
            let company = commands().flat_map(|(command, entry)| in_company(command).into_iter().map(move |call| line(command, entry.args, &call)));
            examples.chain(company).map(|line| object(json!({ "command": line, "input": "a text" }))).collect()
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
    let mut calls: Vec<_> = whole.iter().map(|call| ("as it is", call.clone())).collect();
    for arg in tool.args() {
        let call = match tool {
            Tool::Command(command) => with(&beside(command, arg), arg, first(command, arg)),
            _ => whole.iter().find(|call| call.contains_key(arg.name)).unwrap_or_else(|| panic!("{}: no call has `{}`", tool.name(), arg.name)).clone(),
        };
        calls.push(("left out", without(&call, arg.name)));
        calls.extend(others(arg, &call[arg.name]).into_iter().map(|(how, value)| (how, with(&call, arg, value))));
        for (alias, _) in ALIASES.iter().filter(|(_, name)| *name == arg.name) {
            let renamed: Args = call.iter().map(|(name, value)| (if name == arg.name { alias } else { name.as_str() }.to_string(), value.clone())).collect();
            let beside = |value: Value| call.clone().into_iter().chain([(alias.to_string(), value)]).collect();
            calls.extend([("by another name", renamed), ("by both names", beside(call[arg.name].clone())), ("by both names, and they differ", beside(json!("another")))]);
        }
    }
    let strange = whole[0].clone().into_iter().chain([("nobody_has_this".to_string(), json!(1))]);
    calls.push(("with a name that nobody has", strange.collect()));
    calls
}

fn with(call: &Args, arg: &Arg, value: Value) -> Args {
    let mut call = call.clone();
    call.insert(arg.name.into(), value);
    call
}
fn without(call: &Args, name: &str) -> Args {
    let mut call = call.clone();
    call.remove(name);
    call
}

/// The numbers at which a type can end, and one that isn't whole.
const NUMBERS: [&str; 16] = ["-1", "0", "1", "1.0", "0.5", "1.5", "255", "256", "59999", "60000", "3600000", "3600001", "4294967295", "4294967296", "9007199254740991", "9007199254740992"];

/// Texts at which some type ends: one line and the longest there is, and what looks like something else.
fn texts() -> Vec<(&'static str, Value)> {
    let all = ["a text", "{rust}", "{\"rust\": 1}", "@types/node", "one\ntwo", " one\ttwo\u{200b} ", "a\0b"].map(String::from);
    let long = [LINE_CHARS_MAX, LINE_CHARS_MAX + 1].map(|many| "ä".repeat(many));
    all.into_iter().chain(long).map(|text| ("a text", json!(text))).collect()
}

/// Everything else that a model could write for an argument that is `right`.
fn others(arg: &Arg, right: &Value) -> Vec<(&'static str, Value)> {
    let one = right.as_array().and_then(|several| several.first()).filter(|_| matches!(arg.many, Many::Commas | Many::Again)).unwrap_or(right);
    let mut of_one = vec![("nothing", Value::Null), ("something else", json!({ "no": [] }))];
    of_one.extend(match arg.takes {
        Takes::Number | Takes::Between(..) => {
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
        Takes::TextOr(_) => {
            // As it is, and in a text.
            let objects = [
                json!({ "label": "Here" }),
                json!({ "label": "Here", "about": "There" }),
                json!({ "label": "Here", "about": "one\ntwo" }),
                json!({ "label": "one\ntwo" }),
                json!({ "label": "x".repeat(LINE_CHARS_MAX + 1) }),
                json!({ "label": "Here", "about": "x".repeat(LINE_CHARS_MAX + 1) }),
                json!({ "label": "Here", "about": 5 }),
                json!({ "label": "Here", "about": ["There"] }),
                json!({ "label": 5 }),
                json!({ "label": null }),
                json!({ "about": "There" }),
                json!({ "label": "Here", "nobody_has_this": 1 }),
                json!({ "label": "Here", "nobody_has_this": "There" }),
                json!({}),
            ];
            let as_texts = objects.iter().map(|object| ("an object as a text", json!(object.to_string())));
            let long = json!({ "label": "x".repeat(LINE_CHARS_MAX), "about": "There" });
            let more = [("an object with nothing in it", json!({ "label": "Here", "about": null })), ("a long object as a text", json!(long.to_string())), ("an object", long), ("a number", json!(5))];
            texts().into_iter().chain(as_texts).chain(more).chain(objects.iter().map(|object| ("an object", object.clone()))).collect()
        }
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
        Takes::Text | Takes::Line | Takes::Long | Takes::Path | Takes::Time | Takes::Picture | Takes::Folder | Takes::Word(_) => {
            let long = (arg.takes == Takes::Path).then(|| ("a long path", json!("x".repeat(PATH_BYTES_MAX + 1))));
            texts().into_iter().chain([("an empty text", json!("")), ("a number", json!(5)), ("a yes", json!(true))]).chain(long).collect()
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

/// Calls of a command, on a line and as a tool: some that Deckhand takes with every argument, and some that it doesn't.
pub fn of(command: CommandName) -> Vec<Call> {
    tried(command).into_iter().map(|given| Call { line: line(command, args_of(command), &given), given }).collect()
}

fn args_of(command: CommandName) -> &'static [Arg] {
    command.entry().expect("agents get this command").args
}

/// The example, and each argument with every value that could be meant for it.
fn tried(command: CommandName) -> Vec<Args> {
    let mut calls = vec![example(&command.entry().expect("agents get this command"))];
    let each = args_of(command).iter().flat_map(|arg| values(command, arg).into_iter().map(move |value| with(&beside(command, arg), arg, value)));
    for call in each.chain(in_company(command)) {
        if !calls.contains(&call) {
            calls.push(call);
        }
    }
    calls
}

/// What stands beside an argument, by the catalogue and the command's type: as much of the example as goes with it, and what
/// it needs there.
fn beside(command: CommandName, arg: &Arg) -> Args {
    let args = args_of(command);
    if let Some((name, word)) = arg.with.first() {
        let other = args.iter().find(|other| other.name == *name).expect("held by `problems`");
        return with(&beside(command, other), other, if word.is_empty() { first(command, other) } else { json!(word) });
    }
    let (types, takes) = (cached(), cached().command(command));
    let mut call = example(&command.entry().expect("agents get this command"));
    call.retain(|name, _| args.iter().any(|other| other.name == *name && !given::exclude(other, arg) && types.fit(takes, other, arg)));
    // (a point is both, `x` and `y`)
    let same_kind = |other: &Arg| other.name != arg.name && other.beside.is_some() && other.beside == arg.beside && given::object_of(other) == given::object_of(arg);
    let needs = |other: &&Arg| same_kind(other) || other.need == Need::Must && other.with.iter().any(|(name, _)| *name == arg.name);
    for other in args.iter().filter(needs) {
        call.insert(other.name.into(), first(command, other));
    }
    call
}

/// Each argument that goes only with something else: with every word that this can be, and without it.
fn in_company(command: CommandName) -> Vec<Args> {
    let args = args_of(command);
    let mut calls = vec![];
    for arg in args.iter().filter(|arg| !arg.with.is_empty()) {
        let whole = with(&beside(command, arg), arg, first(command, arg));
        let alone = arg.with.iter().fold(whole, |call, (name, _)| without(&call, name));
        for other in args.iter().filter(|other| arg.with.iter().any(|(name, _)| *name == other.name)) {
            calls.extend(values(command, other).into_iter().map(|value| with(&alone, other, value)));
        }
        calls.push(alone);
    }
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
            (_, Takes::Number | Takes::Between(..), Some(number)) => serde_json::from_str(number).expect("a number"),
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

/// Of each kind that no text shows whole: a hash, a machine, a note, a notice, a question.
const TEXTS: &[&str] = &["a text", "a", "9f3c01aa9f3c01aa9f3c01aa9f3c01aa9f3c01aa9f3c01aa9f3c01aa9f3c01aa", "9f3c01aa9f3c01aa", "note_k3x9#9f3c01aa", "ntc_3", "ask_3"];
const JSON: &[&str] = &[r#"[{"tool": "skill:deploy", "set": "on", "place": {"default": true}}]"#, r#"{"run": "3", "offset": 400}"#, "{}", "[]", "\"a text\"", "1"];

/// What could be meant for an argument, the likeliest first. Nobody asked whether the command takes it.
fn values(command: CommandName, arg: &Arg) -> Vec<Value> {
    // What its own text shows, and then what the texts of others of its name do.
    let others = commands().flat_map(|(_, entry)| entry.args).filter(|other| other.name == arg.name);
    let shown = [arg].into_iter().chain(others).flat_map(|arg| arg.about.split('`').skip(1).step_by(2));
    let mut shown: Vec<String> = shown.map(|shown| if shown.ends_with('_') { format!("{shown}81a4") } else { shown.into() }).collect();
    let words = words(command, arg);
    let one: Vec<Value> = match arg.takes {
        Takes::Text if !words.is_empty() => words.into_iter().map(Value::from).collect(),
        Takes::Text => {
            shown.extend(TEXTS.iter().map(ToString::to_string));
            shown.into_iter().map(Value::from).collect()
        }
        Takes::Line | Takes::Long => vec![json!("a text")],
        Takes::Path | Takes::Folder | Takes::Picture => vec![json!("docs/plan.md")],
        Takes::Time => vec![json!("2026-12-24")],
        Takes::Numbers(names) => vec![json!(vec!["40"; names.len()].join(","))],
        Takes::TextOr(_) => vec![json!("Here"), json!({ "label": "There", "about": "as before" })],
        // (how long a timer lasts is a minute at least)
        Takes::Number => vec![json!(3), json!(400), json!(0.5), json!(60_000)],
        Takes::Between(least, most) => vec![json!(least), json!(most)],
        Takes::Truth => vec![json!(true), json!(false)],
        Takes::Mark(_) => vec![json!(true)],
        Takes::Word(words) => words.iter().map(|word| json!(word)).collect(),
        Takes::Json => shown.iter().map(String::as_str).chain(JSON.iter().copied()).filter_map(|text| serde_json::from_str(text).ok()).collect(),
    };
    if matches!(arg.many, Many::Commas | Many::Again) && arg.takes != Takes::Json { one.iter().map(|value| json!([value])).chain([one[..one.len().min(2)].into()]).collect() } else { one }
}

fn first(command: CommandName, arg: &Arg) -> Value {
    values(command, arg).swap_remove(0)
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
