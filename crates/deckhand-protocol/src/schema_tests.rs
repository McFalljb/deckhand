//! What is generated is what is sent: everything we write fits the committed schema, everything the schema
//! describes is read, and JavaScript gives every message back as it was. (That the committed schema is what the
//! types make is asked in `tests/it/generated.rs`. So these need no `export`, which doubles the time to build.)

use std::{
    collections::{BTreeMap, BTreeSet},
    io::Write as _,
    process::{Command as Program, Stdio},
};

use serde_json::{Map, Value, json};

use crate::{
    agent::Confinement,
    caller::AgentRole,
    command::{
        Command, CommandArgs, CommandName, EachCommand, Replied,
        agents::{AgentSend, CommentAdd, ImageData},
        each_command,
        files::unsaved,
        library::SkillWrite,
    },
    error::ErrorCode,
    frame::split_line,
    hello::{FirstMessage, FirstWords, read_hello},
    id::ProjectId,
    json::{self, Typed},
    limits::{APP_PARAMS_BYTES_MAX, CLIENT_BYTES_MAX, FRAME_BYTES_MAX, JSON, JSON_BYTES_MAX, TEXT_BYTES_MAX},
    message::{AgentRequest, Call, CallWhat, ClientMessage, CoreMessage, Final, Finished, FromCore, GivePrompt, Request, TabCall, WithReply, read_client, read_core, read_passed_on, write},
    number::{Count, Positive},
    policy::{Act, AgentRights, Capability, Decision, Level, Policies, Policy, PolicyAct, PolicyCapability, PolicyChange, RoleRights},
    sample::{Sample, Source},
    table::Table,
    text::{Line, SomeText, Text},
    version::PROTOCOL,
    view::{ViewDelta, Views},
    which::Place,
};

struct Schema {
    whole: std::rc::Rc<Value>,
    /// For a text with a pattern, and a type with a rule that no schema can say: one that was sent.
    seen: BTreeMap<String, Value>,
    /// Where in the last value something of these types stands, and in which type.
    wanted: Wanted,
    places: BTreeMap<Vec<String>, String>,
    /// Where it is now: the way through the value, and the types around it.
    at: Vec<String>,
    within: Vec<String>,
}
/// Types by their name in the schema, and which field of one is meant if it isn't the whole.
type Wanted = &'static [(&'static str, Option<&'static str>)];
/// The lists of names that grow without a new protocol, and what is told apart by such a name.
const GROWING: Wanted = &[
    ("CommandName", None),
    ("EventName", None),
    ("ErrorCode", None),
    ("SettingName", None),
    ("Command", Some("type")),
    ("Replied", Some("command")),
    ("Happened", Some("event")),
    ("Setting", Some("name")),
    ("CallWhat", Some("do")),
];

/// Stands for every record, but for those of a refusal: its code and its sentence count also when the rest is of a
/// later build.
const RECORD: &str = "a record";

fn at<'v>(value: &'v mut Value, place: &[String]) -> &'v mut Value {
    place.iter().fold(value, |at, step| if at.is_array() { &mut at[step.parse::<usize>().unwrap()] } else { &mut at[step] })
}
fn name_in(schema: &Value) -> Option<&str> {
    schema["$ref"].as_str()?.strip_prefix("#/$defs/")
}
fn choices(schema: &Value) -> Option<&Vec<Value>> {
    ["oneOf", "anyOf"].iter().find_map(|key| schema[*key].as_array())
}

