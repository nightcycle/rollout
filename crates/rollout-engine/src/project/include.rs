//! Project fragments: `$include` in `rollout.yml`.
//!
//! A project can be split over several files, as Rojo's `*.project.json`, `*.model.json` and
//! `*.meta.json` are. The file as written keeps its `$include` entries, since that is what
//! `rollout import` writes back. Reading a project resolves them into a second project that holds
//! what they name and has no `$include` in it ([`Project::resolve_includes`]); everything that
//! plans, applies or looks something up reads that one. See "Splitting the project into files" in
//! `docs/guide/project-file.md`.
//!
//! Resolution is pure apart from two things it is given: the files it may read ([`ProjectFiles`])
//! and the lookup of environment variables, so it is tested without a project folder and without
//! the real environment.

use std::collections::BTreeMap;
use std::path::PathBuf;

use rollout_resources::{Definition, PropertyKind};
use serde_json::{Map, Value};
use serde_yaml_ng::{Mapping as YamlMapping, Value as YamlValue};

use super::{
    Project, ProjectError, get_path, glob_match, invalid, set_path, yaml_kind,
    yaml_mapping_to_json_map,
};

/// The key that names a fragment, under a section or under a label.
pub const INCLUDE_KEY: &str = "$include";

/// What a name inside a folder is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryKind {
    File,
    Folder,
}

/// The files a project's fragments are read from. Paths are relative to the project folder and
/// written with `/` on every system; `""` is the project folder itself.
pub trait ProjectFiles {
    /// The names directly inside `folder`, each with what it is. A folder that is not there has
    /// no entries. The order is not promised: what is found is sorted afterwards.
    fn list(&self, folder: &str) -> Result<Vec<(String, EntryKind)>, String>;

    /// The text of the file at `path`.
    fn read(&self, path: &str) -> Result<String, String>;
}

/// The project folder on disk.
#[derive(Debug, Clone)]
pub struct DiskFiles {
    root: PathBuf,
}

impl DiskFiles {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    fn at(&self, path: &str) -> PathBuf {
        if path.is_empty() {
            self.root.clone()
        } else {
            self.root.join(path)
        }
    }
}

impl ProjectFiles for DiskFiles {
    fn list(&self, folder: &str) -> Result<Vec<(String, EntryKind)>, String> {
        let entries = match std::fs::read_dir(self.at(folder)) {
            Ok(entries) => entries,
            // A folder that is not there, or a name that is a file, holds nothing to find.
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                ) =>
            {
                return Ok(Vec::new());
            }
            Err(error) => return Err(error.to_string()),
        };
        let mut found = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|error| error.to_string())?;
            // A name that is not text cannot be matched or written in a path.
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            // What a link points at is what it is.
            let Ok(metadata) = std::fs::metadata(entry.path()) else {
                continue;
            };
            let kind = if metadata.is_dir() {
                EntryKind::Folder
            } else if metadata.is_file() {
                EntryKind::File
            } else {
                continue;
            };
            found.push((name, kind));
        }
        Ok(found)
    }

    fn read(&self, path: &str) -> Result<String, String> {
        std::fs::read_to_string(self.at(path)).map_err(|error| error.to_string())
    }
}

/// Where the resources of a resolved project came from, when it was a fragment: the address of a
/// resource (`places.start`, `passes.vip`, or `experience` for a singleton) and the path of the
/// fragment, from the project folder, written with `/`. A resource written in `rollout.yml` is not
/// here.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Origins {
    fragments: BTreeMap<String, String>,
}

impl Origins {
    pub fn is_empty(&self) -> bool {
        self.fragments.is_empty()
    }

    /// The fragment a resource came from.
    pub fn get(&self, address: &str) -> Option<&str> {
        self.fragments.get(address).map(String::as_str)
    }

