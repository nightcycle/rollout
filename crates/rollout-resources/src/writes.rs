//! The typed form of the write keys of a definition, and their parser ("Writes" in `docs/13`).

use serde_json::Value;

use crate::definition::{
    Obj, ParamValue, Parsed, PropertyDef, describe, invalid, join, parse_params, parse_read_ref,
    valid_pointer,
};
use crate::desired::normalize_desired;

/// How the body of a write call is built.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BodyKind {
    Json,
    Multipart,
    Raw,
    None,
}

/// One write call: `create`, or one entry of `update`.
#[derive(Debug, Clone, PartialEq)]
pub struct TargetDef {
    pub op: String,
    pub params: Vec<(String, ParamValue)>,
    pub body: BodyKind,
    /// The query parameter that lists the fields written (`json` bodies only).
    pub mask: Option<String>,
    /// Pointer to the new resource's ID in the response (`create` only).
    pub id: Option<String>,
    /// Pointer to the new identity of an uploaded file in the response.
    pub identity: Option<String>,
    pub costs_robux: bool,
    /// Body fields sent on every call: pointer to value, in file order.
    pub fixed: Vec<(String, Value)>,
}

/// `main:/name` as a write: when target `main` runs, put the value at `/name` in its body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WriteRef {
    pub target: String,
    pub pointer: String,
}

/// What removing a resource does.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum RemoveDef {
    /// Only drop the resource from state.
    #[default]
    None,
    /// Write these property values first, through the update targets, then drop it from state.
    Set(Vec<(String, Value)>),
}

/// The write targets of a definition, as far as the parser of a property needs them.
pub(crate) struct Targets<'a> {
    pub(crate) create: Option<&'a TargetDef>,
    pub(crate) update: &'a [(String, TargetDef)],
}

impl Targets<'_> {
    fn body(&self, name: &str) -> Option<BodyKind> {
        if name == "create" {
            self.create.map(|t| t.body)
        } else {
            self.update
                .iter()
                .find(|(n, _)| n == name)
                .map(|(_, t)| t.body)
        }
    }
}

fn body_kind(value: Option<&Value>, loc: &str) -> Parsed<BodyKind> {
    match value {
        None => invalid(loc, "required key is missing"),
        Some(Value::String(s)) => match s.as_str() {
            "json" => Ok(BodyKind::Json),
            "multipart" => Ok(BodyKind::Multipart),
            "raw" => Ok(BodyKind::Raw),
            "none" => Ok(BodyKind::None),
            other => invalid(
                loc,
                format!("expected json, multipart, raw or none, found \"{other}\""),
            ),
        },
        Some(other) => invalid(loc, format!("expected text, found {}", describe(other))),
    }
}

/// A pointer that names a place to write in a body of this kind.
fn check_write_pointer(pointer: &str, body: BodyKind, loc: &str) -> Parsed<()> {
    match body {
        BodyKind::Json if pointer.is_empty() => {
            invalid(loc, "a pointer into a json body must name a field")
        }
        BodyKind::Multipart if pointer.is_empty() => invalid(
            loc,
            "a pointer into a multipart body must name a form field",
        ),
        BodyKind::Multipart if pointer.get(1..).is_some_and(|rest| rest.contains('/')) => invalid(
            loc,
            format!("a multipart pointer is a single form field name, found \"{pointer}\""),
        ),
        _ => Ok(()),
    }
}

fn parse_target(value: &Value, loc: &str, is_create: bool) -> Parsed<TargetDef> {
    let mut o = Obj::new(value, loc)?;
    let op = o.required_string("op")?;
    let params = parse_params(o.raw("params"), &o.at("params"))?;
    let anonymous_loc = o.at("anonymous");
    if o.raw("anonymous").is_some() {
        return invalid(anonymous_loc, "a write target is never anonymous");
    }
    let body_loc = o.at("body");
    let body = body_kind(o.raw("body"), &body_loc)?;
    let mask_loc = o.at("mask");
    let mask = o.string("mask")?;
    if mask.is_some() && body != BodyKind::Json {
        return invalid(mask_loc, "`mask` is only allowed with `body: json`");
    }
    let id_loc = o.at("id");
    let id = o.pointer("id")?;
    if id.is_some() && !is_create {
        return invalid(id_loc, "`id` is only allowed on `create`");
    }
    let identity = o.pointer("identity")?;
    let costs_robux = o.boolean("costs-robux")?.unwrap_or(false);
    let fixed_loc = o.at("fixed");
    let fixed_value = o.raw("fixed");
    o.finish()?;
    let mut fixed = Vec::new();
    if let Some(fixed_value) = fixed_value {
        let Value::Object(map) = fixed_value else {
            return invalid(
                fixed_loc,
                format!("expected a mapping, found {}", describe(fixed_value)),
            );
        };
        for (pointer, value) in map {
            let here = join(&fixed_loc, pointer);
            if !valid_pointer(pointer) {
                return invalid(
                    here,
                    format!("expected a JSON pointer such as /name, found \"{pointer}\""),
                );
            }
            check_write_pointer(pointer, body, &here)?;
            fixed.push((pointer.clone(), value.clone()));
        }
    }
    Ok(TargetDef {
        op,
        params,
        body,
        mask,
        id,
        identity,
        costs_robux,
        fixed,
    })
}

