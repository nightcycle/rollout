//! Deterministic, offline damage of the actual built-in read bindings.
//!
//! The oracle below does not use Reader, observe_property, normalize_desired, or the
//! production canonicalizers. Fixtures, targets, dependencies, and count floors come
//! from builtin(), including flag members, alternate reads, and label-only fields.

use std::collections::{BTreeMap, BTreeSet};

use rbx_web::lenient::Warnings;
use serde_json::{Value, json};

use crate::{
    Definition, IdPart, Observed, PropertyDef, PropertyKind, ReadRef, Sources, builtin, observe,
    resolve_context, suggest_label, to_label,
};

const LONG_TEXT: usize = 16_384;
const EXCERPT: usize = 60;

#[derive(Clone, Debug, PartialEq, Eq)]
enum Step {
    Key(String),
    Index(usize),
    Select(String, String),
}

fn steps(pointer: &str) -> Vec<Step> {
    if pointer.is_empty() {
        return Vec::new();
    }
    assert!(
        pointer.starts_with('/'),
        "invalid fixture pointer {pointer}"
    );
    let decode = |s: &str| s.replace("~1", "/").replace("~0", "~");
    pointer[1..]
        .split('/')
        .map(|raw| {
            if let Some(inner) = raw.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
                let (key, value) = inner.split_once('=').expect("selection with '='");
                Step::Select(decode(key), decode(value))
            } else if let Ok(index) = raw.parse::<usize>() {
                assert_eq!(index.to_string(), raw, "noncanonical index {pointer}");
                Step::Index(index)
            } else {
                Step::Key(decode(raw))
            }
        })
        .collect()
}

fn pointer(path: &[Step]) -> String {
    let escape = |s: &str| s.replace('~', "~0").replace('/', "~1");
    path.iter()
        .map(|step| match step {
            Step::Key(key) => format!("/{}", escape(key)),
            Step::Index(index) => format!("/{index}"),
            Step::Select(key, value) => format!("/[{}={}]", escape(key), escape(value)),
        })
        .collect()
}

fn scalar_text(value: &Value) -> Option<String> {
    match value {
        Value::String(s) => Some(s.clone()),
        Value::Number(_) | Value::Bool(_) => Some(value.to_string()),
        _ => None,
    }
}

fn matches_selection(value: &Value, key: &str, wanted: &str) -> bool {
    value.get(key).and_then(scalar_text).as_deref() == Some(wanted)
}

// Construct missing parents, reusing an existing selection element. Never overwrite
// a populated leaf: shared context/property/label fields must agree at baseline.
fn seed_at(root: &mut Value, path: &[Step], value: Value) {
    let Some((head, rest)) = path.split_first() else {
        if root.is_null() {
            *root = value;
        }
        return;
    };
    match head {
        Step::Key(key) => {
            if root.is_null() {
                *root = json!({});
            }
            let map = root.as_object_mut().expect("fixture object parent");
            seed_at(map.entry(key.clone()).or_insert(Value::Null), rest, value);
        }
        Step::Index(index) => {
            if root.is_null() {
                *root = json!([]);
            }
            let array = root.as_array_mut().expect("fixture array parent");
            array.resize(array.len().max(index + 1), Value::Null);
            seed_at(&mut array[*index], rest, value);
        }
        Step::Select(key, wanted) => {
            if root.is_null() {
                *root = json!([]);
            }
            let array = root.as_array_mut().expect("fixture selection parent");
            let index = array
                .iter()
                .position(|v| matches_selection(v, key, wanted))
                .unwrap_or_else(|| {
                    array.push(json!({key: wanted}));
                    array.len() - 1
                });
            seed_at(&mut array[index], rest, value);
        }
    }
}

fn field_kind(property: &PropertyDef) -> PropertyKind {
    match &property.kind {
        PropertyKind::Flags { .. } => PropertyKind::Boolean,
        kind => kind.clone(),
    }
}

fn sample(kind: &PropertyKind) -> Value {
    match kind {
        PropertyKind::String => json!("Sweep Name"),
        PropertyKind::Time => json!("2026-12-20T18:00:00Z"),
        PropertyKind::Uuid => json!("3f2c0a52-5b0f-4d6a-9c1e-7a5b8e2d4f10"),
        PropertyKind::Integer => json!(7),
        PropertyKind::Number => json!(2.5),
        PropertyKind::Boolean => json!(true),
        PropertyKind::Enum { values } => json!(values.first().expect("nonempty enum").wire),
        PropertyKind::File { .. } => json!("4242"),
        PropertyKind::Json => json!([{"name": "sample", "rank": 1}, 2]),
        PropertyKind::Flags { .. } => panic!("seed flags through their members"),
        PropertyKind::Sealed { .. } => panic!("a sealed value is never read"),
    }
}

#[derive(Clone)]
struct Target {
    owner: String,
    reference: ReadRef,
    kind: PropertyKind,
    label: bool,
}

