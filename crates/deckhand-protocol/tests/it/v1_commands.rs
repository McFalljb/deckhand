//! Nothing that v1's commands took, answered or refused is lost without somebody having decided it, nor anything that
//! its core sent without being asked: its views, its events and its state stream. Nor is a word that a field of a view or an
//! event had to choose from. Three files say what became of it:
//! `v1/list.txt` has all of it, made from v1's source; docs/plans/rust-core-parity.toml says which command or view of v2
//! does the work of which; `v1/answers.toml` says the rest. What they name is looked up in the protocol's committed
//! schema.

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

use deckhand_protocol::{
    catalogue::tools::{Profile, Tool},
    command::CommandName,
    error::ErrorCode,
    view::ViewName,
};
use serde_json::{Map, Value};
use sha2::{Digest as _, Sha256};

use crate::toml;

type Fields = BTreeSet<String>;

fn file(path: &str) -> String {
    fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join(path)).unwrap()
}
fn parity() -> Value {
    toml::read(&file("../../docs/plans/rust-core-parity.toml")).unwrap()
}

struct Schema(Value);

impl Schema {
    /// Every field under a part of the schema, by its path: `tabs.title`. What it is one of counts as well.
    fn fields(&self, of: &Value, inside: &[&str]) -> Fields {
        let mut found = Fields::new();
        if let Some(name) = of["$ref"].as_str().and_then(|path| path.strip_prefix("#/$defs/"))
            && !inside.contains(&name)
        {
            found.extend(self.fields(&self.0["$defs"][name], &[inside, &[name]].concat()));
        }
        for one_of in ["anyOf", "oneOf"] {
            found.extend(of[one_of].as_array().into_iter().flatten().flat_map(|part| self.fields(part, inside)));
        }
        for each in ["items", "additionalProperties"] {
            if of[each].is_object() {
                found.extend(self.fields(&of[each], inside));
            }
        }
        for (name, field) in of["properties"].as_object().into_iter().flatten() {
            found.extend(self.fields(field, inside).iter().map(|deeper| format!("{name}.{deeper}")));
            found.insert(name.clone());
        }
        found
    }
    /// The words that a field can have, by its path; for one that is one of several things, their kinds. `None` if it can be
    /// any text, so that every word fits.
    fn words(&self, of: &Value, path: &[&str], inside: &[&str]) -> Option<Fields> {
        let mut found = Fields::new();
        if let Some(name) = of["$ref"].as_str().and_then(|path| path.strip_prefix("#/$defs/"))
            && !inside.contains(&name)
        {
            found.extend(self.words(&self.0["$defs"][name], path, &[inside, &[name]].concat())?);
        }
        for one_of in ["anyOf", "oneOf"] {
            for part in of[one_of].as_array().into_iter().flatten() {
                found.extend(self.words(part, path, inside)?);
            }
        }
        for each in ["items", "additionalProperties"] {
            if of[each].is_object() {
                found.extend(self.words(&of[each], path, inside)?);
            }
        }
        match path {
            [field, deeper @ ..] => found.extend(self.words(&of["properties"][field], deeper, &[])?),
            [] if of["type"] == "string" && of["enum"].is_null() && of["const"].is_null() => return None,
            [] => {
                let words = [&of["const"], &of["properties"]["kind"]["const"]].into_iter().chain(of["enum"].as_array().into_iter().flatten());
                found.extend(words.filter_map(Value::as_str).map(str::to_owned));
            }
        }
        Some(found)
    }
    /// The same for a field of a command's arguments or reply, of a view or a type.
    fn words_at(&self, place: &str, field: &str) -> Option<Fields> {
        let (command, types, path) = (&self.0["commands"][place], &self.0["$defs"], field.split('.').collect::<Vec<_>>());
        let view = &types["Views"]["properties"][place.strip_prefix("view.").unwrap_or_default()];
        let mut found = Fields::new();
        for of in [&command["arguments"], &command["reply"], view, &types[place]] {
            found.extend(self.words(of, &path, &[])?);
        }
        Some(found)
    }
    /// What a command takes and what it replies; for a view or a type, its fields as both.
    fn place(&self, name: &str) -> Option<(Fields, Fields)> {
        if CommandName::from_name(name).is_some() {
            let command = &self.0["commands"][name];
            return Some((self.fields(&command["arguments"], &[]), self.fields(&command["reply"], &[])));
        }
        let types = &self.0["$defs"];
        let view = name.strip_prefix("view.").and_then(ViewName::from_name).map(|view| &types["Views"]["properties"][view.as_str()]);
        let fields = self.fields(view.or(types.get(name))?, &[]);
        Some((fields.clone(), fields))
    }
}