    /// Every resource that came from a fragment, in the order of their addresses.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.fragments
            .iter()
            .map(|(address, path)| (address.as_str(), path.as_str()))
    }

    /// Origins made of these `(address, path)` pairs, for a test of what reads them.
    #[cfg(test)]
    pub(super) fn of(entries: &[(&str, &str)]) -> Self {
        Self {
            fragments: entries
                .iter()
                .map(|(address, path)| ((*address).to_owned(), (*path).to_owned()))
                .collect(),
        }
    }

    /// The resource that holds a location, such as `passes.vip.price` or `passes.vip`, and the
    /// fragment it came from. The longest address wins, since a label may itself hold a dot.
    pub fn containing(&self, location: &str) -> Option<(&str, &str)> {
        self.iter()
            .filter(|(address, _)| {
                location == *address
                    || location
                        .strip_prefix(address)
                        .is_some_and(|rest| rest.starts_with('.'))
            })
            .max_by_key(|(address, _)| address.len())
    }

    /// The sections of an import with every resource that came from a fragment left out, and
    /// every section that has nothing else in it: import never writes into a fragment, and never
    /// copies a fragment's resource into `rollout.yml`.
    pub fn without(&self, sections: &Map<String, Value>) -> Map<String, Value> {
        let mut kept = Map::new();
        for (section, value) in sections {
            if self.get(section).is_some() {
                continue;
            }
            let Value::Object(labels) = value else {
                kept.insert(section.clone(), value.clone());
                continue;
            };
            let left: Map<String, Value> = labels
                .iter()
                .filter(|(label, _)| self.get(&format!("{section}.{label}")).is_none())
                .map(|(label, value)| (label.clone(), value.clone()))
                .collect();
            if !left.is_empty() || labels.is_empty() {
                kept.insert(section.clone(), Value::Object(left));
            }
        }
        kept
    }
}

/// A project with its `$include`s resolved: what [`Project::resolve_includes`] makes.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedProject {
    /// The project with each `$include` replaced by what it names, so that it has none. Paths in
    /// a fragment's `file` properties are made relative to the project folder. The environments,
    /// `auth` and `state` are the written project's.
    pub project: Project,
    /// Which resources came from a fragment, and which.
    pub origins: Origins,
    /// What resolution has to say that is no error: an include marked `optional` that found no
    /// file, as `badges/*/*.badge.yml (optional) matched no files`. One for each include that
    /// did.
    pub notes: Vec<String>,
}

impl Project {
    /// Whether the sections have an `$include` in them, at any depth. A project that has none is
    /// resolved as it is, and its definitions need not be read to say so.
    pub fn has_includes(&self) -> bool {
        self.sections
            .values()
            .any(|section| find_include(section).is_some())
    }

    /// Read every `$include` of the project and build the project they make: the same project,
    /// but with each `$include` replaced by the resources it names. `definitions` say which
    /// sections and kinds the files can hold; `files` is where they are read from, and `lookup`
    /// gives the value of an environment variable.
    ///
    /// The file as written is not changed, and this writes nothing. Every include is checked and
    /// its variables are filled in before the first file is read, so a variable that is not set is
    /// an error before anything has been read.
    pub fn resolve_includes(
        &self,
        definitions: &[Definition],
        files: &dyn ProjectFiles,
        lookup: &dyn Fn(&str) -> Option<String>,
    ) -> Result<ResolvedProject, ProjectError> {
        if !self.has_includes() {
            return Ok(ResolvedProject {
                project: self.clone(),
                origins: Origins::default(),
                notes: Vec::new(),
            });
        }

        // First every include is checked, with its variables filled in. No file is read.
        let mut planned = Vec::new();
        for (key, section) in &self.sections {
            planned.push(plan_section(key, section, definitions, lookup)?);
        }

        // Then the files are read, in the order of the sections.
        let reader = Reader { files, definitions };
        let mut sections = Map::new();
        let mut origins = Origins::default();
        let mut notes = Vec::new();
        for ((key, section), plan) in self.sections.iter().zip(planned) {
            let Some(plan) = plan else {
                sections.insert(key.clone(), section.clone());
                continue;
            };
            let built = reader.read_section(key, &plan, &mut notes)?;
            for (address, path) in built.origins {
                origins.fragments.insert(address, path);
            }
            sections.insert(key.clone(), built.section);
        }

        Ok(ResolvedProject {
            project: Project {
                environments: self.environments.clone(),
                auth: self.auth,
                state: self.state,
                sections,
            },
            origins,
            notes,
        })
    }
}

/// The location of the first `$include` key in a value, as the names from the value down to it,
/// joined with dots; a position in a list is its number.
pub(super) fn find_include(value: &Value) -> Option<String> {
    find_include_below(value, &mut Vec::new())
}

/// The location of the first `$include` key anywhere in the map, or `None`.
pub(super) fn find_include_in(map: &Map<String, Value>) -> Option<String> {
    find_include_in_map(map, &mut Vec::new())
}

fn find_include_below(value: &Value, trail: &mut Vec<String>) -> Option<String> {
    match value {
        Value::Object(map) => find_include_in_map(map, trail),
        Value::Array(items) => {
            for (index, child) in items.iter().enumerate() {
                trail.push(index.to_string());
                if let Some(found) = find_include_below(child, trail) {
                    return Some(found);
                }
                trail.pop();
            }
            None
        }
        _ => None,
    }
}

