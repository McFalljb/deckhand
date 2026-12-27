//! `catalogue::replies` as constants, made of the schema. Constants, and not a trait that `wire!` writes: what became of a
//! request holds the reply of any command, itself included, and a circle of a trait's constants doesn't compile.

use std::{collections::BTreeSet, fmt::Write as _};

use serde_json::{Map, Value};

use super::schema;
use crate::command::CommandName;

/// Texts that aren't somebody else's, by type and field. Whoever adds one says that no other's word can be in it.
const WRITTEN_BY: &[(&str, &str)] = &[
    // Where a list goes on.
    ("MemoryOpenReply.after", "Deckhand"),
    ("MemorySearchReply.after", "Deckhand"),
    ("StateGetReply.after", "Deckhand"),
    // What Deckhand says of itself, or found out.
    ("AgentSendReply.waits", "Deckhand"),
    ("DocStateReply.indent", "Deckhand"),
    ("HarnessRow.can", "Deckhand"),
    ("HarnessRow.isolation_note", "Deckhand"),
    ("HelpRow.about", "Deckhand"),
    ("HelpRow.arguments", "Deckhand"),
    ("HelpRow.example", "Deckhand"),
    ("HelpRow.reply", "Deckhand"),
    ("MemorySearchReply.so_far", "Deckhand"),
    ("ToolRow.next_step", "Deckhand"),
    // What they answered, and what they noted on a page. (What they chose is theirs, and the words of it are the agent's.)
    ("AnswerNews.text", "User"),
    ("AskUserReply.text", "User"),
    ("CommentRow.text", "User"),
    ("ItemAnswered.text", "User"),
];

/// Ids whose names don't end in `Id`.
const IDS: &[&str] = &["MemoryRef", "NoteRef", "Serial", "Sha256"];

struct Table<'a> {
    types: &'a Map<String, Value>,
    /// Of the types: which are written, and which still have to be.
    found: BTreeSet<String>,
    left: Vec<String>,
    /// Which of `WRITTEN_BY` a text was found for.
    said: BTreeSet<&'static str>,
}

/// # Panics
/// If the schema has a form that isn't here, or one that can't be read back by its fields, or if `WRITTEN_BY` names what isn't
/// there.
pub fn table() -> String {
    let schema = schema::whole();
    let mut table = Table { types: schema["$defs"].as_object().expect("it has types"), found: BTreeSet::new(), left: vec![], said: BTreeSet::new() };
    let commands = CommandName::ALL.iter().map(|command| format!("    {}, // {command}\n", table.is(&schema["commands"][command.as_str()]["reply"], ""))).collect::<String>();
    table.named("Refusal");
    let mut types = vec![];
    while let Some(name) = table.left.pop() {
        types.push(format!("pub static {name}: Is = {};\n", table.what(&table.types[&name], &name)));
    }
    types.sort();
    let gone: Vec<_> = WRITTEN_BY.iter().filter(|(place, _)| !table.said.contains(place)).collect();
    assert!(gone.is_empty(), "no reply has these texts: {gone:?}");
    format!(
        "// Made by deckhand-gen from crates/deckhand-protocol. Don't edit. (`catalogue::replies` says what it means.)\n\n/// In the order of the commands.\npub static REPLIES: &[&Is] = &[\n{commands}];\n\n{}",
        types.concat()
    )
}

