//! The catalogue held against the commands themselves: `problems` has a sentence for each place where the two don't
//! agree, and `deckhand-gen` writes nothing while there is one. And the schema of a tool's arguments: `takes`.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value, json};

use super::{agent, schema};
use crate::{
    catalogue::{
        Arg, Entry, GROUPS, GoesOn, Group, Many, NOT_GIVEN, Need, Takes,
        given::{self, ALIASES, Edge, Named},
        help,
        names::Reader,
        tools::{Agent, DEFINITIONS_BYTES_MAX, Harness, Profile, TOOLS_MAX, Tool},
    },
    command::{CommandName, agents::ImageData},
    text::Line,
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

pub(super) struct Types(Value);

/// What stands at one place of a command's arguments.
pub(super) struct At<'a> {
    pub schema: &'a Value,
    /// The object it is a field of.
    of: &'a Value,
}

impl Types {
    pub fn command(&self, command: CommandName) -> &Value {
        self.whole(&self.0["commands"][command.as_str()]["arguments"])
    }
    fn reply(&self, command: CommandName) -> &Value {
        self.whole(&self.0["commands"][command.as_str()]["reply"])
    }
    fn whole<'a>(&'a self, schema: &'a Value) -> &'a Value {
        schema["$ref"].as_str().and_then(|path| path.strip_prefix("#/$defs/")).map_or(schema, |name| self.whole(&self.0["$defs"][name]))
    }
    /// Every form that a value can have.
    pub fn forms<'a>(&'a self, schema: &'a Value) -> Vec<&'a Value> {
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
    pub fn at<'a>(&'a self, schema: &'a Value, path: &str) -> Vec<At<'a>> {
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
    /// The names and words of whatever is in it.
    pub fn inside(&self, schema: &Value) -> BTreeSet<String> {
        let mut fields = BTreeSet::new();
        self.fields(schema, "", &mut fields);
        fields.iter().flat_map(|field| field.split(['.', '=', '[', ']'])).filter(|name| !name.is_empty()).map(Into::into).collect()
    }
    /// Every form of what stands there, or of each item if it is a list.
    fn each<'a>(&'a self, at: &[At<'a>]) -> Vec<&'a Value> {
        let forms = at.iter().flat_map(|at| self.forms(at.schema));
        forms.flat_map(|form| if form["items"].is_object() { self.forms(&form["items"]) } else { vec![form] }).collect()
    }
    /// A text. What the type calls one line has its largest length in it.
    fn text(&self, forms: &[&Value]) -> Value {
        let longest = forms.iter().find_map(|form| form.get("maxLength"));
        longest.map_or(json!({ "type": "string" }), |longest| json!({ "type": "string", "maxLength": longest }))
    }
    /// The object it is, or each item of it, and its fields, which are lines.
    fn object(&self, at: &[At<'_>], fields: &[&str]) -> Value {
        let object = self.each(at).into_iter().find(|form| form["properties"].is_object()).expect("held by `of_text`");
        let line = |name: &&str| (name.to_string(), self.text(&self.forms(&object["properties"][name])));
        json!({ "type": "object", "properties": fields.iter().map(line).collect::<Map<_, _>>(), "required": fields[..1], "additionalProperties": false })
    }
    /// Whether some form of the object that two arguments go into has both. One of them can go deeper into it.
    pub fn fit(&self, takes: &Value, one: &Arg, other: &Arg) -> bool {
        let both = given::object_of(one).split('.').zip(given::object_of(other).split('.')).take_while(|(one, other)| one == other);
        let object = both.map(|(step, _)| step).collect::<Vec<_>>().join(".");
        // (each makes an item of its own in a list)
        if object.is_empty() || object.ends_with("[]") {
            return true;
        }
        let has = |form: &Value, arg: &Arg| {
            let is = |key: &str, word: &str| form["properties"][key]["const"].as_str().is_none_or(|is| is == word);
            let field = &arg.into[object.len() + 1..];
            if let Some((deeper, _)) = field.split_once('.') {
                return form["properties"].get(deeper.trim_end_matches("[]")).is_some();
            }
            let marked = if let Takes::Mark(word) = arg.takes { is(field, word.trim_matches('"')) } else { true };
            form["properties"].get(field).is_some() && marked && arg.beside.is_none_or(|(key, word)| is(key, word))
        };
        self.each(&self.at(takes, &object)).iter().any(|form| has(form, one) && has(form, other))
    }
    /// Which words of the union around it an argument goes with, if it can't be given without one. `true`: it is needed there.
    /// It goes with all of them, or says its own (`beside`), or it is what says the word: then it is `None`.
    fn goes_with<'a>(&'a self, takes: &'a Value, arg: &Arg) -> Option<(BTreeSet<&'a str>, bool)> {
        let (object, field) = arg.into.rsplit_once('.')?;
        let forms = self.each(&self.at(takes, object));
        let word = |form: &'a Value, key: &str| form["properties"][key]["const"].as_str();
        let key = forms.first()?["properties"].as_object()?.keys().find(|key| word(forms[0], key).is_some())?;
        let has: Vec<_> = forms.iter().filter(|form| form["properties"].get(field).is_some()).collect();
        let needs = |form: &Value, other: &dyn Fn(&str) -> bool| form["required"].as_array().is_some_and(|needed| needed.iter().filter_map(Value::as_str).any(other));
        let needed = has.iter().all(|form| needs(form, &|name| name == field));
        // (one that says its word can still not stand there alone: the conversation is missing)
        let alone = if arg.beside.is_some() { needed || !has.iter().any(|form| needs(form, &|name| name != key)) } else { has.len() == forms.len() };
        if field == key || alone { None } else { Some((has.iter().filter_map(|form| word(form, key)).collect(), needed)) }
    }
    /// A number: any, or a whole one with its least and its largest. Where there is no type, it is a `Count` (`given::values`).
    fn number(&self, at: &[At<'_>]) -> Value {
        let is = |form: &&Value, kind: &str| form["type"] == kind || form["type"].as_array().is_some_and(|kinds| kinds.iter().any(|of| of == kind));
        let count = &self.0["$defs"]["Count"];
        let forms: Vec<_> = if at.is_empty() { vec![count] } else { at.iter().flat_map(|at| self.forms(at.schema)).collect() };
        if let Some(whole) = forms.iter().find(|form| is(form, "integer")) {
            // (a type of Rust's own has its name there, and not its largest)
            let largest = match whole["format"].as_str() {
                Some("uint8") => u8::MAX.into(),
                Some("uint16") => u16::MAX.into(),
                Some("uint32") => u32::MAX.into(),
                _ => whole["maximum"].clone(),
            };
            assert!(whole["minimum"].is_number() && largest.is_number(), "a whole number without bounds: {whole}");
            return json!({ "type": "integer", "minimum": whole["minimum"], "maximum": largest });
        }
        assert!(forms.iter().any(|form| is(form, "number")), "no number where one goes: {forms:?}");
        json!({ "type": "number" })
    }
    /// The words it can be, if it is one of a few, but for those that agents don't say.
    pub fn words(&self, arg: &Arg, at: &[At<'_>]) -> Vec<String> {
        let mut words = vec![];
        for form in self.each(at) {
            words.extend(form["enum"].as_array().into_iter().flatten().chain(form.get("const")).filter_map(Value::as_str).map(String::from));
        }
        words.retain(|word| !NOT_GIVEN.iter().any(|(field, _)| *field == format!("{}={word}", arg.into)));
        words
    }
}

/// Stands for whoever would read files: for the examples, and for whoever reads what is said of them.
pub(super) struct Nowhere(Reader<'static>);
/// They are typed.
pub(super) const TYPED: Nowhere = Nowhere(Reader::Line);
/// They are given to a tool.
pub(super) const CALLED: Nowhere = Nowhere(Reader::Agent(Agent { profile: Profile { harness: Harness::Other, shell: false }, given: &[], may: &[] }));
impl Edge for Nowhere {
    fn reader(&self) -> Reader<'_> {
        self.0
    }
    fn whole(&self, path: &str) -> Result<String, String> {
        Ok(path.into())
    }
    fn input(&self) -> Result<String, String> {
        Ok("a text".into())
    }
    fn picture(&self, _: &str) -> Result<ImageData, String> {
        Ok(ImageData { mime: Line::new("image/png").expect("it is a line"), data: "iVBORw0KGgo=".into() })
    }
    fn folder(&self, path: &str) -> Result<BTreeMap<String, String>, String> {
        Ok([("plugin.toml".into(), format!("# {path}"))].into())
    }
}

/// What is wrong with the catalogue. Nothing, or nothing is generated.
pub fn problems() -> Vec<String> {
    // (a text that names nothing can't be shown to anybody, and the rest shows texts)
    let found = agent::texts::problems();
    if !found.is_empty() {
        return found;
    }
    let types = cached();
    let mut found: Vec<_> = Named::all()
        .flat_map(|named| {
            let of = match named {
                Named::Command(command) => of_entry(types, command, &command.entry().expect("one of those that have one")),
                Named::Own(own) => of_args(own.entry().args).into_iter().chain(of_example(named, &own.entry())).collect(),
            };
            of.into_iter().map(move |problem| format!("{}: {problem}", named.words()))
        })
        .collect();
    let args: Vec<_> = Named::all().map(|named| (named.words(), named.args())).chain(Tool::all().into_iter().map(|tool| (tool.name(), tool.args()))).collect();
    found.extend(of_names(&args));
    found.extend(of_words(Named::all().map(Named::words).collect()));
    found.extend(of_groups());
    found.extend(Profile::all().flat_map(|profile| of_tools(profile, &profile.tools())));
    found.sort();
    found.dedup();
    found
}

/// Whether an entry is what the command takes, for `problems` and for the tests, which plant mistakes.
pub fn check(command: CommandName, entry: &Entry) -> Vec<String> {
    of_entry(cached(), command, entry)
}

fn of_entry(types: &Types, command: CommandName, entry: &Entry) -> Vec<String> {
    let mut found = of_args(entry.args);
    let takes = types.command(command);
    let needed = |arg: &Arg| arg.with.is_empty() && takes["required"].as_array().is_some_and(|needed| needed.iter().any(|field| field == first_of(arg)));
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
            Need::Must if arg.with.is_empty() && !needed(arg) => found.push(format!("`{}` can be left out: say what happens then", arg.name)),
            _ => {}
        }
        found.extend(of_company(types, takes, arg, entry.args));
        found.extend(of_text(types, arg, &at));
        // (what agents read has to name the words that the type has, all of them and no others)
        let words: BTreeSet<_> = types.words(arg, &at).into_iter().collect();
        if !words.is_empty() && !matches!(arg.takes, Takes::Mark(_)) {
            let named: BTreeSet<_> = arg.about.split('`').skip(1).step_by(2).map(String::from).collect();
            // (or it speaks of what another argument can be)
            let of_args = |word: &String| entry.args.iter().any(|other| other.name != arg.name && other.about.contains(&format!("`{word}`")));
            // (or it names the argument that says it, like `{--project}` for `project`)
            let by_other = |word: &String| arg.about.contains(&format!("{{--{word}}}"));
            found.extend(words.difference(&named).filter(|word| !by_other(word)).map(|word| format!("`{}` can be `{word}`, and doesn't say so", arg.name)));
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
    found.extend(of_example(Named::Command(command), entry));
    found.extend(of_reply(types, command, entry));
    found
}

/// Whether the list goes on as the command's own type has it, and what is said with an answer belongs to a field of it.
fn of_reply(types: &Types, command: CommandName, entry: &Entry) -> Vec<String> {
    let reply = types.reply(command);
    let is_needed = |field: &str| reply["required"].as_array().is_some_and(|needed| needed.iter().any(|needed| needed == field));
    let has = |field: &str| reply["properties"].get(field).is_some();
    // (`notice.list` calls its own `next`, until that is `after` as everywhere)
    let after = ["after", "next"].iter().any(|field| has(field) && !is_needed(field));
    let is = match (after, has("next") && is_needed("next")) {
        (false, false) => Some(GoesOn::No),
        (true, false) => Some(GoesOn::After),
        (true, true) => Some(GoesOn::AfterAndNext),
        (false, true) => None,
    };
    let takes_after = entry.args.iter().any(|arg| arg.name == "after");
    let mut found = vec![];
    if is != Some(entry.goes_on) || has("after") && is_needed("after") || takes_after != (entry.goes_on != GoesOn::No) {
        found.push(format!(
            "its list goes on as {:?}, and by its type as {is:?}: `after` can be left out and is there only if there is more now, `next` is always there, and an argument `after` takes both",
            entry.goes_on
        ));
    }
    if let Some((yes, _)) = entry.then
        && !types.at(reply, yes).iter().any(|at| types.forms(at.schema).iter().any(|form| form["type"] == "boolean"))
    {
        found.push(format!("something is said if `{yes}` is yes, and its reply has no such field"));
    }
    found
}

/// What an argument goes only with, as the command's type has it.
fn of_company(types: &Types, takes: &Value, arg: &Arg, args: &[Arg]) -> Option<String> {
    // The word that stands in the command if this other argument says it.
    let said = |(name, word): &(&'static str, &'static str)| {
        let other = args.iter().find(|other| other.name == *name)?;
        match other.takes {
            _ if !word.is_empty() => Some(*word),
            Takes::Mark(word) => Some(word.trim_matches('"')),
            _ => other.beside.map(|(_, word)| word),
        }
    };
    let says: Option<BTreeSet<_>> = arg.with.iter().map(said).collect();
    let is = types.goes_with(takes, arg);
    let same = match &is {
        None => arg.with.is_empty(),
        Some((words, needed)) => says.as_ref() == Some(words) && *needed == (arg.need == Need::Must),
    };
    (!same).then(|| format!("`{}` goes with {is:?} in the command, and `with` says {says:?}: `true` is `Need::Must`", arg.name))
}

/// Whether a text is one line, and which fields an object has.
fn of_text(types: &Types, arg: &Arg, at: &[At<'_>]) -> Option<String> {
    let is_line = |forms: &[&Value]| types.text(forms).get("maxLength").is_some();
    match arg.takes {
        Takes::Text | Takes::Long if is_line(&types.each(at)) => Some(format!("`{}` is one line: `Takes::Line`", arg.name)),
        Takes::Line if !is_line(&types.each(at)) => Some(format!("`{}` isn't one line in the command", arg.name)),
        Takes::TextOr(fields) => {
            let object = types.each(at).into_iter().find(|form| form["properties"].is_object())?;
            let there: BTreeSet<_> = object["properties"].as_object()?.keys().map(String::as_str).collect();
            let lines = object["properties"].as_object()?.values().all(|field| is_line(&types.forms(field)));
            let same = there == fields.iter().copied().collect() && object["required"] == json!(fields[..1]) && lines;
            (!same).then(|| format!("`{}` has other fields in the command than {fields:?}, or others are needed, or they aren't lines: {object}", arg.name))
        }
        _ => None,
    }
}

fn of_example(named: Named, entry: &Entry) -> Option<String> {
    agent::texts::works(named, entry.args, entry.example).err().map(|why| format!("its example doesn't work: {why}"))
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
        [arg.about, says].iter().any(|text| text.contains(&format!("{{--{name}}}")))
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
    let there = |(name, _): &(&str, &str)| args.iter().any(|arg| arg.name == *name);
    found.extend(args.iter().filter(|arg| !arg.with.iter().all(there)).map(|arg| format!("`{}` goes with what isn't there", arg.name)));
    let mut names = BTreeSet::new();
    let mut last_place: Option<&Arg> = None;
    for arg in args {
        let mut wrong = |what: &str| found.push(format!("`{}`: {what}", arg.name));
        if !names.insert(arg.name) {
            wrong("it is there twice");
        }
        if given::WITH_ANY.iter().any(|own| own.name == arg.name) || arg.name.contains('-') {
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
            let named = |name: &str| which.contains(&format!("{{--{name}}}"));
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
        Takes::Text | Takes::Line | Takes::Long | Takes::Word(_) | Takes::Mark(_) => "a text",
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
    let groups = || GROUPS.iter().flat_map(|(_, groups)| *groups).map(|group| group.name.to_string());
    let there: BTreeSet<_> = groups().collect();
    assert_eq!(there.len(), groups().count(), "a group is there twice");
    let differ = used.symmetric_difference(&there).map(|group| format!("{group}: `GROUPS` and the commands don't agree"));
    differ.chain(GROUPS.iter().flat_map(|(_, groups)| *groups).flat_map(promises)).collect()
}

/// What the one line about a group says of something that only some may do, without the command for it. A word of the line
/// that is one of the group's commands is told by that command, and never stands in what everybody is told of the group.
pub fn promises(group: &Group) -> Vec<String> {
    let by = |word: &str| help::in_group(group.name).find(|named| named.words().split(' ').nth(1) == Some(word));
    let words = |text: &'static str| text.split(|c: char| !c.is_ascii_alphanumeric() && c != '-');
    let is = words(group.is).filter_map(|word| Some(format!("{}: “{word}” is a command, `{}`, and everybody is told of it", group.name, by(word)?.words())));
    let does = group.does.iter().flat_map(|(does, command)| {
        let others = words(does).filter(move |word| by(word).is_some_and(|named| named != Named::Command(*command)));
        let strange = help::in_group(group.name).all(|named| named != Named::Command(*command)).then_some(*does);
        others.chain(strange).map(move |word| format!("{}: “{word}” isn't what `{command}` does", group.name))
    });
    is.chain(does).collect()
}

/// Whether a harness can be given these tools.
pub fn of_tools(profile: Profile, tools: &[Tool]) -> Vec<String> {
    let whose = agent::tools::name(profile);
    let mut found = vec![];
    if tools.len() > TOOLS_MAX {
        found.push(format!("{whose}: {} tools, and {TOOLS_MAX} are the most", tools.len()));
    }
    let bytes = agent::tools::told(profile, tools).len();
    if bytes > DEFINITIONS_BYTES_MAX {
        found.push(format!("{whose}: {bytes} bytes of definitions, and {DEFINITIONS_BYTES_MAX} are the most"));
    }
    for tool in tools {
        let name = tool.name();
        found.extend(of_args(tool.args()).into_iter().map(|problem| format!("{name}: {problem}")));
        if let Tool::Command(command) = tool
            && command.entry().is_none()
        {
            found.push(format!("{name}: a tool is a command that agents may use, or one of the harness's own"));
        }
        // (as long as most harnesses' own models take, with what the harness puts before it)
        let shown = profile.harness.prefix().map_or_else(longest_prefix, str::len) + name.len();
        if shown > NAME_MAX || !name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_') {
            found.push(format!("{whose}: {name}: a name is of a to z, 0 to 9 and _, and has at most {NAME_MAX} with the harness's prefix"));
        }
    }
    let names: BTreeSet<_> = tools.iter().map(|tool| tool.name()).collect();
    if names.len() < tools.len() {
        found.push(format!("{whose}: two tools of one name"));
    }
    found
}
const NAME_MAX: usize = 64;
/// Of the prefixes that are known. For a harness whose own isn't.
fn longest_prefix() -> usize {
    Harness::ALL.iter().filter_map(|harness| harness.prefix()).map(str::len).max().unwrap_or(0)
}

/// The schema of a tool's arguments, which stay in the order of the catalogue.
///
/// A harness checks a call against this before Deckhand sees it. So an argument that has an alias isn't among the needed
/// ones, and others than those named are let through: `given::command` says what is missing and what doesn't exist.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Schema {
    r#type: &'static str,
    #[serde(serialize_with = "in_order")]
    properties: Vec<(&'static str, Value)>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    required: Vec<&'static str>,
    #[serde(rename = "additionalProperties", skip_serializing_if = "std::clone::Clone::clone")]
    others: bool,
}

fn in_order<S: serde::Serializer>(fields: &[(&'static str, Value)], to: S) -> Result<S::Ok, S::Error> {
    to.collect_map(fields.iter().map(|(name, value)| (name, value)))
}

pub fn takes(tool: Tool, reader: Reader<'_>) -> Schema {
    let args = tool.args();
    let has_alias = |arg: &Arg| ALIASES.iter().any(|(_, name)| *name == arg.name);
    let property = |arg: &Arg| {
        let mut property = of_arg(arg, &if let Tool::Command(command) = tool { cached().at(cached().command(command), arg.into) } else { vec![] });
        property["description"] = format!("{} {}", arg.is(args, reader), arg.needed(args, reader)).into();
        (arg.name, property)
    };
    Schema {
        r#type: "object",
        properties: args.iter().map(property).collect(),
        required: args.iter().filter(|arg| arg.is_always_needed() && !has_alias(arg)).map(|arg| arg.name).collect(),
        others: args.iter().any(has_alias),
    }
}

/// The commands' own types.
pub(super) fn cached() -> &'static Types {
    static TYPES: std::sync::LazyLock<Types> = std::sync::LazyLock::new(|| Types(schema::whole()));
    &TYPES
}

/// `at`: where in the command it goes. Nowhere for what is no command of the core.
fn of_arg(arg: &Arg, at: &[At<'_>]) -> Value {
    let types = cached();
    let words = types.words(arg, at);
    let one = match arg.takes {
        Takes::Text | Takes::Long | Takes::Path | Takes::Time | Takes::Picture | Takes::Folder | Takes::Numbers(_) => json!({ "type": "string" }),
        Takes::Line => types.text(&types.each(at)),
        Takes::TextOr(fields) => {
            let object = types.object(at, fields);
            json!({ "anyOf": [object["properties"][fields[0]], object] })
        }
        Takes::Number => types.number(at),
        Takes::Truth | Takes::Mark(_) => json!({ "type": "boolean" }),
        Takes::Word(words) => json!({ "type": "string", "enum": words }),
        Takes::Json => json!({}),
    };
    let one = if words.is_empty() || arg.takes != Takes::Text { one } else { json!({ "type": "string", "enum": words }) };
    if matches!(arg.many, Many::Commas | Many::Again) { json!({ "type": "array", "items": one }) } else { one }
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
