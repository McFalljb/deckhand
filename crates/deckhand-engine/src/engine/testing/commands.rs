//! One command of each name, made from the schema that clients read. So a new command is in the matrix by itself, and one that
//! can't be made is named.

use std::collections::BTreeMap;

use deckhand_protocol::command::{Command, CommandName};
use serde_json::{Map, Value, json};

/// With nothing in it that needn't be, and about things of this machine.
pub fn one_of_each() -> BTreeMap<CommandName, Command> {
    each("")
}
const FAR: &str = "@0707070707070707";
fn is_far(value: &Value) -> bool {
    value.to_string().contains(FAR)
}
/// The same about things of another machine, in every field that can name one.
pub fn one_of_each_elsewhere() -> BTreeMap<CommandName, Command> {
    each(FAR)
}
/// `of`: what is added to each id.
fn each(of: &str) -> BTreeMap<CommandName, Command> {
    let schema: Value = serde_json::from_str(include_str!("../../../../../schema/v2/protocol.schema.json")).expect("JSON");
    let made = |name: &CommandName| {
        let mut it = a(&schema["commands"][name.as_str()]["arguments"], &schema["$defs"], of);
        it["type"] = json!(name);
        for (_, field, value) in MORE.iter().filter(|(of, ..)| of == name) {
            it[*field] = serde_json::from_str(value).expect("JSON");
        }
        it.as_object_mut().expect("a command").retain(|_, value| !value.is_null());
        serde_json::from_value::<Command>(it.clone()).map(|command| (*name, command)).map_err(|why| format!("{name}: {why} in {it}"))
    };
    let (all, not): (Vec<_>, Vec<_>) = CommandName::ALL.iter().map(made).partition(Result::is_ok);
    let not: Vec<_> = not.into_iter().filter_map(Result::err).collect();
    assert!(not.is_empty(), "these have no case in the matrix. Say in `MORE` what they need:\n{}", not.join("\n"));
    all.into_iter().flatten().collect()
}
/// What a command needs that the schema can't say. `null`: that it can't be there with the rest.
const MORE: &[(CommandName, &str, &str)] = &[
    (CommandName::SkillWrite, "scope", r#"{"all":true}"#),
    (CommandName::SkillScope, "scope", r#"{"all":true}"#),
    (CommandName::SkillAdopt, "scope", r#"{"all":true}"#),
    (CommandName::AgentProfileCreate, "fields", r#"{"harnesses":{"all":true}}"#),
    (CommandName::PluginStyleClear, "which", r#"{"all":true}"#),
    (CommandName::SkillGraduate, "version", "1"),
    (CommandName::PluginPropose, "files", r#"{"plugin.toml":"x"}"#),
    (CommandName::MemoryTimeline, "timeline", "null"),
    (CommandName::MemoryTimeline, "project", "null"),
    (CommandName::BrowserScroll, "dy", "1"),
    (CommandName::AppInput, "events", r#"[{"event":"key"}]"#),
];
fn a(schema: &Value, all: &Value, of: &str) -> Value {
    if let Some(name) = schema["$ref"].as_str() {
        return a(&all[name.rsplit('/').next().expect("a name")], all, of);
    }
    if let Some(it) = schema.get("const").or(schema["enum"].get(0)) {
        return it.clone();
    }
    if let Some(ways) = schema["oneOf"].as_array().or(schema["anyOf"].as_array()) {
        let mut ways = ways.iter().map(|way| a(way, all, of));
        let first = ways.next().expect("one of them");
        return if of.is_empty() || is_far(&first) { first } else { ways.find(is_far).unwrap_or(first) };
    }
    match schema["type"].as_str().or(schema["type"][0].as_str()) {
        Some("object") => {
            let needed = |field: &str| schema["required"].as_array().into_iter().flatten().any(|it| it == field);
            let fields = schema["properties"].as_object().into_iter().flatten();
            let made = fields.filter(|(field, _)| needed(field) || !of.is_empty()).map(|(field, it)| (field.clone(), a(it, all, of)));
            Value::Object(made.filter(|(field, it)| needed(field) || is_far(it)).collect::<Map<_, _>>())
        }
        Some("array") => {
            let least = schema["minItems"].as_u64().unwrap_or(0).max(u64::from(!of.is_empty() && is_far(&a(&schema["items"], all, of))));
            (0..least).map(|_| a(&schema["items"], all, of)).collect()
        }
        Some("string") => {
            let pattern = schema["pattern"].as_str().unwrap_or("");
            // (for a note and a timeline it doesn't say that they can be another machine's)
            (if pattern.contains('@') { text(pattern) + of } else { text(pattern).replace("_x", &format!("_x{of}")) }).into()
        }
        Some("integer" | "number") => json!(1),
        Some("boolean") => json!(true),
        _ => json!({}),
    }
}
/// Something that fits.
fn text(pattern: &str) -> String {
    match pattern.trim_start_matches('^') {
        "[0-9a-f]{16}$" => "1".repeat(16),
        "[0-9a-f]{64}$" => "1".repeat(64),
        it if it.starts_with("req_") => format!("req_{0}_{0}_1", "1".repeat(16)),
        it if it.starts_with("((agt|tab)") => "agt_1".into(),
        it if it.starts_with("((note|") => "note_x".into(),
        it if it.starts_with("note_[^#]") || it.starts_with("(note_[^#]") => "note_x#11111111".into(),
        "tl_[^#]+[.][0-9]+-[0-9]+#[0-9]+$" => "tl_x.0-1#1".into(),
        it if it.starts_with("/") => "/x".into(),
        it if it.contains(":[0-9]") => "127.0.0.1:7433".into(),
        it if it.starts_with("(0|") => "1".into(),
        // (`tab_1`, and `x` for a name)
        it => match it.split(['[', '(', '$']).next() {
            None | Some("") => "x".into(),
            Some(kind) => format!("{kind}1"),
        },
    }
}
