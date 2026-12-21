//! Derive provider schemas from the response models while leaving their
//! deserializers free to accept omissions in fallback replies.

use std::collections::BTreeSet;

use schemars::generate::SchemaSettings;
use schemars::transform::{RecursiveTransform, Transform};
use schemars::{JsonSchema, Schema};
use serde_json::{json, Value};

pub(crate) fn schema_value<T: JsonSchema>() -> Value {
    let mut schema = SchemaSettings::draft2020_12()
        .with(|settings| {
            settings.inline_subschemas = true;
            settings.meta_schema = None;
        })
        .into_generator()
        .into_root_schema_for::<T>();
    RecursiveTransform(make_strict).transform(&mut schema);
    schema.to_value()
}

fn make_strict(schema: &mut Schema) {
    schema.remove("title");
    schema.remove("default");
    // Rust integer widths and float precision are implementation details.
    if matches!(schema.get("format").and_then(Value::as_str), Some(format)
        if format.starts_with("int") || format.starts_with("uint") || format == "float" || format == "double")
    {
        schema.remove("format");
    }
    if schema.get("description").and_then(Value::as_str) == Some("") {
        schema.remove("description");
    }
    if let Some(properties) = schema.get("properties").and_then(Value::as_object) {
        let required = json!(properties.keys().collect::<Vec<_>>());
        schema.insert("required".into(), required);
        schema.insert("additionalProperties".into(), false.into());
    }

    // Strict providers accept anyOf for tagged variants. A unique tag makes
    // its alternatives mutually exclusive, so this is equivalent to oneOf.
    if let Some(branches) = schema.get("oneOf").and_then(Value::as_array) {
        let tags = branches
            .iter()
            .filter_map(|branch| branch.pointer("/properties/type/const")?.as_str())
            .collect::<BTreeSet<_>>();
        if tags.len() == branches.len() {
            if let Some(branches) = schema.remove("oneOf") {
                schema.insert("anyOf".into(), branches);
            }
        }
    }
    if let Some(value) = schema.remove("const") {
        schema.insert("enum".into(), json!([value]));
    }
}