fn targets(definition: &Definition) -> Vec<Target> {
    let mut out = Vec::new();
    for (name, property) in &definition.properties {
        for reference in property.read_refs() {
            out.push(Target {
                owner: name.clone(),
                reference: reference.clone(),
                kind: field_kind(property),
                label: false,
            });
        }
    }
    if let Some(label) = &definition.label {
        for (i, fixed) in label.fixed.iter().enumerate() {
            out.push(Target {
                owner: format!("<label.fixed.{i}>"),
                reference: fixed.when.clone(),
                kind: literal_kind(&fixed.equals),
                label: true,
            });
        }
        for (i, from) in label.sources().enumerate() {
            out.push(Target {
                // The first field of `from` is `<label.from>`, and each field after it has a place of its own.
                owner: if i == 0 {
                    "<label.from>".into()
                } else {
                    format!("<label.from.{i}>")
                },
                reference: from.clone(),
                kind: PropertyKind::String,
                label: true,
            });
        }
    }
    out
}

fn literal_kind(value: &Value) -> PropertyKind {
    match value {
        Value::Bool(_) => PropertyKind::Boolean,
        Value::Number(_) => PropertyKind::Number,
        Value::String(_) => PropertyKind::String,
        _ => PropertyKind::Json,
    }
}

struct Fixture {
    sources: Sources,
    source_names: BTreeSet<String>,
    baseline: BTreeMap<String, Observed>,
    targets: Vec<Target>,
}

fn resolved(reference: &ReadRef, sources: &Sources) -> Vec<Step> {
    let resolve = |pointer: &str| steps(&sources.resolve(pointer).expect("seeded context"));
    // A `$id` segment names the member whose key is the item's ID, even when the ID is digits,
    // which every other step of a pointer would take for a position in a list.
    match crate::member::split_id_segment(&reference.pointer) {
        Some((before, after)) => {
            let id = sources.item_id().expect("a fixture item has an ID");
            let mut path = resolve(before);
            path.push(Step::Key(id.to_owned()));
            path.extend(resolve(after));
            path
        }
        None => resolve(&reference.pointer),
    }
}

fn seed(sources: &mut Sources, reference: &ReadRef, value: Value) {
    let path = resolved(reference, sources);
    let mut root = sources
        .get(&reference.source)
        .cloned()
        .unwrap_or(Value::Null);
    seed_at(&mut root, &path, value);
    sources.insert(&reference.source, root);
}

fn fixture(definition: &Definition) -> Fixture {
    let mut sources = Sources::new();
    // A selection by `$id` reads the row of this item.
    sources.set_item_id("4242");
    let targets = targets(definition);
    let mut source_names: BTreeSet<_> = definition.read.iter().map(|(n, _)| n.clone()).collect();
    if definition.list.is_some() {
        source_names.insert("item".into());
    }
    source_names.extend(targets.iter().map(|t| t.reference.source.clone()));
    for name in &source_names {
        sources.insert(name, Value::Null);
    }
    // A value that is taken without a prefix is seeded with the prefix in front of it.
    let seeded = |name: &str, bare: bool| {
        let prefix = definition.context_strip_of(name).unwrap_or("");
        if bare {
            "en".to_owned()
        } else {
            format!("{prefix}en")
        }
    };
    sources.set_context(
        definition
            .context
            .iter()
            .map(|(n, _)| (n.clone(), Ok(seeded(n, true))))
            .collect(),
    );
    for (name, reference) in &definition.context {
        seed(&mut sources, reference, json!(seeded(name, false)));
    }
    for target in targets.iter().filter(|t| !t.label) {
        seed(&mut sources, &target.reference, sample(&target.kind));
    }
    if let Some(label) = &definition.label {
        for fixed in &label.fixed {
            seed(&mut sources, &fixed.when, fixed.equals.clone());
        }
        for from in label.sources() {
            seed(&mut sources, from, json!("Sweep Name"));
        }
    }
    if let Some(list) = &definition.list {
        // The ID of a member of a map is its key, which is no field of the item to seed. An ID of several
        // pieces has a field for each piece that is a pointer.
        if !list.over_members() {
            for part in list.id.parts() {
                if let IdPart::Pointer(pointer) = part {
                    seed(
                        &mut sources,
                        &ReadRef {
                            source: "item".into(),
                            pointer: pointer.clone(),
                        },
                        json!("4242"),
                    );
                }
            }
        }
        for (path, value) in &list.filters {
            seed(
                &mut sources,
                &ReadRef {
                    source: "item".into(),
                    pointer: path.clone(),
                },
                value.clone(),
            );
        }
    }
    for name in &source_names {
        if sources.get(name).is_some_and(Value::is_null) {
            sources.insert(name, json!({}));
        }
    }
    let mut warnings = Warnings::new();
    let context = resolve_context(definition, &sources, &mut warnings);
    assert!(
        context.iter().all(|(_, v)| v.is_ok()),
        "{} baseline context: {context:?}",
        definition.kind
    );
    sources.set_context(context);
    let baseline: BTreeMap<_, _> = observe(definition, &sources, &definition.kind, &mut warnings)
        .into_iter()
        .collect();
    for (name, property) in &definition.properties {
        if property.read_refs().next().is_none() {
            continue;
        }
        let message = format!(
            "{} property={name} pointers={:?} damage=baseline",
            definition.kind,
            property.read_refs().collect::<Vec<_>>()
        );
        assert!(
            matches!(baseline.get(name), Some(Observed::Known(_))),
            "{message}: {:?}",
            baseline.get(name)
        );
        let expected = predict(property, &sources);
        assert_eq!(baseline[name], expected.value, "{message}");
    }
    assert!(
        warnings.is_empty(),
        "{} baseline warnings: {warnings:?}",
        definition.kind
    );
    assert_label(definition, &sources, "baseline");
    Fixture {
        sources,
        source_names,
        baseline,
        targets,
    }
}

