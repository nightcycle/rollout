//! The JSON Schema of `rollout.yml`, generated from the resource definitions.
//!
//! An editor that reads JSON Schema (Red Hat's YAML extension for VS Code) gives completion, hover text and
//! warnings from it. Nothing here is written by hand except the project format's own fixed keys
//! (`environments`, `auth`, `state`, `observe`, `$include`, `$json`): every section, property, type, allowed value,
//! read-only mark and cookie requirement comes from the definitions, so a patch file that changes a definition
//! changes the schema `rollout schema` writes for that project.
//!
//! The schema checks shape. The loading rules that need the files, the environment or Roblox (a path that finds
//! no file, a label defined twice, a value Roblox is known to refuse) stay with `rollout plan`.
//!
//! The keywords used, and no others (the validator in the tests knows exactly these):
//! `$schema`, `title`, `description`, `definitions`, `$ref`, `type`, `properties`, `additionalProperties`,
//! `required`, `items`, `enum`, `anyOf`, `not`, `pattern`, `minimum`.
//!
//! Where the loader accepts several forms of a value, each is a branch of an `anyOf` (a path or a map with
//! `path`; a value or `null`). Where the loader accepts something the format does not document (an enum value in
//! another case), the schema accepts it too: a warning the loader would not give is worse than a missing one.

use serde_json::{Map, Value, json};

use crate::definition::{Definition, PropertyDef, PropertyKind};

const DRAFT: &str = "http://json-schema.org/draft-07/schema#";

/// What needs a `.ROBLOSECURITY` cookie, as the engine works it out from the definitions and the spec: the caller
/// gives it, since this crate does not read the spec.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CookieFacts {
    /// `(kind, property)` of each property that cannot be read without a cookie.
    pub reads: Vec<(String, String)>,
    /// `(kind, property, target)` of each write that goes through a cookie-only operation.
    pub writes: Vec<(String, String, String)>,
}

impl CookieFacts {
    fn read(&self, kind: &str, property: &str) -> bool {
        self.reads.iter().any(|(k, p)| k == kind && p == property)
    }

    /// Every call that writes the property needs the cookie.
    fn cookie_only_write(&self, kind: &str, property: &str, targets: &[&str]) -> bool {
        !targets.is_empty()
            && targets.iter().all(|target| {
                self.writes
                    .iter()
                    .any(|(k, p, t)| k == kind && p == property && t == target)
            })
    }
}

/// The calls that write a property: its `write` targets, the targets of its `write-when` and flag members, the call
/// that takes its value away, and the create when it takes the value as a parameter. Empty for a property that
/// nothing writes.
pub fn write_targets(property: &PropertyDef) -> Vec<&str> {
    property
        .write
        .iter()
        .map(|write| write.target.as_str())
        .chain(
            property
                .write_when
                .iter()
                .map(|(_, write)| write.target.as_str()),
        )
        .chain(
            property
                .flag_writes
                .iter()
                .map(|(_, write)| write.target.as_str()),
        )
        // The call that takes the property's value away.
        .chain(property.unset.as_deref())
        // The create takes the property's value in one of its parameters.
        .chain(property.in_create_params.then_some("create"))
        .collect()
}

/// The key a definition is written under in `rollout.yml`.
fn section_key(definition: &Definition) -> &str {
    if definition.singleton {
        &definition.kind
    } else {
        definition.section.as_deref().unwrap_or(&definition.kind)
    }
}

/// Whether a project may write the kind: a report is read and never written.
fn writable_kind(definition: &Definition) -> bool {
    definition.observed.is_none()
}

/// Where a value sits: in the project, or in an environment's overrides, where `null` takes a value away at any
/// depth and nothing is refused for being left out.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Flavor {
    Project,
    Override,
}

