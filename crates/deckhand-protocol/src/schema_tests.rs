//! What is generated is what is sent: everything we write fits the committed schema, everything the schema
//! describes is read, and JavaScript gives every message back as it was. (That the committed schema is what the
//! types make is asked in `tests/generated.rs`. So these need no `export`, which doubles the time to build.)

use std::{
    collections::BTreeMap,
    io::Write as _,
    process::{Command as Program, Stdio},
};

use serde_json::{Map, Value, json};

use crate::{
    hello::{FirstMessage, FirstWords, read_hello},
    message::{ClientMessage, CoreMessage, read_client, read_core, write},
    sample::{Sample, Source},
    version::PROTOCOL,
};

struct Schema {
    whole: std::rc::Rc<Value>,
    /// For a text with a pattern, and a type with a rule that no schema can say: one that was sent.
    seen: BTreeMap<String, Value>,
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
            if let Err(why) = self.fits(&whole["$defs"][name], value) {
                return Err(format!("{name}: {why}"));
            }
            self.seen.insert(name.into(), value.clone());
        }
        if let Some(choices) = choices(of) {
            let tries: Vec<_> = choices.iter().map(|one| self.fits(one, value)).collect();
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
        for item in value.as_array().into_iter().flatten().filter(|_| of["items"].is_object()) {
            self.fits(&of["items"], item)?;
        }
        if let Some(fields) = value.as_object() {
            if let Some(missing) = of["required"].as_array().into_iter().flatten().find(|name| !fields.contains_key(name.as_str().unwrap())) {
                return Err(format!("{value} is without {missing}"));
            }
            for (name, value) in fields {
                match (of["properties"].get(name), &of["additionalProperties"]) {
                    (Some(field), _) => self.fits(field, value)?,
                    (None, Value::Bool(false)) => return Err(format!("{name:?} isn't a field")),
                    (None, every) if every.is_object() => self.fits(every, value)?,
                    _ => {}
                }
            }
        }
        Ok(())
    }

    /// A value that the schema describes. `turn` chooses among several, and whether optional fields are there.
    fn example(&self, of: &Value, turn: usize, depth: usize) -> Value {
        let mut made = Value::Null;
        if let Some(name) = name_in(of) {
            const RULES: [&str; 5] = ["Grid", "ServiceSpec", "AppCall", "DocImage", "Refusal"];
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

    /// Of each message there is, and of each kind of the thing in it, some examples.
    fn examples(&self, of: &Value) -> Vec<Value> {
        let mut of = of;
        while let Some(name) = name_in(of) {
            of = &self.whole["$defs"][name];
        }
        choices(of).unwrap().iter().flat_map(|message| (0..900).map(|turn| self.example(message, turn, 0))).collect()
    }
}

fn schema() -> Schema {
    Schema { whole: serde_json::from_str::<Value>(include_str!("../../../schema/v2/protocol.schema.json")).unwrap().into(), seen: BTreeMap::new() }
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

#[test]
fn what_is_sent_is_what_is_generated() {
    let mut schema = schema();
    let part = |schema: &Schema, name: &str| schema.whole[name].clone();
    let (hello, client, core) = (part(&schema, "hello"), part(&schema, "client"), part(&schema, "core"));
    let mut fits = |of: &Value, bytes: Vec<u8>| {
        let value: Value = serde_json::from_slice(&bytes).unwrap();
        schema.fits(of, &value).unwrap_or_else(|why| panic!("{why}\n{value}"));
    };
    made::<FirstWords>(2000).for_each(|words| fits(&hello, write(&words)));
    made::<ClientMessage>(12_000).for_each(|message| fits(&client, write(&message)));
    made::<CoreMessage>(12_000).for_each(|message| fits(&core, write(&message)));

    // and back
    for mut example in schema.examples(&hello) {
        example["protocol"] = json!(PROTOCOL);
        assert!(matches!(read_hello(&write(&example)), FirstMessage::Hello { .. }), "{:?}\n{example}", read_hello(&write(&example)));
    }
    let mut commands = std::collections::BTreeSet::new();
    for example in schema.examples(&client) {
        commands.extend(example["command"]["type"].as_str().map(String::from));
        read_client(&write(&example)).unwrap_or_else(|why| panic!("{why:?}\n{example}"));
    }
    assert_eq!(commands.len(), crate::command::CommandName::ALL.len(), "each was there");
    for example in schema.examples(&core) {
        assert!(matches!(read_core(&write(&example)), Ok(Some(_))), "{:?}\n{example}", read_core(&write(&example)));
    }
}

/// `JSON.parse` keeps every number we send. What an app says to another isn't ours, so it can have others.
#[test]
fn javascript_changes_nothing() {
    let ours = |bytes: Vec<u8>| String::from_utf8(bytes).unwrap().replace("18446744073709551617", "1");
    let sent: Vec<String> = made::<ClientMessage>(4000).map(|message| ours(write(&message))).chain(made::<CoreMessage>(4000).map(|message| ours(write(&message)))).collect();
    let script = "for (const line of require('fs').readFileSync(0, 'utf8').split('\\n')) console.log(JSON.stringify(JSON.parse(line)))";
    let start = |program| Program::new(program).args(["-e", script]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn();
    let mut javascript = start("node").or_else(|_| start("bun")).expect("node, or devbox's bun");
    let (mut to, lines) = (javascript.stdin.take().unwrap(), sent.join("\n"));
    let writer = std::thread::spawn(move || to.write_all(lines.as_bytes()).unwrap());
    let out = javascript.wait_with_output().unwrap();
    writer.join().unwrap();
    let back = String::from_utf8(out.stdout).unwrap();
    assert_eq!(back.lines().count(), sent.len());
    for (sent, back) in sent.iter().zip(back.lines()) {
        let same = match read_client(sent.as_bytes()) {
            Ok(message) => read_client(back.as_bytes()) == Ok(message),
            Err(_) => read_core(sent.as_bytes()) == read_core(back.as_bytes()) && read_core(back.as_bytes()).is_ok(),
        };
        assert!(same, "{sent}\n{back}");
    }
    assert!(sent.iter().any(|line| line.contains(":9007199254740991")) && sent.iter().any(|line| line.contains("\"18446744073709551615\"")), "the largest ones were sent");
}
