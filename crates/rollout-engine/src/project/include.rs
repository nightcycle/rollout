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

mod json_file;

pub use json_file::JSON_KEY;
use json_file::{JsonFiles, has_json_key};

/// The key that names a fragment, under a section or under a label.
pub const INCLUDE_KEY: &str = "$include";

/// What a name inside a folder is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EntryKind {
    File,
    Folder,
    /// An entry that cannot be examined, with why: a link whose target is gone, an entry the system
    /// will not describe, or a name that is not text. It is neither a file nor a folder as far as
    /// anyone can tell, so what lies behind it cannot be found. The reason is the sentence a person
    /// is shown when the entry matters: it names the entry and says what to do.
    Unexaminable(String),
}

/// The files a project's fragments are read from. Paths are relative to the project folder and
/// written with `/` on every system; `""` is the project folder itself.
pub trait ProjectFiles {
    /// The names directly inside `folder`, each with what it is. A folder that is not there has
    /// no entries. The order is not promised: what is found is sorted afterwards.
    ///
    /// A folder is listed whole, and an entry is never left out: one that cannot be examined (a
    /// link whose target is gone, a name that is not text) is there as [`EntryKind::Unexaminable`],
    /// with its name (for a name that is not text, its lossy form: each part that is not text as
    /// U+FFFD) and why. Whether it matters is for the walk to say, which knows the name or the
    /// pattern it is looking for at that level: only an entry whose name could match it can hold
    /// what the path is meant to find, and one that could would read as taken out of the project.
    /// An error is for a folder that cannot be listed at all.
    fn list(&self, folder: &str) -> Result<Vec<(String, EntryKind)>, String>;

    /// The text of the file at `path`.
    fn read(&self, path: &str) -> Result<String, String>;

    /// The bytes of the file at `path`, for a file that must be told apart when it is not text (a
    /// `$json` file: see [`json_file`]). A fragment is read as text by [`ProjectFiles::read`]. The
    /// default gives the bytes of the text, so a source that holds only text need not say more.
    fn read_bytes(&self, path: &str) -> Result<Vec<u8>, String> {
        self.read(path).map(String::into_bytes)
    }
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
            // An entry the system cannot even name leaves nothing to decide by: the folder cannot
            // be listed.
            let entry = entry.map_err(|error| error.to_string())?;
            // The folder is read whole. An entry that cannot be examined is listed as such and not
            // left out: whether it matters is for the walk, which knows what name it wants here.
            let file_name = entry.file_name();
            let Some(name) = file_name.to_str() else {
                // Decided on its lossy form, in which each part that is not text is U+FFFD: a
                // path cannot name this entry, and a pattern is matched against that form.
                let lossy = file_name.to_string_lossy().into_owned();
                let reason = format!(
                    "{} has a name that is not valid text (shown here with each part that is not text as U+FFFD), so a path cannot name it and it cannot be read; what it holds would read as taken out of the project. Rename it, or take it out",
                    join_path(folder, &lossy)
                );
                found.push((lossy, EntryKind::Unexaminable(reason)));
                continue;
            };
            let shown = join_path(folder, name);
            // What a link points at is what it is.
            let metadata = match std::fs::metadata(entry.path()) {
                Ok(metadata) => metadata,
                Err(error) => {
                    let reason = if entry.file_type().is_ok_and(|kind| kind.is_symlink()) {
                        format!(
                            "{shown} is a link that cannot be followed ({error}); what lies behind it cannot be listed, and would read as taken out of the project. Mend the link, or take it out"
                        )
                    } else {
                        format!(
                            "{shown} cannot be read ({error}); what it holds would read as taken out of the project. Make it readable, or take it out"
                        )
                    };
                    found.push((name.to_owned(), EntryKind::Unexaminable(reason)));
                    continue;
                }
            };
            let kind = if metadata.is_dir() {
                EntryKind::Folder
            } else if metadata.is_file() {
                EntryKind::File
            } else {
                // A socket, a pipe or a device is neither a fragment nor a folder that could hold
                // one: nothing is defined in it, so nothing is left out by passing it over.
                continue;
            };
            found.push((name.to_owned(), kind));
        }
        Ok(found)
    }

    fn read(&self, path: &str) -> Result<String, String> {
        std::fs::read_to_string(self.at(path)).map_err(|error| error.to_string())
    }

    fn read_bytes(&self, path: &str) -> Result<Vec<u8>, String> {
        std::fs::read(self.at(path)).map_err(|error| error.to_string())
    }
}

/// Where the resources of a resolved project came from, when it was a fragment: the address of a
/// resource (`places.start`, `passes.vip`, or `experience` for a singleton), the path of the
/// fragment, from the project folder, written with `/`, and the include that found it, whether it
/// is under a label, under a section or under `experience`. A resource written in `rollout.yml` is
/// not here.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Origins {
    fragments: BTreeMap<String, Origin>,
}

/// The fragment a resource came from, and the include that found it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Origin {
    path: String,
    found_by: FoundBy,
}

