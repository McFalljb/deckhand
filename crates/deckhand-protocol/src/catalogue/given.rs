//! From what an agent typed or called to the command that is sent. The CLI, `deckhand mcp` and the tools in Pi all go
//! through here, so an argument has the same name, the same meaning and the same mistakes in each of them.
//!
//! | Step | Function |
//! |---|---|
//! | a line into its words, where no shell did it | [`split`] |
//! | the words into a command and what is left of them | [`find`] |
//! | the rest into arguments by their names | [`words`] |
//! | the arguments, from there or from a tool call, into the command | [`command`] |
//!
//! Every mistake is said with the names that the agent used, and with what would be right.

use std::{collections::BTreeMap, iter};

use serde_json::{Map, Value};

use super::{Arg, Many, Need, Own, Takes};
use crate::{
    command::{Command, CommandName, agents::ImageData},
    error::{ErrorCode, Refusal},
    json,
    limits::JSON,
};

/// Arguments by their names, as a tool call has them.
pub type Given = Map<String, Value>;

/// Other names that agents have used, and the name each one stands for. The core never sees one. It is short on purpose:
/// what isn't in it is refused, with the names there are.
pub const ALIASES: &[(&str, &str)] = &[("tab_id", "tab"), ("tabId", "tab"), ("cmd", "command"), ("content", "text")];

/// What only the program knows that the agent runs or calls. An error is a sentence for the agent.
pub trait Edge {
    /// A path as a whole one, from the folder the agent is in. One that begins with `~/` stays as it is.
    fn whole(&self, path: &str) -> String;
    /// What stands on the standard input, for a `-`.
    fn input(&self) -> Result<String, String>;
    fn picture(&self, path: &str) -> Result<ImageData, String>;
    /// The files of a folder, by their paths in it.
    fn folder(&self, path: &str) -> Result<BTreeMap<String, String>, String>;
}

fn bad(message: impl Into<String>) -> Refusal {
    Refusal::new(ErrorCode::BadArguments, message)
}

/// What a line names: a command of the core, or something that the CLI does by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Named {
    Command(CommandName),
    Own(Own),
}

impl Named {
    pub fn all() -> impl Iterator<Item = Self> {
        CommandName::ALL.iter().filter(|command| command.entry().is_some()).map(|command| Self::Command(*command)).chain(Own::ALL.iter().map(|own| Self::Own(*own)))
    }
    pub fn words(self) -> String {
        match self {
            Self::Command(command) => command.words(),
            Self::Own(own) => own.word().into(),
        }
    }
    pub fn args(self) -> &'static [Arg] {
        match self {
            Self::Command(command) => command.entry().map_or(&[], |entry| entry.args),
            Self::Own(own) => own.entry().args,
        }
    }
}

/// The words of a line, as a shell would take it apart. Only that: a line that wants more of a shell is refused, so that
/// nobody takes a `|` for a text.
pub fn split(line: &str) -> Result<Vec<String>, Refusal> {
    let mut words = vec![];
    let mut word: Option<String> = None;
    let mut rest = line.chars().peekable();
    while let Some(c) = rest.next() {
        match c {
            _ if c.is_whitespace() => words.extend(word.take()),
            '\'' => {
                let word = word.get_or_insert_default();
                loop {
                    match rest.next() {
                        Some('\'') => break,
                        Some(c) => word.push(c),
                        None => return Err(bad("A ' is missing at the end of a text.")),
                    }
                }
            }
            '"' => {
                let word = word.get_or_insert_default();
                loop {
                    match rest.next() {
                        Some('"') => break,
                        Some('\\') if rest.peek().is_some_and(|c| "\"\\$`".contains(*c)) => word.extend(rest.next()),
                        Some('$' | '`') => return Err(bad("This isn't a shell, so $ and ` do nothing in it. Put the text between ' and '.")),
                        Some(c) => word.push(c),
                        None => return Err(bad("A \" is missing at the end of a text.")),
                    }
                }
            }
            '\\' => word.get_or_insert_default().extend(rest.next()),
            '|' | '&' | ';' | '<' | '>' | '$' | '`' | '(' | ')' => {
                return Err(bad(format!("This isn't a shell: it takes one command, without {c}. Put a text that has it between ' and '.")));
            }
            _ => word.get_or_insert_default().push(c),
        }
    }
    words.extend(word);
    Ok(words)
}