/// The whole schema of `rollout.yml`.
pub fn project_schema(definitions: &[Definition], cookies: &CookieFacts) -> Result<Value, String> {
    let kinds: Vec<&Definition> = definitions.iter().filter(|d| writable_kind(d)).collect();
    let mut properties = Map::new();
    properties.insert(
        "environments".to_owned(),
        environments(definitions, cookies),
    );
    properties.insert(
        "auth".to_owned(),
        json!({
            "description": "auth: allow-cookie (the default) lets rollout send a .ROBLOSECURITY cookie where a property needs one; key-only never sends it, even if one is set.",
            "enum": ["allow-cookie", "key-only"],
        }),
    );
    properties.insert(
        "state".to_owned(),
        json!({
            "description": "state: where each environment's state is kept. datastore (the default) is a data store named rollout in the experience; local is the folder .rollout/state/<env>/.",
            "enum": ["datastore", "local"],
        }),
    );
    properties.insert("observe".to_owned(), observe(definitions, false));
    for definition in &kinds {
        let key = section_key(definition);
        if properties.contains_key(key) {
            return Err(format!(
                "section `{key}` of kind {} is also a fixed key of the project file",
                definition.kind
            ));
        }
        properties.insert(
            key.to_owned(),
            section(definition, Flavor::Project, cookies, true),
        );
    }
    let mut root = Map::new();
    root.insert("$schema".to_owned(), json!(DRAFT));
    root.insert("title".to_owned(), json!("rollout.yml"));
    root.insert(
        "description".to_owned(),
        json!(
            "The project file of rollout, infrastructure-as-code for Roblox experiences. The schema checks the shape of the file; rollout plan checks every loading rule."
        ),
    );
    root.insert("type".to_owned(), json!("object"));
    root.insert("properties".to_owned(), Value::Object(properties));
    root.insert("required".to_owned(), json!(["environments"]));
    root.insert("additionalProperties".to_owned(), json!(false));
    root.insert("definitions".to_owned(), include_definitions());
    Ok(Value::Object(root))
}

/// The schema of each form of fragment (`docs/guide/project-file.md`, "What a fragment is called"), as
/// `(file name, schema)`: `<kind>.schema.json` for a file of one resource, and `<section>.schema.json` for a file
/// that maps labels to resources. A section that is one resource has only the first. A report has none.
pub fn fragment_schemas(
    definitions: &[Definition],
    cookies: &CookieFacts,
) -> Result<Vec<(String, Value)>, String> {
    let mut files: Vec<(String, Value)> = Vec::new();
    let mut add = |name: String, schema: Value| -> Result<(), String> {
        if files.iter().any(|(existing, _)| *existing == name) {
            return Err(format!("two fragment schemas are both named {name}"));
        }
        files.push((name, schema));
        Ok(())
    };
    for definition in definitions.iter().filter(|d| writable_kind(d)) {
        let describe = describe_kind(definition);
        let mut one = item(definition, Flavor::Project, cookies);
        make_nullable(&mut one);
        let one = with_fields(
            one,
            &[
                ("$schema", json!(DRAFT)),
                ("title", json!(format!("<name>.{}.yml", definition.kind))),
                (
                    "description",
                    json!(format!(
                        "{describe} One resource, as it is written under a label in rollout.yml."
                    )),
                ),
            ],
        );
        // Only a `$json` is written in a fragment: a fragment cannot include another.
        let one = with_definitions(one);
        add(format!("{}.schema.json", definition.kind), one)?;
        if definition.singleton {
            continue;
        }
        let key = section_key(definition);
        let mut label = item(definition, Flavor::Project, cookies);
        make_nullable(&mut label);
        let many = json!({
            "$schema": DRAFT,
            "title": format!("<name>.{key}.yml"),
            "description": format!("{describe} Several resources: a map from label to properties, as it is written under `{key}` in rollout.yml."),
            "type": ["object", "null"],
            "additionalProperties": label,
            "definitions": { "jsonFile": json_file_definition() },
        });
        add(format!("{key}.schema.json"), many)?;
    }
    Ok(files)
}

/// The text of a schema as it is kept in a file: indented, with a final newline.
pub fn render_schema(schema: &Value) -> Result<String, String> {
    let mut text = serde_json::to_string_pretty(schema)
        .map_err(|error| format!("cannot write the schema: {error}"))?;
    text.push('\n');
    Ok(text)
}

fn with_fields(mut value: Value, fields: &[(&str, Value)]) -> Value {
    if let Value::Object(map) = &mut value {
        let mut ordered = Map::new();
        for (key, field) in fields {
            ordered.insert((*key).to_owned(), field.clone());
        }
        for (key, field) in std::mem::take(map) {
            if !ordered.contains_key(&key) {
                ordered.insert(key, field);
            }
        }
        *map = ordered;
    }
    value
}