/// The include that found the file of a resource: its path as it is written and as it was searched,
/// and the variables its path names. What it finds depends on the variables, so under other values
/// of them the same path may name another file, which holds another resource of the address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundBy {
    /// The path as it is written, with its variables: `shop/${TIER}/gold.pass.yml`.
    pub written: String,
    /// The path as it was searched, with its variables filled in: `shop/silver/gold.pass.yml`.
    pub searched: String,
    /// The names of the variables the path names, each once, in the order they are written:
    /// `["TIER"]`. Empty when it names none.
    pub variables: Vec<String>,
}

impl FoundBy {
    /// Whether the path names a variable, so that another value of it may name another file.
    pub fn names_a_variable(&self) -> bool {
        !self.variables.is_empty()
    }
}

/// A resource that came from a fragment whose file a path that names a variable found, and that
/// some of the locations asked about fall inside: see [`Origins::chosen_among`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChosenFragment {
    /// The address of the resource: `passes.gold`, or `experience`.
    pub address: String,
    /// The fragment it came from, from the project folder, written with `/`.
    pub fragment: String,
    /// The include that found the fragment.
    pub found_by: FoundBy,
    /// The locations asked about that fall inside the resource, in the order they were given and as
    /// they were given: `passes.gold.price`.
    pub locations: Vec<String>,
}

impl Origins {
    pub fn is_empty(&self) -> bool {
        self.fragments.is_empty()
    }

    /// The fragment a resource came from.
    pub fn get(&self, address: &str) -> Option<&str> {
        self.fragments
            .get(address)
            .map(|origin| origin.path.as_str())
    }

    /// The include that found the fragment of a resource, under a label, under a section or under
    /// `experience`.
    pub fn found_by(&self, address: &str) -> Option<&FoundBy> {
        self.fragments.get(address).map(|origin| &origin.found_by)
    }

    /// Every resource that came from a fragment, in the order of their addresses.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.fragments
            .iter()
            .map(|(address, origin)| (address.as_str(), origin.path.as_str()))
    }

    /// Origins made of these `(address, path)` pairs, for a test of what reads them. Each was found
    /// by an include that is the path itself, and names no variable.
    #[cfg(test)]
    pub(super) fn of(entries: &[(&str, &str)]) -> Self {
        Self {
            fragments: entries
                .iter()
                .map(|(address, path)| {
                    (
                        (*address).to_owned(),
                        Origin {
                            path: (*path).to_owned(),
                            found_by: FoundBy {
                                written: (*path).to_owned(),
                                searched: (*path).to_owned(),
                                variables: Vec::new(),
                            },
                        },
                    )
                })
                .collect(),
        }
    }

    /// Of these locations (`passes.gold.price`, `experience.visibility`, as the values an import
    /// wrote are called), the resources that came from a fragment whose file a path that names a
    /// variable found, each once and in the order of their addresses, with the locations that fall
    /// inside it. A location that no such resource holds, because it is in no fragment or in one
    /// that a path with no variable found, is left out: what it finds does not change with whoever
    /// reads the project, and a resource that was found by a path that names a variable may be
    /// another file under other values.
    pub fn chosen_among(&self, locations: &[String]) -> Vec<ChosenFragment> {
        let mut chosen: BTreeMap<&str, ChosenFragment> = BTreeMap::new();
        for location in locations {
            let Some((address, fragment)) = self.containing(location) else {
                continue;
            };
            let Some(found_by) = self.found_by(address) else {
                continue;
            };
            if !found_by.names_a_variable() {
                continue;
            }
            chosen
                .entry(address)
                .or_insert_with(|| ChosenFragment {
                    address: address.to_owned(),
                    fragment: fragment.to_owned(),
                    found_by: found_by.clone(),
                    locations: Vec::new(),
                })
                .locations
                .push(location.clone());
        }
        chosen.into_values().collect()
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
    /// Which resources came from a fragment, which, and the include that found it.
    pub origins: Origins,
    /// What resolution has to say that is no error: an include marked `optional` that found no
    /// file, as `badges/*/*.badge.yml (optional) matched no files`. One for each include that
    /// did.
    pub notes: Vec<String>,
    /// Every include under a section, as data, in the order of the sections and, in one, of its
    /// includes: the section each one adds labels to, its path as written and as it was searched,
    /// and whether it found files. `rollout import` reads them to tell which of the labels it adds
    /// to a section a fragment may hold under other variables or in another checkout.
    pub section_includes: Vec<SectionInclude>,
}

/// An include under a section, which adds labels to it. What it finds depends on the variables its
/// path names and on the files that are there, so what it found in this run is not all it could
/// hold: under other values of its variables, or in another checkout, it may find a fragment of a
/// label that the project as it was read does not have.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SectionInclude {
    /// The key of the section the include adds labels to: `passes`.
    pub section: String,
    /// The path as it is written, with its variables: `seasonal/${SEASON:-none}/*.pass.yml`.
    pub written: String,
    /// The path as it was searched, with its variables filled in: `seasonal/none/*.pass.yml`.
    pub searched: String,
    /// The names of the variables the path names, each once, in the order they are written:
    /// `["SEASON"]`. Empty when it names none.
    pub variables: Vec<String>,
    /// Whether the include is marked `optional`.
    pub optional: bool,
    /// Whether the include found a file in this run. An include that is not `optional` has, or the
    /// project does not resolve.
    pub found: bool,
}