#[derive(Clone)]
enum Action {
    Remove,
    Replace(Value),
    Fail,
}

#[derive(Clone)]
struct Damage {
    name: &'static str,
    source: String,
    // Physical path in the baseline: selections are resolved to array indices.
    path: Vec<Step>,
    // Removal of an array element can shift all the indices after it.
    footprint: Vec<Step>,
    action: Action,
    bounded_text: bool,
}

fn physical(root: &Value, path: &[Step]) -> Vec<Step> {
    let mut current = root;
    let mut out = Vec::new();
    for step in path {
        let step = match step {
            Step::Select(key, wanted) => Step::Index(
                current
                    .as_array()
                    .expect("baseline array")
                    .iter()
                    .position(|v| matches_selection(v, key, wanted))
                    .expect("baseline match"),
            ),
            other => other.clone(),
        };
        current = match &step {
            Step::Key(key) => &current[key],
            Step::Index(index) => &current[*index],
            Step::Select(..) => unreachable!(),
        };
        out.push(step);
    }
    out
}

fn changed_case(text: &str) -> String {
    text.chars()
        .map(|c| {
            if c.is_ascii_lowercase() {
                c.to_ascii_uppercase()
            } else {
                c.to_ascii_lowercase()
            }
        })
        .collect()
}

// Each row is a separate mutation of a fresh clone. Equal JSON types are retained
// too: this exercises legitimate coercions and empty containers, not only failures.
fn replacements(kind: &PropertyKind, original: &Value) -> Vec<(&'static str, Value)> {
    let mut table = vec![
        ("null", Value::Null),
        ("string", json!("not-a-number")),
        ("number", json!(7)),
        ("boolean", json!(false)),
        ("array", json!([1, {"sample": true}])),
        ("object", json!({"sample": true})),
        ("empty-string", json!("")),
        ("empty-array", json!([])),
        ("empty-object", json!({})),
    ];
    match kind {
        PropertyKind::String
        | PropertyKind::Time
        | PropertyKind::Uuid
        | PropertyKind::Enum { .. } => {
            table.extend([
                ("long-string", json!("x".repeat(LONG_TEXT))),
                (
                    "unusual-string",
                    json!("quote\"backslash\\newline\n\u{00e9}\0".repeat(512)),
                ),
                (
                    "different-case",
                    // A label field that is also a number property (a version) holds its number, not text.
                    json!(
                        original
                            .as_str()
                            .map_or_else(|| original.to_string(), changed_case)
                    ),
                ),
            ]);
            if let PropertyKind::Enum { values } = kind {
                table.push(("enum-name", json!(values[0].name)));
                if let Some(number) = values.iter().find_map(|v| v.number) {
                    table.push(("enum-number", json!(number)));
                    table.push(("enum-number-string", json!(number.to_string())));
                }
            }
        }
        PropertyKind::Integer | PropertyKind::Number => table.extend([
            ("negative", json!(-7)),
            ("zero", json!(0)),
            ("fraction", json!(1.25)),
            ("beyond-i64", json!(9_223_372_036_854_775_808u64)),
            ("beyond-i64-string", json!("9223372036854775808")),
            ("number-string", json!(original.to_string())),
            ("integral-float", json!(7.0)),
        ]),
        PropertyKind::File { .. } => table.extend([
            ("identity-number", json!(4242)),
            ("identity-digits", json!("4242")),
            ("identity-empty", json!("")),
            ("identity-text", json!("asset-revision-alpha")),
        ]),
        PropertyKind::Boolean => table.extend([
            ("boolean-zero", json!(0)),
            ("boolean-one", json!(1)),
            ("boolean-true-text", json!(" TrUe ")),
            ("boolean-false-text", json!(" FaLsE ")),
        ]),
        PropertyKind::Json => {}
        PropertyKind::Flags { .. } => unreachable!("member targets are booleans"),
        PropertyKind::Sealed { .. } => unreachable!("a sealed value is never read"),
    }
    table
}