/// The names in a row of the plan's list that are a command or a view, and those that look like one and aren't.
fn named(row: &Value) -> (Vec<&str>, Vec<&str>) {
    let words = ["v2", "into"].into_iter().filter_map(|key| row[key].as_str()).flat_map(|text| text.split([',', ' ', ';']));
    let words = words.map(|word| word.trim_matches(|c: char| !c.is_ascii_alphanumeric())).filter(|word| !word.is_empty());
    let (there, others): (Vec<_>, Vec<_>) = words.partition(|word| is_there(word));
    (there, others.into_iter().filter(|word| word.contains('.') && word.starts_with(|c: char| c.is_ascii_lowercase())).collect())
}
fn is_there(word: &str) -> bool {
    CommandName::from_name(word).is_some() || word.strip_prefix("view.").is_some_and(|view| ViewName::from_name(view).is_some())
}

/// What of v1 the plan's list has rows for, and how `list.txt` calls it.
const ROWS: [(&str, &str); 4] = [("command:", ""), ("view_selector:", "view:"), ("event:", "event:"), ("state_section:", "state:")];

/// The rows of v1's commands, views, events and state in the plan's list, by their names in `list.txt`.
fn rows(parity: &Value) -> BTreeMap<String, &Value> {
    let name = |id: &str| ROWS.iter().find_map(|(there, here)| Some(format!("{here}{}", id.strip_prefix(there)?.trim_end_matches(":<id>"))));
    parity["row"].as_array().unwrap().iter().filter_map(|row| Some((name(row["id"].as_str()?)?, row))).collect()
}
/// Whether the core sent it without being asked.
fn is_sent(name: &str) -> bool {
    ROWS[1..].iter().any(|(_, here)| name.starts_with(here))
}

/// The name in `list.txt` of a set of words that v1 has in a field.
const WORDS: &str = "values:";

/// Of `list.txt`, so that nothing goes from it without anybody noticing.
const LIST_SHA256: &str = "e50603825394f9d82991cda0d033bff358af788879b906e5f22655e4d7ea9a2c";

#[test]
fn the_list_is_the_one_that_was_answered() {
    let now: String = Sha256::digest(file("tests/v1/list.txt")).iter().map(|byte| format!("{byte:02x}")).collect();
    assert_eq!(now, LIST_SHA256, "list.txt was changed. It is made from v1's source: python3 -I tests/v1/list.py V1_SOURCE. If that is what it says, put the first digest here");
}

/// What `list.txt` has besides commands: what is around every answer, and the answer to a link's first message.
const NO_COMMANDS: [&str; 2] = ["*", "hello"];

/// What v2 has under the name of something that is gone. In v1 this was the sentence that marks a text as data, and it is a
/// note now.
const ANOTHER: [(&str, &str); 2] = [("memory_open", "note"), ("memory_read_session", "note")];

/// `list.txt`: each command, view, event and part of the state with its lines, a kind and a name. (After the name can be
/// where v1 writes it.)
fn list(text: &str) -> BTreeMap<&str, Vec<(&str, &str)>> {
    let mut commands = BTreeMap::<&str, Vec<_>>::new();
    let mut command = "";
    for line in text.lines().filter(|line| !line.is_empty() && !line.starts_with('#')) {
        match line.strip_prefix("  ") {
            None => {
                command = line.trim_end_matches(" (v1's own)");
                assert!(commands.insert(command, vec![]).is_none(), "{command} is there twice");
            }
            Some(item) => commands.get_mut(command).unwrap().push(item.split(" @").next().unwrap().trim_end_matches('!').split_once(' ').unwrap()),
        }
    }
    commands
}

/// `args."rows.title" = …` and `args.rows.title = …` alike.
fn flat(from: &Value) -> BTreeMap<String, &str> {
    let mut found = BTreeMap::new();
    for (key, value) in from.as_object().into_iter().flatten() {
        match value.as_str() {
            Some(text) => drop(found.insert(key.clone(), text)),
            None => found.extend(flat(value).into_iter().map(|(deeper, text)| (format!("{key}.{deeper}"), text))),
        }
    }
    found
}

