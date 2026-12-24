//! The catalogue held against the commands themselves: `problems` has a sentence for each place where the two don't
//! agree, and `deckhand-gen` writes nothing while there is one. And what a tool is to a harness: `definition`.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value, json};

use super::schema;
use crate::{
    catalogue::{
        Arg, Entry, GROUPS, Many, NOT_GIVEN, Need, Takes,
        given::{self, ALIASES, Edge, Named},
        tools::{DEFINITIONS_BYTES_MAX, Local, Profile, TOOLS_MAX, Tool},
    },
    command::{CommandName, agents::ImageData},
};

/// What each argument of these types is called, whichever command it is of: the first name, or another one where a command
/// has two of them. Nothing else has such a name.
const IDEAS: &[(&str, &[&str])] = &[
    ("ProjectId", &["project", "projects", "from_project", "other"]),
    ("SessionId", &["session"]),
    ("TabId", &["tab"]),
    ("PaneId", &["pane"]),
    ("SplitId", &["split"]),
    ("DocId", &["doc"]),
    ("CommentId", &["comment"]),
    ("AskId", &["ask"]),
    ("NoticeId", &["notice", "after"]),
    ("TrashId", &["trash"]),
    ("TaskId", &["task"]),
    ("MailId", &["mail"]),
    ("ChangeId", &["change", "after"]),
    ("ConversationId", &["conversation"]),
    ("RunId", &["run"]),
    ("RejectionId", &["rejection"]),
    ("DockId", &["dock"]),
    ("RecipeId", &["recipe"]),
    ("TemplateId", &["template"]),
    ("AdoptionId", &["backup"]),
    ("JobId", &["job"]),
    ("ServiceId", &["service"]),
    ("PluginId", &["plugin"]),
    ("SkillId", &["skill", "except", "name"]),
    ("RequestId", &["request"]),
    ("AgentRef", &["agent"]),
    ("HarnessId", &["harness", "harnesses"]),
    ("AccountName", &["account"]),
    ("NoteRef", &["note", "replace"]),
    ("MemoryRef", &["id"]),
    ("MachineId", &["machine"]),
    ("FileArg", &["path", "paths", "folder", "from", "to", "source", "base"]),
];
/// Names of those above that mean something else as well, and to whom.
const ALSO: &[(&str, &str)] = &[
    ("after", "a cursor: where to go on in whatever the command lists"),
    ("name", "what somebody called something"),
    ("template", "an agent profile to begin with"),
    ("from", "a profile or a prompt to begin with"),
    ("run", "`skill verify`: to run the checks"),
    ("value", "of a setting, or of an option in a page"),
];

struct Types(Value);

/// What stands at one place of a command's arguments.
struct At<'a> {
    schema: &'a Value,
    /// The object it is a field of.
    of: &'a Value,
}