fn damages(target: &Target, fixture: &Fixture) -> Vec<Damage> {
    let root = fixture
        .sources
        .get(&target.reference.source)
        .expect("baseline source");
    let logical = resolved(&target.reference, &fixture.sources);
    let path = physical(root, &logical);
    let original = root.pointer(&pointer(&path)).expect("baseline field");
    let make = |name, path: Vec<Step>, action| {
        let footprint =
            if matches!(action, Action::Remove) && matches!(path.last(), Some(Step::Index(_))) {
                path[..path.len() - 1].to_vec()
            } else {
                path.clone()
            };
        Damage {
            name,
            source: target.reference.source.clone(),
            footprint,
            path,
            action,
            bounded_text: matches!(name, "long-string" | "unusual-string"),
        }
    };
    let mut out = vec![make("removed", path.clone(), Action::Remove)];
    out.extend(
        replacements(&target.kind, original)
            .into_iter()
            .map(|(name, value)| make(name, path.clone(), Action::Replace(value))),
    );
    let parent = path[..path.len().saturating_sub(1)].to_vec();
    out.extend([
        make("parent-removed", parent.clone(), Action::Remove),
        make("parent-null", parent.clone(), Action::Replace(Value::Null)),
        make(
            "parent-string",
            parent,
            Action::Replace(json!("broken parent")),
        ),
    ]);
    for (i, step) in logical.iter().enumerate() {
        if matches!(step, Step::Index(_) | Step::Select(..)) {
            let array = path[..i].to_vec();
            out.push(make(
                "array-emptied",
                array.clone(),
                Action::Replace(json!([])),
            ));
            out.push(make(
                "array-object",
                array.clone(),
                Action::Replace(json!({})),
            ));
            let mut removed = make(
                "matching-element-removed",
                path[..=i].to_vec(),
                Action::Remove,
            );
            removed.footprint = array;
            out.push(removed);
        }
    }
    out
}

fn source_damages(source: &str) -> Vec<Damage> {
    [
        ("source-null", Action::Replace(Value::Null)),
        ("source-object", Action::Replace(json!({}))),
        ("source-array", Action::Replace(json!([]))),
        ("source-string", Action::Replace(json!("broken source"))),
        ("source-failed", Action::Fail),
    ]
    .into_iter()
    .map(|(name, action)| Damage {
        name,
        source: source.into(),
        path: Vec::new(),
        footprint: Vec::new(),
        action,
        bounded_text: false,
    })
    .collect()
}

fn apply_damage(clean: &Sources, damage: &Damage) -> Sources {
    let mut sources = clean.clone();
    if matches!(damage.action, Action::Fail) {
        sources.insert_failure(&damage.source, "synthetic offline source failure");
        return sources;
    }
    let mut body = sources
        .get(&damage.source)
        .expect("source to damage")
        .clone();
    match &damage.action {
        Action::Replace(value) => {
            *body
                .pointer_mut(&pointer(&damage.path))
                .expect("damage target") = value.clone()
        }
        Action::Remove if damage.path.is_empty() => body = json!({}),
        Action::Remove => {
            let (last, parent) = damage.path.split_last().expect("nonroot removal");
            let container = body.pointer_mut(&pointer(parent)).expect("damage parent");
            match last {
                Step::Key(key) => {
                    assert!(
                        container
                            .as_object_mut()
                            .expect("remove object field")
                            .remove(key)
                            .is_some()
                    );
                }
                Step::Index(index) => {
                    container
                        .as_array_mut()
                        .expect("remove array element")
                        .remove(*index);
                }
                Step::Select(..) => unreachable!("physical mutation paths"),
            }
        }
        Action::Fail => unreachable!(),
    }
    sources.insert(&damage.source, body);
    sources
}

// Independent path oracle. A selection requires an array; a wrong container is
// different from a well-formed array with no match (which really is missing).
enum Cell<'a> {
    Value(&'a Value),
    Missing,
    Null,
    Wrong(String),
}

fn locate<'a>(root: &'a Value, path: &[Step]) -> Cell<'a> {
    let mut current = root;
    for (i, step) in path.iter().enumerate() {
        if current.is_null() {
            return Cell::Null;
        }
        let next = match (step, current) {
            (Step::Key(key), Value::Object(map)) => map.get(key),
            (Step::Index(index), Value::Array(array)) => array.get(*index),
            (Step::Select(key, wanted), Value::Array(array)) => {
                array.iter().find(|v| matches_selection(v, key, wanted))
            }
            _ => return Cell::Wrong(pointer(&path[..i])),
        };
        let Some(next) = next else {
            return Cell::Missing;
        };
        current = next;
    }
    if current.is_null() {
        Cell::Null
    } else {
        Cell::Value(current)
    }
}