/// Everything that is wrong with the answers, and how much was asked.
fn wrong(schema: &Schema, list: &str, parity: &Value, answers: &Value) -> (Vec<String>, usize) {
    let empty = Map::new();
    let rows = rows(parity);
    let (mut wrong, mut asked) = (vec![], 0);
    let used = RefCell::new(BTreeSet::<String>::new());
    let reasons = answers["why"].as_object().unwrap();
    // Whether an answer is one, with the fields there are where it isn't said.
    let holds = |answer: &str, here: &Fields, taken: bool| match (answer.strip_prefix("gone: "), answer.split_once(": ")) {
        (Some(why), _) => {
            used.borrow_mut().insert(format!("why.{why}"));
            reasons.contains_key(why) || why.len() >= 25
        }
        (_, Some((place, field))) => schema.place(place).is_some_and(|(takes, replies)| (taken && takes.contains(field)) || replies.contains(field)),
        _ => here.contains(answer) || answer.starts_with("view.") && schema.place(answer).is_some(),
    };
    let list = self::list(list);
    let mut led = BTreeMap::<String, (Vec<&str>, String)>::new(); // where a field of v1 is now
    let differ = |one: BTreeSet<&str>, other: BTreeSet<&str>, what: &str| one.difference(&other).map(|name| format!("{name} {what}")).collect::<Vec<_>>();
    let (listed, planned): (BTreeSet<_>, BTreeSet<_>) =
        (list.keys().copied().filter(|name| !NO_COMMANDS.contains(name) && !name.starts_with(WORDS)).collect(), rows.keys().map(String::as_str).collect());
    wrong.extend(differ(listed.iter().copied().filter(|name| !is_sent(name)).collect(), planned.clone(), "has no row in rust-core-parity.toml"));
    wrong.extend(differ(planned, listed, "has a row in rust-core-parity.toml, and isn't in list.txt"));
    let state: BTreeSet<_> = list.get("get_state").into_iter().flatten().collect();
    let answered = answers.as_object().unwrap().keys().map(String::as_str).filter(|key| !["why", "words"].contains(key)).collect();
    wrong.extend(differ(answered, list.keys().copied().collect(), "has an answer, and isn't in list.txt"));

    for (command, items) in list.iter().filter(|(name, _)| !name.starts_with(WORDS)) {
        let (row, lines) = (rows.get(*command).copied().unwrap_or(&Value::Null), &answers[*command]);
        let (mut places, unknown) = named(row);
        wrong.extend(unknown.iter().map(|word| format!("{command} is {word} in rust-core-parity.toml, which isn't in v2")));
        if row["status"] == "legacy" {
            if !lines.is_null() {
                wrong.push(format!("{command} is legacy, and needs no answer"));
            }
            continue;
        }
        // what the state stream has at the same place as `get_state` is answered there
        let same = |item: &&(&str, &str)| command.starts_with("state:") && state.contains(item);
        asked += items.len();
        match lines["is"].as_str() {
            None if places.is_empty() && *command != "*" => wrong.push(format!("{command} isn't said to be anything")),
            None => {}
            Some(_) if !places.is_empty() => wrong.push(format!("{command} is said twice, here and in rust-core-parity.toml")),
            Some(gone) if gone.starts_with("gone: ") => {
                let section = gone.split_whitespace().nth(1).unwrap_or_default().trim_end_matches(':');
                if !holds(gone, &Fields::new(), true) || !row["plan"].as_str().is_some_and(|plan| section.starts_with('§') && plan.contains(section)) && row["status"] == "changed by plan" {
                    wrong.push(format!("{command} is dropped, but not by the plan"));
                }
                continue;
            }
            Some(place) => places.push(place),
        }
        let (mut takes, mut replies) = (Fields::new(), Fields::new());
        for place in &places {
            match schema.place(place) {
                Some((more_takes, more_replies)) => {
                    takes.extend(more_takes);
                    replies.extend(more_replies);
                }
                None => wrong.push(format!("{command} is {place}, which isn't in v2")),
            }
        }
        for (part, kind, here) in [("args", "arg", &takes), ("answer", "field", &replies), ("refusals", "refusal", &Fields::new())] {
            let own = flat(&lines[part]);
            let words = answers["words"][part].as_object().unwrap_or(&empty);
            let said = |key: String| used.borrow_mut().insert(key);
            // A word of v1 at the end of a path, as v2 has it.
            let word = |path: &str| {
                let (before, last) = path.rsplit_once('.').map_or(("", path), |(before, last)| (&path[..=before.len()], last));
                let found = words.get(last)?.as_array()?.iter().map(|word| format!("{before}{}", word.as_str().unwrap())).find(|path| here.contains(path))?;
                said(format!("words.{part}.{last}"));
                Some(found)
            };
            // what is so for every line that has no answer of its own
            let rest = lines["rest"].as_str().filter(|_| part == "answer" && command.starts_with("state:"));
            for (_, item) in items.iter().filter(|(k, _)| *k == kind).filter(|item| !same(item)) {
                // the longest beginning of its path that has an answer
                let cuts = item.match_indices('.').map(|(at, _)| at).chain([item.len()]).rev();
                let line = cuts.map(|at| (&item[..at], item[at..].trim_start_matches('.'))).find_map(|(path, rest)| Some((path, *own.get(path)?, rest)));
                let now = if let Some((path, answer, rest)) = line {
                    said(format!("{command}.{part}.{path}"));
                    if part == "refusals" {
                        ErrorCode::from_name(answer).map(|_| answer.to_owned())
                    } else if rest.is_empty() || answer.starts_with("gone: ") {
                        holds(answer, here, part == "args").then(|| answer.to_owned())
                    } else {
                        let whole = answer.starts_with("view.") && !answer.contains(": ");
                        let deeper = format!("{answer}{}{rest}", if whole { ": " } else { "." });
                        if holds(&deeper, here, part == "args") { Some(deeper) } else { word(&deeper) }
                    }
                } else if let Some(rest) = rest {
                    holds(rest, here, false).then(|| rest.to_owned())
                } else if part == "refusals" {
                    let now = words.get(*item).and_then(Value::as_str);
                    if now.is_some() {
                        said(format!("words.{part}.{item}"));
                    }
                    ErrorCode::from_name(now.unwrap_or(item)).map(|_| (*item).to_owned())
                } else if here.contains(*item) {
                    Some((*item).to_owned())
                } else {
                    let answer = words.get(*item).and_then(Value::as_str);
                    word(item).or_else(|| answer.filter(|answer| said(format!("words.{part}.{item}")) | holds(answer, here, false)).map(str::to_owned))
                };
                if let Some((path, answer, _)) = line.filter(|(path, answer, _)| answer.starts_with("gone: ") && here.contains(*path) && !ANOTHER.contains(&(command, path))) {
                    wrong.push(format!("{command}: {kind} {path}: {answer:?}, and it is there"));
                }
                match now {
                    Some(now) => drop(led.insert(format!("{command} {item}"), (places.clone(), now))),
                    None => wrong.push(format!("{command}: {kind} {item}: {}", line.map_or("no answer".into(), |(_, answer, _)| format!("{answer:?} isn't there, or is no reason")))),
                }
            }
            wrong.extend(own.keys().filter(|path| !used.borrow().contains(&format!("{command}.{part}.{path}"))).map(|path| format!("{command}: {kind} {path} isn't one of v1's, or needs no answer")));
        }
    }
    // Where a field that has fixed words in v1 is a choice now, each of its words is one of that choice's, or is answered.
    for (name, items) in list.iter().filter(|(name, _)| name.starts_with(WORDS)) {
        let own = flat(&answers[*name]["value"]);
        let of = |wanted: &str| items.iter().filter(|(kind, _)| *kind == wanted).map(|(_, one)| *one).collect::<Vec<_>>();
        let mut fitted = BTreeSet::new();
        for field in of("at") {
            let (command, item) = field.split_once(' ').unwrap_or_default();
            if !list.get(command).is_some_and(|items| items.contains(&("field", item))) {
                wrong.push(format!("{name}: {field} isn't in list.txt"));
            }
            let Some((places, now)) = led.get(field).filter(|(_, now)| !now.starts_with("gone: ")) else { continue };
            let fields = now.split_once(": ").map_or_else(|| places.iter().map(|place| (*place, now.as_str())).collect(), |one| vec![one]);
            // (`None`: any text)
            let choice = fields.into_iter().try_fold(Fields::new(), |all, (place, field)| Some(&all | &schema.words_at(place, field)?));
            asked += of("value").len();
            for word in of("value") {
                let (line, has) = (own.get(word).copied(), |one: &str| choice.as_ref().is_none_or(|choice| choice.contains(one)));
                let is_place = |one: &str| one.contains(": ") || one.starts_with("view.");
                let fits: Vec<_> = match line {
                    None => Some(word).filter(|word| has(word)).into_iter().collect(),
                    Some(gone) if gone.starts_with("gone: ") => Some(gone).filter(|gone| holds(gone, &Fields::new(), false) && !(choice.is_some() && has(word))).into_iter().collect(),
                    Some(line) => {
                        let words: Vec<_> = line.split(", ").filter(|one| !is_place(one) && has(one)).collect();
                        if words.is_empty() { line.split(", ").find(|one| is_place(one) && holds(one, &Fields::new(), false)).into_iter().collect() } else { words }
                    }
                };
                match fits[..] {
                    [_, ..] => fitted.extend(fits.iter().map(|one| (word, *one))),
                    [] => wrong.push(format!("{name}: {word} in {field}: {}, of {:?}", line.map_or("no answer".into(), |line| format!("{line:?}")), choice.iter().flatten().collect::<Vec<_>>())),
                }
            }
        }
        let parts = own.iter().flat_map(|(word, line)| if line.starts_with("gone: ") { vec![(word, *line)] } else { line.split(", ").map(|one| (word, one)).collect() });
        wrong.extend(parts.filter(|(word, one)| !fitted.contains(&(word.as_str(), *one))).map(|(word, one)| format!("{name}: {word} is {one:?} in no field")));
    }
    let shared = reasons.keys().map(|why| format!("why.{why}"));
    let words = answers["words"].as_object().unwrap().iter().flat_map(|(part, words)| words.as_object().unwrap().keys().map(move |word| format!("words.{part}.{word}")));
    wrong.extend(shared.chain(words).filter(|key| !used.borrow().contains(key)).map(|key| format!("{key} is used nowhere")));
    (wrong, asked)
}