/// Which command these words begin with, and the words after it. The longest that fits: `agent profile list` isn't
/// something of `agent`.
pub fn find(typed: &[String]) -> Option<(Named, &[String])> {
    let typed = typed.strip_prefix(&["deckhand".to_string()]).unwrap_or(typed);
    Named::all()
        .filter_map(|named| {
            let words = named.words();
            let count = words.split(' ').count();
            (typed.len() >= count && words.split(' ').zip(typed).all(|(word, typed)| word == typed)).then_some((count, named))
        })
        .max_by_key(|(count, _)| *count)
        .map(|(count, named)| (named, &typed[count..]))
}

fn arg_of<'a>(args: &'a [Arg], name: &str) -> Option<&'a Arg> {
    let named = |name: &str| args.iter().find(|arg| arg.name == name);
    named(name).or_else(|| ALIASES.iter().find(|(alias, _)| *alias == name).and_then(|(_, name)| named(name)))
}

fn no_such(args: &[Arg], name: &str) -> Refusal {
    let names: Vec<_> = args.iter().map(|arg| format!("`{}`", arg.name)).collect();
    let there = if names.is_empty() { "It takes no arguments.".into() } else { format!("There are: {}.", names.join(", ")) };
    bad(format!("There is no argument `{}` here. {there}", json::short(name)))
}

/// The arguments on a command line, by their names. Flags (`--timeout-ms 5`, `--on`, `--on=false`) and those that go by
/// their place can stand in any order, and after `--` there are no flags any more.
pub fn words(args: &[Arg], typed: &[String], edge: &impl Edge) -> Result<Given, Refusal> {
    let mut given = Given::new();
    let mut placed = vec![];
    let mut typed = typed.iter();
    let text = |arg: &Arg, text: &str| -> Result<Value, Refusal> {
        let from_input = text == "-" && matches!(arg.takes, Takes::Long | Takes::Json);
        if from_input { edge.input().map(|text| text.strip_suffix('\n').map_or(text.clone(), Into::into).into()).map_err(bad) } else { Ok(text.into()) }
    };
    while let Some(word) = typed.next() {
        let Some(flag) = word.strip_prefix("--") else {
            placed.push(word);
            continue;
        };
        if flag.is_empty() {
            placed.extend(typed.by_ref());
            break;
        }
        let (name, value) = flag.split_once('=').map_or((flag, None), |(name, value)| (name, Some(value)));
        let name = name.replace('-', "_");
        let arg = arg_of(args, &name).ok_or_else(|| no_such(args, &name))?;
        let value = match (value, arg.takes) {
            (Some(value), _) => text(arg, value)?,
            (None, Takes::Truth | Takes::Mark(_)) => true.into(),
            (None, _) => text(arg, typed.next().ok_or_else(|| bad(format!("A value is missing after --{flag}: {}.", arg.about)))?)?,
        };
        add(&mut given, arg, &name, value)?;
    }
    let mut placed = placed.into_iter();
    for arg in args.iter().filter(|arg| arg.by_place) {
        // One that was given by its name has no place any more.
        if given.keys().any(|name| arg_of(args, name) == Some(arg)) {
            continue;
        }
        let these: Vec<_> = placed.by_ref().take(if matches!(arg.many, Many::Again | Many::Rest) { usize::MAX } else { 1 }).collect();
        match (arg.many, &these[..]) {
            (_, []) => {}
            (Many::Rest, [one]) => _ = given.insert(arg.name.into(), text(arg, one)?),
            (Many::Rest, several) => _ = given.insert(arg.name.into(), several.iter().map(|word| word.as_str()).collect::<Vec<_>>().join(" ").into()),
            (Many::Again, several) => _ = given.insert(arg.name.into(), several.iter().map(|word| text(arg, word)).collect::<Result<Vec<_>, _>>()?.into()),
            (Many::One | Many::Commas, several) => _ = given.insert(arg.name.into(), text(arg, several[0])?),
        }
    }
    match placed.next() {
        Some(more) => Err(bad(format!("“{}” is too much here. Put a text with spaces between quotes.", json::short(more)))),
        None => Ok(given),
    }
}