fn whole(value: &Value) -> Option<i128> {
    match value {
        Value::Number(n) if n.is_i64() => n.as_i64().map(i128::from),
        Value::Number(n) if n.is_u64() => n.as_u64().map(i128::from),
        Value::String(s) => s
            .trim()
            .parse::<i128>()
            .ok()
            .or_else(|| s.trim().parse::<f64>().ok().and_then(integral_float)),
        Value::Number(n) => n.as_f64().and_then(integral_float),
        _ => None,
    }
}

fn integral_float(n: f64) -> Option<i128> {
    (n.is_finite() && n.fract() == 0.0 && n.abs() < 2_f64.powi(64)).then_some(n as i128)
}

fn numeric(value: &Value) -> Option<Value> {
    let n = match value {
        Value::Number(n) => n.as_f64()?,
        Value::String(s) => s.trim().parse::<f64>().ok()?,
        _ => return None,
    };
    if !n.is_finite() {
        None
    } else if n.fract() == 0.0 && n.abs() < 9.0e15 {
        Some(json!(n as i64))
    } else {
        Some(json!(n))
    }
}

fn canonical(value: &Value) -> Value {
    match value {
        Value::Number(_) => numeric(value).expect("finite JSON number"),
        Value::Array(values) => Value::Array(values.iter().map(canonical).collect()),
        Value::Object(values) => Value::Object(
            values
                .iter()
                .map(|(k, v)| (k.clone(), canonical(v)))
                .collect(),
        ),
        other => other.clone(),
    }
}

fn coerce(kind: &PropertyKind, value: &Value) -> Option<Value> {
    match kind {
        PropertyKind::String => scalar_text(value).map(Value::String),
        PropertyKind::Time => scalar_text(value)
            .filter(|text| crate::instant::parse_instant(text).is_some())
            .map(Value::String),
        PropertyKind::Uuid => scalar_text(value)
            .map(|text| Value::String(crate::canonical_uuid(&text).unwrap_or(text))),
        PropertyKind::Integer => whole(value)
            .and_then(|n| i64::try_from(n).ok())
            .map(Value::from),
        PropertyKind::Number => numeric(value),
        PropertyKind::Json => Some(canonical(value)),
        PropertyKind::Boolean => match value {
            Value::Bool(_) => Some(value.clone()),
            Value::String(s) if s.trim().eq_ignore_ascii_case("true") => Some(json!(true)),
            Value::String(s) if s.trim().eq_ignore_ascii_case("false") => Some(json!(false)),
            Value::Number(n) if n.as_f64() == Some(0.0) => Some(json!(false)),
            Value::Number(n) if n.as_f64() == Some(1.0) => Some(json!(true)),
            _ => None,
        },
        PropertyKind::File { .. } => match value {
            Value::String(s) if !s.trim().is_empty() => Some(value.clone()),
            Value::Number(_) => whole(value).map(|n| json!(n.to_string())),
            _ => None,
        },
        PropertyKind::Enum { values } => {
            let text = value.as_str().map(str::trim);
            let by_text = text
                .and_then(|s| values.iter().find(|v| v.wire.eq_ignore_ascii_case(s)))
                .or_else(|| {
                    text.and_then(|s| values.iter().find(|v| v.name.eq_ignore_ascii_case(s)))
                });
            let by_number = whole(value)
                .and_then(|n| i64::try_from(n).ok())
                .and_then(|n| values.iter().find(|v| v.number == Some(n)));
            by_text.or(by_number).map(|v| json!(v.name))
        }
        PropertyKind::Flags { .. } => unreachable!("coerce members independently"),
        PropertyKind::Sealed { .. } => unreachable!("a sealed value is never read"),
    }
}

enum Read {
    Known(Value),
    Missing,
    Null,
    Unknown(String),
}

fn predicted_read(kind: &PropertyKind, reference: &ReadRef, sources: &Sources) -> Read {
    if sources.failure(&reference.source).is_some() {
        return Read::Unknown(format!("{}:", reference.source));
    }
    let root = sources
        .get(&reference.source)
        .expect("all sources supplied");
    let path = resolved(reference, sources);
    match locate(root, &path) {
        Cell::Missing => Read::Missing,
        Cell::Null => Read::Null,
        Cell::Wrong(at) => Read::Unknown(at),
        Cell::Value(value) => coerce(kind, value)
            .map(Read::Known)
            .unwrap_or_else(|| Read::Unknown(pointer(&path))),
    }
}

struct Expected {
    value: Observed,
    warnings: Vec<String>,
}