fn find_include_in_map(map: &Map<String, Value>, trail: &mut Vec<String>) -> Option<String> {
    for (key, child) in map {
        trail.push(key.clone());
        if key == INCLUDE_KEY {
            return Some(trail.join("."));
        }
        if let Some(found) = find_include_below(child, trail) {
            return Some(found);
        }
        trail.pop();
    }
    None
}

// ------------------------------------------------------------------ the first pass: checking

/// One path of an `$include`, as written and with its variables filled in.
struct Include {
    /// Where it is written, for an error: `passes.$include`, or `passes.$include.1` in a list.
    location: String,
    /// The path as written.
    written: String,
    /// The names in the path once its variables are in: its folders, then its file or pattern.
    segments: Vec<String>,
    optional: bool,
}

impl Include {
    /// The path as it is searched, in `/` form.
    fn shown(&self) -> String {
        self.segments.join("/")
    }

    /// The path as a message names it: as written, and as searched when that is not the same.
    fn named(&self) -> String {
        named(&self.written, &self.shown())
    }

    fn has_pattern(&self) -> bool {
        self.segments.iter().any(|segment| is_pattern(segment))
    }
}

fn named(written: &str, searched: &str) -> String {
    if written == searched {
        written.to_owned()
    } else {
        format!("{written} (as {searched})")
    }
}

/// What a section holds, in the order it is written.
enum Slot {
    /// A label that is written in `rollout.yml`, as it is.
    Label(String, Value),
    /// A label whose resource is a file's: `places.start.$include`.
    Fragment(String, Include),
    /// Files that each add labels: `passes.$include`.
    Files(Vec<Include>),
}

/// What is to be read for a section that has an `$include`.
enum SectionPlan<'a> {
    /// A singleton: `experience.$include`.
    Singleton(&'a Definition, Include),
    /// A section of labels.
    Labels(&'a Definition, Vec<Slot>),
}

/// The key of the section a definition is written under.
fn section_key(definition: &Definition) -> &str {
    if definition.singleton {
        definition.kind.as_str()
    } else {
        definition
            .section
            .as_deref()
            .unwrap_or(definition.kind.as_str())
    }
}

fn json_kind(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "list",
        Value::Object(_) => "map",
    }
}

fn plan_section<'a>(
    key: &str,
    section: &Value,
    definitions: &'a [Definition],
    lookup: &dyn Fn(&str) -> Option<String>,
) -> Result<Option<SectionPlan<'a>>, ProjectError> {
    if find_include(section).is_none() {
        return Ok(None);
    }
    let Some(definition) = definitions
        .iter()
        .find(|definition| section_key(definition) == key)
    else {
        let known: Vec<&str> = definitions.iter().map(section_key).collect();
        return Err(invalid(
            key,
            format!("unknown section; known sections: {}", known.join(", ")),
        ));
    };
    let Value::Object(map) = section else {
        return Ok(None);
    };

    if definition.singleton {
        return plan_singleton(key, map, definition, lookup).map(Some);
    }

    let mut slots = Vec::new();
    for (label, value) in map {
        if label == INCLUDE_KEY {
            let location = format!("{key}.{INCLUDE_KEY}");
            slots.push(Slot::Files(includes_of(value, &location, lookup)?));
            continue;
        }
        let Value::Object(own) = value else {
            slots.push(Slot::Label(label.clone(), value.clone()));
            continue;
        };
        let Some(included) = own.get(INCLUDE_KEY) else {
            if let Some(found) = find_include(value) {
                return Err(stray(&format!("{key}.{label}.{found}")));
            }
            slots.push(Slot::Label(label.clone(), value.clone()));
            continue;
        };
        let address = format!("{key}.{label}");
        let others: Vec<&str> = own
            .keys()
            .filter(|name| name.as_str() != INCLUDE_KEY)
            .map(String::as_str)
            .collect();
        if !others.is_empty() {
            return Err(invalid(
                &address,
                format!(
                    "`$include` is the only key under a label whose resource comes from a file; found {} beside it",
                    list_of_names(&others)
                ),
            ));
        }
        let location = format!("{address}.{INCLUDE_KEY}");
        let include = single_include(included, &location, &address, lookup)?;
        slots.push(Slot::Fragment(label.clone(), include));
    }
    Ok(Some(SectionPlan::Labels(definition, slots)))
}