/// A flag's value: another one for a list, and a mistake if there is only one.
fn add(given: &mut Given, arg: &Arg, name: &str, value: Value) -> Result<(), Refusal> {
    match (given.get_mut(name), arg.many) {
        (None, Many::Again) => _ = given.insert(name.into(), vec![value].into()),
        (None, _) => _ = given.insert(name.into(), value),
        (Some(Value::Array(values)), Many::Again) => values.push(value),
        (Some(_), _) => return Err(bad(format!("`{name}` is there twice."))),
    }
    Ok(())
}

/// The arguments under their own names. Two names of one argument have to say the same.
pub fn named(args: &[Arg], given: Given) -> Result<BTreeMap<&'static str, Value>, Refusal> {
    let mut named: BTreeMap<&'static str, (String, Value)> = BTreeMap::new();
    for (name, value) in given {
        let arg = arg_of(args, &name).ok_or_else(|| no_such(args, &name))?;
        // (many models write `null` for what they leave out)
        if value.is_null() {
            continue;
        }
        if let Some((other, there)) = named.get(arg.name)
            && *there != value
        {
            return Err(bad(format!("`{other}` and `{name}` are the same argument, and say different things. Give only `{}`.", arg.name)));
        }
        named.insert(arg.name, (name, value));
    }
    Ok(named.into_iter().map(|(name, (_, value))| (name, value)).collect())
}

/// The command, as it is sent. Whatever is wrong is said here, before anybody is asked: a missing argument, one that isn't
/// there, one of the wrong kind.
pub fn command(name: CommandName, given: Given, edge: &impl Edge) -> Result<Command, Refusal> {
    let Some(entry) = name.entry() else {
        return Err(Refusal::new(ErrorCode::UserOnly, format!("Agents can't use `{name}`.")));
    };
    let mut given = named(entry.args, given)?;
    complete(entry.args, &given)?;
    let mut fields = Map::new();
    let mut said: Vec<&Arg> = vec![];
    for arg in entry.args {
        let value = match (given.remove(arg.name), arg.need) {
            (Some(value), _) => value,
            (None, Need::Usually(value)) if !said.iter().any(|other| same_place(other, arg)) => value.into(),
            (None, _) => continue,
        };
        let Some(value) = value_of(arg, value, edge)? else { continue };
        put(&mut fields, arg, value).map_err(|()| {
            let other = said.iter().find(|other| same_object(other, arg)).map_or("what else is given".into(), |other| format!("`{}`", other.name));
            bad(format!("`{}` doesn't go with {other}. Give one of them.", arg.name))
        })?;
        said.push(arg);
    }
    fields.insert("type".into(), name.as_str().into());
    let sent = serde_json::to_vec(&fields).expect("a map is JSON");
    json::parse(&sent).map_err(|why| bad(format!("{}.", json::why(&why))))
}

/// Whether everything is there that has to be.
fn complete(args: &[Arg], given: &BTreeMap<&'static str, Value>) -> Result<(), Refusal> {
    for arg in args {
        let there = match arg.need {
            Need::Must => given.contains_key(arg.name),
            Need::OneOf(which) => args.iter().any(|other| other.need == Need::OneOf(which) && given.contains_key(other.name)),
            Need::May(_) | Need::Usually(_) => true,
        };
        match arg.need {
            _ if there => {}
            Need::OneOf(which) => return Err(bad(format!("Say one of these: {which}."))),
            _ => return Err(bad(format!("`{}` is missing: {}.", arg.name, arg.about))),
        }
    }
    Ok(())
}

fn object_of(arg: &Arg) -> &'static str {
    arg.into.rsplit_once('.').map_or("", |(object, _)| object)
}
fn same_object(one: &Arg, other: &Arg) -> bool {
    object_of(one) == object_of(other)
}
/// Whether both say the same field: one directly, the other perhaps as what stands beside it.
fn same_place(one: &Arg, other: &Arg) -> bool {
    let field = |arg: &Arg| arg.into.rsplit('.').next();
    same_object(one, other) && (one.into == other.into || one.beside.is_some_and(|(beside, _)| Some(beside) == field(other)))
}

/// A value where it belongs in the command. Not if something else is there.
fn put(fields: &mut Map<String, Value>, arg: &Arg, value: Value) -> Result<(), ()> {
    let Some((list, field)) = arg.into.split_once("[].") else {
        return put_field(fields, arg.into, arg.beside, value);
    };
    let Value::Array(items) = fields.entry(list).or_insert_with(|| Value::Array(vec![])) else { return Err(()) };
    // What can be several, or says its own kind, makes an item for each value. What else there is belongs to each item.
    if arg.many != Many::One || arg.beside.is_some() {
        let values = if let Value::Array(values) = value { values } else { vec![value] };
        for value in values {
            let mut item = Map::new();
            put_field(&mut item, field, arg.beside, value)?;
            items.push(item.into());
        }
        return Ok(());
    }
    items.iter_mut().filter_map(Value::as_object_mut).try_for_each(|item| put_field(item, field, None, value.clone()))
}