fn predict(property: &PropertyDef, sources: &Sources) -> Expected {
    let mut warnings = Vec::new();
    let mut missing = Vec::new();
    let mut null = false;
    let absent = || {
        property
            .default
            .clone()
            .map(Observed::Known)
            .unwrap_or(Observed::Absent)
    };
    if let PropertyKind::Flags { members } = &property.kind {
        let mut enabled = Vec::new();
        for (name, reference) in members {
            match predicted_read(&PropertyKind::Boolean, reference, sources) {
                Read::Known(Value::Bool(true)) => enabled.push(name.clone()),
                Read::Unknown(at) => warnings.push(at),
                Read::Missing if !property.omitted_when_unset => {
                    warnings.push(reference.pointer.clone())
                }
                _ => {}
            }
        }
        enabled.sort();
        return Expected {
            value: if warnings.is_empty() {
                Observed::Known(json!(enabled))
            } else {
                Observed::Unknown
            },
            warnings,
        };
    }
    for reference in &property.read {
        match predicted_read(&property.kind, reference, sources) {
            Read::Known(v) => {
                return Expected {
                    value: Observed::Known(v),
                    warnings: Vec::new(),
                };
            }
            Read::Missing => missing.push(reference.pointer.clone()),
            Read::Null => null = true,
            Read::Unknown(at) => warnings.push(at),
        }
    }
    let value = if !warnings.is_empty() {
        Observed::Unknown
    } else if !null
        && !property.omitted_when_unset
        && !missing.is_empty()
        && !property
            .read
            .first()
            .is_some_and(|reference| pointer_form_says_unset(property, reference, sources))
    {
        warnings.push(missing.remove(0));
        Observed::Unknown
    } else {
        absent()
    };
    Expected { value, warnings }
}

/// The pointer form of `omitted-when-unset`, worked out again here: the named field's parent is an
/// object and the field is missing from it or null.
fn pointer_form_says_unset(property: &PropertyDef, reference: &ReadRef, sources: &Sources) -> bool {
    let (Some(at), Some(root)) = (&property.omitted_at, sources.get(&reference.source)) else {
        return false;
    };
    // A `$id` segment is the member named by the item's ID, as the read itself takes it.
    let at = match sources.item_id() {
        Some(id) => at.replace("/$id", &format!("/{id}")),
        None => at.clone(),
    };
    let Some((parent, field)) = at.rsplit_once('/') else {
        return false;
    };
    match root.pointer(parent) {
        Some(Value::Object(map)) => map.get(field).is_none_or(Value::is_null),
        _ => false,
    }
}

fn overlaps(a: &[Step], b: &[Step]) -> bool {
    a.starts_with(b) || b.starts_with(a)
}

fn affected(reference: &ReadRef, damage: &Damage, clean: &Sources) -> bool {
    if reference.source != damage.source {
        return false;
    }
    let logical = resolved(reference, clean);
    let path = physical(
        clean.get(&reference.source).expect("baseline source"),
        &logical,
    );
    if overlaps(&path, &damage.footprint) {
        return true;
    }
    // A read also depends on the discriminator of every selection it traverses.
    logical.iter().enumerate().any(|(i, step)| {
        if let Step::Select(key, _) = step {
            let mut discriminator = path[..=i].to_vec();
            discriminator.push(Step::Key(key.clone()));
            overlaps(&discriminator, &damage.footprint)
        } else {
            false
        }
    })
}

fn assert_label(definition: &Definition, sources: &Sources, case: &str) {
    let Some(rule) = &definition.label else {
        return;
    };
    let read = |reference: &ReadRef| {
        let root = sources.get(&reference.source)?;
        match locate(root, &resolved(reference, sources)) {
            Cell::Value(value) => Some(value.clone()),
            _ => None,
        }
    };
    let fixed = rule
        .fixed
        .iter()
        .find(|f| read(&f.when).as_ref() == Some(&f.equals));
    let expected = fixed
        .map(|f| f.label.clone())
        .or_else(|| {
            // Every field of `from`, in order, each readable as text; a number would be its digits.
            rule.from.as_ref()?;
            let texts: Option<Vec<String>> = rule
                .sources()
                .map(|reference| {
                    let value = read(reference)?;
                    match &value {
                        Value::String(text) => Some(text.clone()),
                        Value::Number(number) => number
                            .as_i64()
                            .map(|n| n.to_string())
                            .or_else(|| number.as_u64().map(|n| n.to_string())),
                        _ => None,
                    }
                })
                .collect();
            let label = to_label(&texts?.join(" "));
            (!label.is_empty()).then_some(label)
        })
        .unwrap_or_else(|| to_label(&definition.kind));
    let label = suggest_label(definition, sources, &BTreeSet::new());
    assert_eq!(
        label, expected,
        "{} {case}: label selection/fallback",
        definition.kind
    );
    assert!(
        label.chars().next().is_some_and(char::is_alphabetic)
            && label.chars().all(char::is_alphanumeric),
        "{} {case}: unusable label {label:?}",
        definition.kind
    );
    let taken = BTreeSet::from([label.clone()]);
    assert_eq!(
        suggest_label(definition, sources, &taken),
        format!("{label}2"),
        "{} {case}: label collision",
        definition.kind
    );
}