/// What a kind is, in one sentence: the opening comment of its definition file.
fn describe_kind(definition: &Definition) -> String {
    crate::builtin::builtin_description(&definition.kind)
        .unwrap_or_else(|| format!("This section describes the `{}` kind.", definition.kind))
}

/// The form a `json` property takes its whole value from a file in: `{ $json: <path> }`.
fn json_file_definition() -> Value {
    json!({
        "description": "$json: the path of a JSON file that holds this property's whole value (relative to the folder of the file that names it, written with /, where ${NAME} and ${NAME:-text} read an environment variable). $json is then the only key.",
        "type": "object",
        "properties": { "$json": { "type": "string" } },
        "required": ["$json"],
        "additionalProperties": false,
    })
}

/// A schema with the definitions its `$ref`s name, for a file that has no `$include`.
fn with_definitions(schema: Value) -> Value {
    let mut schema = schema;
    if let Value::Object(map) = &mut schema {
        map.insert(
            "definitions".to_owned(),
            json!({ "jsonFile": json_file_definition() }),
        );
    }
    schema
}

fn include_definitions() -> Value {
    json!({
        "includeFile": {
            "description": "$include: the path of one file (relative to the folder that holds rollout.yml, written with /), or { path: <path> }. Under a label or under experience it names one file, which must exist.",
            "anyOf": [
                { "type": "string" },
                {
                    "type": "object",
                    "properties": {
                        "path": { "type": "string" },
                        "optional": { "enum": [false] },
                    },
                    "required": ["path"],
                    "additionalProperties": false,
                },
            ],
        },
        "includeFiles": {
            "description": "$include: a path (relative to the folder that holds rollout.yml, written with /, where * and ? match within one name and ${NAME} and ${NAME:-text} read an environment variable), a map { path: <path>, optional: <true or false> }, or a list of those.",
            "anyOf": [
                { "$ref": "#/definitions/includeOne" },
                { "type": "array", "items": { "$ref": "#/definitions/includeOne" } },
            ],
        },
        "includeOne": {
            "anyOf": [
                { "type": "string" },
                {
                    "type": "object",
                    "properties": {
                        "path": { "type": "string" },
                        "optional": { "type": "boolean" },
                    },
                    "required": ["path"],
                    "additionalProperties": false,
                },
            ],
        },
        "jsonFile": json_file_definition(),
        "includeOnly": {
            "description": "A label whose resource comes from one file. $include is then the only key.",
            "type": "object",
            "properties": { "$include": { "$ref": "#/definitions/includeFile" } },
            "required": ["$include"],
            "additionalProperties": false,
        },
    })
}

/// The top-level `observe` list, or an environment's override of it.
fn observe(definitions: &[Definition], in_override: bool) -> Value {
    let names: Vec<Value> = definitions
        .iter()
        .filter(|d| d.observed.as_ref().is_some_and(|o| o.on_request))
        .map(|d| json!(section_key(d)))
        .collect();
    let items = if names.is_empty() {
        json!({ "type": "string" })
    } else {
        json!({ "enum": names })
    };
    let (kind, description) = if in_override {
        (
            json!(["array", "null"]),
            "observe: replaces the list for this environment; [] asks for nothing, and null takes the list away.",
        )
    } else {
        (
            json!("array"),
            "observe: the sections rollout reads only when asked, and never writes. plan prints them and import binds them.",
        )
    };
    json!({ "description": description, "type": kind, "items": items })
}