impl Schema {
    fn fits(&mut self, of: &Value, value: &Value) -> Result<(), String> {
        if let Some(name) = name_in(of) {
            let whole = self.whole.clone();
            let wanted = self.wanted.iter().find(|(wanted, _)| *wanted == name);
            if let Some((_, field)) = wanted {
                let place = self.at.iter().cloned().chain(field.map(String::from)).collect();
                self.places.insert(place, self.within.last().cloned().unwrap_or_default());
            }
            self.within.push(name.into());
            let fits = self.fits(&whole["$defs"][name], value);
            self.within.pop();
            fits.map_err(|why| format!("{name}: {why}"))?;
            self.seen.insert(name.into(), value.clone());
        }
        if let Some(choices) = choices(of) {
            let another = |one: &Value| one["properties"].as_object().is_some_and(|fields| fields.iter().any(|(name, field)| field.get("const").is_some_and(|word| value.get(name) != Some(word))));
            let tries: Vec<_> = choices.iter().map(|one| if another(one) { Err("another kind".into()) } else { self.fits(one, value) }).collect();
            if tries.iter().all(Result::is_err) {
                return Err(tries.into_iter().filter_map(Result::err).max_by_key(String::len).unwrap());
            }
        }
        let kind = match value {
            Value::Null => "null",
            Value::Bool(_) => "boolean",
            Value::Number(n) if n.is_f64() => "number",
            Value::Number(_) => "integer",
            Value::String(_) => "string",
            Value::Array(_) => "array",
            Value::Object(_) => "object",
        };
        let types: Vec<_> = of["type"].as_array().cloned().unwrap_or_else(|| vec![of["type"].clone()]);
        let typed = types.iter().any(|t| t.is_null() || t == kind || t == "number" && kind == "integer");
        let within = value.as_f64().is_none_or(|n| of["minimum"].as_f64().is_none_or(|least| n >= least) && of["maximum"].as_f64().is_none_or(|most| n <= most));
        let one_of = of["enum"].as_array().is_none_or(|words| words.contains(value)) && of.get("const").is_none_or(|word| word == value);
        if !typed || !within || !one_of {
            return Err(format!("{value} isn't {of}"));
        }
        if value.as_array().is_some_and(|items| (items.len() as u64) < of["minItems"].as_u64().unwrap_or(0)) {
            return Err(format!("{value} has too few items"));
        }
        if name_in(&of["not"]) == Some("CommandName") && value.as_str().and_then(CommandName::from_name).is_some() {
            return Err(format!("{value} is {}", of["not"]));
        }
        // (of a pattern, what it starts with: the kind of an id)
        let start: String = of["pattern"].as_str().and_then(|pattern| pattern.strip_prefix('^')).unwrap_or_default().chars().take_while(|c| c.is_ascii_lowercase() || *c == '_').collect();
        if value.as_str().is_some_and(|text| !text.starts_with(&start)) {
            return Err(format!("{value} doesn't start with {start}"));
        }
        for (at, item) in value.as_array().into_iter().flatten().enumerate().filter(|_| of["items"].is_object()) {
            self.inside(&at.to_string(), &of["items"], item)?;
        }
        if let Some(fields) = value.as_object() {
            if let Some(missing) = of["required"].as_array().into_iter().flatten().find(|name| !fields.contains_key(name.as_str().unwrap())) {
                return Err(format!("{value} is without {missing}"));
            }
            // A map keyed by Line is a patternProperties object, not a fixed record.
            let lines = of["patternProperties"].get(self.whole["$defs"]["Line"]["pattern"].as_str().unwrap());
            for (name, value) in fields {
                let field = of["properties"].get(name).or_else(|| lines.filter(|_| Line::new(name).is_ok()));
                match (field, &of["additionalProperties"]) {
                    (Some(field), _) => self.inside(name, field, value)?,
                    (None, Value::Bool(false)) => return Err(format!("{name:?} isn't a field")),
                    (None, every) if every.is_object() => self.inside(name, every, value)?,
                    _ => {}
                }
            }
            let record = of["type"] == "object" && lines.is_none() && !of["additionalProperties"].is_object() && !self.within.iter().any(|within| within == "Refusal");
            if record && self.wanted.contains(&(RECORD, None)) {
                let kind = of["properties"].as_object().into_iter().flatten().filter_map(|(_, field)| field["const"].as_str());
                let named = self.within.last().map(String::as_str).into_iter().chain(kind).collect::<Vec<_>>().join(" ");
                self.places.entry(self.at.clone()).or_insert(named);
            }
        }
        Ok(())
    }

    fn inside(&mut self, step: &str, of: &Value, value: &Value) -> Result<(), String> {
        self.at.push(step.into());
        let fits = self.fits(of, value);
        self.at.pop();
        fits
    }

    /// Every type that speaks of one of `wanted`, among those that `of` leads to.
    fn naming(&self, of: &Value, within: &str, seen: &mut BTreeSet<String>, found: &mut BTreeSet<String>) {
        if let Some(name) = name_in(of) {
            if self.wanted.iter().any(|(wanted, _)| *wanted == name) {
                found.insert(within.into());
            }
            if seen.insert(name.into()) {
                self.naming(&self.whole["$defs"][name], name, seen, found);
            }
        }
        // (what it isn't is no place)
        let parts = of.as_object().into_iter().flat_map(|of| of.iter().filter(|(key, _)| *key != "not").map(|(_, part)| part)).chain(of.as_array().into_iter().flatten());
        parts.for_each(|part| self.naming(part, within, seen, found));
    }