fn plan_singleton<'a>(
    key: &str,
    map: &Map<String, Value>,
    definition: &'a Definition,
    lookup: &dyn Fn(&str) -> Option<String>,
) -> Result<SectionPlan<'a>, ProjectError> {
    let Some(included) = map.get(INCLUDE_KEY) else {
        // It is deeper in: under one of the properties.
        let found = find_include_in(map).unwrap_or_default();
        return Err(stray(&format!("{key}.{found}")));
    };
    let others: Vec<&str> = map
        .keys()
        .filter(|name| name.as_str() != INCLUDE_KEY)
        .map(String::as_str)
        .collect();
    if !others.is_empty() {
        return Err(invalid(
            key,
            format!(
                "`$include` is the only key under `{key}` when its properties come from a file; found {} beside it",
                list_of_names(&others)
            ),
        ));
    }
    let location = format!("{key}.{INCLUDE_KEY}");
    let include = single_include(included, &location, key, lookup)?;
    Ok(SectionPlan::Singleton(definition, include))
}

/// An `$include` under a label or under a singleton names one file: not a list, and not
/// optional, since a label needs its properties.
fn single_include(
    value: &Value,
    location: &str,
    holder: &str,
    lookup: &dyn Fn(&str) -> Option<String>,
) -> Result<Include, ProjectError> {
    if value.is_array() {
        return Err(invalid(
            location,
            format!(
                "`{holder}` takes the properties of one file, and this is a list; name one path"
            ),
        ));
    }
    let mut includes = includes_of(value, location, lookup)?;
    let Some(include) = includes.pop() else {
        return Err(invalid(location, "expected a path"));
    };
    if include.optional {
        return Err(invalid(
            location,
            format!(
                "`optional` is for an include under a section: `{holder}` needs its properties, so its file must be there"
            ),
        ));
    }
    Ok(include)
}

/// What the value of an `$include` names: a path, a map with `path` and `optional`, or a list of
/// those. Each path has its variables filled in.
fn includes_of(
    value: &Value,
    location: &str,
    lookup: &dyn Fn(&str) -> Option<String>,
) -> Result<Vec<Include>, ProjectError> {
    let Value::Array(items) = value else {
        return Ok(vec![include_of(value, location, lookup)?]);
    };
    if items.is_empty() {
        return Err(invalid(
            location,
            "an empty list includes nothing; name at least one path",
        ));
    }
    items
        .iter()
        .enumerate()
        .map(|(index, item)| include_of(item, &format!("{location}.{index}"), lookup))
        .collect()
}

fn include_of(
    value: &Value,
    location: &str,
    lookup: &dyn Fn(&str) -> Option<String>,
) -> Result<Include, ProjectError> {
    let (written, optional) = match value {
        Value::String(path) => (path.clone(), false),
        Value::Object(map) => {
            if let Some(unknown) = map
                .keys()
                .find(|key| key.as_str() != "path" && key.as_str() != "optional")
            {
                return Err(invalid(
                    location,
                    format!(
                        "unknown key `{unknown}`; an include is written as a path, or as `path` with `optional`"
                    ),
                ));
            }
            let path = match map.get("path") {
                Some(Value::String(path)) => path.clone(),
                Some(other) => {
                    return Err(invalid(
                        location,
                        format!("`path` must be text, found {}", json_kind(other)),
                    ));
                }
                None => return Err(invalid(location, "missing `path`")),
            };
            let optional = match map.get("optional") {
                None => false,
                Some(Value::Bool(optional)) => *optional,
                Some(other) => {
                    return Err(invalid(
                        location,
                        format!(
                            "`optional` must be true or false, found {}",
                            json_kind(other)
                        ),
                    ));
                }
            };
            (path, optional)
        }
        other => {
            return Err(invalid(
                location,
                format!(
                    "expected a path, a map with `path` (and `optional`), or a list of those; found {}",
                    json_kind(other)
                ),
            ));
        }
    };
    let expanded = expand_variables(&written, lookup)
        .map_err(|error| invalid(location, error.message(&written)))?;
    let segments = path_segments(&expanded).map_err(|reason| {
        invalid(
            location,
            format!("{}: {reason}", named(&written, &expanded)),
        )
    })?;
    Ok(Include {
        location: location.to_owned(),
        written,
        segments,
        optional,
    })
}

/// A key `$include` where it is not allowed.
fn stray(location: &str) -> ProjectError {
    invalid(
        location,
        "`$include` is not allowed here; it goes under a section, or under a label in a section",
    )
}

