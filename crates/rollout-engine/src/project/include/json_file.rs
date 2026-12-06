//! `$json`: the whole value of a `json` property, taken from a file.
//!
//! ```yaml
//! dashboards:
//!   overview:
//!     name: Overview
//!     document: { $json: dashboards/overview.json }
//! ```
//!
//! The value is read when the project is loaded, where the resource that holds it is read, so that
//! everything after sees the value as if it were written inline: nothing in the reader, the plan, the
//! guard or apply knows `$json` exists. The path is an `$include` path (the same variables, filled
//! in by the same code, and the same finding of the file, by exact name), relative to the file that
//! names it. What the file holds is taken as it is: a `$json` key inside it is data, since each
//! resource is resolved once, before what its files hold is put in. See "A JSON value in a file of
//! its own" in `docs/guide/project-file.md`.

use rollout_resources::{Definition, PropertyKind};
use serde_json::Value;

use super::{
    Include, Reader, expand_variables, is_pattern, json_kind, list_of_names, named, path_segments,
    push_segments, section_key, variables_named,
};
use crate::project::{ProjectError, get_path, invalid, set_path};

/// The key whose map is a `json` property's whole value, and names the file that holds it.
pub const JSON_KEY: &str = "$json";

/// Whether a key `$json` is anywhere in a value, at any depth.
pub(super) fn has_json_key(value: &Value) -> bool {
    match value {
        Value::Object(map) => map.contains_key(JSON_KEY) || map.values().any(has_json_key),
        Value::Array(items) => items.iter().any(has_json_key),
        _ => false,
    }
}

/// What a `$json` is read with: the files of the project, as an `$include` reads them, and the
/// variables a path may name.
pub(super) struct JsonFiles<'a> {
    pub(super) reader: &'a Reader<'a>,
    pub(super) lookup: &'a dyn Fn(&str) -> Option<String>,
}

impl JsonFiles<'_> {
    /// Resolve each `$json` in a section, as written in `rollout.yml` or in an environment's
    /// overrides: a section that is one resource holds its properties, and any other holds
    /// resources by label. `shown` goes before an address in an error: `` for a section of the
    /// project, `environments.staging.overrides.` for one of an environment's overrides. A section
    /// that no definition names is left for the checks of sections to name.
    pub(super) fn resolve_section(
        &self,
        key: &str,
        section: &mut Value,
        shown: &str,
    ) -> Result<(), ProjectError> {
        let Some(definition) = self
            .reader
            .definitions
            .iter()
            .find(|definition| section_key(definition) == key)
        else {
            return Ok(());
        };
        if definition.singleton {
            return self.resolve_resource(definition, section, &format!("{shown}{key}"), "");
        }
        let Value::Object(labels) = section else {
            return Ok(());
        };
        for (label, resource) in labels.iter_mut() {
            self.resolve_resource(definition, resource, &format!("{shown}{key}.{label}"), "")?;
        }
        Ok(())
    }

    /// Resolve each `$json` in the sections of an environment's overrides.
    pub(super) fn resolve_overrides(
        &self,
        environment: &str,
        overrides: &mut serde_json::Map<String, Value>,
    ) -> Result<(), ProjectError> {
        let shown = format!("environments.{environment}.overrides.");
        for (key, section) in overrides.iter_mut() {
            self.resolve_section(key, section, &shown)?;
        }
        Ok(())
    }

    /// Resolve each `$json` in one resource (or in the properties an override sets for one): a
    /// property's whole value that is a map whose only key is `$json` is replaced by what its file
    /// holds. `address` is where the resource is (`dashboards.overview`), for an error. `folder` is
    /// the folder of the file that holds the resource, from the project folder: `""` for
    /// `rollout.yml`, which a path in it is relative to.
    ///
    /// Only a property's whole value counts. A `$json` key deeper in is the value's own, and so is
    /// one in a property that is not named by the definition (the checks of properties name it).
    pub(super) fn resolve_resource(
        &self,
        definition: &Definition,
        resource: &mut Value,
        address: &str,
        folder: &str,
    ) -> Result<(), ProjectError> {
        for (name, property) in &definition.properties {
            let Some(Value::Object(map)) = get_path(resource, name) else {
                continue;
            };
            let Some(written) = map.get(JSON_KEY) else {
                continue;
            };
            let location = format!("{address}.{name}");
            if !matches!(property.kind, PropertyKind::Json) {
                return Err(invalid(
                    &location,
                    format!(
                        "`{JSON_KEY}` takes a value from a file, and only a `json` property can have one; `{name}` is of type {}",
                        type_of(&property.kind)
                    ),
                ));
            }
            let others: Vec<&str> = map
                .keys()
                .filter(|key| key.as_str() != JSON_KEY)
                .map(String::as_str)
                .collect();
            if !others.is_empty() {
                return Err(invalid(
                    &location,
                    format!(
                        "`{JSON_KEY}` is the only key of a property whose value comes from a file; found {} beside it. To write a map with a key named `{JSON_KEY}`, put the whole value in a file, where the key is data",
                        list_of_names(&others)
                    ),
                ));
            }
            let Value::String(written) = written else {
                return Err(invalid(
                    &location,
                    format!(
                        "`{JSON_KEY}` takes the path of a file, as text; found {}",
                        json_kind(written)
                    ),
                ));
            };
            let value = self.read_value(written, folder, &format!("{location}.{JSON_KEY}"))?;
            if !set_path(resource, name, value) {
                return Err(invalid(
                    &location,
                    format!("`{JSON_KEY}` cannot be put where `{name}` is"),
                ));
            }
        }
        Ok(())
    }

    /// The JSON document in the file a `$json` names. `location` is where it is written, for an
    /// error: it names the property.
    fn read_value(
        &self,
        written: &str,
        folder: &str,
        location: &str,
    ) -> Result<Value, ProjectError> {
        let expanded = expand_variables(written, self.lookup)
            .map_err(|error| invalid(location, error.message(written)))?;
        let own = path_segments(&expanded).map_err(|reason| {
            invalid(location, format!("{}: {reason}", named(written, &expanded)))
        })?;
        // One value comes from one file: a pattern has nothing to say which of several.
        if own.iter().any(|segment| is_pattern(segment)) {
            return Err(invalid(
                location,
                format!(
                    "{}: a `*` or a `?` makes a pattern, and `{JSON_KEY}` names one file; write the path of the file",
                    named(written, &expanded)
                ),
            ));
        }
        let mut segments = Vec::new();
        push_segments(&mut segments, folder);
        push_segments(&mut segments, &expanded);
        let include = Include {
            location: location.to_owned(),
            written: written.to_owned(),
            segments,
            optional: false,
            variables: variables_named(written),
        };
        let path = self.reader.one_file(&include, JSON_KEY)?;
        let bytes = self
            .reader
            .files
            .read_bytes(&path)
            .map_err(|reason| invalid(location, format!("{path}: cannot read it: {reason}")))?;
        let text = std::str::from_utf8(&bytes).map_err(|error| {
            invalid(
                location,
                format!(
                    "{path}: not UTF-8 text (the first byte that is not is at offset {}); a `{JSON_KEY}` file is read as UTF-8",
                    error.valid_up_to()
                ),
            )
        })?;
        // A file saved by a Windows editor may start with a byte order mark, which is no part of
        // the document.
        let text = text.strip_prefix('\u{FEFF}').unwrap_or(text);
        serde_json::from_str::<Strict>(text)
            .map(|Strict(value)| value)
            .map_err(|error| {
                // serde_json's own sentence ends with where: `... at line 3 column 3`. A key written twice is
                // well-formed JSON, so it is not called malformed.
                if error.classify() == serde_json::error::Category::Data {
                    invalid(
                        location,
                        format!(
                            "{path}: {error}, in an object of the file; a value that is published whole cannot take one of two, so write each key once"
                        ),
                    )
                } else {
                    invalid(location, format!("{path}: not JSON: {error}"))
                }
            })
    }
}