    /// A value that the schema describes. `turn` chooses among several, and whether optional fields are there.
    fn example(&self, of: &Value, turn: usize, depth: usize) -> Value {
        let mut made = Value::Null;
        if let Some(name) = name_in(of) {
            const RULES: [&str; 9] = ["Grid", "PluginBundle", "ServiceSpec", "AppCall", "DocImage", "Refusal", "StyleMatch", "ToolScope", "ThesePlaces"];
            let named = &self.whole["$defs"][name];
            let as_seen = named["type"] == "string" && named.get("enum").is_none() || depth > 12 || RULES.contains(&name) || name.ends_with("Id") || name.ends_with("Ref");
            made = match self.seen.get(name) {
                Some(seen) if as_seen => seen.clone(),
                _ => self.example(named, turn, depth + 1),
            };
        } else if let Some(choices) = choices(of) {
            made = self.example(&choices[turn % choices.len()], turn / choices.len() + depth, depth + 1);
        }
        if let Some(word) = of.get("const") {
            return word.clone();
        }
        if let Some(words) = of["enum"].as_array() {
            return words[turn % words.len()].clone();
        }
        let kinds = of["type"].as_array().map(|kinds| kinds[turn % kinds.len()].clone());
        match kinds.as_ref().unwrap_or(&of["type"]).as_str() {
            Some("null") | None if of["properties"].is_null() => made,
            Some("boolean") => turn.is_multiple_of(2).into(),
            Some("integer" | "number") => of["minimum"].as_i64().unwrap_or(0).max(1).into(),
            Some("string") => "a".into(),
            Some("array") => (0..(turn % 2).max(of["minItems"].as_u64().unwrap_or(0) as usize)).map(|_| self.example(&of["items"], turn / 2 + 1, depth + 1)).collect(),
            _ => {
                let needed = |name: &String| of["required"].as_array().is_some_and(|needed| needed.iter().any(|field| field == name));
                let mut fields = made.as_object().cloned().unwrap_or_default();
                for (at, (name, field)) in of["properties"].as_object().unwrap_or(&Map::new()).iter().enumerate() {
                    if needed(name) || (turn >> (at % 5)) & 1 == 1 {
                        fields.insert(name.clone(), self.example(field, turn + at, depth + 1));
                    }
                }
                fields.into()
            }
        }
    }

    /// Shows `check` the places in what was `sent` where one of `wanted` stands: in which type, and how it is with
    /// something else there. Each such type that `of` leads to has to come up. (The first few in each field of each type.)
    fn at_every_place(&mut self, of: &Value, sent: impl IntoIterator<Item = Vec<u8>>, check: &mut dyn FnMut(&str, With)) {
        const FEW: usize = 3;
        let (mut reached, mut there, mut shown) = (BTreeSet::new(), BTreeSet::new(), BTreeMap::new());
        self.naming(of, "", &mut BTreeSet::new(), &mut there);
        for sent in sent {
            let value: Value = serde_json::from_slice(&sent).unwrap();
            self.places.clear();
            self.fits(of, &value).unwrap_or_else(|why| panic!("{why}\n{value}"));
            for (place, within) in std::mem::take(&mut self.places) {
                let field = place.iter().rfind(|step| step.parse::<usize>().is_err()).cloned();
                let times = shown.entry((within.clone(), field)).or_insert(0);
                *times += 1;
                if *times > FEW {
                    continue;
                }
                check(&within, &|other| {
                    let mut new = value.clone();
                    *at(&mut new, &place) = other;
                    write(&new)
                });
                reached.insert(within);
            }
        }
        assert_eq!(reached, there);
    }

    /// Of each message there is, and of each kind of the thing in it, so many examples.
    fn examples(&self, of: &Value, many: usize) -> Vec<Value> {
        let mut of = of;
        while let Some(name) = name_in(of) {
            of = &self.whole["$defs"][name];
        }
        choices(of).unwrap().iter().flat_map(|message| (0..many).map(|turn| self.example(message, turn, 0))).collect()
    }
}

/// What was sent, with something else in one place.
type With<'a> = &'a dyn Fn(Value) -> Vec<u8>;

fn schema(wanted: Wanted) -> Schema {
    Schema {
        wanted,
        whole: serde_json::from_str::<Value>(include_str!("../../../schema/v2/protocol.schema.json")).unwrap().into(),
        seen: BTreeMap::new(),
        places: BTreeMap::new(),
        at: vec![],
        within: vec![],
    }
}

fn sample_of<T: Sample>(seed: u64) -> T {
    made(seed + 1).last().unwrap()
}
/// The same for the same seed: `n` values of a type.
fn made<T: Sample>(n: u64) -> impl Iterator<Item = T> {
    (0..n).map(|seed| {
        let mut state = seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
        let mut byte = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state >> 24) as u8
        };
        T::sample(&mut Source::new((0..500).map(|_| byte()).collect()))
    })
}