fn schema() -> Schema {
    Schema(serde_json::from_str(&file("../../schema/v2/protocol.schema.json")).unwrap())
}

#[test]
fn everything_of_v1s_commands_has_an_answer() {
    let answers = toml::read(&file("tests/v1/answers.toml")).unwrap();
    let (wrong, asked) = wrong(&schema(), &file("tests/v1/list.txt"), &parity(), &answers);
    assert!(wrong.is_empty(), "{} are wrong:\n{}", wrong.len(), wrong.join("\n"));
    assert!(asked > 5500, "only {asked}");
}

/// The check itself, with one mistake at a time.
#[test]
fn a_wrong_answer_is_found() {
    let schema = schema();
    let (list, plan) = (
        "one\n  arg tab_id!\n  arg old\n  field rows.at\n  field state\n  refusal busy\n*\n  refusal lost\nvalues:how\n  value idle\n  value working\n  at one state\n",
        r#"row = [{ id = "command:one", status = "kept", v2 = "tab.close" }]"#,
    );
    let answers = r#"
        [why]
        long = "a reason"
        [words.args]
        tab_id = ["pane", "tab"]
        [words.refusals]
        lost = "gone"
        [one]
        args.old = "view.sessions: title"
        answer.rows = "gone: long"
        answer.state = "view.tabs: mark"
        ["values:how"]
        value.idle = "quiet""#;
    let found = |list: &str, plan: &str, answers: &str| wrong(&schema, list, &toml::read(plan).unwrap(), &toml::read(answers).unwrap()).0;
    assert_eq!(found(list, plan, answers), [""; 0]);
    // the same row, written in another way
    let spaced = "row = [\n  {   v2=\"tab.close\" ,\n id   =  'command:one', status = \"kept\" } ]";
    assert_eq!(found(list, spaced, answers), [""; 0]);
    for ((from, to), expected) in [
        (("tab.close", "no.such"), "one is no.such in rust-core-parity.toml, which isn't in v2"),
        (("tab.close", "tab.focus, no.such"), "one is no.such in rust-core-parity.toml, which isn't in v2"),
        (("command:one", "command:two"), "one has no row in rust-core-parity.toml"),
        (("*\n", "hello\n  field framed\n*\n"), "hello isn't said to be anything"),
        (("arg old", "arg new"), "one: arg new: no answer"),
        (("arg old\n", "arg old\n  arg older\n"), "one: arg older: no answer"),
        (("refusal busy", "refusal bored"), "one: refusal bored: no answer"),
        (("view.sessions: title", "view.sessions: tittle"), "one: arg old: \"view.sessions: tittle\" isn't there, or is no reason"),
        (("view.sessions: title", "gone: because"), "one: arg old: \"gone: because\" isn't there, or is no reason"),
        (("lost = \"gone\"", "lost = \"lost\""), "*: refusal lost: no answer"),
        (("args.old", "args.odd = \"tab\"\nargs.old"), "one: arg odd isn't one of v1's, or needs no answer"),
        (("[why]", "[two]\nargs.a = \"tab\"\n[why]"), "two has an answer, and isn't in list.txt"),
        (("long = ", "short = \"another\"\nlong = "), "why.short is used nowhere"),
        (("[\"pane\", \"tab\"]", "[\"pane\"]"), "one: arg tab_id: no answer"),
        (("value working", "value ended"), "values:how: ended in one state: no answer, of "),
        (("\"quiet\"", "\"quite\""), "values:how: idle in one state: \"quite\", of "),
        (("\"quiet\"", "\"quiet, view.tabs: unseen\""), "values:how: idle is \"view.tabs: unseen\" in no field"),
        (("\"quiet\"", "\"view.tabs: seen\""), "values:how: idle in one state: \"view.tabs: seen\", of "),
        (("value.idle", "value.working = \"gone: long\"\nvalue.idle"), "values:how: working in one state: \"gone: long\", of "),
        (("\"quiet\"", "\"quiet, unseen, seen\""), "values:how: idle is \"seen\" in no field"),
        (("value.idle", "value.odd = \"working\"\nvalue.idle"), "values:how: odd is \"working\" in no field"),
        (("at one state", "at one status"), "values:how: one status isn't in list.txt"),
    ] {
        let changed = |text: &str| text.replace(from, to);
        let found = found(&changed(list), &changed(plan), &changed(answers));
        // (which words there are is up to the schema)
        let is_it = |why: &String| if expected.ends_with(", of ") { why.starts_with(expected) } else { why == expected };
        assert!(found.iter().any(is_it), "{expected}: {found:?}");
    }
}