/// `a`, `a and b`, `a, b and c`, each in backticks.
fn list_of_names(names: &[&str]) -> String {
    let quoted: Vec<String> = names.iter().map(|name| format!("`{name}`")).collect();
    match quoted.split_last() {
        Some((last, [])) => last.clone(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
        None => String::new(),
    }
}

// --------------------------------------------------------------------------- the path text

/// Why the variables of a path could not be filled in.
enum ExpandError {
    /// `${` with no `}` after it.
    Unterminated,
    /// What is between `${` and `}` does not start with a name.
    BadName(String),
    /// The variable is not set, or is empty, and the path gives no default.
    Unset(String),
}

impl ExpandError {
    fn message(&self, written: &str) -> String {
        match self {
            Self::Unterminated => format!("{written}: `${{` has no closing `}}`"),
            Self::BadName(inner) => format!(
                "{written}: `${{{inner}}}` does not name a variable; a name is letters, digits and underscores, and does not start with a digit"
            ),
            Self::Unset(name) => format!(
                "{written}: the environment variable `{name}` is not set, or is empty; set it, or write `${{{name}:-text}}` to give it a default"
            ),
        }
    }
}

/// Whether text is a variable name: letters, digits and underscores, not starting with a digit.
fn is_variable_name(name: &str) -> bool {
    let mut characters = name.chars();
    characters
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && characters.all(|character| character.is_ascii_alphanumeric() || character == '_')
}

/// Fill in `${NAME}` and `${NAME:-text}`. A variable that is not set, or is empty, is `text` when
/// there is one and an error when there is not. A `$` that does not start `${` is itself, and the
/// text of a default runs to the first `}`: it is not filled in again.
fn expand_variables(
    text: &str,
    lookup: &dyn Fn(&str) -> Option<String>,
) -> Result<String, ExpandError> {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find("${") {
        out.push_str(&rest[..at]);
        let after = &rest[at + 2..];
        let Some(end) = after.find('}') else {
            return Err(ExpandError::Unterminated);
        };
        let inner = &after[..end];
        let (name, default) = match inner.split_once(":-") {
            Some((name, default)) => (name, Some(default)),
            None => (inner, None),
        };
        if !is_variable_name(name) {
            return Err(ExpandError::BadName(inner.to_owned()));
        }
        match lookup(name).filter(|value| !value.is_empty()) {
            Some(value) => out.push_str(&value),
            None => match default {
                Some(default) => out.push_str(default),
                None => return Err(ExpandError::Unset(name.to_owned())),
            },
        }
        rest = &after[end + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

/// Whether a path begins at the root of a drive or of a file system.
fn looks_absolute(path: &str) -> bool {
    let mut characters = path.chars();
    path.starts_with('/')
        || path.starts_with('\\')
        || matches!(
            (characters.next(), characters.next()),
            (Some(letter), Some(':')) if letter.is_ascii_alphabetic()
        )
}

/// Add the names of a path to those of the folder it is relative to, folding `.` and `..`: a `..`
/// takes the folder before it away, and one with none before it is kept, so that a project can
/// name a folder beside its own.
fn push_segments(out: &mut Vec<String>, path: &str) {
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if out.last().is_some_and(|last| last != "..") {
                    out.pop();
                } else {
                    out.push("..".to_owned());
                }
            }
            other => out.push(other.to_owned()),
        }
    }
}

/// The names in an include's path once its variables are in: `/` between them, no `\`, nothing
/// absolute, nothing empty, no `**`.
fn path_segments(text: &str) -> Result<Vec<String>, String> {
    if text.contains('\\') {
        return Err(
            "a path is written with `/` on every system, and this has a `\\` in it".to_owned(),
        );
    }
    if looks_absolute(text) {
        return Err(
            "an absolute path is not allowed; a path is relative to the folder that holds rollout.yml"
                .to_owned(),
        );
    }
    let mut segments = Vec::new();
    push_segments(&mut segments, text);
    if segments.is_empty() {
        return Err("the path is empty".to_owned());
    }
    if segments.iter().any(|segment| segment.contains("**")) {
        return Err(
            "`**` is not supported: `*` matches within one folder, so write one `*` for each folder level"
                .to_owned(),
        );
    }
    Ok(segments)
}

/// Whether a name in a path is a pattern.
fn is_pattern(segment: &str) -> bool {
    segment.contains('*') || segment.contains('?')
}

fn join_path(folder: &str, name: &str) -> String {
    if folder.is_empty() {
        name.to_owned()
    } else {
        format!("{folder}/{name}")
    }
}

// --------------------------------------------------------------- the second pass: reading

/// What reading a section made.
struct Built {
    section: Value,
    /// The address and fragment of each resource that came from one.
    origins: Vec<(String, String)>,
}

/// A label with its properties, and the file they came from, `None` for `rollout.yml`.
struct Made {
    label: String,
    value: Value,
    from: Option<String>,
}

/// What an include of a path found.
enum Found {
    Files(Vec<String>),
    /// A path with no pattern in it names a folder.
    Folder,
}

struct Reader<'a> {
    files: &'a dyn ProjectFiles,
    definitions: &'a [Definition],
}