impl Table<'_> {
    /// A reference to what this is. `at`: the type and field that it stands in.
    fn is(&mut self, schema: &Value, at: &str) -> String {
        if let Some(name) = schema["$ref"].as_str().map(|to| to.trim_start_matches("#/$defs/").to_string()) {
            let types = self.types;
            let of = &types[&name];
            let has = |key: &str| of.get(key).is_some();
            return match name.as_str() {
                "Wall" => "&Moment".into(),
                "Secret" => "&Secret".into(),
                "Replied" => "&Replied".into(),
                // (a type of its own for another one)
                _ if has("$ref") => self.is(of, at),
                _ if name.ends_with("Id") || IDS.contains(&name.as_str()) => format!("&Ident({:?})", kind_of_id(&name, of)),
                _ if of["type"] == "string" && !has("enum") => self.text(at),
                _ if ["type", "oneOf", "anyOf", "enum"].iter().all(|key| !has(key)) => self.json(at),
                _ if is_choice(of) => "&Choice".into(),
                _ if of["type"] == "integer" => "&Number".into(),
                _ => self.named(&name),
            };
        }
        format!("&{}", self.what(schema, at))
    }
    fn named(&mut self, name: &str) -> String {
        if self.found.insert(name.into()) {
            self.left.push(name.into());
        }
        format!("&{name}")
    }
    fn by(&mut self, at: &str) -> &'static str {
        let said = WRITTEN_BY.iter().find(|(place, _)| *place == at);
        self.said.extend(said.map(|(place, _)| *place));
        said.map_or("Others", |(_, by)| *by)
    }
    fn text(&mut self, at: &str) -> String {
        format!("&Text({})", self.by(at))
    }
    fn json(&mut self, at: &str) -> String {
        format!("&Json({})", self.by(at))
    }

    fn what(&mut self, schema: &Value, at: &str) -> String {
        if is_choice(schema) {
            return "Choice".into();
        }
        if let Some(several) = schema["oneOf"].as_array().or(schema["anyOf"].as_array()) {
            let is = self.one_of(several, at);
            if schema["properties"].is_null() {
                return is;
            }
            // (what each of them has, whichever it is)
            let all = self.record(&[schema], at);
            let (all, is) = all.strip_suffix("])").zip(is.strip_prefix("Record(&[")).unwrap_or_else(|| panic!("{at}: nobody knows which fields this has: {schema}"));
            return format!("{all}, {is}");
        }
        // (a field that can be left out can be `null` in the schema)
        let kind = schema["type"].as_array().map_or(&schema["type"], |kinds| kinds.iter().find(|kind| *kind != "null").expect("it has another"));
        match kind.as_str() {
            Some("null") => "Nothing".into(),
            Some("boolean") => "Truth".into(),
            Some("integer" | "number") => "Number".into(),
            Some("string") => self.text(at).split_off(1),
            Some("array") => format!("List({})", self.is(&schema["items"], at)),
            Some("object") if schema["additionalProperties"].is_object() => {
                let by = self.by(at);
                format!("Names({by}, {})", self.is(&schema["additionalProperties"], at))
            }
            Some("object") => self.record(&[schema], at),
            _ => panic!("{at}: no reply had a type like this before: {schema}"),
        }
    }
    fn one_of(&mut self, several: &[Value], at: &str) -> String {
        // A field that can be left out.
        if let [one, nothing] = several
            && nothing["type"] == "null"
        {
            return self.is(one, at).split_off(1);
        }
        // Whose field of the same name is another word in each.
        let tag = several[0]["properties"]
            .as_object()
            .and_then(|fields| fields.iter().find(|(name, _)| several.iter().all(|one| one["properties"][name]["const"].is_string())))
            .map(|(name, _)| name.clone());
        if let Some(tag) = tag {
            let mut kinds = String::new();
            for one in several {
                let is = if one.get("$ref").is_some() {
                    self.is(one, at)
                } else {
                    let mut others = one.clone();
                    others["properties"].as_object_mut().expect("it has the tag").remove(&tag);
                    format!("&{}", self.what(&others, at))
                };
                let _ = write!(kinds, "({}, {is}), ", one["properties"][&tag]["const"]);
            }
            return format!("Kinds({tag:?}, &[{}])", kinds.trim_end_matches(", "));
        }
        // Records that are told apart by which fields they have, as `Everything` is.
        let types = self.types;
        let looked_up: Vec<_> = several.iter().map(|one| one["$ref"].as_str().map_or(one, |to| &types[to.trim_start_matches("#/$defs/")])).collect();
        if looked_up.iter().all(|one| one["properties"].is_object()) {
            return self.record(&looked_up, at);
        }
        // (a word out of a list that grows: a later build has more of them)
        if is_choice(looked_up[0]) && looked_up[1..].iter().all(|one| one["type"] == "string") {
            return "Choice".into();
        }
        let kinds: BTreeSet<_> = looked_up.iter().map(|one| one["type"].as_str().unwrap_or_else(|| panic!("{at}: one of several has no type of JSON: {one}")).replace("integer", "number")).collect();
        assert_eq!(kinds.len(), several.len(), "{at}: JSON doesn't tell these apart, so nobody knows whose words they are");
        format!("Either(&[{}])", several.iter().map(|one| self.is(one, at)).collect::<Vec<_>>().join(", "))
    }
    /// The fields of these: of several only some are there.
    fn record(&mut self, several: &[&Value], at: &str) -> String {
        let name = at.split('.').next().unwrap_or(at);
        let mut fields: Vec<(&String, String)> = vec![];
        for one in several {
            for (field, is) in one["properties"].as_object().into_iter().flatten() {
                let needed = several.len() == 1 && one["required"].as_array().is_some_and(|needed| needed.iter().any(|needed| needed == field));
                let is = format!("{}({field:?}, {})", if needed { "must" } else { "may" }, self.is(is, &format!("{name}.{field}")));
                match fields.iter().find(|(there, _)| *there == field) {
                    Some((_, other)) => assert_eq!(*other, is, "{at}: `{field}` is in several of these, and only one can say whose words it has"),
                    None => fields.push((field, is)),
                }
            }
        }
        format!("Record(&[{}])", fields.into_iter().map(|(_, is)| is).collect::<Vec<_>>().join(", "))
    }
}

