//! One command of each name, made from the schema that clients read. So a new command is in the matrix by itself, and one that
//! can't be made is named.

use std::collections::BTreeMap;

use deckhand_protocol::command::{Command, CommandName};
use serde_json::{Map, Value, json};

/// With nothing in it that needn't be, and about things of this machine.
pub fn one_of_each() -> BTreeMap<CommandName, Command> {
    let schema: Value = serde_json::from_str(include_str!("../../../../../schema/v2/protocol.schema.json")).expect("JSON");
    let made = |name: &CommandName| {
        let mut it = a(&schema["commands"][name.as_str()]["arguments"], &schema["$defs"]);
        it["type"] = json!(name);
        for (_, field, value) in MORE.iter().filter(|(of, ..)| of == name) {
            it[*field] = serde_json::from_str(value).expect("JSON");
        }
        serde_json::from_value::<Command>(it.clone()).map(|command| (*name, command)).map_err(|why| format!("{name}: {why} in {it}"))
    };
    let (all, not): (Vec<_>, Vec<_>) = CommandName::ALL.iter().map(made).partition(Result::is_ok);
    let not: Vec<_> = not.into_iter().filter_map(Result::err).collect();
    assert!(not.is_empty(), "these have no case in the matrix. Say in `MORE` what they need:\n{}", not.join("\n"));
    all.into_iter().flatten().collect()
}
/// What a command needs that the schema can't say.
const MORE: &[(CommandName, &str, &str)] = &[
    (CommandName::SkillWrite, "scope", r#"{"all":true}"#),
    (CommandName::SkillScope, "scope", r#"{"all":true}"#),
    (CommandName::SkillAdopt, "scope", r#"{"all":true}"#),
    (CommandName::AgentProfileCreate, "fields", r#"{"harnesses":{"all":true}}"#),
    (CommandName::PluginStyleClear, "which", r#"{"all":true}"#),
];
fn a(schema: &Value, all: &Value) -> Value {
    let first = |of: &str| schema[of].as_array().map(|all| &all[0]);
    if let Some(name) = schema["$ref"].as_str() {
        return a(&all[name.rsplit('/').next().expect("a name")], all);
    }
    if let Some(it) = schema.get("const").or(first("enum")) {
        return it.clone();
    }
    if let Some(one) = first("oneOf").or(first("anyOf")) {
        return a(one, all);
    }
    match schema["type"].as_str().or(schema["type"][0].as_str()) {
        Some("object") => {
            let needed = schema["required"].as_array().into_iter().flatten().filter_map(Value::as_str);
            Value::Object(needed.map(|field| (field.into(), a(&schema["properties"][field], all))).collect::<Map<_, _>>())
        }
        Some("array") => (0..schema["minItems"].as_u64().unwrap_or(0)).map(|_| a(&schema["items"], all)).collect(),
        Some("string") => text(schema["pattern"].as_str().unwrap_or("")).into(),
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
        it if it.starts_with("(note|") => "note_x".into(),
        it if it.starts_with("note_[^#]") => "note_x#11111111".into(),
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
