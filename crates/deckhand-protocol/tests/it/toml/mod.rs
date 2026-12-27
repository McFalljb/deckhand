//! TOML files as the JSON that serde reads.

use serde_json::Value as Json;
use toml_edit::{DocumentMut, Item, TableLike, Value};

pub fn read(text: &str) -> Result<Json, String> {
    Ok(table(text.parse::<DocumentMut>().map_err(|why| why.to_string())?.as_table()))
}

fn table(from: &dyn TableLike) -> Json {
    from.iter().map(|(key, item)| (key.to_string(), of(item))).collect()
}

fn of(item: &Item) -> Json {
    match item {
        Item::Value(value) => value_of(value),
        Item::Table(inside) => table(inside),
        Item::ArrayOfTables(tables) => tables.iter().map(|inside| table(inside)).collect(),
        Item::None => Json::Null,
    }
}

fn value_of(value: &Value) -> Json {
    match value {
        Value::String(text) => text.value().as_str().into(),
        Value::Integer(n) => (*n.value()).into(),
        Value::Float(n) => (*n.value()).into(),
        Value::Boolean(is) => (*is.value()).into(),
        Value::Datetime(at) => at.value().to_string().into(),
        Value::Array(items) => items.iter().map(value_of).collect(),
        Value::InlineTable(inside) => table(inside),
    }
}