/// An example that keeps the rules that no schema says: each `check` of a command.
fn as_checked(command: &mut Value) {
    let all = json!({ "all": true });
    let missing = |command: &Value, names: &[&str]| names.iter().all(|name| command[name].is_null());
    match command["type"].as_str().unwrap() {
        "skill.write" if command["op"] == "add" && missing(command, &["scope"]) => command["scope"] = all,
        "skill.write" | "skill.graduate" if command["op"] != "add" && missing(command, &["version", "hash"]) => command["version"] = json!(3),
        "skill.scope" if missing(command, &["scope", "atlas_may_change"]) => command["scope"] = all,
        "agent.profile.create" if missing(&command["fields"], &["harnesses"]) => command["fields"]["harnesses"] = all,
        "browser.type" if command["text"] == "" => command["clear"] = json!(true),
        "browser.scroll" if missing(command, &["at", "dx", "dy"]) => command["dy"] = json!(-300),
        "browser.screenshot" | "app.screenshot" if command["rect"].is_object() => command["rect"]["w"] = json!(0.5),
        "file.search" => command["text"] = json!(command["text"].as_str().unwrap().replace(['\n', '\r'], " ")),
        "file.show" if !command["line"].is_null() => command["anchor"] = Value::Null,
        "app.call" if command["params"].is_null() => command["params"] = json!({}),
        "app.input" => command["events"] = json!([{ "event": "key" }]),
        "app.open" if command["app"]["kind"] == "one_off" => command["app"]["argv"] = json!(["mkdocs"]),
        "plugin.propose" => command["files"] = json!({ "plugin.toml": "id = 1" }),
        _ => {}
    }
}

#[test]
fn what_is_sent_is_what_is_generated() {
    sent_is_generated(3_000, 400);
}
#[test]
#[ignore = "the same for long: more of each"]
fn what_is_sent_is_what_is_generated_for_long() {
    sent_is_generated(100_000, 5_000);
}
fn sent_is_generated(messages: u64, examples: usize) {
    let mut schema = schema(&[]);
    let part = |schema: &Schema, name: &str| schema.whole[name].clone();
    let (hello, client, core) = (part(&schema, "hello"), part(&schema, "client"), part(&schema, "core"));
    let mut fits = |of: &Value, bytes: Vec<u8>| {
        let value: Value = serde_json::from_slice(&bytes).unwrap();
        schema.fits(of, &value).unwrap_or_else(|why| panic!("{why}\n{value}"));
    };
    made::<FirstWords>(messages / 6).for_each(|words| fits(&hello, write(&words)));
    // (one of each command, so that every kind of text that an example takes from what was sent is there)
    each(2).0.into_iter().for_each(|command| fits(&client, write(&ClientMessage::Command(Request { id: sample_of(1), command }))));
    made::<ClientMessage>(messages).for_each(|message| fits(&client, write(&message)));
    made::<CoreMessage>(messages).for_each(|message| fits(&core, write(&message)));

    // and back
    for mut example in schema.examples(&hello, examples) {
        example["protocol"] = json!(PROTOCOL);
        assert!(matches!(read_hello(&write(&example)), FirstMessage::Hello { .. }), "{:?}\n{example}", read_hello(&write(&example)));
    }
    let mut commands = BTreeSet::new();
    for mut example in schema.examples(&client, examples) {
        if let Some(command) = example.get_mut("command") {
            as_checked(command);
        }
        commands.extend(example["command"]["type"].as_str().map(String::from));
        read_client(&write(&example)).unwrap_or_else(|why| panic!("{why:?}\n{example}"));
    }
    assert_eq!(commands.len(), CommandName::ALL.len(), "each was there");
    for mut example in schema.examples(&core, examples) {
        // (it passes commands on, too. Another call has only the name of one)
        if let Some(command) = example.get_mut("what").and_then(|what| what.get_mut("command")).filter(|command| command.is_object()) {
            as_checked(command);
        }
        assert!(matches!(read_core(&write(&example)), Ok(FromCore::Message(_))), "{:?}\n{example}", read_core(&write(&example)));
    }
}

/// So many of each command, and of each reply.
struct Each(u64, Vec<Command>, Vec<Replied>);
impl EachCommand for Each {
    fn visit<C: CommandArgs>(&mut self) {
        self.1.extend(made::<C>(self.0).map(Into::into));
        self.2.extend(made::<C::Reply>(self.0).map(|reply| Replied::new(C::NAME, &Typed::of(&reply)).unwrap()));
    }
}
fn each(many: u64) -> (Vec<Command>, Vec<Replied>) {
    let mut each = Each(many, vec![], vec![]);
    each_command(&mut each);
    (each.1, each.2)
}
/// How many messages these make by day, for each of the commands. There are 500 times as many of other kinds.
const SOME: u64 = 3;
#[test]
#[ignore = "the same for long: with many more messages"]
fn a_schema_holds_for_many_more() {
    new_names_can_stand(12);
    what_is_taken_can_be_passed_on(12);
    records_are_strict(12);
}