/// What was left out on purpose doesn't come back unnoticed.
#[test]
fn what_is_gone_isnt_there() {
    let plan = toml::read(r#"row = [{ id = "command:one", status = "kept", v2 = "memory.search" }]"#).unwrap();
    let found = |arg: &str| {
        let answers = format!("[why]\nlong = \"a reason\"\n[words.args]\n[one]\nargs.{arg} = \"gone: long\"");
        wrong(&schema(), &format!("one\n  arg {arg}\n*\n"), &plan, &toml::read(&answers).unwrap()).0
    };
    assert_eq!(found("until"), [""; 0]);
    assert_eq!(found("since"), ["one: arg since: \"gone: long\", and it is there"]);
}

/// Where an answer says that the plan decided it, the plan has that section.
#[test]
fn the_sections_there_are() {
    let (plan, answers) = (file("../../docs/plans/rust-core-rewrite.md"), file("tests/v1/answers.toml"));
    let named: BTreeSet<_> = answers.split('§').skip(1).map(|text| text.split([' ', ':', ',']).next().unwrap()).collect();
    let missing: Vec<_> = named.iter().filter(|section| !plan.contains(&format!("\n### {section} "))).collect();
    assert!(named.len() > 5 && missing.is_empty(), "{missing:?}");
}

/// The names that the plan's list has for commands and views, all of them.
#[test]
fn every_name_in_the_plans_list_is_there() {
    let parity = parity();
    let known: Vec<_> = parity["known"].as_array().unwrap().iter().map(|name| name.as_str().unwrap()).collect();
    // (the others are an agent's tools)
    let tools: BTreeSet<_> = Profile::all().flat_map(Profile::tools).map(Tool::name).collect();
    let missing: Vec<_> = known.iter().filter(|name| !is_there(name) && !tools.contains(**name)).collect();
    assert!(known.len() > 300 && missing.is_empty(), "{missing:?}");
}