fn put_field(mut object: &mut Map<String, Value>, path: &str, beside: Option<(&str, &str)>, value: Value) -> Result<(), ()> {
    let (objects, field) = path.rsplit_once('.').map_or(("", path), |(objects, field)| (objects, field));
    for name in objects.split('.').filter(|name| !name.is_empty()) {
        object = object.entry(name).or_insert_with(|| Map::new().into()).as_object_mut().ok_or(())?;
    }
    let beside = beside.map(|(name, value)| (name, value.into()));
    for (name, value) in beside.into_iter().chain(iter::once((field, value))) {
        if *object.entry(name).or_insert_with(|| value.clone()) != value {
            return Err(());
        }
    }
    Ok(())
}

/// The value as the command has it. `None` for a mark that isn't made.
fn value_of(arg: &Arg, value: Value, edge: &impl Edge) -> Result<Option<Value>, Refusal> {
    let one = |value: Value| one_value(arg, value, edge);
    Ok(Some(match (arg.many, arg.takes, value) {
        (_, Takes::Mark(stands_for), value) => {
            return Ok(truth(arg, &value)?.then(|| serde_json::from_str(stands_for).expect("checked by `gen::catalogue`")));
        }
        (Many::Commas, _, Value::String(text)) => text.split(',').map(str::trim).filter(|one| !one.is_empty()).map(|text| one(text.into())).collect::<Result<Vec<_>, _>>()?.into(),
        (Many::Commas | Many::Again, _, Value::Array(values)) => values.into_iter().map(one).collect::<Result<Vec<_>, _>>()?.into(),
        (Many::Again | Many::Commas, _, value) => vec![one(value)?].into(),
        (Many::Rest, _, Value::Array(values)) => values.iter().map(|value| plain(arg, value)).collect::<Result<Vec<_>, _>>()?.join(" ").into(),
        (Many::Rest | Many::One, _, value) => one(value)?,
    }))
}

fn one_value(arg: &Arg, value: Value, edge: &impl Edge) -> Result<Value, Refusal> {
    let wrong = |wanted: &str| bad(format!("`{}` is {wanted}, and not {}.", arg.name, json::short(&value.to_string())));
    let in_edge = |why: String| bad(format!("`{}`: {why}", arg.name));
    Ok(match arg.takes {
        Takes::Text | Takes::Long => plain(arg, &value)?.into(),
        Takes::Path => edge.whole(&plain(arg, &value)?).into(),
        Takes::Picture => serde_json::to_value(edge.picture(&edge.whole(&plain(arg, &value)?)).map_err(in_edge)?).expect("a picture is JSON"),
        Takes::Folder => serde_json::to_value(edge.folder(&edge.whole(&plain(arg, &value)?)).map_err(in_edge)?).expect("texts are JSON"),
        Takes::Number => number(&value).ok_or_else(|| wrong("a number"))?,
        Takes::Truth => truth(arg, &value)?.into(),
        Takes::Time => value.as_str().and_then(moment).ok_or_else(|| wrong("a day or a time, like `2026-12-24` or `2026-12-24T09:30:00Z`"))?.into(),
        Takes::Json => foreign(arg, value)?,
        Takes::TextOr(field) => match foreign(arg, value)? {
            Value::String(text) => Map::from_iter([(field.to_string(), text.into())]).into(),
            other => other,
        },
        Takes::Numbers(names) => {
            let parts: Option<Vec<Value>> = match &value {
                Value::Object(_) => return Ok(value),
                Value::Array(parts) => parts.iter().map(number).collect(),
                Value::String(parts) => parts.split(',').map(|part| number(&part.into())).collect(),
                _ => None,
            };
            let parts = parts.filter(|parts| parts.len() == names.len()).ok_or_else(|| wrong(&format!("{} numbers, `{}`", names.len(), names.join(","))))?;
            names.iter().map(|name| name.to_string()).zip(parts).collect::<Map<_, _>>().into()
        }
        Takes::Word(there) => value.as_str().filter(|word| there.contains(word)).ok_or_else(|| wrong(&format!("one of {}", there.join(", "))))?.into(),
        Takes::Mark(_) => unreachable!("it has no value"),
    })
}