fn call(command: Command) -> CoreMessage {
    CoreMessage::Call(Call { call: 1.into(), what: CallWhat::Tab(TabCall { command, ..sample_of(7) }) })
}

/// A core can be newer than its client, and name a command, an event, a refusal or a setting that the client never
/// heard of: at every place where one can stand, the rest is read.
#[test]
fn a_new_name_can_stand_wherever_one_can() {
    new_names_can_stand(SOME);
}
fn new_names_can_stand(many: u64) {
    let (commands, replies) = each(many);
    let mut schema = schema(GROWING);
    let core = schema.whole["core"].clone();
    let calls = commands.into_iter().map(call);
    schema.at_every_place(&core, made(500 * many).chain(calls).map(|message| write(&message)), &mut |within, with| {
        let new = with("later.thing".into());
        assert!(read_core(&new).is_ok(), "{within}: {}", String::from_utf8_lossy(&new));
    });
    let replied = json!({ "$ref": "#/$defs/Replied" });
    let outcomes = made(400).map(Replied::RequestOutcome);
    schema.at_every_place(&replied, replies.into_iter().chain(outcomes).map(|reply| write(&reply)), &mut |within, with| {
        let new = with("later.thing".into());
        assert!(json::parse::<Replied>(&new).is_ok(), "{within}: {}", String::from_utf8_lossy(&new));
    });
}