pub(crate) fn parse_create(value: &Value) -> Parsed<TargetDef> {
    parse_target(value, "create", true)
}

pub(crate) fn parse_update(value: &Value) -> Parsed<Vec<(String, TargetDef)>> {
    let Value::Object(map) = value else {
        return invalid(
            "update",
            format!("expected a mapping, found {}", describe(value)),
        );
    };
    if map.is_empty() {
        return invalid("update", "needs at least one target");
    }
    let mut out = Vec::new();
    for (name, target) in map {
        let loc = join("update", name);
        if name == "create" || name == "item" {
            return invalid(
                loc,
                format!("`{name}` is reserved and cannot name a target"),
            );
        }
        out.push((name.clone(), parse_target(target, &loc, false)?));
    }
    Ok(out)
}

pub(crate) fn parse_remove(
    value: &Value,
    properties: &[(String, PropertyDef)],
) -> Parsed<RemoveDef> {
    if let Value::String(s) = value {
        return if s == "none" {
            Ok(RemoveDef::None)
        } else {
            invalid(
                "remove",
                format!("expected `none` or a mapping with `set`, found \"{s}\""),
            )
        };
    }
    let mut o = Obj::new(value, "remove")?;
    let set_loc = o.at("set");
    let set = o.raw("set");
    o.finish()?;
    let Some(set) = set else {
        return invalid("remove", "expected `none` or a mapping with `set`");
    };
    let Value::Object(map) = set else {
        return invalid(
            set_loc,
            format!("expected a mapping, found {}", describe(set)),
        );
    };
    if map.is_empty() {
        return invalid(set_loc, "needs at least one property");
    }
    let mut out = Vec::new();
    for (name, value) in map {
        let here = join(&set_loc, name);
        let Some((_, property)) = properties.iter().find(|(n, _)| n == name) else {
            return invalid(here, format!("there is no property `{name}`"));
        };
        match normalize_desired(name, property, value) {
            Ok(canonical) => out.push((name.clone(), canonical)),
            Err(message) => return invalid(here, message),
        }
    }
    Ok(RemoveDef::Set(out))
}

/// `target:/pointer`, checked against the body kind of the target when the target is known.
pub(crate) fn parse_write_ref(value: &Value, loc: &str, targets: &Targets<'_>) -> Parsed<WriteRef> {
    let Value::String(text) = value else {
        return invalid(
            loc,
            format!("expected `target:/pointer`, found {}", describe(value)),
        );
    };
    let reference = parse_read_ref(text, loc)?;
    if let Some(body) = targets.body(&reference.source) {
        check_write_pointer(&reference.pointer, body, loc)?;
    }
    Ok(WriteRef {
        target: reference.source,
        pointer: reference.pointer,
    })
}

pub(crate) fn parse_write(
    value: &Value,
    loc: &str,
    targets: &Targets<'_>,
) -> Parsed<Vec<WriteRef>> {
    match value {
        Value::Array(items) => {
            if items.is_empty() {
                return invalid(loc, "a list of writes must not be empty");
            }
            items
                .iter()
                .enumerate()
                .map(|(i, item)| parse_write_ref(item, &format!("{loc}[{i}]"), targets))
                .collect()
        }
        other => Ok(vec![parse_write_ref(other, loc, targets)?]),
    }
}

/// A `write-when` key. YAML keys reach us as text, so `true` and `"true"` cannot be told apart:
/// text that reads as a boolean or a number becomes one.
fn when_key(text: &str) -> Value {
    match text {
        "true" => return Value::Bool(true),
        "false" => return Value::Bool(false),
        _ => {}
    }
    if let Ok(i) = text.parse::<i64>() {
        return Value::from(i);
    }
    if let Ok(f) = text.parse::<f64>()
        && let Some(n) = crate::desired::canonical_number(f)
    {
        return n;
    }
    Value::String(text.to_owned())
}

pub(crate) fn parse_write_when(value: &Value, loc: &str) -> Parsed<Vec<(Value, String)>> {
    let Value::Object(map) = value else {
        return invalid(
            loc,
            format!("expected a mapping, found {}", describe(value)),
        );
    };
    if map.is_empty() {
        return invalid(loc, "needs at least one value");
    }
    let mut out = Vec::new();
    for (key, target) in map {
        let here = join(loc, key);
        match target {
            Value::String(name) if !name.is_empty() => {
                out.push((when_key(key), name.clone()));
            }
            other => {
                return invalid(
                    here,
                    format!("expected a target name, found {}", describe(other)),
                );
            }
        }
    }
    Ok(out)
}