fn environments(definitions: &[Definition], cookies: &CookieFacts) -> Value {
    let mut overrides = Map::new();
    for definition in definitions.iter().filter(|d| writable_kind(d)) {
        overrides.insert(
            section_key(definition).to_owned(),
            section(definition, Flavor::Override, cookies, false),
        );
    }
    overrides.insert("observe".to_owned(), observe(definitions, true));
    json!({
        "description": "environments: one target experience for each name you choose. Required.",
        "type": "object",
        "additionalProperties": {
            "description": "An environment: one experience, named by its universe.",
            "type": "object",
            "properties": {
                "universe": {
                    "description": "The experience's universe ID, as a number or a string of digits. Required.",
                    "anyOf": [
                        { "type": "integer", "minimum": 1 },
                        { "type": "string", "pattern": "^[0-9]*[1-9][0-9]*$" },
                    ],
                },
                "branches": {
                    "description": "git branch patterns this environment deploys from: * matches any run of characters, including /, and ? matches one character.",
                    "type": "array",
                    "items": { "type": "string" },
                },
                "overrides": {
                    "description": "Values that replace the base project's for this environment, merged by address. null takes a value away.",
                    "type": ["object", "null"],
                    "properties": overrides,
                    "additionalProperties": false,
                },
            },
            "required": ["universe"],
            "additionalProperties": false,
        },
    })
}

/// One section: a map from label to resource, or the resource itself for a section that is one.
fn section(
    definition: &Definition,
    flavor: Flavor,
    cookies: &CookieFacts,
    with_includes: bool,
) -> Value {
    let describe = describe_kind(definition);
    let mut properties = item(definition, flavor, cookies);
    let in_override = flavor == Flavor::Override;
    if definition.singleton {
        let mut value = if with_includes {
            json!({ "anyOf": [properties, { "$ref": "#/definitions/includeOnly" }] })
        } else {
            properties
        };
        if in_override {
            make_nullable(&mut value);
        }
        return with_fields(value, &[("description", json!(describe))]);
    }
    make_nullable(&mut properties);
    let label = if with_includes {
        json!({ "anyOf": [properties, { "$ref": "#/definitions/includeOnly" }] })
    } else {
        properties
    };
    let mut map = Map::new();
    map.insert(
        "description".to_owned(),
        json!(format!("{describe} A map from label to properties.")),
    );
    map.insert(
        "type".to_owned(),
        if in_override {
            json!(["object", "null"])
        } else {
            json!("object")
        },
    );
    if with_includes {
        map.insert(
            "properties".to_owned(),
            json!({ "$include": { "$ref": "#/definitions/includeFiles" } }),
        );
    }
    map.insert("additionalProperties".to_owned(), label);
    Value::Object(map)
}

/// Lets `null` stand where the value is: in an override it takes a value away; in a label of a project it is a
/// resource with no properties.
fn make_nullable(schema: &mut Value) {
    let Value::Object(map) = schema else { return };
    match map.get_mut("type") {
        Some(Value::String(only)) => {
            let only = std::mem::take(only);
            if only != "null" {
                map.insert("type".to_owned(), json!([only, "null"]));
            }
        }
        Some(Value::Array(types)) => {
            if !types.iter().any(|t| t == "null") {
                types.push(json!("null"));
            }
        }
        _ => {
            if let Some(Value::Array(branches)) = map.get_mut("anyOf") {
                if !branches.iter().any(|b| b == &json!({ "type": "null" })) {
                    branches.push(json!({ "type": "null" }));
                }
            } else {
                let inner = Value::Object(std::mem::take(map));
                let description = inner.get("description").cloned();
                map.insert("anyOf".to_owned(), json!([inner, { "type": "null" }]));
                if let Some(description) = description {
                    map.insert("description".to_owned(), description);
                }
            }
        }
    }
}

/// The properties of one resource: dotted names are nested maps.
fn item(definition: &Definition, flavor: Flavor, cookies: &CookieFacts) -> Value {
    let mut root = Node::default();
    for (name, property) in &definition.properties {
        let leaf = leaf(definition, name, property, flavor, cookies);
        let whole = matches!(
            property.kind,
            PropertyKind::Json | PropertyKind::Sealed { .. }
        );
        root.insert(&name.split('.').collect::<Vec<_>>(), leaf, whole);
    }
    root.into_object(flavor)
}

/// A tree of the dotted property names.
#[derive(Default)]
struct Node {
    /// The schema of a property that ends here, and whether its value is taken whole (a map is not split into
    /// further names).
    leaf: Option<(Value, bool)>,
    children: Vec<(String, Node)>,
}