/// What an app, a plugin or a page says is taken up to its limit and no further, and every message that can carry it
/// has room for it: on to another machine, to whoever it is for, and back.
#[test]
fn whatever_is_taken_can_be_passed_on() {
    what_is_taken_can_be_passed_on(SOME);
}
fn what_is_taken_can_be_passed_on(many: u64) {
    let nested = |depth: u32| (1..depth).fold(json!({}), |inside, _| json!({ "a": inside }));
    let long = |bytes: usize| json!({ "a": "x".repeat(bytes - r#"{"a":""}"#.len()) });
    let keys = |count: u32| Value::Object((0..count).map(|key| (key.to_string(), 0.into())).collect());
    // (an event says which one it is, and that is as long as what is taken from it here)
    let as_event = |mut value: Value| {
        let fields = value.as_object_mut().unwrap();
        if fields.remove("0").is_none()
            && let Some(Value::String(text)) = fields.get_mut("a")
        {
            text.truncate(text.len() - r#","event":"key""#.len());
        }
        fields.insert("event".into(), "key".into());
        value
    };
    // (`app.call` takes less than the others)
    let at_most = |within: &str| if within == "app.call" { APP_PARAMS_BYTES_MAX } else { JSON_BYTES_MAX };
    let mut schema = schema(&[("Json", None), ("StoredValue", None)]);
    let client = schema.whole["client"].clone();
    let mut tried = BTreeSet::new();
    // (what is said about a plugin's page is only in a few of all comments)
    let (mut commands, replies) = each(many);
    commands.extend(made::<CommentAdd>(40).map(Command::from));
    let asked = commands.clone().into_iter().map(|command| ClientMessage::Command(Request { id: sample_of(1), command }));
    schema.at_every_place(&client, asked.chain(made(400 * many)).map(|message| write(&message)), &mut |within, with| {
        if within == "AppErrorDetail" {
            return read_client(&with(nested(JSON.depth))).map(drop).unwrap();
        }
        let sent: Value = serde_json::from_slice(&with(json!({}))).unwrap();
        let within = sent["command"]["type"].as_str().unwrap_or(within);
        let with = |value| with(if within == "app.input" { as_event(value) } else { value });
        let passed_on = |sent: &[u8]| match read_client(sent) {
            Ok(ClientMessage::Command(Request { command, .. }) | ClientMessage::AgentCommand(AgentRequest { command, .. })) => {
                let relayed = write(&ClientMessage::AgentCommand(AgentRequest { command: command.clone(), ..sample_of(7) }));
                assert!(read_passed_on(&relayed).is_ok() && matches!(read_core(&write(&call(command))), Ok(FromCore::Message(_))), "{within}");
                true
            }
            Ok(ClientMessage::PluginCommand(request)) => {
                let relayed = write(&ClientMessage::PluginCommand(request.clone()));
                assert!(read_passed_on(&relayed).is_ok() && matches!(read_core(&write(&call(request.call.into()))), Ok(FromCore::Message(_))), "{within}");
                true
            }
            _ => false,
        };
        assert!(passed_on(&with(nested(JSON.depth))) && !passed_on(&with(nested(JSON.depth + 1))), "{within}");
        // (a megabyte takes long, and the limit is the same for all but `app.call`)
        if tried.insert(within.to_string()) && (many > SOME || within == "app.call" || tried.len() == 1) {
            assert!(passed_on(&with(long(at_most(within)))) && !passed_on(&with(long(at_most(within) + 1))), "{within}");
            // (so many are over what `app.call` takes)
            assert!((within == "app.call" || passed_on(&with(keys(JSON.keys)))) && !passed_on(&with(keys(JSON.keys + 1))), "{within}");
        }
    });
    let replied = json!({ "$ref": "#/$defs/Replied" });
    // (a refusal has something of an app only now and then)
    let outcomes = made(400).map(Replied::RequestOutcome);
    schema.at_every_place(&replied, replies.into_iter().chain(outcomes).map(|reply| write(&reply)), &mut |within, with| {
        for (value, fits) in [(nested(JSON.depth), true), (nested(JSON.depth + 1), false)] {
            let reply: Typed = json::parse(&with(value)).unwrap();
            let last = write(&CoreMessage::Finished(Finished { answer: Final::Ok(WithReply { reply: reply.clone() }), ..sample_of(7) }));
            // (what a refusal has besides its sentence is left out instead)
            let fits = fits || within == "AppErrorDetail";
            assert!(reply.read::<Replied>().is_ok() == fits && (!fits || matches!(read_core(&last), Ok(FromCore::Message(_)))), "{within}");
        }
    });
    let core = schema.whole["core"].clone();
    // (what a plugin stored is a small part of all the views, so it is sent by itself, too)
    let plugins = |all| Views { plugins: Some(all), ..Views::default() };
    let stored = made(100).filter_map(|all| plugins(Table(BTreeMap::new())).diff(&plugins(all))).map(|moved| CoreMessage::ViewDelta(ViewDelta { moved, ..sample_of(7) }));
    let sent = made(500 * many).chain(commands.into_iter().map(call)).chain(stored);
    schema.at_every_place(&core, sent.map(|message| write(&message)), &mut |within, with| {
        let sent: Value = serde_json::from_slice(&with(json!({}))).unwrap();
        let value = if sent["what"]["command"]["type"] == "app.input" { as_event(nested(JSON.depth)) } else { nested(JSON.depth) };
        assert!(matches!(read_core(&with(value)), Ok(FromCore::Message(_))), "{within}");
    });
}

/// The largest message of a client still fits a frame when another machine is sent it, with an agent's rights around it. (What is
/// around it is as large whatever is in it. So by day the message is a small one.)
#[test]
fn the_largest_message_can_be_passed_on() {
    can_be_passed_on(1_000, 4_000);
}
/// So does a prompt with its pictures when an integration gets it as a line, which is the same message.
#[test]
fn the_largest_prompt_can_be_given_as_a_line() {
    can_be_given_as_a_line(1_000, 4_000);
}
#[test]
#[ignore = "the same for long: with the largest there are"]
fn the_largest_there_are_can_be_passed_on() {
    can_be_passed_on(TEXT_BYTES_MAX, CLIENT_BYTES_MAX as usize);
    can_be_given_as_a_line(TEXT_BYTES_MAX, CLIENT_BYTES_MAX as usize);
    let too_large = ClientMessage::Command(Request {
        id: sample_of(1),
        command: SkillWrite { body: Some(Text::new("x".repeat(TEXT_BYTES_MAX)).unwrap()), evidence: Some(Text::new("x".repeat(TEXT_BYTES_MAX)).unwrap()), ..sample_of(3) }.into(),
    });
    assert_eq!(read_client(&write(&too_large)).unwrap_err().refusal.code(), ErrorCode::TooLarge);
}
/// One of `most` bytes, with a text of so many.
fn can_be_passed_on(text: usize, most: usize) {
    let skill = |body: usize, evidence: usize| {
        let text = |bytes| Some(Text::new("x".repeat(bytes)).unwrap());
        ClientMessage::Command(Request { id: sample_of(1), command: SkillWrite { body: text(body), evidence: text(evidence), ..sample_of(3) }.into() })
    };
    let sent = write(&skill(text, most - write(&skill(text, 0)).len()));
    assert_eq!(sent.len(), most);
    let Ok(ClientMessage::Command(Request { id, command })) = read_client(&sent) else { panic!("{} bytes", sent.len()) };

    // (one for each role, with and without a link in between, in several projects that chose everything themselves)
    let mut policies = Policies::new(Policy::preset(Level::Balanced));
    let projects = [1, 2, 3, 4].map(ProjectId::here);
    for (project, role) in projects.iter().flat_map(|project| AgentRole::ALL.iter().map(move |role| (project, *role))) {
        let areas = Capability::ALL.iter().map(|it| PolicyChange::Capability(PolicyCapability { role, capability: *it, decision: Decision::Allow }));
        let acts = Act::ALL.iter().map(|it| PolicyChange::Act(PolicyAct { role, act: *it, decision: Decision::Allow }));
        areas.chain(acts).for_each(|change| policies.change(Some(project), change).unwrap());
    }
    let of = |project, role| policies.rights(Some(project), role, Confinement::None, true).unwrap();
    let of_each = projects
        .iter()
        .flat_map(|project| AgentRole::ALL.iter().flat_map(move |role| of(project, *role).set))
        .map(|it| RoleRights { unread: Some(Place::Project(projects[0])), ..it })
        .flat_map(|it| [it.clone(), RoleRights { over_link: true, ..it }]);
    let rights = AgentRights { set: of_each.collect(), ..of(&projects[0], AgentRole::TabAgent) };
    let relayed = write(&ClientMessage::AgentCommand(AgentRequest { id, agent: sample_of(5), rights, command }));
    let around = relayed.len() - most;
    assert!(CLIENT_BYTES_MAX as usize + around <= FRAME_BYTES_MAX as usize && read_passed_on(&relayed).is_ok(), "{around} bytes around it");
}
fn can_be_given_as_a_line(text: usize, most: usize) {
    let send = |bytes: usize| {
        let images = Some(vec![ImageData { mime: Line::new("image/png").unwrap(), data: "A".repeat(bytes) }]);
        let command = AgentSend { text: SomeText::new("x".repeat(text)).unwrap(), images, ..sample_of(3) }.into();
        write(&ClientMessage::Command(Request { id: sample_of(1), command }))
    };
    let room = most - send(0).len();
    let Ok(ClientMessage::Command(Request { command: Command::AgentSend(sent), .. })) = read_client(&send(room)) else { panic!() };
    let prompt = GivePrompt { delivery: Positive::new(u32::MAX).unwrap(), text: sent.text.into(), wake: true, steer: false, expands: false, images: sent.images, from: Some(sample_of(7)) };
    let mut line = write(&CoreMessage::Call(Call { call: Count::MAX, what: CallWhat::Prompt(prompt) }));
    let bytes = line.len();
    line.push(b'\n');
    assert!(CLIENT_BYTES_MAX as usize + bytes <= FRAME_BYTES_MAX as usize + most, "{bytes} bytes of {most}");
    let read = split_line(&line, FRAME_BYTES_MAX).map(|line| line.map(|(line, taken)| (line.len(), taken)));
    assert_eq!(read, Ok(Some((bytes, bytes + 1))));
    assert!(matches!(read_core(&line[..bytes]), Ok(FromCore::Message(_))));
}

/// Nobody reads a record from an array, which would need its fields in order; and a client can't send a field nobody
/// knows, however deep in: it would be left out without a word. (Each type once, wherever it came first.)
#[test]
fn a_record_is_strict_all_the_way_down() {
    records_are_strict(SOME);
}
fn records_are_strict(many: u64) {
    let (commands, replies) = each(many);
    let mut schema = schema(&[(RECORD, None)]);
    let [client, core, hello] = ["client", "core", "hello"].map(|name| schema.whole[name].clone());
    let mut checked = BTreeSet::new();
    let mut check = |of: &Value, sent: Vec<u8>, strict: bool, read: &dyn Fn(&[u8]) -> bool| {
        let value: Value = serde_json::from_slice(&sent).unwrap();
        schema.places.clear();
        schema.fits(of, &value).unwrap();
        for (place, _) in std::mem::take(&mut schema.places).into_iter().filter(|(_, named)| checked.insert(named.clone())) {
            let changed = |change: &dyn Fn(&mut Value)| {
                let mut new = value.clone();
                change(at(&mut new, &place));
                (read(&write(&new)), new)
            };
            let (taken, new) = changed(&|record| record["no_such_field"] = 1.into());
            assert!(!strict || !taken, "a field nobody knows: {new}");
            let (taken, new) = changed(&|record| *record = record.as_object().unwrap().values().cloned().collect());
            assert!(!taken, "an array for a record: {new}");
        }
    };
    let asked = commands.into_iter().map(|command| ClientMessage::Command(Request { id: sample_of(1), command }));
    asked.chain(made(400 * many)).for_each(|message: ClientMessage| check(&client, write(&message), true, &|sent| read_client(sent).is_ok()));
    made::<FirstWords>(300).for_each(|words| check(&hello, write(&words), true, &|sent| json::parse::<FirstWords>(sent).is_ok()));
    made::<CoreMessage>(400 * many).for_each(|message| check(&core, write(&message), false, &|sent| matches!(read_core(sent), Ok(FromCore::Message(_)))));
    let replied = json!({ "$ref": "#/$defs/Replied" });
    replies.iter().for_each(|reply| check(&replied, write(reply), false, &|sent| json::parse::<Replied>(sent).is_ok()));
    assert!(checked.len() > 900, "{}", checked.len());
}

/// Whatever can end a document's last view takes the user's decisions, each for the revision they saw (§3.2).
#[test]
fn what_ends_a_document_names_what_was_agreed() {
    let schema = schema(&[]);
    let takes = |name: &&CommandName| {
        let arguments = name_in(&schema.whole["commands"][name.as_str()]["arguments"]).unwrap();
        schema.whole["$defs"][arguments]["properties"]["unsaved"].to_string().contains("#/$defs/DocDecision")
    };
    let taking: Vec<_> = CommandName::ALL.iter().filter(|name| takes(name)).map(|name| name.as_str()).collect();
    assert_eq!(taking, ["worktree.remove", "session.close", "tab.close", "quit", "update.install", "file.open"]);
}

/// What a script prints that is given `lines`.
fn javascript(script: &str, lines: String) -> String {
    let start = |program| Program::new(program).args(["-e", script]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn();
    let mut running = start("node").or_else(|_| start("bun")).expect("node, or devbox's bun");
    let mut to = running.stdin.take().unwrap();
    let writer = std::thread::spawn(move || to.write_all(lines.as_bytes()).unwrap());
    let out = running.wait_with_output().unwrap();
    writer.join().unwrap();
    String::from_utf8(out.stdout).unwrap()
}

/// A document is saved when its file has the very revision there is now. Both sides say so alike.
#[test]
fn a_document_is_unsaved_unless_its_file_has_this_revision() {
    let (rule, _) = include_str!("../../../schema/v2/protocol.gen.ts").split_once("export const unsaved = ").unwrap().1.split_once('\n').unwrap();
    let (_, rule) = rule.split_once("=> ").unwrap();
    let count = |n| Count::new(n).unwrap();
    let cases = [(4, Some(4), false), (4, Some(3), true), (4, None, true), (0, Some(0), false), (0, None, true)];
    for (rev, saved, is) in cases {
        assert_eq!(unsaved(count(rev), saved.map(count)), is, "{rev} {saved:?}");
    }
    let docs = json!(cases.map(|(rev, saved, _)| saved.map_or(json!({ "rev": rev }), |saved| json!({ "rev": rev, "saved": saved }))));
    let said = javascript(&format!("console.log(JSON.stringify(JSON.parse(require('fs').readFileSync(0, 'utf8')).map((doc) => {})))", rule.trim_end_matches(';')), docs.to_string());
    assert_eq!(serde_json::from_str::<Value>(&said).unwrap(), json!(cases.map(|(.., is)| is)));
}

/// `JSON.parse` keeps every number we send. What somebody else wrote is a number of JavaScript's afterwards, whatever
/// it was, and the same one for whoever reads it there.
#[test]
fn javascript_changes_nothing() {
    let text = |bytes: Vec<u8>| String::from_utf8(bytes).unwrap();
    let sent: Vec<String> = made::<ClientMessage>(1_500).map(|message| text(write(&message))).chain(made::<CoreMessage>(1_500).map(|message| text(write(&message)))).collect();
    let script = "for (const line of require('fs').readFileSync(0, 'utf8').split('\\n')) console.log(JSON.stringify(JSON.parse(line)))";
    let out = javascript(script, sent.join("\n"));
    // (the one number in somebody else's JSON that isn't exact there, and only that one: `sample`)
    let back = out.replace("18446744073709552000", "18446744073709551617");
    assert_eq!(back.lines().count(), sent.len());
    for (sent, back) in sent.iter().zip(back.lines()) {
        let same = match read_client(sent.as_bytes()) {
            Ok(message) => read_client(back.as_bytes()) == Ok(message),
            Err(_) => read_core(sent.as_bytes()) == read_core(back.as_bytes()) && read_core(back.as_bytes()).is_ok(),
        };
        assert!(same, "{sent}\n{back}");
    }
    assert!(sent.iter().any(|line| line.contains("18446744073709551617")) && sent.iter().any(|line| line.contains("0.1")), "numbers that aren't exact were sent");
    assert!(sent.iter().any(|line| line.contains(":9007199254740991")) && sent.iter().any(|line| line.contains("\"9999999999999999999\"")), "the largest ones were sent");
}
