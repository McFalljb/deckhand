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
