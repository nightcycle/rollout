//! Small helpers the engine needs: parameters, source selection and labels.

use std::collections::BTreeSet;

use rollout_lenient::{Lookup, Reader, Warnings};
use serde_json::{Map, Value};

use crate::definition::{Definition, ParamValue, ReadRef};
use crate::desired::value_eq;
use crate::observe::Sources;

/// What the parameter expressions can be resolved against.
#[derive(Debug, Clone, Copy, Default)]
pub struct ParamContext<'a> {
    pub id: Option<&'a str>,
    pub experience_id: Option<&'a str>,
    pub parent_id: Option<&'a str>,
    pub value: Option<&'a Value>,
}

/// Turn parameter definitions into request values. `Err` names the expression that could not
/// be resolved.
pub fn resolve_params(
    params: &[(String, ParamValue)],
    context: &ParamContext<'_>,
) -> Result<Map<String, Value>, String> {
    let mut out = Map::new();
    for (name, param) in params {
        let resolved = match param {
            ParamValue::Literal(v) => v.clone(),
            ParamValue::Id => text(context.id, "$id", name)?,
            ParamValue::ExperienceId => text(context.experience_id, "$experience.id", name)?,
            ParamValue::ParentId => text(context.parent_id, "$parent.id", name)?,
            ParamValue::Value => context
                .value
                .cloned()
                .ok_or_else(|| format!("$value has no value (parameter `{name}`)"))?,
        };
        out.insert(name.clone(), resolved);
    }
    Ok(out)
}

fn text(value: Option<&str>, expression: &str, name: &str) -> Result<Value, String> {
    value
        .map(|v| Value::String(v.to_owned()))
        .ok_or_else(|| format!("{expression} is not available (parameter `{name}`)"))
}

/// The source names needed to read these properties (all properties when `names` is `None`),
/// in `read` order, without `item`. Names that are not properties are ignored.
pub fn sources_needed(definition: &Definition, names: Option<&[&str]>) -> Vec<String> {
    let mut needed: BTreeSet<&str> = BTreeSet::new();
    for (name, property) in &definition.properties {
        if names.is_some_and(|n| !n.contains(&name.as_str())) {
            continue;
        }
        for reference in property.read_refs() {
            needed.insert(&reference.source);
        }
    }
    definition
        .read
        .iter()
        .filter(|(name, _)| needed.contains(name.as_str()))
        .map(|(name, _)| name.clone())
        .collect()
}

/// True when reading any of these properties (all properties when `names` is `None`) needs
/// the list item: at least one of them has a read on `item`.
pub fn reads_item(definition: &Definition, names: Option<&[&str]>) -> bool {
    definition
        .properties
        .iter()
        .filter(|(name, _)| names.is_none_or(|n| n.contains(&name.as_str())))
        .any(|(_, property)| property.read_refs().any(|r| r.source == "item"))
}

/// Lower camel case, letters and digits only, starting with a letter.
///
/// `"First Capture!"` becomes `"firstCapture"`. Returns an empty string when nothing is left.
pub fn to_label(text: &str) -> String {
    let mut out = String::new();
    for word in text.split(|c: char| !c.is_alphanumeric()) {
        let mut chars = word.chars();
        let Some(first) = chars.next() else {
            continue;
        };
        let rest = chars.as_str();
        // Keep the case inside a mixed-case word ("firstCapture"); lower an all-caps one.
        let keep = rest.chars().any(char::is_lowercase);
        if out.is_empty() {
            out.extend(first.to_lowercase());
        } else {
            out.extend(first.to_uppercase());
        }
        if keep {
            out.push_str(rest);
        } else {
            out.extend(rest.chars().flat_map(char::to_lowercase));
        }
    }
    out.trim_start_matches(|c: char| !c.is_alphabetic())
        .to_owned()
}

/// Name an existing item: a matching `fixed` rule, else the `from` value, else the kind's name.
/// A label in `taken` gets a number appended (`vip`, `vip2`).
pub fn suggest_label(
    definition: &Definition,
    sources: &Sources,
    taken: &BTreeSet<String>,
) -> String {
    let mut base = None;
    if let Some(rule) = &definition.label {
        for fixed in &rule.fixed {
            if let Some(v) = read_value(sources, &fixed.when)
                && value_eq(&v, &fixed.equals)
            {
                base = Some(fixed.label.clone());
                break;
            }
        }
        if base.is_none()
            && let Some(from) = &rule.from
            && let Some(Value::String(text)) = read_value(sources, from)
        {
            let label = to_label(&text);
            if !label.is_empty() {
                base = Some(label);
            }
        }
    }
    let base = base.unwrap_or_else(|| {
        let label = to_label(&definition.kind);
        if label.is_empty() {
            "item".to_owned()
        } else {
            label
        }
    });
    if !taken.contains(&base) {
        return base;
    }
    (2u64..)
        .map(|n| format!("{base}{n}"))
        .find(|candidate| !taken.contains(candidate))
        .unwrap_or(base)
}

fn read_value(sources: &Sources, reference: &ReadRef) -> Option<Value> {
    let root = sources.get(&reference.source)?;
    let mut scratch = Warnings::new();
    let mut reader = Reader::new(root, "label", &mut scratch);
    match reader.value(&reference.pointer) {
        Lookup::Known(v) => Some(v.clone()),
        _ => None,
    }
}