/// What a property's type is called in a message.
fn type_of(kind: &PropertyKind) -> &'static str {
    match kind {
        PropertyKind::String => "string",
        PropertyKind::Integer => "integer",
        PropertyKind::Number => "number",
        PropertyKind::Boolean => "boolean",
        PropertyKind::Time => "time",
        PropertyKind::Uuid => "uuid",
        PropertyKind::Json => "json",
        PropertyKind::Sealed { .. } => "sealed",
        PropertyKind::Enum { .. } => "enum",
        PropertyKind::Flags { .. } => "flags",
        PropertyKind::File { .. } => "file",
    }
}

/// A JSON document read so that an object with a key twice is an error: `serde_json` keeps the last
/// value of a repeated key, and a value that is published whole must not be a silent choice between
/// two. The same value written in `rollout.yml` is refused by the YAML reader.
struct Strict(Value);

impl<'de> serde::Deserialize<'de> for Strict {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visit;

        impl<'de> serde::de::Visitor<'de> for Visit {
            type Value = Value;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("any JSON value")
            }

            fn visit_bool<E>(self, value: bool) -> Result<Value, E> {
                Ok(Value::Bool(value))
            }

            fn visit_i64<E>(self, value: i64) -> Result<Value, E> {
                Ok(Value::from(value))
            }

            fn visit_u64<E>(self, value: u64) -> Result<Value, E> {
                Ok(Value::from(value))
            }

            fn visit_f64<E>(self, value: f64) -> Result<Value, E> {
                Ok(Value::from(value))
            }

            fn visit_str<E>(self, value: &str) -> Result<Value, E> {
                Ok(Value::String(value.to_owned()))
            }

            fn visit_string<E>(self, value: String) -> Result<Value, E> {
                Ok(Value::String(value))
            }

            fn visit_none<E>(self) -> Result<Value, E> {
                Ok(Value::Null)
            }

            fn visit_unit<E>(self) -> Result<Value, E> {
                Ok(Value::Null)
            }

            fn visit_some<D: serde::Deserializer<'de>>(
                self,
                deserializer: D,
            ) -> Result<Value, D::Error> {
                serde::Deserialize::deserialize(deserializer).map(|Strict(value)| value)
            }

            fn visit_seq<A: serde::de::SeqAccess<'de>>(
                self,
                mut seq: A,
            ) -> Result<Value, A::Error> {
                let mut items = Vec::new();
                while let Some(Strict(item)) = seq.next_element()? {
                    items.push(item);
                }
                Ok(Value::Array(items))
            }

            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<Value, A::Error> {
                let mut object = serde_json::Map::new();
                while let Some(key) = map.next_key::<String>()? {
                    if object.contains_key(&key) {
                        return Err(serde::de::Error::custom(format!("duplicate key `{key}`")));
                    }
                    let Strict(value) = map.next_value()?;
                    object.insert(key, value);
                }
                Ok(Value::Object(object))
            }
        }

        deserializer.deserialize_any(Visit).map(Strict)
    }
}