impl SectionInclude {
    /// Whether the path names a variable, so that another value of it may name other files.
    pub fn names_a_variable(&self) -> bool {
        !self.variables.is_empty()
    }

    /// Whether this is an `optional` include that found nothing, which is told in a note.
    pub fn found_nothing(&self) -> bool {
        self.optional && !self.found
    }
}

impl Project {
    /// Whether the sections may have an `$include` where one goes: a key of a section, or of one of
    /// its labels. Deeper in, a key of that name is a value's own, as it was before fragments. A
    /// project that has none is resolved as it is, and its definitions need not be read to say so.
    ///
    /// This does not know what a section is, so it may say yes for a section that is one resource,
    /// the experience, where a property that is a map with such a key sits where a label would;
    /// resolving the project then finds that it is no include.
    pub fn has_includes(&self) -> bool {
        self.sections
            .values()
            .any(|section| section.as_object().is_some_and(has_include_position))
    }

    /// Whether a key `$json` is written anywhere in the sections or in an environment's overrides.
    /// It may be a `json` property's own data, which is no `$json`; resolving the project then
    /// finds that it names no file. A project that has none is resolved as it is.
    pub fn has_json_files(&self) -> bool {
        self.sections.values().any(has_json_key)
            || self.environments.iter().any(|environment| {
                environment
                    .overrides
                    .as_ref()
                    .is_some_and(|overrides| overrides.values().any(has_json_key))
            })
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
        if !self.has_includes() && !self.has_json_files() {
            return Ok(ResolvedProject {
                project: self.clone(),
                origins: Origins::default(),
                notes: Vec::new(),
                section_includes: Vec::new(),
            });
        }

        // First every include is checked, with its variables filled in. No file is read.
        let mut planned = Vec::new();
        for (key, section) in &self.sections {
            planned.push(plan_section(key, section, definitions, lookup)?);
        }

        // Then the files are read, in the order of the sections. A `$json` is read where the
        // resource that holds it is read, so that what a file holds is taken as it is and is not
        // looked at for a `$json` again.
        let reader = Reader { files, definitions };
        let json = JsonFiles {
            reader: &reader,
            lookup,
        };
        let mut sections = Map::new();
        let mut origins = Origins::default();
        let mut said = Said::default();
        for ((key, section), plan) in self.sections.iter().zip(planned) {
            let Some(plan) = plan else {
                let mut section = section.clone();
                json.resolve_section(key, &mut section, "")?;
                sections.insert(key.clone(), section);
                continue;
            };
            let built = reader.read_section(key, &plan, &mut said, &json)?;
            for (address, origin) in built.origins {
                origins.fragments.insert(address, origin);
            }
            sections.insert(key.clone(), built.section);
        }
        let mut environments = self.environments.clone();
        for environment in &mut environments {
            let name = environment.name.clone();
            if let Some(overrides) = &mut environment.overrides {
                json.resolve_overrides(&name, overrides)?;
            }
        }

        Ok(ResolvedProject {
            project: Project {
                environments,
                auth: self.auth,
                state: self.state,
                observe: self.observe.clone(),
                sections,
            },
            origins,
            notes: said.notes,
            section_includes: said.includes,
        })
    }
}

// ------------------------------------------------------- where an `$include` can go
//
// A key named `$include` is an include only where one can go. Anywhere deeper it belongs to a
// value, as it did before fragments: a property's own key (and then an unknown property, which the
// checks of properties name), a map in a list, or a key of a config's entries or of any other
// `json` value, whose keys are the person's. These functions say where "where one can go" is, in a
// section, in an environment's overrides and in a fragment, and nothing else looks for the key.

/// Whether a key `$include` is where an include goes in a section: a key of the section's own map,
/// or of the map of one of its labels.
fn has_include_position(section: &Map<String, Value>) -> bool {
    section.contains_key(INCLUDE_KEY)
        || section.values().any(|label| {
            label
                .as_object()
                .is_some_and(|own| own.contains_key(INCLUDE_KEY))
        })
}

/// The location of the first `$include` where an include would go in an environment's overrides: a
/// key of the overrides themselves, of one of their sections or of one of the labels of a section.
/// The file is read before its sections are known, so the second level down counts as a label's
/// whatever the section is. Deeper in, the key is a value's own.
pub(super) fn include_in_overrides(overrides: &Map<String, Value>) -> Option<String> {
    if overrides.contains_key(INCLUDE_KEY) {
        return Some(INCLUDE_KEY.to_owned());
    }
    for (section, value) in overrides {
        let Some(labels) = value.as_object() else {
            continue;
        };
        if labels.contains_key(INCLUDE_KEY) {
            return Some(format!("{section}.{INCLUDE_KEY}"));
        }
        for (label, own) in labels {
            if own
                .as_object()
                .is_some_and(|map| map.contains_key(INCLUDE_KEY))
            {
                return Some(format!("{section}.{label}.{INCLUDE_KEY}"));
            }
        }
    }
    None
}

/// What the body of a fragment is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Shape {
    /// The properties of one resource: a file named for a kind, or for the experience.
    Resource,
    /// A map from label to the properties of a resource: a file named for a section.
    Labels,
}