/// One of a few words.
fn is_choice(schema: &Value) -> bool {
    schema.get("enum").is_some() || schema["const"].is_string() || schema["oneOf"].as_array().is_some_and(|several| several.iter().all(is_choice))
}

/// `tab` of a `TabId`, which begins with `tab_`. Empty for one that anything can begin.
fn kind_of_id(name: &str, of: &Value) -> String {
    let says = of["pattern"].as_str().and_then(|pattern| pattern[1..].split_once('_')).is_some_and(|(begin, _)| !begin.is_empty() && begin.bytes().all(|b| b.is_ascii_lowercase()));
    let Some(name) = name.strip_suffix("Id").filter(|_| says) else { return String::new() };
    name.chars().enumerate().flat_map(|(i, c)| (i > 0 && c.is_uppercase()).then_some('_').into_iter().chain(c.to_lowercase())).collect()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// Whoever shows a reply takes a field by its name alone, and would take the words of one alternative for the other's.
    #[test]
    fn what_can_be_two_things_says_which() {
        let types = json!({ "TabId": { "type": "string", "pattern": "^tab_" }, "Line": { "type": "string" } });
        let of = |one: Value, other: Value| {
            let types = types.as_object().unwrap().clone();
            std::panic::catch_unwind(move || {
                let mut table = Table { types: &types, found: BTreeSet::new(), left: vec![], said: BTreeSet::new() };
                table.what(&json!({ "anyOf": [one, other] }), "Made.up")
            })
            .map_err(|why| why.downcast_ref::<String>().cloned().unwrap_or_default())
        };
        let record = |name: &str, of: &str| json!({ "type": "object", "properties": { name: { "$ref": format!("#/$defs/{of}") } } });
        assert_eq!(of(record("a", "Line"), record("b", "TabId")).unwrap(), r#"Record(&[may("a", &Text(Others)), may("b", &Ident("tab"))])"#);
        assert_eq!(of(record("a", "Line"), record("a", "Line")).unwrap(), r#"Record(&[may("a", &Text(Others))])"#);
        assert!(of(record("a", "Line"), record("a", "TabId")).unwrap_err().contains("Made.up: `a` is in several of these"));
        assert_eq!(of(json!({ "type": "string" }), json!({ "type": "integer" })).unwrap(), "Either(&[&Text(Others), &Number])");
        let types = types.as_object().unwrap();
        let both = json!({ "type": "object", "required": ["tab"], "properties": { "tab": { "$ref": "#/$defs/TabId" } }, "oneOf": [record("a", "Line"), record("b", "Line")] });
        let is = Table { types, found: BTreeSet::new(), left: vec![], said: BTreeSet::new() }.what(&both, "Made.up");
        assert_eq!(is, r#"Record(&[must("tab", &Ident("tab")), may("a", &Text(Others)), may("b", &Text(Others))])"#);
        for (one, other) in [(json!({ "type": "string" }), json!({ "$ref": "#/$defs/TabId" })), (json!({ "type": "number" }), json!({ "type": "integer" }))] {
            assert!(of(one, other).unwrap_err().contains("Made.up: JSON doesn't tell these apart"));
        }
    }
}