impl Types {
    fn command(&self, command: CommandName) -> &Value {
        self.whole(&self.0["commands"][command.as_str()]["arguments"])
    }
    fn whole<'a>(&'a self, schema: &'a Value) -> &'a Value {
        schema["$ref"].as_str().and_then(|path| path.strip_prefix("#/$defs/")).map_or(schema, |name| self.whole(&self.0["$defs"][name]))
    }
    /// Every form that a value can have.
    fn forms<'a>(&'a self, schema: &'a Value) -> Vec<&'a Value> {
        let schema = self.whole(schema);
        let several: Vec<_> = ["anyOf", "oneOf"].iter().filter_map(|key| schema[*key].as_array()).flatten().flat_map(|form| self.forms(form)).collect();
        if several.is_empty() { vec![schema] } else { several }
    }
    /// The name of its type, if it has one.
    fn name<'a>(&'a self, schema: &'a Value) -> Option<&'a str> {
        let own = schema["$ref"].as_str().and_then(|path| path.strip_prefix("#/$defs/"));
        own.or_else(|| schema["anyOf"].as_array()?.iter().find_map(|form| self.name(form))).or_else(|| self.name(schema.get("items")?))
    }
    /// The places that `path` leads to: several if several forms have it.
    fn at<'a>(&'a self, schema: &'a Value, path: &str) -> Vec<At<'a>> {
        let (first, rest) = path.split_once('.').map_or((path, None), |(first, rest)| (first, Some(rest)));
        let name = first.trim_end_matches("[]");
        let found = self.forms(schema).into_iter().filter_map(|of| Some(At { schema: of["properties"].get(name)?, of }));
        found
            .flat_map(|at| match rest {
                None => vec![at],
                Some(rest) if first.ends_with("[]") => self.forms(at.schema).into_iter().filter_map(|list| list.get("items")).flat_map(|item| self.at(item, rest)).collect(),
                Some(rest) => self.at(at.schema, rest),
            })
            .collect()
    }
    /// Every single field in it, by its path. `select.kind=project` for one that tells the forms apart.
    fn fields(&self, schema: &Value, path: &str, found: &mut BTreeSet<String>) {
        for form in self.forms(schema) {
            if let Some(word) = form["const"].as_str() {
                found.insert(format!("{path}={word}"));
            } else if let Some(fields) = form["properties"].as_object() {
                for (name, field) in fields {
                    self.fields(field, &if path.is_empty() { name.clone() } else { format!("{path}.{name}") }, found);
                }
                if fields.is_empty() && !path.is_empty() {
                    found.insert(path.into());
                }
            } else if form["items"].is_object() && self.forms(&form["items"]).iter().any(|item| item["properties"].is_object()) {
                self.fields(&form["items"], &format!("{path}[]"), found);
            } else if form["type"] != "null" && !path.is_empty() {
                found.insert(path.into());
            }
        }
    }
    /// The object it is, or each item of it, if its fields are plain.
    fn object(&self, at: &[At<'_>]) -> Option<Value> {
        let forms = at.iter().flat_map(|at| self.forms(at.schema)).flat_map(|form| if form["items"].is_object() { self.forms(&form["items"]) } else { vec![form] });
        let object = forms.into_iter().find(|form| form["properties"].is_object())?;
        let fields: Map<_, _> = object["properties"].as_object()?.iter().map(|(name, field)| (name.clone(), json!({ "type": self.forms(field)[0]["type"] }))).collect();
        Some(json!({ "type": "object", "properties": fields, "required": object["required"], "additionalProperties": false }))
    }
    /// The words it can be, if it is one of a few, but for those that agents don't say.
    fn words(&self, arg: &Arg, at: &[At<'_>]) -> Vec<String> {
        let mut words = vec![];
        for form in at.iter().flat_map(|at| self.forms(at.schema)).flat_map(|form| if form["items"].is_object() { self.forms(&form["items"]) } else { vec![form] }) {
            words.extend(form["enum"].as_array().into_iter().flatten().chain(form.get("const")).filter_map(Value::as_str).map(String::from));
        }
        words.retain(|word| !NOT_GIVEN.iter().any(|(field, _)| *field == format!("{}={word}", arg.into)));
        words
    }
}

/// Stands for whoever would read files: for the examples.
struct Nowhere;
impl Edge for Nowhere {
    fn whole(&self, path: &str) -> String {
        path.into()
    }
    fn input(&self) -> Result<String, String> {
        Ok("a text".into())
    }
    fn picture(&self, _: &str) -> Result<ImageData, String> {
        Err("an example has no pictures".into())
    }
    fn folder(&self, path: &str) -> Result<BTreeMap<String, String>, String> {
        Ok([(path.into(), String::new())].into())
    }
}

/// What is wrong with the catalogue. Nothing, or nothing is generated.
pub fn problems() -> Vec<String> {
    let types = Types(schema::whole());
    let mut found: Vec<_> = Named::all()
        .flat_map(|named| {
            let of = match named {
                Named::Command(command) => of_entry(&types, command, &command.entry().expect("one of those that have one")),
                Named::Own(own) => of_args(own.entry().args),
            };
            of.into_iter().map(move |problem| format!("{}: {problem}", named.words()))
        })
        .collect();
    let args: Vec<_> = Named::all().map(|named| (named.words(), named.args())).chain(Profile::all().flat_map(Profile::tools).map(|tool| (tool.name(), tool.args()))).collect();
    found.extend(of_names(&args));
    found.extend(of_words(Named::all().map(Named::words).collect()));
    found.extend(of_groups());
    found.extend(Profile::all().flat_map(|profile| of_tools(&format!("{profile:?}"), &profile.tools())));
    found.sort();
    found.dedup();
    found
}

/// Whether an entry is what the command takes, for `problems` and for the tests, which plant mistakes.
pub fn check(command: CommandName, entry: &Entry) -> Vec<String> {
    of_entry(&Types(schema::whole()), command, entry)
}

fn of_entry(types: &Types, command: CommandName, entry: &Entry) -> Vec<String> {
    let mut found = of_args(entry.args);
    let takes = types.command(command);
    let needed = |arg: &Arg| takes["required"].as_array().is_some_and(|needed| needed.iter().any(|field| field == first_of(arg)));
    for arg in entry.args {
        let at = types.at(takes, arg.into);
        if at.is_empty() {
            found.push(format!("`{}` goes to `{}`, which the command doesn't have", arg.name, arg.into));
        }
        if let Some((beside, word)) = arg.beside
            && !at.iter().any(|at| at.of["properties"][beside]["const"] == word)
        {
            found.push(format!("`{}` stands beside `{beside}: {word}`, which the command doesn't have", arg.name));
        }
        if let Takes::Mark(json) = arg.takes
            && serde_json::from_str::<Value>(json).is_err()
        {
            found.push(format!("`{}` stands for {json}, which isn't JSON", arg.name));
        }
        // (somebody else may say that field: `project` beside `owner`)
        let said = entry.args.iter().any(|other| first_of(other) == first_of(arg) && !matches!(other.need, Need::May(_)));
        match arg.need {
            Need::May(_) if needed(arg) && !said => found.push(format!("`{}` can't be left out: the command needs it", arg.name)),
            Need::Must if !needed(arg) => found.push(format!("`{}` can be left out: say what happens then", arg.name)),
            _ => {}
        }
        // (what agents read has to name the words that the type has, all of them and no others)
        let words: BTreeSet<_> = types.words(arg, &at).into_iter().collect();
        if !words.is_empty() && !matches!(arg.takes, Takes::Mark(_)) {
            let named: BTreeSet<_> = arg.about.split('`').skip(1).step_by(2).map(String::from).collect();
            // (or it speaks of another argument, or of what that one can be)
            let of_args = |word: &String| entry.args.iter().any(|other| other.name == word || other.name != arg.name && other.about.contains(&format!("`{word}`")));
            found.extend(words.difference(&named).map(|word| format!("`{}` can be `{word}`, and doesn't say so", arg.name)));
            found.extend(named.difference(&words).filter(|word| !of_args(word)).map(|word| format!("`{}` can't be `{word}`, as it says", arg.name)));
        }
        let type_names: BTreeSet<_> = at.iter().filter_map(|at| types.name(at.schema)).collect();
        for name in type_names {
            let idea = IDEAS.iter().find(|(idea, _)| *idea == name);
            // (a text of the user's own in place of an id, or an object, is told by its own description)
            if idea.is_some_and(|(_, names)| !names.contains(&arg.name)) {
                found.push(format!("`{}` is a {name}, which is called `{}` everywhere else", arg.name, idea.map_or("", |(_, names)| names[0])));
            }
            let owned = IDEAS.iter().any(|(_, names)| names.contains(&arg.name));
            if owned && idea.is_none() && !ALSO.iter().any(|(also, _)| *also == arg.name) && !matches!(arg.takes, Takes::Mark(_)) {
                found.push(format!("`{}` is a {name}, and something else in other commands", arg.name));
            }
        }
    }
    let mut fields = BTreeSet::new();
    types.fields(takes, "", &mut fields);
    found.extend(fields.iter().filter(|field| !given_by(entry.args, field)).map(|field| format!("nobody can give `{field}`: it has no argument, and `NOT_GIVEN` doesn't say why")));
    let sent = given::split(entry.example).and_then(|typed| given::words(entry.args, &typed, &Nowhere)).and_then(|given| given::command(command, given, &Nowhere));
    if let Err(why) = sent {
        found.push(format!("its example doesn't work: {}", why.message()));
    }
    found
}

fn first_of(arg: &Arg) -> &str {
    arg.into.split(['.', '[']).next().unwrap_or(arg.into)
}

/// Whether an argument says this field, or there is a reason that none does.
fn given_by(args: &[Arg], field: &str) -> bool {
    let (path, word) = field.split_once('=').map_or((field, None), |(path, word)| (path, Some(word)));
    let last = path.rsplit(['.']).next().unwrap_or(path);
    let not_given = NOT_GIVEN.iter().any(|(name, _)| *name == field || path.split('.').any(|part| part.trim_end_matches("[]") == *name));
    not_given
        || args.iter().any(|arg| {
            let inside = path == arg.into || path.strip_prefix(arg.into).is_some_and(|rest| rest.starts_with(['.', '[']));
            let mark = if let Takes::Mark(json) = arg.takes { Some(json.trim_matches('"')) } else { None };
            let beside =
                arg.beside.is_some_and(|(name, says)| Some(says) == word && last == name && path.strip_suffix(name) == arg.into.rsplit_once('.').map(|(object, _)| format!("{object}.")).as_deref());
            beside || inside && (word.is_none() || mark.is_none() || mark == word)
        })
}

/// What can be said of arguments without knowing the command.
fn of_args(args: &[Arg]) -> Vec<String> {
    let mut found = vec![];
    let named_by = |arg: &Arg, name: &str| {
        let says = if let Need::May(says) | Need::OneOf(says) = arg.need { says } else { "" };
        [arg.about, says].iter().any(|text| text.contains(&format!("`{name}`")))
    };
    for (i, arg) in args.iter().enumerate() {
        for other in &args[..i] {
            // Both can go to one place only if they say two things there: each a kind of its own, or each another word.
            let two_kinds = matches!((arg.beside, other.beside), (Some((key, kind)), Some((same, other))) if key == same && kind != other);
            let two_words = matches!((arg.takes, other.takes), (Takes::Mark(word), Takes::Mark(other)) if word != other);
            if arg.into == other.into && !two_kinds && !two_words {
                found.push(format!("`{}` goes where `{}` goes, so it is a second name for it", arg.name, other.name));
            }
            if given::exclude(arg, other) && !named_by(arg, other.name) && !named_by(other, arg.name) {
                found.push(format!("`{}` and `{}` exclude each other, and neither says so", other.name, arg.name));
            }
        }
        if arg.takes == Takes::Path && args.iter().any(|other| other.name == "session") && !named_by(arg, "session") {
            found.push(format!("`{}` is from the folder of the `session` if there is one, and doesn't say so", arg.name));
        }
    }
    let mut names = BTreeSet::new();
    let mut last_place: Option<&Arg> = None;
    for arg in args {
        let mut wrong = |what: &str| found.push(format!("`{}`: {what}", arg.name));
        if !names.insert(arg.name) {
            wrong("it is there twice");
        }
        if ["json", "help"].contains(&arg.name) || arg.name.contains('-') {
            wrong("the CLI has that name for itself");
        }
        let says = match arg.need {
            Need::Must => "it is needed",
            Need::May(says) | Need::OneOf(says) | Need::Usually(says) => says,
        };
        for text in [arg.about, says] {
            if text.trim().is_empty() || text.ends_with('.') || text.contains('\n') {
                wrong("it has to say what it is and what happens without it, each as a part of a sentence");
            }
        }
        if let Need::OneOf(which) = arg.need {
            // Whoever reads the one learns of the others.
            let named = |name: &str| which.contains(&format!("`{name}`"));
            if !named(arg.name) {
                wrong("the words of its choice don't name it");
            }
        }
        if arg.by_place
            && let Some(before) = last_place.replace(arg)
            && matches!(before.many, Many::Again | Many::Rest)
        {
            wrong("what stands before it takes all the words that are left");
        }
    }
    found
}

/// One name for each idea, over all commands and tools.
fn of_names(all: &[(String, &[Arg])]) -> Vec<String> {
    let mut found = vec![];
    // An argument is given in the same way wherever it is.
    let way = |takes: Takes| match takes {
        Takes::Text | Takes::Long | Takes::Word(_) | Takes::Mark(_) => "a text",
        Takes::Path | Takes::Folder => "a path",
        Takes::Picture => "a picture",
        Takes::Number => "a number",
        Takes::Time => "a time",
        Takes::Truth => "a yes or no",
        Takes::Json => "JSON",
        Takes::TextOr(_) => "a text or an object",
        Takes::Numbers(_) => "numbers",
    };
    let mut ways: BTreeMap<&str, BTreeMap<&str, &str>> = BTreeMap::new();
    for (of, args) in all {
        for arg in *args {
            ways.entry(arg.name).or_default().entry(way(arg.takes)).or_insert(of);
        }
    }
    found.extend(ways.iter().filter(|(name, ways)| ways.len() > 1 && !ALSO.iter().any(|(also, _)| also == *name)).map(|(name, ways)| format!("`{name}` is several things: {ways:?}")));
    for (alias, name) in ALIASES {
        if ways.contains_key(alias) || !ways.contains_key(name) {
            found.push(format!("`{alias}` can't stand for `{name}`: the one is an argument itself, or the other isn't one"));
        }
    }
    found
}

/// No command's words begin another's, so whoever types them can mean only one.
fn of_words(mut words: Vec<String>) -> Vec<String> {
    // Sorted, whatever begins with another one's words comes right after it.
    words.iter_mut().for_each(|words| words.push(' '));
    words.sort();
    words.windows(2).filter(|two| two[1].starts_with(&two[0])).map(|two| format!("{}: another command has or begins with these words", two[0].trim_end())).collect()
}

/// Every command is in a group, and every group has one.
fn of_groups() -> Vec<String> {
    let first = |words: String| words.split(' ').next().unwrap_or_default().to_string();
    let used: BTreeSet<_> = Named::all().map(|named| first(named.words())).collect();
    let there: BTreeSet<_> = GROUPS.iter().map(|(group, _)| group.to_string()).collect();
    used.symmetric_difference(&there).map(|group| format!("{group}: `GROUPS` and the commands don't agree")).collect()
}

/// Whether a harness can be given these tools.
pub fn of_tools(whose: &str, tools: &[Tool]) -> Vec<String> {
    let mut found = vec![];
    if tools.len() > TOOLS_MAX {
        found.push(format!("{whose}: {} tools, and {TOOLS_MAX} are the most", tools.len()));
    }
    let bytes: usize = tools.iter().map(|tool| definition(*tool).to_string().len()).sum();
    if bytes > DEFINITIONS_BYTES_MAX {
        found.push(format!("{whose}: {bytes} bytes of definitions, and {DEFINITIONS_BYTES_MAX} are the most"));
    }
    for tool in tools {
        found.extend(of_args(tool.args()).into_iter().map(|problem| format!("{}: {problem}", tool.name())));
        if let Tool::Command(command) = tool
            && command.entry().is_none()
        {
            found.push(format!("{}: a tool is a command that agents may use, or one of the harness's own", tool.name()));
        }
    }
    let names: BTreeSet<_> = tools.iter().map(|tool| tool.name()).collect();
    if names.len() < tools.len() {
        found.push(format!("{whose}: two tools of one name"));
    }
    found
}

/// A tool as MCP lists it: its name without the harness's prefix, what it does, and its arguments. Pi takes the same schema.
///
/// A harness checks a call against this before Deckhand sees it. So an argument that has an alias isn't among the needed
/// ones, and others than those named are let through: `given::command` says what is missing and what doesn't exist.
pub fn definition(tool: Tool) -> Value {
    let types = if let Tool::Command(_) = tool { Some(cached()) } else { None };
    let mut fields = Map::new();
    let mut needed = vec![];
    let mut aliased = false;
    for arg in tool.args() {
        let (words, object) = match (tool, types) {
            (Tool::Command(command), Some(types)) => {
                let at = types.at(types.command(command), arg.into);
                (types.words(arg, &at), types.object(&at))
            }
            _ => (vec![], None),
        };
        fields.insert(arg.name.into(), of_arg(arg, words, object));
        let has_alias = ALIASES.iter().any(|(_, name)| *name == arg.name);
        aliased |= has_alias;
        if arg.need == Need::Must && !has_alias {
            needed.push(arg.name);
        }
    }
    let mut takes = json!({ "type": "object", "properties": fields });
    if !needed.is_empty() {
        takes["required"] = needed.into();
    }
    if !aliased {
        takes["additionalProperties"] = false.into();
    }
    json!({ "name": tool.name(), "description": tool.about(), "inputSchema": takes })
}

/// Each tool's schema, and calls that it has to let through, for a real validator (`tests/formal/smt/tool_calls.mjs`): what the
/// tool's texts show, and the same under each alias of a name in it.
pub fn calls() -> String {
    let tools: BTreeMap<_, _> = Profile::all().flat_map(Profile::tools).map(|tool| (tool.name(), tool)).collect();
    let lines = tools.iter().map(|(name, tool)| {
        let mut calls = examples(*tool);
        for (alias, of) in ALIASES {
            let renamed =
                calls.iter().filter(|call| call.contains_key(*of)).map(|call| call.iter().map(|(name, value)| (if name == of { alias } else { name.as_str() }.to_string(), value.clone())).collect());
            let renamed: Vec<Map<_, _>> = renamed.collect();
            calls.extend(renamed);
        }
        format!("{}: {}", json!(name), json!({ "inputSchema": definition(*tool)["inputSchema"], "calls": calls }))
    });
    format!("{{\n{}\n}}\n", lines.collect::<Vec<_>>().join(",\n"))
}

/// Calls as a model writes them.
fn examples(tool: Tool) -> Vec<Map<String, Value>> {
    let more = match tool {
        Tool::Command(CommandName::AskUser) => vec![json!({ "question": "Where?", "options": ["Here", { "label": "There", "about": "as before" }] })],
        Tool::Command(_) => vec![],
        Tool::Read => vec![json!({ "command": "deckhand browser read tab_7" })],
        Tool::Run => vec![json!({ "command": "deckhand comment edit com_2 -", "input": "It is too small." })],
        Tool::Local(Local::BgShell) => {
            vec![json!({ "command": "cargo test", "timeout_ms": 600_000 }), json!({ "id": "task_3", "watch": "error" }), json!({ "after_ms": 60_000, "prompt": "Look again." })]
        }
        Tool::Local(Local::BgControl) => vec![json!({ "action": "list" }), json!({ "action": "stop", "id": "task_3", "watch_only": true })],
        Tool::Local(Local::Workflow) => vec![json!({ "steps": [{ "agent": "reviewer", "prompt": "Review it." }], "worktrees": true })],
    };
    let typed = if let Tool::Command(command) = tool {
        let entry = command.entry().expect("a tool has one");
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
        Some(call.collect())
    } else {
        None
    };
    typed.into_iter().chain(more.into_iter().map(|call| serde_json::from_value(call).expect("an object"))).collect()
}

fn cached() -> &'static Types {
    static TYPES: std::sync::LazyLock<Types> = std::sync::LazyLock::new(|| Types(schema::whole()));
    &TYPES
}

/// What is said of an argument: what it is, and what happens without it. For a tool's schema and for the help.
pub fn about(arg: &Arg) -> String {
    let about = capital(arg.about);
    match arg.need {
        Need::Must => format!("{about}. Needed."),
        Need::May(without) => format!("{about}. Without it: {without}."),
        Need::OneOf(which) => format!("{about}. One of these is needed: {which}."),
        Need::Usually(value) => format!("{about}. Without it: `{value}`."),
    }
}

fn capital(text: &str) -> String {
    let mut rest = text.chars();
    rest.next().map_or(String::new(), |first| first.to_uppercase().chain(rest).collect())
}

fn of_arg(arg: &Arg, words: Vec<String>, object: Option<Value>) -> Value {
    let one = match arg.takes {
        Takes::Text | Takes::Long | Takes::Path | Takes::Time | Takes::Picture | Takes::Folder | Takes::Numbers(_) => json!({ "type": "string" }),
        Takes::TextOr(_) => json!({ "anyOf": [{ "type": "string" }, object.expect("the command has an object there")] }),
        Takes::Number => json!({ "type": "number" }),
        Takes::Truth | Takes::Mark(_) => json!({ "type": "boolean" }),
        Takes::Word(words) => json!({ "type": "string", "enum": words }),
        Takes::Json => json!({}),
    };
    let mut one = if words.is_empty() || arg.takes != Takes::Text { one } else { json!({ "type": "string", "enum": words }) };
    if matches!(arg.many, Many::Commas | Many::Again) {
        one = json!({ "type": "array", "items": one });
    }
    one["description"] = about(arg).into();
    one
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_commands_words_begin_anothers() {
        let of = |words: &[&str]| of_words(words.iter().map(|words| words.to_string()).collect()).len();
        assert_eq!(of(&["agent start", "agent-list", "agent", "agents"]), 1);
        assert_eq!(of(&["agent start", "agent start"]), 1);
        assert_eq!(of(&["agent start", "agent start-over", "agents"]), 0);
    }
}