/// The location, in a fragment's body, of the first `$include` where an include would go: a key of
/// the body itself and, in a file of several resources, of one of its labels. A fragment cannot
/// include another, so these are refused; deeper in, the key is a value's own.
fn include_in_body(body: &Map<String, Value>, shape: Shape) -> Option<String> {
    if body.contains_key(INCLUDE_KEY) {
        return Some(INCLUDE_KEY.to_owned());
    }
    if shape == Shape::Labels {
        for (label, value) in body {
            if value
                .as_object()
                .is_some_and(|own| own.contains_key(INCLUDE_KEY))
            {
                return Some(format!("{label}.{INCLUDE_KEY}"));
            }
        }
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
    /// The variables the path names, each once, in the order they are written.
    variables: Vec<String>,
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

    /// The include as it is kept with what it found: see [`FoundBy`].
    fn found_by(&self) -> FoundBy {
        FoundBy {
            written: self.written.clone(),
            searched: self.shown(),
            variables: self.variables.clone(),
        }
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
    let Value::Object(map) = section else {
        return Ok(None);
    };
    // An `$include` is read where one goes, and nowhere deeper: a key of that name inside a
    // property's value is data, and under a property that has no such key it is an unknown
    // property, which the checks of properties name.
    if !has_include_position(map) {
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

    if definition.singleton {
        return plan_singleton(key, map, definition, lookup);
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

/// What a section that is one resource takes from a file, if it takes anything: an `$include` that
/// is a key of the section itself. One that is a key of a property's map is that property's own, so
/// there is nothing to read and the section stays as written.
fn plan_singleton<'a>(
    key: &str,
    map: &Map<String, Value>,
    definition: &'a Definition,
    lookup: &dyn Fn(&str) -> Option<String>,
) -> Result<Option<SectionPlan<'a>>, ProjectError> {
    let Some(included) = map.get(INCLUDE_KEY) else {
        return Ok(None);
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
    Ok(Some(SectionPlan::Singleton(definition, include)))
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
        variables: variables_named(&written),
        written,
        segments,
        optional,
    })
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
    /// The variable's value cannot be meant as part of a path. `problem` says what kind of
    /// character is wrong and where, and never shows the value, which may be a secret.
    BadValue { name: String, problem: String },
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
            Self::BadValue { name, problem } => format!(
                "{written}: the environment variable `{name}` {problem}; the value is part of the path and is not trimmed, so set it without that character (in the shell, in the CI settings or in .env)"
            ),
        }
    }
}

/// The characters of Unicode's general category Cf (Format), as the first and the last code point
/// of each range, in order. Most of them show nothing: a soft hyphen, a zero-width space, a
/// direction mark, a word joiner, a byte order mark. Rust has no test for the category and a
/// library to ask would be a dependency for twenty ranges, so the list is here.
///
/// It is the list of the Unicode Character Database, `UnicodeData.txt`, for the characters of
/// category `Cf`, as of Unicode 16.0 (the version of the tables of the Rust that builds this), and
/// the same 21 ranges and 170 code points as Unicode 15.1. A character that a later version adds to
/// the category is not refused until it is added here.
const FORMAT_CHARACTERS: [(u32, u32); 21] = [
    (0x00AD, 0x00AD),   // soft hyphen
    (0x0600, 0x0605),   // Arabic number sign .. number mark above
    (0x061C, 0x061C),   // Arabic letter mark
    (0x06DD, 0x06DD),   // Arabic end of ayah
    (0x070F, 0x070F),   // Syriac abbreviation mark
    (0x0890, 0x0891),   // Arabic pound mark above, piastre mark above
    (0x08E2, 0x08E2),   // Arabic disputed end of ayah
    (0x180E, 0x180E),   // Mongolian vowel separator
    (0x200B, 0x200F),   // zero width space .. right-to-left mark
    (0x202A, 0x202E),   // left-to-right embedding .. right-to-left override
    (0x2060, 0x2064),   // word joiner .. invisible plus
    (0x2066, 0x206F),   // isolates, and the deprecated format characters
    (0xFEFF, 0xFEFF),   // zero width no-break space: the byte order mark
    (0xFFF9, 0xFFFB),   // interlinear annotation anchor .. terminator
    (0x110BD, 0x110BD), // Kaithi number sign
    (0x110CD, 0x110CD), // Kaithi number sign above
    (0x13430, 0x1343F), // Egyptian hieroglyph format controls
    (0x1BCA0, 0x1BCA3), // shorthand format letter overlap .. up step
    (0x1D173, 0x1D17A), // musical symbol begin beam .. end phrase
    (0xE0001, 0xE0001), // language tag
    (0xE0020, 0xE007F), // tag space .. cancel tag
];

/// Whether a character is one of Unicode's format characters ([`FORMAT_CHARACTERS`]).
fn is_format_character(character: char) -> bool {
    let code = u32::from(character);
    FORMAT_CHARACTERS
        .iter()
        .any(|&(first, last)| first <= code && code <= last)
}