impl Reader<'_> {
    fn read_section(
        &self,
        key: &str,
        plan: &SectionPlan<'_>,
        notes: &mut Vec<String>,
    ) -> Result<Built, ProjectError> {
        match plan {
            SectionPlan::Singleton(definition, include) => {
                let path = self.one_file(include, key)?;
                self.check_name(&path, include, definition, Position::Singleton, key)?;
                let mut value = Value::Object(self.read_body(&path, &include.location)?);
                rebase_files(definition, &mut value, folder_of(&path));
                Ok(Built {
                    section: value,
                    origins: vec![(key.to_owned(), path)],
                })
            }
            SectionPlan::Labels(definition, slots) => {
                let mut made = Vec::new();
                for slot in slots {
                    match slot {
                        Slot::Label(label, value) => made.push(Made {
                            label: label.clone(),
                            value: value.clone(),
                            from: None,
                        }),
                        Slot::Fragment(label, include) => {
                            let address = format!("{key}.{label}");
                            let path = self.one_file(include, &address)?;
                            self.check_name(&path, include, definition, Position::Label, &address)?;
                            let mut value =
                                Value::Object(self.read_body(&path, &include.location)?);
                            rebase_files(definition, &mut value, folder_of(&path));
                            made.push(Made {
                                label: label.clone(),
                                value,
                                from: Some(path),
                            });
                        }
                        Slot::Files(includes) => {
                            for include in includes {
                                for path in self.files_of(include, notes)? {
                                    made.extend(self.read_labels(&path, include, definition, key)?);
                                }
                            }
                        }
                    }
                }
                assemble(key, made)
            }
        }
    }

    /// Whether the name of a file says it holds what its position takes.
    fn check_name(
        &self,
        path: &str,
        include: &Include,
        definition: &Definition,
        position: Position,
        holder: &str,
    ) -> Result<(String, Held), ProjectError> {
        held_by(path, definition, position, holder, self.definitions)
            .map_err(|message| invalid(&include.location, message))
    }

    /// The labels a file adds under a section: its own name, for a file of one resource, and the
    /// labels it holds, for a file of several.
    fn read_labels(
        &self,
        path: &str,
        include: &Include,
        definition: &Definition,
        key: &str,
    ) -> Result<Vec<Made>, ProjectError> {
        let (name, held) = self.check_name(path, include, definition, Position::Section, key)?;
        let body = self.read_body(path, &include.location)?;
        let folder = folder_of(path);
        match held {
            Held::Kind => {
                let label = label_from_name(&name, path, &definition.kind)
                    .map_err(|message| invalid(&include.location, message))?;
                let mut value = Value::Object(body);
                rebase_files(definition, &mut value, folder);
                Ok(vec![Made {
                    label,
                    value,
                    from: Some(path.to_owned()),
                }])
            }
            Held::Section => {
                let mut made = Vec::new();
                for (label, mut value) in body {
                    if label.trim().is_empty() {
                        return Err(invalid(
                            &include.location,
                            format!("{path}: a label cannot be empty"),
                        ));
                    }
                    rebase_files(definition, &mut value, folder);
                    made.push(Made {
                        label,
                        value,
                        from: Some(path.to_owned()),
                    });
                }
                Ok(made)
            }
        }
    }

    /// The files an include under a section finds, in the order of their paths. An include that
    /// finds none is an error, unless it is marked `optional`, which adds a note and no files.
    fn files_of(
        &self,
        include: &Include,
        notes: &mut Vec<String>,
    ) -> Result<Vec<String>, ProjectError> {
        match self.find(include)? {
            Found::Folder => Err(invalid(
                &include.location,
                format!("{} is a folder, not a file", include.named()),
            )),
            Found::Files(files) if files.is_empty() => {
                if include.optional {
                    notes.push(format!("{} (optional) matched no files", include.shown()));
                    return Ok(files);
                }
                Err(invalid(&include.location, missing(include, true)))
            }
            Found::Files(files) => Ok(files),
        }
    }

    /// The one file an include under a label or under a singleton names. A pattern is fine when
    /// it finds exactly one.
    fn one_file(&self, include: &Include, holder: &str) -> Result<String, ProjectError> {
        match self.find(include)? {
            Found::Folder => Err(invalid(
                &include.location,
                format!("{} is a folder, not a file", include.named()),
            )),
            Found::Files(mut files) => match files.len() {
                0 => Err(invalid(&include.location, missing(include, false))),
                1 => Ok(files.remove(0)),
                count => Err(invalid(
                    &include.location,
                    format!(
                        "{} matched {count} files ({}); `{holder}` takes one",
                        include.named(),
                        files.join(", ")
                    ),
                )),
            },
        }
    }

    /// The files that match an include's path, in the order of their paths.
    fn find(&self, include: &Include) -> Result<Found, ProjectError> {
        let listing = |folder: &str| {
            self.files.list(folder).map_err(|reason| {
                invalid(
                    &include.location,
                    format!(
                        "{}: cannot read the folder {}: {reason}",
                        include.named(),
                        if folder.is_empty() { "." } else { folder }
                    ),
                )
            })
        };
        let segments = &include.segments;
        let mut level = vec![String::new()];
        for (index, segment) in segments.iter().enumerate() {
            let last = index + 1 == segments.len();
            let mut next = Vec::new();
            if is_pattern(segment) {
                let wanted = if last {
                    EntryKind::File
                } else {
                    EntryKind::Folder
                };
                for folder in &level {
                    for (name, kind) in listing(folder)? {
                        // As in a shell, a name that starts with a dot is matched only by a
                        // pattern that starts with one: `.git` and an editor's leftovers are not
                        // found by a `*`.
                        if name.starts_with('.') && !segment.starts_with('.') {
                            continue;
                        }
                        if kind == wanted && glob_match(segment, &name) {
                            next.push(join_path(folder, &name));
                        }
                    }
                }
            } else if last {
                for folder in &level {
                    let listed = listing(folder)?;
                    match listed.iter().find(|(name, _)| name == segment) {
                        Some((_, EntryKind::File)) => next.push(join_path(folder, segment)),
                        // A path that is only names, and names a folder, is said to: it is not
                        // taken for a file that is not there.
                        Some((_, EntryKind::Folder)) if !include.has_pattern() => {
                            return Ok(Found::Folder);
                        }
                        _ => {}
                    }
                }
            } else {
                // A folder that is not there is found out by the listing of what is under it.
                for folder in &level {
                    next.push(join_path(folder, segment));
                }
            }
            level = next;
        }
        // In the order of their paths, compared name by name, so that `a/b` comes before `a-b/c`,
        // as it would in a walk of the folders.
        level.sort_by(|a, b| a.split('/').cmp(b.split('/')));
        level.dedup();
        Ok(Found::Files(level))
    }

    /// A fragment's contents as a map. An empty file is an empty map.
    fn read_body(&self, path: &str, location: &str) -> Result<Map<String, Value>, ProjectError> {
        let text = self
            .files
            .read(path)
            .map_err(|reason| invalid(location, format!("{path}: cannot read it: {reason}")))?;
        let yaml: YamlValue = serde_yaml_ng::from_str(&text)
            .map_err(|error| invalid(location, format!("{path}: invalid YAML: {error}")))?;
        let mapping = match yaml {
            YamlValue::Null => YamlMapping::new(),
            YamlValue::Mapping(mapping) => mapping,
            other => {
                return Err(invalid(
                    location,
                    format!("{path}: a fragment is a map, found {}", yaml_kind(&other)),
                ));
            }
        };
        let body = yaml_mapping_to_json_map(mapping, "").map_err(|error| match error {
            ProjectError::Invalid {
                location: inside,
                message,
            } if !inside.is_empty() => invalid(location, format!("{path}: {inside}: {message}")),
            ProjectError::Invalid { message, .. } => {
                invalid(location, format!("{path}: {message}"))
            }
            other => other,
        })?;
        if let Some(found) = find_include_in(&body) {
            return Err(invalid(
                location,
                format!(
                    "{path}: `$include` is not allowed inside a fragment (found at {found}); a fragment cannot include another"
                ),
            ));
        }
        Ok(body)
    }
}