fn check_case(
    definition: &Definition,
    fixture: &Fixture,
    owner: &str,
    reference: &ReadRef,
    damage: &Damage,
) {
    let case = format!(
        "kind={} property={owner} pointer={}:{} damage={} at={}",
        definition.kind,
        reference.source,
        reference.pointer,
        damage.name,
        pointer(&damage.path)
    );
    let sources = apply_damage(&fixture.sources, damage);
    let mut warnings = Warnings::new();
    let observed: BTreeMap<_, _> = observe(definition, &sources, &definition.kind, &mut warnings)
        .into_iter()
        .collect();
    assert_eq!(
        observed.len(),
        fixture.baseline.len(),
        "{case}: dropped a property"
    );
    let mut expected_warnings = BTreeSet::new();
    for (name, property) in &definition.properties {
        if property.read_refs().next().is_none() {
            continue;
        }
        let expected = predict(property, &sources);
        assert_eq!(
            observed.get(name),
            Some(&expected.value),
            "{case}: observed property={name}; warnings={warnings:?}"
        );
        expected_warnings.extend(expected.warnings);
        if !property
            .read_refs()
            .any(|r| affected(r, damage, &fixture.sources))
        {
            assert_eq!(
                observed[name], fixture.baseline[name],
                "{case}: damaged unrelated property={name}"
            );
        }
    }
    let actual_warnings: BTreeSet<_> = warnings.iter().map(|w| w.pointer.clone()).collect();
    assert_eq!(
        actual_warnings, expected_warnings,
        "{case}: warning pointers; {warnings:?}"
    );
    for warning in &warnings {
        assert_eq!(warning.context, definition.kind, "{case}: warning context");
        if damage.bounded_text {
            let Action::Replace(Value::String(payload)) = &damage.action else {
                unreachable!()
            };
            let rendered = warning.to_string();
            assert!(
                !rendered.contains(payload),
                "{case}: warning contains complete payload"
            );
            let over_excerpt: String = payload.chars().take(EXCERPT + 1).collect();
            assert!(
                !rendered.contains(&over_excerpt),
                "{case}: warning exceeds the 60-character excerpt"
            );
            assert!(
                warning.found.chars().count() <= EXCERPT + 12,
                "{case}: unbounded found text"
            );
            let fixed_size = warning.context.chars().count()
                + warning.pointer.chars().count()
                + warning.expected.chars().count();
            assert!(
                rendered.chars().count() <= fixed_size + EXCERPT + 40,
                "{case}: unbounded warning"
            );
        }
    }
    assert_label(definition, &sources, &case);
    if owner == "<label.from>" {
        // Exercise `from` even when a fixed rule (place.root today) takes precedence.
        // Do this after property checks so the additional label setup cannot mask
        // a change to a property that shares a fixed-rule field.
        let mut from_sources = sources.clone();
        for fixed in &definition.label.as_ref().expect("label target").fixed {
            if let Some(root) = from_sources.get(&fixed.when.source) {
                let mut root = root.clone();
                let path = resolved(&fixed.when, &fixture.sources);
                let concrete = physical(
                    fixture
                        .sources
                        .get(&fixed.when.source)
                        .expect("baseline label source"),
                    &path,
                );
                if let Some(value) = root.pointer_mut(&pointer(&concrete)) {
                    *value = Value::Null;
                }
                from_sources.insert(&fixed.when.source, root);
            }
        }
        assert_label(
            definition,
            &from_sources,
            &format!("{case}; fixed rules disabled"),
        );
    }
}

// Count independently of damages()/replacements(): deleting a table row or a loop
// silently must fail this floor. Every target has 10 leaf + 3 parent cases.
fn implied_cases(kind: &PropertyKind, path: &[Step]) -> usize {
    let typed = match kind {
        PropertyKind::String | PropertyKind::Time | PropertyKind::Uuid => 3,
        PropertyKind::Enum { values } => {
            4 + usize::from(values.iter().any(|v| v.number.is_some())) * 2
        }
        PropertyKind::Integer | PropertyKind::Number => 7,
        PropertyKind::File { .. } | PropertyKind::Boolean => 4,
        PropertyKind::Json => 0,
        PropertyKind::Flags { .. } | PropertyKind::Sealed { .. } => unreachable!(),
    };
    13 + typed
        + path
            .iter()
            .filter(|s| matches!(s, Step::Index(_) | Step::Select(..)))
            .count()
            * 3
}