/// What kind of character this is, for a message about a value that is not shown.
fn kind_of_character(character: char) -> String {
    match character {
        ' ' => "a space".to_owned(),
        '\t' => "a tab".to_owned(),
        '\n' | '\r' => "a line break".to_owned(),
        other if other.is_whitespace() => {
            format!("a white space character (U+{:04X})", u32::from(other))
        }
        other if other.is_control() => format!("a control character (U+{:04X})", u32::from(other)),
        other if is_format_character(other) => {
            format!("a format character (U+{:04X})", u32::from(other))
        }
        other => format!("the character U+{:04X}", u32::from(other)),
    }
}

/// What is wrong with a variable's value as part of a path, if anything: white space at its start or
/// its end, which a person cannot see and a path would keep, or a control character or a format
/// character (which Unicode lists as a category of its own, and most of which show nothing)
/// anywhere. It says what kind of character, with its code point, and where, as `has a space at its
/// end`, and never shows the value: the variable may be a credential's, and the message is printed.
fn problem_with_value(value: &str) -> Option<String> {
    let first = value.chars().next()?;
    if first.is_whitespace() {
        return Some(format!("has {} at its start", kind_of_character(first)));
    }
    if let Some(last) = value.chars().next_back()
        && last.is_whitespace()
    {
        return Some(format!("has {} at its end", kind_of_character(last)));
    }
    let count = value.chars().count();
    value.chars().enumerate().find_map(|(index, character)| {
        if character.is_control() {
            Some(format!(
                "has {} at position {}",
                kind_of_character(character),
                index + 1
            ))
        } else if is_format_character(character) {
            // The ends are said as they are for white space, since a byte order mark is at the
            // start and a zero-width space pasted with a value is at its end.
            let at = if index == 0 {
                "its start".to_owned()
            } else if index + 1 == count {
                "its end".to_owned()
            } else {
                format!("position {}", index + 1)
            };
            Some(format!("has {} at {at}", kind_of_character(character)))
        } else {
            None
        }
    })
}

/// Whether text is a variable name: letters, digits and underscores, not starting with a digit.
fn is_variable_name(name: &str) -> bool {
    let mut characters = name.chars();
    characters
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && characters.all(|character| character.is_ascii_alphanumeric() || character == '_')
}

/// The names of the variables a path names, each once, in the order they are written: `${A}`,
/// `${B:-text}` and `${A}` again are `A` and `B`. It reads the text as [`expand_variables`] does (the
/// text of a default runs to the first `}`, and is not read again), so the two agree on what is a
/// variable; a `${` that does not name one is not counted, and the path is an error where it is
/// filled in.
fn variables_named(text: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find("${") {
        let after = &rest[at + 2..];
        let Some(end) = after.find('}') else {
            break;
        };
        let inner = &after[..end];
        let name = inner.split_once(":-").map_or(inner, |(name, _)| name);
        if is_variable_name(name) && !names.iter().any(|known| known == name) {
            names.push(name.to_owned());
        }
        rest = &after[end + 1..];
    }
    names
}

/// Fill in `${NAME}` and `${NAME:-text}`. A variable that is not set, or is empty, is `text` when
/// there is one and an error when there is not. A value with white space at its start or its end,
/// or a control character or a format character anywhere, is an error that names the variable: it
/// is not trimmed, and not used as it is. A `$` that does not start `${` is itself, and the text of
/// a default runs to the first `}`: it is not filled in again.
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
            Some(value) => {
                if let Some(problem) = problem_with_value(&value) {
                    return Err(ExpandError::BadValue {
                        name: name.to_owned(),
                        problem,
                    });
                }
                out.push_str(&value);
            }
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
    /// The address of each resource that came from a fragment, with where it came from.
    origins: Vec<(String, Origin)>,
}

/// A label with its properties, and the file they came from and the include that found it, `None`
/// for `rollout.yml`.
struct Made {
    label: String,
    value: Value,
    from: Option<Origin>,
}

/// What an include of a path found.
enum Found {
    /// The files, in the order of their paths. When there are none, `near` is what a name or a
    /// pattern of the path would have found had case been ignored: the paths a system that ignores
    /// it would have given, so that the error can say so.
    Files {
        files: Vec<String>,
        near: Vec<String>,
    },
    /// A path with no pattern in it names a folder.
    Folder,
}