/// What is said of an include that found no file, or names none.
fn missing(include: &Include, under_a_section: bool) -> String {
    let named = include.named();
    let how = if include.has_pattern() {
        format!("{named} matched no files")
    } else {
        format!("{named}: no such file")
    };
    if under_a_section {
        format!("{how}; if that is all right, write it as {{ path: ..., optional: true }}")
    } else {
        how
    }
}

/// The labels in the order they are written, with the section they make. A label made twice is an
/// error that names both files.
fn assemble(key: &str, made: Vec<Made>) -> Result<Built, ProjectError> {
    let mut section = Map::new();
    let mut origins = Vec::new();
    let mut first_from: BTreeMap<String, Option<String>> = BTreeMap::new();
    for Made { label, value, from } in made {
        if let Some(earlier) = first_from.get(&label) {
            let address = format!("{key}.{label}");
            let message = match (earlier, &from) {
                (Some(a), Some(b)) if a == b => format!(
                    "{a} is included more than once, and defines this label each time; a label is defined in one file"
                ),
                _ => format!(
                    "this label is defined in {} and in {}; a label is defined in one file",
                    earlier.as_deref().unwrap_or("rollout.yml"),
                    from.as_deref().unwrap_or("rollout.yml")
                ),
            };
            return Err(invalid(&address, message));
        }
        first_from.insert(label.clone(), from.clone());
        if let Some(path) = from {
            origins.push((format!("{key}.{label}"), path));
        }
        section.insert(label, value);
    }
    Ok(Built {
        section: Value::Object(section),
        origins,
    })
}