fn definition_minimum(definition: &Definition, sources: &Sources) -> usize {
    // Walk the definitions afresh, not Fixture.targets or its source_names: dropping
    // an entire target/source from fixture construction must also fail the count.
    let mut source_names: BTreeSet<_> = definition.read.iter().map(|(n, _)| n.clone()).collect();
    if definition.list.is_some() {
        source_names.insert("item".into());
    }
    let mut count = 1;
    for (_, property) in &definition.properties {
        for reference in property.read_refs() {
            source_names.insert(reference.source.clone());
            count += implied_cases(&field_kind(property), &resolved(reference, sources));
        }
    }
    if let Some(label) = &definition.label {
        count += 1; // all label sources failed, regardless of their number
        for fixed in &label.fixed {
            source_names.insert(fixed.when.source.clone());
            count += implied_cases(
                &literal_kind(&fixed.equals),
                &resolved(&fixed.when, sources),
            );
        }
        for from in label.sources() {
            source_names.insert(from.source.clone());
            count += implied_cases(&PropertyKind::String, &resolved(from, sources));
        }
    }
    count + source_names.len() * 5
}

#[test]
fn experience_icon_wrong_selection_container_must_be_unknown_with_warning() {
    let definition = builtin()
        .unwrap()
        .into_iter()
        .find(|d| d.kind == "experience")
        .unwrap();
    let fixture = fixture(&definition);
    let target = fixture
        .targets
        .iter()
        .find(|target| target.owner == "icon")
        .expect("experience icon target");
    let damage = damages(target, &fixture)
        .into_iter()
        .find(|damage| damage.name == "array-object")
        .expect("selection container damage");
    assert_eq!(pointer(&damage.path), "/data");
    let sources = apply_damage(&fixture.sources, &damage);
    let property = definition.property("icon").unwrap();
    let mut warnings = Warnings::new();
    assert_eq!(
        crate::observe_property("icon", property, &sources, "experience", &mut warnings),
        Observed::Unknown
    );
    assert_eq!(warnings.len(), 1);
    let warning = warnings.iter().next().unwrap();
    assert_eq!(warning.pointer, "/data");
    assert_eq!(warning.expected, "array");
    assert_eq!(warning.found, "object");
    check_case(
        &definition,
        &fixture,
        &target.owner,
        &target.reference,
        &damage,
    );
}

#[test]
fn every_builtin_survives_forgiveness_sweep_with_definition_derived_counts() {
    let mut definitions = builtin().expect("built-in definitions parse");
    // The sweep puts a sample list in every `json` property, which an `each` pointer cannot read
    // entry by entry, and which holds a map and a number that a list of text cannot read; what
    // `each` does is tested in `each_tests` and what `text-elements` does in `text_elements_tests`,
    // and the sweep treats the read as the whole value it would be without either. A map kept as a
    // list reads a list of objects with a key and a text, which the sample is not: what `as-list`
    // does is tested in `as_list_tests`, and the sweep reads the list whole, as for the others.
    for definition in &mut definitions {
        for (_, property) in &mut definition.properties {
            property.each = None;
            property.text_elements = false;
            property.as_list = None;
        }
    }
    let mut total = 0;
    let mut minimum = 0;
    for definition in &definitions {
        let fixture = fixture(definition);
        let mut property_cases = 0;
        let mut label_cases = 0;
        let mut source_cases = 0;
        let floor = definition_minimum(definition, &fixture.sources);
        for target in &fixture.targets {
            for damage in damages(target, &fixture) {
                check_case(
                    definition,
                    &fixture,
                    &target.owner,
                    &target.reference,
                    &damage,
                );
                if target.label {
                    label_cases += 1;
                } else {
                    property_cases += 1;
                }
            }
        }
        for source in &fixture.source_names {
            for damage in source_damages(source) {
                check_case(
                    definition,
                    &fixture,
                    "<whole-source>",
                    &ReadRef {
                        source: source.clone(),
                        pointer: String::new(),
                    },
                    &damage,
                );
                source_cases += 1;
            }
        }
        // Also make every label source fail at once: a fixed rule in another source
        // must not prevent the kind-name fallback from ever being exercised.
        if let Some(label) = &definition.label {
            let mut sources = fixture.sources.clone();
            for reference in label.fixed.iter().map(|f| &f.when).chain(label.sources()) {
                sources.insert_failure(&reference.source, "synthetic label failure");
            }
            assert_label(definition, &sources, "all-label-sources-failed");
            assert_eq!(
                suggest_label(definition, &sources, &BTreeSet::new()),
                to_label(&definition.kind)
            );
            label_cases += 1;
        }
        let count = 1 + property_cases + label_cases + source_cases;
        assert_eq!(
            count, floor,
            "{} ran {count} cases, definitions require {floor}",
            definition.kind
        );
        println!(
            "forgiveness {}: {count} executed cases (baseline=1, property={property_cases}, label={label_cases}, source={source_cases})",
            definition.kind
        );
        total += count;
        minimum += floor;
    }
    assert!(total > 0);
    assert_eq!(
        total, minimum,
        "executed cases must equal the definition-derived minimum"
    );
    println!(
        "forgiveness TOTAL: {total} executed cases across {} kinds; definition-derived minimum={minimum}",
        definitions.len()
    );
}
