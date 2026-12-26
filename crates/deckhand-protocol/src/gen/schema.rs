//! The JSON schema of every message, with the commands, the error codes and the limits beside it.

use schemars::{JsonSchema, SchemaGenerator, generate::SchemaSettings};
use serde_json::{Map, Value, json};

use crate::{
    command::{CommandArgs, EachCommand, each_command},
    error::ErrorCode,
    hello::FirstWords,
    limits,
    message::{ClientMessage, CoreMessage},
    plugin::{PluginManifest, ServiceSpec},
    version::PROTOCOL,
};

struct Commands<'g> {
    types: &'g mut SchemaGenerator,
    found: Map<String, Value>,
}
impl EachCommand for Commands<'_> {
    fn visit<C: CommandArgs>(&mut self) {
        let command = json!({ "about": C::NAME.about(), "arguments": reference::<C>(self.types), "reply": reference::<C::Reply>(self.types) });
        self.found.insert(C::NAME.as_str().into(), command);
    }
}

fn reference<T: JsonSchema>(types: &mut SchemaGenerator) -> Value {
    types.subschema_for::<T>().to_value()
}

pub fn protocol() -> String {
    serde_json::to_string_pretty(&whole()).expect("a schema is JSON") + "\n"
}

/// What `help` shows of a command: the schemas of its arguments and its reply, each with the definitions that it uses. A line
/// for each command, compact, so that the core finds one and passes it on without reading any.
pub fn alone() -> String {
    let whole = whole();
    let alone = |schema: &Value| {
        let (mut used, mut left) = (Map::new(), uses(schema));
        while let Some(name) = left.pop() {
            if !used.contains_key(name) {
                left.extend(uses(&whole["$defs"][name]));
                used.insert(name.into(), whole["$defs"][name].clone());
            }
        }
        let mut schema = schema.clone();
        schema["$defs"] = used.into();
        schema
    };
    let commands = whole["commands"].as_object().expect("they are by their names");
    let lines = commands.iter().map(|(name, it)| format!("{}: {}", json!(name), json!({ "arguments": alone(&it["arguments"]), "reply": alone(&it["reply"]) })));
    format!("{{\n{}\n}}\n", lines.collect::<Vec<_>>().join(",\n"))
}
/// The definitions that a schema names.
fn uses(schema: &Value) -> Vec<&str> {
    match schema {
        Value::Object(fields) => fields.iter().flat_map(|(key, it)| if key == "$ref" { it.as_str().and_then(|to| to.strip_prefix("#/$defs/")).into_iter().collect() } else { uses(it) }).collect(),
        Value::Array(all) => all.iter().flat_map(uses).collect(),
        _ => vec![],
    }
}

pub fn whole() -> Value {
    let mut types = SchemaSettings::draft2020_12().into_generator();
    let mut commands = Commands { types: &mut types, found: Map::new() };
    each_command(&mut commands);
    let commands = commands.found;
    let errors: Map<String, Value> = (ErrorCode::ALL.iter())
        .map(|code| {
            let next = code.next_step();
            (code.as_str().into(), json!({ "then": next.then, "say": next.say, "commands": next.commands() }))
        })
        .collect();
    json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "$comment": "Made by deckhand-gen from crates/deckhand-protocol. Don't edit.",
        "title": "What Deckhand and its clients say to each other",
        "protocol": PROTOCOL,
        "hello": reference::<FirstWords>(&mut types),
        "client": reference::<ClientMessage>(&mut types),
        "core": reference::<CoreMessage>(&mut types),
        "plugin.toml": reference::<PluginManifest>(&mut types),
        "service.toml": reference::<ServiceSpec>(&mut types),
        "commands": commands,
        "errors": errors,
        "limits": {
            "frame_bytes": limits::FRAME_BYTES_MAX,
            "hello_bytes": limits::HELLO_BYTES_MAX,
            "chunk_bytes": limits::CHUNK_BYTES_MAX,
            "text_bytes": limits::TEXT_BYTES_MAX,
            "line_chars": limits::LINE_CHARS_MAX,
            "message_bytes": limits::CLIENT_BYTES_MAX,
            "message_depth": limits::CLIENT_JSON.depth,
            "message_keys": limits::CLIENT_JSON.keys,
            "json_bytes": limits::JSON_BYTES_MAX,
            "json_depth": limits::JSON.depth,
            "json_keys": limits::JSON.keys,
            "doc_edit_ops": limits::DOC_OPS_MAX,
            "doc_edit_bytes": limits::DOC_EDIT_BYTES_MAX,
            "doc_bytes": limits::DOC_BYTES_MAX,
            "image_bytes": limits::IMAGE_BYTES_MAX,
            "image_source_bytes": limits::IMAGE_SOURCE_BYTES_MAX,
            "views_bytes": limits::VIEWS_BYTES_MAX,
            "app_params_bytes": limits::APP_PARAMS_BYTES_MAX,
            "app_line_bytes": limits::APP_LINE_BYTES_MAX,
            "columns": limits::COLUMNS_MAX,
            "rows": limits::ROWS_MAX,
        },
        "$defs": types.take_definitions(true),
    })
}