/// A text. A number or a truth is one, too: models write `5` for `"5"`.
fn plain(arg: &Arg, value: &Value) -> Result<String, Refusal> {
    match value {
        Value::String(text) => Ok(text.clone()),
        Value::Number(_) | Value::Bool(_) => Ok(value.to_string()),
        _ => Err(bad(format!("`{}` is a text: {}.", arg.name, arg.about))),
    }
}

fn number(value: &Value) -> Option<Value> {
    match value {
        Value::Number(_) => Some(value.clone()),
        Value::String(text) => {
            let text = text.trim();
            text.parse::<i64>().map(Value::from).ok().or_else(|| serde_json::Number::from_f64(text.parse().ok()?).map(Value::from))
        }
        _ => None,
    }
}

fn truth(arg: &Arg, value: &Value) -> Result<bool, Refusal> {
    match value {
        Value::Bool(yes) => Ok(*yes),
        Value::String(text) if text == "true" => Ok(true),
        Value::String(text) if text == "false" => Ok(false),
        _ => Err(bad(format!("`{}` is true or false.", arg.name))),
    }
}

/// JSON that is written as a text on a command line, and sometimes by a model. What begins like a list or an object has to
/// be one. Any other text stands for itself.
fn foreign(arg: &Arg, value: Value) -> Result<Value, Refusal> {
    let Value::String(text) = value else { return Ok(value) };
    match json::read::<Value>(text.as_bytes(), JSON) {
        Ok(value) => Ok(value),
        Err(why) if text.trim_start().starts_with(['{', '[']) => Err(bad(format!("`{}` isn't JSON: {why}.", arg.name))),
        Err(_) => Ok(text.into()),
    }
}

/// `2026-12-24`, `2026-12-24T09:30`, `2026-12-24T09:30:00.5+01:00`: in milliseconds since 1970. Without a zone it is UTC.
fn moment(text: &str) -> Option<i64> {
    let (day, time) = text.split_once(['T', ' ']).map_or((text, None), |(day, time)| (day, Some(time)));
    let numbers = |text: &str, by: char, digits: &[usize]| -> Option<Vec<i64>> {
        let parts: Vec<_> = text.split(by).collect();
        let fits = parts.len() == digits.len() && parts.iter().zip(digits).all(|(part, digits)| part.len() == *digits && part.bytes().all(|b| b.is_ascii_digit()));
        fits.then(|| parts.iter().map(|part| part.parse().expect("digits")).collect())
    };
    let [year, month, day] = numbers(day, '-', &[4, 2, 2])?[..] else { return None };
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let long = [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    if !(1..=12).contains(&month) || !(1..=long[month as usize - 1]).contains(&day) {
        return None;
    }
    // (days since 1970, counted in years that begin in March, so that the odd day comes last)
    let (years, months) = if month > 2 { (year, month - 3) } else { (year - 1, month + 9) };
    let days = years * 365 + years / 4 - years / 100 + years / 400 + (months * 153 + 2) / 5 + day - 1 - 719_468;
    let Some(time) = time else { return Some(days * 86_400_000) };

    let (time, zone) = match time.find(['Z', '+', '-']) {
        Some(at) => time.split_at(at),
        None => (time, "Z"),
    };
    let zone = match zone.split_at(1) {
        ("Z", "") => 0,
        (sign, zone) if sign != "Z" => {
            let [hours, minutes] = numbers(zone, ':', &[2, 2])?[..] else { return None };
            if hours > 23 || minutes > 59 {
                return None;
            }
            (hours * 60 + minutes) * if sign == "-" { -1 } else { 1 }
        }
        _ => return None,
    };
    let (time, part) = time.split_once('.').unwrap_or((time, "0"));
    let [hours, minutes, seconds] = numbers(time, ':', &[2, 2, 2]).or_else(|| numbers(&format!("{time}:00"), ':', &[2, 2, 2]))?[..] else { return None };
    if hours > 23 || minutes > 59 || seconds > 59 || part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let part: i64 = format!("{part:0<3}")[..3].parse().ok()?;
    Some(((days * 24 + hours) * 60 + minutes - zone) * 60_000 + seconds * 1000 + part)
}