impl Node {
    fn insert(&mut self, path: &[&str], leaf: Value, whole: bool) {
        let Some((first, rest)) = path.split_first() else {
            self.leaf = Some((leaf, whole));
            return;
        };
        let position = match self.children.iter().position(|(name, _)| name == first) {
            Some(position) => position,
            None => {
                self.children.push(((*first).to_owned(), Node::default()));
                self.children.len() - 1
            }
        };
        self.children[position].1.insert(rest, leaf, whole);
    }

    /// The schema of a value at this node, as an object of its children.
    fn into_object(self, flavor: Flavor) -> Value {
        let mut properties = Map::new();
        for (name, child) in self.children {
            properties.insert(name, child.into_schema(flavor));
        }
        let mut map = Map::new();
        map.insert(
            "type".to_owned(),
            if flavor == Flavor::Override {
                json!(["object", "null"])
            } else {
                json!("object")
            },
        );
        map.insert("properties".to_owned(), Value::Object(properties));
        map.insert("additionalProperties".to_owned(), json!(false));
        Value::Object(map)
    }

    fn into_schema(self, flavor: Flavor) -> Value {
        match self.leaf {
            None => self.into_object(flavor),
            Some((leaf, _)) if self.children.is_empty() => leaf,
            // A whole value takes whatever is written there: the names under it are never looked at.
            Some((leaf, true)) => leaf,
            Some((leaf, false)) => {
                let object = Node {
                    leaf: None,
                    children: self.children,
                }
                .into_object(flavor);
                json!({ "anyOf": [leaf, object] })
            }
        }
    }
}

/// The schema of one property's value, with its hover text.
fn leaf(
    definition: &Definition,
    name: &str,
    property: &PropertyDef,
    flavor: Flavor,
    cookies: &CookieFacts,
) -> Value {
    let description = describe_property(definition, name, property, cookies);
    let mut schema = if property.read_only {
        // A value the loader refuses; in an override only `null` is left, which takes the value away.
        if flavor == Flavor::Override {
            json!({ "type": "null" })
        } else {
            json!({ "not": {} })
        }
    } else {
        let mut core = value_schema(property);
        let nullable = flavor == Flavor::Override
            || !matches!(
                property.kind,
                PropertyKind::Json | PropertyKind::Sealed { .. } | PropertyKind::File { .. }
            );
        if nullable {
            make_nullable(&mut core);
        }
        core
    };
    if let Value::Object(map) = &mut schema {
        let mut ordered = Map::new();
        ordered.insert("description".to_owned(), json!(description));
        for (key, value) in std::mem::take(map) {
            ordered.insert(key, value);
        }
        *map = ordered;
    }
    schema
}

/// What the loader accepts for a property of this kind (`normalize_desired`), not counting `null`.
fn value_schema(property: &PropertyDef) -> Value {
    match &property.kind {
        PropertyKind::String | PropertyKind::Time | PropertyKind::Uuid => {
            json!({ "type": "string" })
        }
        PropertyKind::Integer => json!({ "type": "integer" }),
        PropertyKind::Number => json!({ "type": "number" }),
        PropertyKind::Boolean => json!({ "type": "boolean" }),
        PropertyKind::File { .. } => json!({ "type": "string", "pattern": "\\S" }),
        PropertyKind::Sealed { .. } => json!({
            "type": "object",
            "properties": {
                "env": { "type": "string", "pattern": "^[A-Za-z_][A-Za-z0-9_]*$" },
            },
            "required": ["env"],
            "additionalProperties": false,
        }),
        PropertyKind::Enum { values } => {
            // A value that Roblox sets and refuses is left out when something writes the property.
            let names: Vec<&str> = values
                .iter()
                .filter(|value| !(value.read_only && property.is_written()))
                .map(|value| value.name.as_str())
                .collect();
            // The loader also takes a name in any case of its ASCII letters.
            let pattern = names
                .iter()
                .map(|name| format!("^{}$", any_case(name)))
                .collect::<Vec<_>>()
                .join("|");
            json!({
                "anyOf": [
                    { "enum": names },
                    { "type": "string", "pattern": pattern },
                ],
            })
        }
        PropertyKind::Flags { members } => {
            let names: Vec<&str> = members.iter().map(|(name, _)| name.as_str()).collect();
            json!({ "type": "array", "items": { "enum": names } })
        }
        // A `json` property may also take its whole value from a file: `{ $json: <path> }`.
        // A map that has a `$json` key is that form and no other: the loader refuses `{ $json: 5 }` and a `$json`
        // with another key beside it, so the inline branch refuses any map that has the key.
        PropertyKind::Json => {
            let mut inline = json_value_schema(property);
            if let Value::Object(map) = &mut inline {
                map.insert(
                    "not".to_owned(),
                    json!({ "type": "object", "required": ["$json"] }),
                );
            }
            json!({ "anyOf": [inline, { "$ref": "#/definitions/jsonFile" }] })
        }
    }
}

