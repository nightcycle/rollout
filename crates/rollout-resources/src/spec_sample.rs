//! A sample response built from the pinned spec's schema, for tests that need a body shaped as
//! Roblox's document says and not as the test thought of it: every property the schema lists is
//! there, an enum takes its first value, and a map has one member.

use rbx_web::spec::Spec;
use serde_json::{Map, Value, json};

/// The deepest schema the walk follows.
const DEPTH: usize = 12;

/// A body for the 200 response of `operation`, with every map holding one member named `key`.
pub(crate) fn response(spec: &Spec, operation: &str, key: &str) -> Value {
    let found = spec.operation(operation).and_then(|op| {
        let transport = op.transports.first()?;
        let raw = spec.pointer(&transport.pointer)?;
        let response = spec.resolve(raw.get("responses")?.get("200")?);
        let media = response.get("content")?.as_object()?.values().next()?;
        media.get("schema")
    });
    match found {
        Some(schema) => build(spec, schema, key, 0, &mut Vec::new()),
        None => Value::Null,
    }
}

fn build<'a>(
    spec: &'a Spec,
    schema: &'a Value,
    key: &str,
    depth: usize,
    ancestors: &mut Vec<&'a Value>,
) -> Value {
    let schema = spec.resolve(schema);
    if depth > DEPTH || ancestors.iter().any(|a| std::ptr::eq(*a, schema)) {
        return Value::Null;
    }
    if let Some(first) = schema
        .get("enum")
        .and_then(Value::as_array)
        .and_then(|values| values.first())
    {
        return first.clone();
    }
    ancestors.push(schema);
    let mut object = Map::new();
    let mut is_object = false;
    if let Some(parts) = schema.get("allOf").and_then(Value::as_array) {
        for part in parts {
            if let Value::Object(members) = build(spec, part, key, depth + 1, ancestors) {
                is_object = true;
                object.extend(members);
            }
        }
    }
    if let Some(properties) = schema.get("properties").and_then(Value::as_object) {
        is_object = true;
        for (name, child) in properties {
            object.insert(name.clone(), build(spec, child, key, depth + 1, ancestors));
        }
    }
    let value = if is_object {
        Value::Object(object)
    } else if let Some(values) = schema.get("additionalProperties").filter(|v| v.is_object()) {
        let mut map = Map::new();
        map.insert(
            key.to_owned(),
            build(spec, values, key, depth + 1, ancestors),
        );
        Value::Object(map)
    } else if let Some(items) = schema.get("items") {
        Value::Array(vec![build(spec, items, key, depth + 1, ancestors)])
    } else {
        match schema.get("type").and_then(Value::as_str) {
            Some("integer") => json!(7),
            Some("number") => json!(2.5),
            Some("boolean") => json!(true),
            Some("object") => json!({}),
            Some("string") if schema.get("format").and_then(Value::as_str) == Some("date-time") => {
                json!("2026-12-01T00:00:00Z")
            }
            Some("string") => json!("sample"),
            _ => Value::Null,
        }
    };
    ancestors.pop();
    value
}

#[test]
fn a_sample_has_every_field_of_the_schema_and_one_member_of_each_map() {
    let spec = Spec::embedded().unwrap();
    let body = response(
        &spec,
        "GET apis/matchmaking-api/v1/matchmaking/scoring-configurations/{universeId}",
        "skill",
    );
    let signal = &body["scoringConfigurations"][0]["customSignals"]["skill"];
    assert_eq!(signal["customSignalType"], "Invalid");
    assert_eq!(signal["weight"], 2.5);
    assert_eq!(signal["name"], "sample");
    assert_eq!(
        signal["serverNumericalSignalConfiguration"]["playerAttribute"]["id"],
        "sample"
    );
    assert_eq!(
        signal["playerNumericalSignalConfiguration"]["aggregation"]["aggregationFunction"],
        "Invalid"
    );
    assert_eq!(
        body["scoringConfigurations"][0]["customSignals"]
            .as_object()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        body["scoringConfigurations"][0]["createdTime"],
        "2026-12-01T00:00:00Z"
    );
}