// ------------------------------------------------------------------- what a file is called

/// Where an `$include` is, which decides what files it takes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Position {
    /// Under `experience`, or another singleton.
    Singleton,
    /// Under a label.
    Label,
    /// Under a section, beside its labels or alone.
    Section,
}

/// What a file holds, by its name: one resource of the kind, or several of the section.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Held {
    Kind,
    Section,
}

/// The name of a file: what follows the last `/`.
fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// The folder a file is in, from the project folder: what comes before the last `/`.
fn folder_of(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(folder, _)| folder)
}

/// What the name of a file says it holds: a name, then `.<kind>` or `.<section>`, then `.yml` or
/// `.yaml`. The part before the last of those is returned with what the file holds. An error is a
/// message that says what is wrong with the name and what the position takes.
fn held_by(
    path: &str,
    definition: &Definition,
    position: Position,
    holder: &str,
    known: &[Definition],
) -> Result<(String, Held), String> {
    let section = section_key(definition);
    let kind = definition.kind.as_str();
    let takes = match position {
        Position::Singleton | Position::Label => format!("a file named <name>.{kind}.yml"),
        Position::Section => format!(
            "a file named <name>.{kind}.yml (one {kind}, whose label is the name) or <name>.{section}.yml (several, by label)"
        ),
    };
    let wrong = |what: String| format!("{path}: {what}, and `{holder}` takes {takes}");
    let name = file_name(path);
    let Some(stem) = name
        .strip_suffix(".yml")
        .or_else(|| name.strip_suffix(".yaml"))
    else {
        return Err(wrong("its name does not end in .yml or .yaml".to_owned()));
    };
    let Some((label, held)) = stem.rsplit_once('.') else {
        return Err(wrong("its name does not say what it holds".to_owned()));
    };
    if held == kind {
        return Ok((label.to_owned(), Held::Kind));
    }
    if position == Position::Section && !definition.singleton && held == section {
        return Ok((label.to_owned(), Held::Section));
    }
    let is_known = known
        .iter()
        .any(|other| other.kind == held || (!other.singleton && section_key(other) == held));
    Err(wrong(if is_known {
        format!("it is a `{held}` fragment")
    } else {
        format!("`{held}` is not a kind or a section")
    }))
}

/// The label a file of one resource adds under a section: the part of its name before
/// `.<kind>.yml`, which must be a label the project could write.
fn label_from_name(name: &str, path: &str, kind: &str) -> Result<String, String> {
    if name.is_empty() {
        return Err(format!(
            "{path}: the name has nothing before .{kind}.yml, and that part is the label"
        ));
    }
    if name.contains('.') {
        return Err(format!(
            "{path}: the part of the name before .{kind}.yml is the label, and `{name}` has a dot in it; a label has none"
        ));
    }
    if name == INCLUDE_KEY {
        return Err(format!(
            "{path}: `{INCLUDE_KEY}` cannot be a label; it names an include"
        ));
    }
    Ok(name.to_owned())
}

// ------------------------------------------------------------------ the paths in a fragment

/// Make the paths of a resource's `file` properties relative to the project folder instead of the
/// fragment's folder: a fragment's paths are written from where the fragment is. A path that is
/// absolute is left as it is, and so is anything that is not text, which is reported as it is.
fn rebase_files(definition: &Definition, resource: &mut Value, folder: &str) {
    if folder.is_empty() || !resource.is_object() {
        return;
    }
    for (name, property) in &definition.properties {
        if !matches!(property.kind, PropertyKind::File { .. }) {
            continue;
        }
        let Some(Value::String(path)) = get_path(resource, name) else {
            continue;
        };
        if path.is_empty() || looks_absolute(path) {
            continue;
        }
        let mut segments = Vec::new();
        push_segments(&mut segments, folder);
        push_segments(&mut segments, path);
        let joined = segments.join("/");
        let _ = set_path(resource, name, Value::String(joined));
    }
}