/// What the loader accepts written inline for a `json` property.
fn json_value_schema(property: &PropertyDef) -> Value {
    if property.merge {
        match &property.as_list {
            Some(form) if form.deletes() => json!({
                "type": "object",
                "additionalProperties": { "type": ["string", "null"] },
            }),
            Some(_) => json!({
                "type": "object",
                "additionalProperties": { "type": "string" },
            }),
            None => json!({ "type": "object" }),
        }
    } else if property.text_elements {
        json!({
            "type": "array",
            "items": { "anyOf": [{ "type": "string" }, { "type": "integer" }] },
        })
    } else if property.add_only {
        json!({ "type": "array" })
    } else {
        // Any value but null: its contents are Roblox's own.
        json!({ "type": ["object", "array", "string", "number", "boolean"] })
    }
}

/// A regular expression, in the part of the syntax the schema uses, that matches the text in any case of its
/// ASCII letters.
fn any_case(text: &str) -> String {
    let mut out = String::new();
    for ch in text.chars() {
        if ch.is_ascii_alphabetic() {
            out.push('[');
            out.push(ch.to_ascii_lowercase());
            out.push(ch.to_ascii_uppercase());
            out.push(']');
        } else {
            if "^$\\.*+?()[]{}|/".contains(ch) {
                out.push('\\');
            }
            out.push(ch);
        }
    }
    out
}

fn type_word(kind: &PropertyKind) -> &'static str {
    match kind {
        PropertyKind::String => "string",
        PropertyKind::Integer => "integer",
        PropertyKind::Number => "number",
        PropertyKind::Boolean => "boolean",
        PropertyKind::Time => "time (RFC 3339, like 2026-12-20T18:00:00Z)",
        PropertyKind::Uuid => "uuid",
        PropertyKind::Json => "json (a whole value, never null)",
        PropertyKind::Enum { .. } => "enum",
        PropertyKind::Flags { .. } => "flags",
        PropertyKind::File { .. } => "file (a path, relative to the project folder)",
        PropertyKind::Sealed { .. } => "sealed ({ env: NAME }, never the value)",
    }
}

/// The hover text of a property: its type and allowed values, the cookie mark and its sentence, and a read-only
/// mark.
fn describe_property(
    definition: &Definition,
    name: &str,
    property: &PropertyDef,
    cookies: &CookieFacts,
) -> String {
    let mut text = type_word(&property.kind).to_owned();
    match &property.kind {
        PropertyKind::Enum { values } => {
            let names: Vec<&str> = values
                .iter()
                .filter(|value| !(value.read_only && property.is_written()))
                .map(|value| value.name.as_str())
                .collect();
            text.push_str(&format!(": {}", names.join(", ")));
        }
        PropertyKind::Flags { members } => {
            let names: Vec<&str> = members.iter().map(|(name, _)| name.as_str()).collect();
            text.push_str(&format!(": a list of any of {}", names.join(", ")));
        }
        PropertyKind::File {
            extension: Some(extension),
            ..
        } => text.push_str(&format!(", extension {extension}")),
        _ => {}
    }
    text.push('.');
    let targets = write_targets(property);
    if property.read_refs().next().is_some() && cookies.read(&definition.kind, name) {
        text.push_str(" \u{1f36a} needs a cookie to read.");
    }
    if !property.read_only
        && !targets.is_empty()
        && cookies.cookie_only_write(&definition.kind, name, &targets)
    {
        text.push_str(" \u{1f36a} needs a cookie to write.");
    }
    if property.read_only {
        text.push_str(" Read-only: rollout cannot write it; leave it out.");
        if let Some(note) = &property.read_only_note {
            text.push(' ');
            text.push_str(note);
        }
    }
    text
}