/// What reading the fragments has to say that is no error: [`ResolvedProject::notes`], and every
/// include under a section as data ([`ResolvedProject::section_includes`]).
#[derive(Default)]
struct Said {
    notes: Vec<String>,
    includes: Vec<SectionInclude>,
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
        said: &mut Said,
        json: &JsonFiles<'_>,
    ) -> Result<Built, ProjectError> {
        match plan {
            SectionPlan::Singleton(definition, include) => {
                let path = self.one_file(include, key)?;
                self.check_name(&path, include, definition, Position::Singleton, key)?;
                let mut value =
                    Value::Object(self.read_body(&path, &include.location, Shape::Resource)?);
                rebase_files(definition, &mut value, folder_of(&path));
                json.resolve_resource(definition, &mut value, key, folder_of(&path))?;
                Ok(Built {
                    section: value,
                    origins: vec![(
                        key.to_owned(),
                        Origin {
                            path,
                            found_by: include.found_by(),
                        },
                    )],
                })
            }
            SectionPlan::Labels(definition, slots) => {
                let mut made = Vec::new();
                for slot in slots {
                    match slot {
                        Slot::Label(label, value) => {
                            let mut value = value.clone();
                            json.resolve_resource(
                                definition,
                                &mut value,
                                &format!("{key}.{label}"),
                                "",
                            )?;
                            made.push(Made {
                                label: label.clone(),
                                value,
                                from: None,
                            });
                        }
                        Slot::Fragment(label, include) => {
                            let address = format!("{key}.{label}");
                            let path = self.one_file(include, &address)?;
                            self.check_name(&path, include, definition, Position::Label, &address)?;
                            let mut value = Value::Object(self.read_body(
                                &path,
                                &include.location,
                                Shape::Resource,
                            )?);
                            rebase_files(definition, &mut value, folder_of(&path));
                            json.resolve_resource(
                                definition,
                                &mut value,
                                &address,
                                folder_of(&path),
                            )?;
                            made.push(Made {
                                label: label.clone(),
                                value,
                                from: Some(Origin {
                                    path,
                                    found_by: include.found_by(),
                                }),
                            });
                        }
                        Slot::Files(includes) => {
                            for include in includes {
                                for path in self.files_of(include, key, said)? {
                                    made.extend(self.read_labels(
                                        &path,
                                        include,
                                        (definition, key),
                                        json,
                                    )?);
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
        (definition, key): (&Definition, &str),
        json: &JsonFiles<'_>,
    ) -> Result<Vec<Made>, ProjectError> {
        let (name, held) = self.check_name(path, include, definition, Position::Section, key)?;
        let shape = match held {
            Held::Kind => Shape::Resource,
            Held::Section => Shape::Labels,
        };
        let body = self.read_body(path, &include.location, shape)?;
        let folder = folder_of(path);
        match held {
            Held::Kind => {
                let label = label_from_name(&name, path, (&definition.kind, key))
                    .map_err(|message| invalid(&include.location, message))?;
                let mut value = Value::Object(body);
                rebase_files(definition, &mut value, folder);
                json.resolve_resource(definition, &mut value, &format!("{key}.{label}"), folder)?;
                Ok(vec![Made {
                    label,
                    value,
                    from: Some(origin_of(path, include)),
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
                    if label.contains(crate::leftover::RESERVED) {
                        return Err(invalid(
                            &include.location,
                            format!(
                                "{path}: {}",
                                crate::leftover::reserved_label_message(key, &label)
                            ),
                        ));
                    }
                    rebase_files(definition, &mut value, folder);
                    json.resolve_resource(
                        definition,
                        &mut value,
                        &format!("{key}.{label}"),
                        folder,
                    )?;
                    made.push(Made {
                        label,
                        value,
                        from: Some(origin_of(path, include)),
                    });
                }
                Ok(made)
            }
        }
    }

    /// The files an include under the section `section` finds, in the order of their paths. An
    /// include that finds none is an error, unless it is marked `optional`, which adds a note and
    /// no files. Every include is kept in `said` as data, with its section and whether it found
    /// files, since what it did not find under other variables is what import has to warn of.
    fn files_of(
        &self,
        include: &Include,
        section: &str,
        said: &mut Said,
    ) -> Result<Vec<String>, ProjectError> {
        let (files, near) = match self.find(include)? {
            Found::Folder => {
                return Err(invalid(
                    &include.location,
                    format!("{} is a folder, not a file", include.named()),
                ));
            }
            Found::Files { files, near } => (files, near),
        };
        if files.is_empty() {
            if !include.optional {
                return Err(invalid(&include.location, missing(include, true, &near)));
            }
            // `optional` allows an absence. A name or a pattern that finds something only when case
            // is ignored is not that: it is a mistake in the path or in a variable, and the plan
            // that went on would read what the files hold as taken out of the project. It is an
            // error, as the miss of an include that is not optional is.
            if !near.is_empty() {
                return Err(invalid(&include.location, missed_by_case(include, &near)));
            }
            said.notes
                .push(format!("{} (optional) matched no files", include.shown()));
        }
        said.includes.push(SectionInclude {
            section: section.to_owned(),
            written: include.written.clone(),
            searched: include.shown(),
            variables: include.variables.clone(),
            optional: include.optional,
            found: !files.is_empty(),
        });
        Ok(files)
    }

    /// The one file an include under a label or under a singleton names. A pattern is fine when
    /// it finds exactly one.
    fn one_file(&self, include: &Include, holder: &str) -> Result<String, ProjectError> {
        match self.find(include)? {
            Found::Folder => Err(invalid(
                &include.location,
                format!("{} is a folder, not a file", include.named()),
            )),
            Found::Files { mut files, near } => match files.len() {
                0 => Err(invalid(&include.location, missing(include, false, &near))),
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
    ///
    /// Every name of the path is matched against the listing of its folder, exactly. A name with
    /// no pattern in it is not handed to the file system to be looked up, as the folders were:
    /// the file system ignores case on Windows and macOS and honours it on Linux, so a path would
    /// find a fragment on one machine and nothing on another, and with `optional` the run that
    /// found nothing would plan to remove what the other made. Matched against the listing, a
    /// path finds the same files on every system, and a name that differs only in case is no match.
    /// A pattern is matched exactly too. A name or a pattern that finds nothing in a folder, and
    /// would have found something there had case been ignored, leaves a guess for the error
    /// ([`near_by_case`]), at a level with a pattern in it as at a plain name: that is a mistake of
    /// case, and not the absence that `optional` allows.
    ///
    /// A folder is listed whole, and an entry in it that cannot be examined (a link whose target is
    /// gone, a name that is not text) is an error only where its name could be the one the path is
    /// looking for at that level: the name written there, or a name the pattern written there
    /// matches (a name that starts with a dot only by a pattern that starts with one). What lies
    /// behind such an entry could be a fragment, and the plan would read it as taken out of the
    /// project. Any other entry is passed over: nothing the path could find is behind it, whatever
    /// it is (an editor's lock file beside `rollout.yml`, a `result` or `bazel-*` link, a link into
    /// a submodule that is not checked out). A name that is not text is decided on its lossy form.
    fn find(&self, include: &Include) -> Result<Found, ProjectError> {
        let cannot_read = |folder: &str, reason: &str| {
            invalid(
                &include.location,
                format!(
                    "{}: cannot read the folder {}: {reason}",
                    include.named(),
                    if folder.is_empty() { "." } else { folder }
                ),
            )
        };
        let listing = |folder: &str| {
            self.files
                .list(folder)
                .map_err(|reason| cannot_read(folder, &reason))
        };
        let segments = &include.segments;
        let mut level = vec![String::new()];
        // What a name or a pattern of the path would have found had case been ignored, as the paths
        // a system that ignores it would have given: for the error that says so.
        let mut near: Vec<String> = Vec::new();
        for (index, segment) in segments.iter().enumerate() {
            let last = index + 1 == segments.len();
            let mut next = Vec::new();
            if segment == ".." {
                // `..` is not a name in a listing: it goes up a folder, and has no case. Only a
                // path of nothing else ends in one.
                if last {
                    return Ok(Found::Folder);
                }
                for folder in &level {
                    next.push(join_path(folder, segment));
                }
                level = next;
                continue;
            }
            let wanted = if last {
                EntryKind::File
            } else {
                EntryKind::Folder
            };
            for folder in &level {
                let mut listed = listing(folder)?;
                // In the order of their names, so that the entry an error names does not depend on
                // the order the system lists a folder in.
                listed.sort_by(|a, b| a.0.cmp(&b.0));
                // The names of the path after this one, which a guess carries on the end.
                let rest = segments[index + 1..].join("/");
                if is_pattern(segment) {
                    let found_before = next.len();
                    for (name, kind) in &listed {
                        // As in a shell, a name that starts with a dot is matched only by a
                        // pattern that starts with one: `.git` and an editor's leftovers are not
                        // found by a `*`.
                        if name.starts_with('.') && !segment.starts_with('.') {
                            continue;
                        }
                        if !glob_match(segment, name) {
                            continue;
                        }
                        match kind {
                            // Its name could be one this pattern is looking for here, and nothing
                            // says what it is or what lies behind it.
                            EntryKind::Unexaminable(reason) => {
                                return Err(cannot_read(folder, reason));
                            }
                            kind if *kind == wanted => next.push(join_path(folder, name)),
                            _ => {}
                        }
                    }
                    // The pattern found nothing it wants in this folder. What it would have found
                    // had case been ignored is a guess for the error, and the reason that nothing
                    // found here is a mistake of case and not an absence.
                    if next.len() == found_before {
                        near_by_case(&mut near, folder, &listed, (segment, &rest), &wanted);
                    }
                    continue;
                }
                // The name written here: an entry called that, and one that cannot be examined is
                // not passed over.
                if let Some((_, EntryKind::Unexaminable(reason))) =
                    listed.iter().find(|(name, kind)| {
                        name == segment && matches!(kind, EntryKind::Unexaminable(_))
                    })
                {
                    return Err(cannot_read(folder, reason));
                }
                match listed.iter().find(|(name, _)| name == segment) {
                    Some((_, kind)) if *kind == wanted => next.push(join_path(folder, segment)),
                    // A path that is only names, and names a folder, is said to: it is not taken
                    // for a file that is not there.
                    Some((_, EntryKind::Folder)) if last && !include.has_pattern() => {
                        return Ok(Found::Folder);
                    }
                    Some(_) => {}
                    None => near_by_case(&mut near, folder, &listed, (segment, &rest), &wanted),
                }
            }
            level = next;
        }
        // In the order of their paths, compared name by name, so that `a/b` comes before `a-b/c`,
        // as it would in a walk of the folders.
        level.sort_by(|a, b| a.split('/').cmp(b.split('/')));
        level.dedup();
        Ok(Found::Files { files: level, near })
    }

    /// A fragment's contents as a map. An empty file is an empty map. `shape` says what the map is,
    /// which decides where an `$include` would be one: it is refused there, since a fragment cannot
    /// include another, and deeper in it is a value's own.
    fn read_body(
        &self,
        path: &str,
        location: &str,
        shape: Shape,
    ) -> Result<Map<String, Value>, ProjectError> {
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
        if let Some(found) = include_in_body(&body, shape) {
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

/// What a name, or a pattern, of a path would have found in a folder had case been ignored, added to
/// `near` as the paths a system that ignores case would have given: each entry of the listing of
/// the kind the path wants here that the name or pattern matches when both are lowered, as the
/// folder and the rest of the path (`rest`, the names after this one) as written. A name with no
/// pattern in it matches the entries that are the same name in another case. As in a shell, a name
/// that starts with a dot is matched only by a pattern that starts with one, and an entry that
/// cannot be examined is not one: nothing can be seen of it, so nothing is guessed from it (the
/// walk has already stopped for one that the name or pattern matches as it is written).
fn near_by_case(
    near: &mut Vec<String>,
    folder: &str,
    listed: &[(String, EntryKind)],
    (segment, rest): (&str, &str),
    wanted: &EntryKind,
) {
    let segment_lowered = segment.to_lowercase();
    for (name, kind) in listed {
        if kind != wanted || (name.starts_with('.') && !segment.starts_with('.')) {
            continue;
        }
        if glob_match(&segment_lowered, &name.to_lowercase()) {
            let here = join_path(folder, name);
            near.push(if rest.is_empty() {
                here
            } else {
                format!("{here}/{rest}")
            });
        }
    }
}

/// How an include found nothing: it matched no files, or names no file.
fn how_it_missed(include: &Include) -> String {
    let named = include.named();
    if include.has_pattern() {
        format!("{named} matched no files")
    } else {
        format!("{named}: no such file")
    }
}

/// What is said of an `optional` include that found nothing while a name or a pattern of its path
/// finds something when case is ignored. `near` is what the path would have found had case been
/// ignored, and is not empty.
fn missed_by_case(include: &Include, near: &[String]) -> String {
    let how = how_it_missed(include);
    let guess = did_you_mean(near).unwrap_or_default();
    format!(
        "{how}; {guess} `optional` allows an include to find nothing, not to miss a name that is there in another case: that is a mistake in the path or in a variable, and what the files hold would read as taken out of the project. Write the name as it is there"
    )
}

/// What is said of an include that found no file, or names none. `near` is what a name or a pattern
/// of the path would have found had case been ignored.
fn missing(include: &Include, under_a_section: bool, near: &[String]) -> String {
    let how = how_it_missed(include);
    match (under_a_section, did_you_mean(near)) {
        (true, Some(guess)) => format!(
            "{how}; {guess} If finding nothing is all right, write it as {{ path: ..., optional: true }}"
        ),
        (true, None) => {
            format!("{how}; if that is all right, write it as {{ path: ..., optional: true }}")
        }
        (false, Some(guess)) => format!("{how}; {guess}"),
        (false, None) => how,
    }
}

/// The question that says what a name or a pattern of a path would have found had case been
/// ignored, as a system that ignores it would have found it: at most three of the paths, in order,
/// and how many more there are. `None` when nothing was near.
fn did_you_mean(near: &[String]) -> Option<String> {
    let mut paths: Vec<&str> = near.iter().map(String::as_str).collect();
    paths.sort_unstable();
    paths.dedup();
    if paths.is_empty() {
        return None;
    }
    let more = paths.len().saturating_sub(3);
    paths.truncate(3);
    let rest = if more > 0 {
        format!(" (and {more} more)")
    } else {
        String::new()
    };
    Some(format!("did you mean {}{rest}?", paths.join(", ")))
}

/// A fragment's path with the include that found it.
fn origin_of(path: &str, include: &Include) -> Origin {
    Origin {
        path: path.to_owned(),
        found_by: include.found_by(),
    }
}

/// The labels in the order they are written, with the section they make. A label made twice is an
/// error that names both files.
fn assemble(key: &str, made: Vec<Made>) -> Result<Built, ProjectError> {
    let mut section = Map::new();
    let mut origins = Vec::new();
    let mut first_from: BTreeMap<String, Option<String>> = BTreeMap::new();
    for Made { label, value, from } in made {
        let path = from.as_ref().map(|origin| origin.path.clone());
        if let Some(earlier) = first_from.get(&label) {
            let address = format!("{key}.{label}");
            let message = match (earlier, &path) {
                (Some(a), Some(b)) if a == b => format!(
                    "{a} is included more than once, and defines this label each time; a label is defined in one file"
                ),
                _ => format!(
                    "this label is defined in {} and in {}; a label is defined in one file",
                    earlier.as_deref().unwrap_or("rollout.yml"),
                    path.as_deref().unwrap_or("rollout.yml")
                ),
            };
            return Err(invalid(&address, message));
        }
        first_from.insert(label.clone(), path);
        if let Some(origin) = from {
            origins.push((format!("{key}.{label}"), origin));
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
fn label_from_name(
    name: &str,
    path: &str,
    (kind, section): (&str, &str),
) -> Result<String, String> {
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
    if name.contains(crate::leftover::RESERVED) {
        return Err(format!(
            "{path}: {}",
            crate::leftover::reserved_label_message(section, name)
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
