//! Tests of `$include`: how fragments are found, read, typed and joined into a project, without a
//! project folder and without the real environment. The files are in memory and the variables are
//! a list.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use rollout_resources::Definition;
use serde_json::{Map, Value, json};

use super::{
    ChosenFragment, DiskFiles, EntryKind, FoundBy, INCLUDE_KEY, Origins, Project, ProjectError,
    ProjectFiles, ResolvedProject, SectionInclude,
};
use crate::merge_into_written_for;

const HEADER: &str = "environments:\n  production:\n    universe: 100\n";

fn definitions() -> Vec<Definition> {
    rollout_resources::builtin().unwrap()
}

/// The files of a project, in memory, which remember what was asked of them. A folder lists its
/// entries in reverse order, so that a test that finds files in the order of their paths shows it
/// is the finding that sorts them, and not the listing.
struct Memory {
    files: BTreeMap<String, String>,
    reads: RefCell<Vec<String>>,
    lists: RefCell<Vec<String>>,
}

impl Memory {
    fn new(files: &[(&str, &str)]) -> Self {
        Self {
            files: files
                .iter()
                .map(|(path, text)| ((*path).to_owned(), (*text).to_owned()))
                .collect(),
            reads: RefCell::new(Vec::new()),
            lists: RefCell::new(Vec::new()),
        }
    }

    fn touched(&self) -> usize {
        self.reads.borrow().len() + self.lists.borrow().len()
    }
}

impl ProjectFiles for Memory {
    fn list(&self, folder: &str) -> Result<Vec<(String, EntryKind)>, String> {
        self.lists.borrow_mut().push(folder.to_owned());
        let prefix = if folder.is_empty() {
            String::new()
        } else {
            format!("{folder}/")
        };
        let mut names: BTreeMap<String, EntryKind> = BTreeMap::new();
        for path in self.files.keys() {
            let Some(rest) = path.strip_prefix(&prefix) else {
                continue;
            };
            match rest.split_once('/') {
                Some((inside, _)) => {
                    names.insert(inside.to_owned(), EntryKind::Folder);
                }
                None => {
                    names.insert(rest.to_owned(), EntryKind::File);
                }
            }
        }
        Ok(names.into_iter().rev().collect())
    }

    fn read(&self, path: &str) -> Result<String, String> {
        self.reads.borrow_mut().push(path.to_owned());
        self.files
            .get(path)
            .cloned()
            .ok_or_else(|| "no such file".to_owned())
    }
}

/// The files of a project on a system that ignores case, as Windows's and macOS's do: a folder
/// asked for in another case is the folder of that name, and lists what it holds. [`Memory`] is the
/// other kind, as Linux's is.
struct IgnoresCase(Memory);

impl IgnoresCase {
    fn new(files: &[(&str, &str)]) -> Self {
        Self(Memory::new(files))
    }
}

impl ProjectFiles for IgnoresCase {
    fn list(&self, folder: &str) -> Result<Vec<(String, EntryKind)>, String> {
        let wanted: Vec<String> = folder
            .split('/')
            .filter(|name| !name.is_empty())
            .map(str::to_lowercase)
            .collect();
        let mut names: BTreeMap<String, EntryKind> = BTreeMap::new();
        for path in self.0.files.keys() {
            let parts: Vec<&str> = path.split('/').collect();
            let inside = parts.len() > wanted.len()
                && parts
                    .iter()
                    .zip(&wanted)
                    .all(|(part, want)| part.to_lowercase() == *want);
            if inside {
                let kind = if parts.len() == wanted.len() + 1 {
                    EntryKind::File
                } else {
                    EntryKind::Folder
                };
                names.insert(parts[wanted.len()].to_owned(), kind);
            }
        }
        Ok(names.into_iter().rev().collect())
    }

    fn read(&self, path: &str) -> Result<String, String> {
        let wanted = path.to_lowercase();
        self.0
            .files
            .iter()
            .find(|(known, _)| known.to_lowercase() == wanted)
            .map(|(_, text)| text.clone())
            .ok_or_else(|| "no such file".to_owned())
    }
}

/// Files in memory, where listing one folder fails the way [`DiskFiles`] fails for a folder it
/// cannot list at all: with the reason, and no entries.
struct CannotList {
    files: Memory,
    folder: &'static str,
}

impl ProjectFiles for CannotList {
    fn list(&self, folder: &str) -> Result<Vec<(String, EntryKind)>, String> {
        if folder == self.folder {
            return Err(format!(
                "{} cannot be listed (permission denied)",
                if folder.is_empty() { "." } else { folder }
            ));
        }
        self.files.list(folder)
    }

    fn read(&self, path: &str) -> Result<String, String> {
        self.files.read(path)
    }
}

/// Files in memory with entries among them that cannot be examined, as [`DiskFiles`] lists a link
/// whose target is gone or a name that is not text: each of `entries` is a folder and a name in it.
struct WithUnexaminable {
    files: Memory,
    entries: Vec<(&'static str, &'static str)>,
}

impl ProjectFiles for WithUnexaminable {
    fn list(&self, folder: &str) -> Result<Vec<(String, EntryKind)>, String> {
        let mut listed = self.files.list(folder)?;
        for (at, name) in &self.entries {
            if *at == folder {
                let shown = if folder.is_empty() {
                    (*name).to_owned()
                } else {
                    format!("{folder}/{name}")
                };
                listed.push((
                    (*name).to_owned(),
                    EntryKind::Unexaminable(format!(
                        "{shown} is a link that cannot be followed (the target is gone)"
                    )),
                ));
            }
        }
        Ok(listed)
    }

    fn read(&self, path: &str) -> Result<String, String> {
        self.files.read(path)
    }
}

fn parse(yaml: &str) -> Project {
    Project::from_yaml_str(&format!("{HEADER}{yaml}")).unwrap()
}

fn resolve_on(
    yaml: &str,
    files: &dyn ProjectFiles,
    variables: &[(&str, &str)],
) -> Result<ResolvedProject, ProjectError> {
    let lookup = |name: &str| {
        variables
            .iter()
            .find(|(known, _)| *known == name)
            .map(|(_, value)| (*value).to_owned())
    };
    parse(yaml).resolve_includes(&definitions(), files, &lookup)
}

fn resolve_with(
    yaml: &str,
    files: &Memory,
    variables: &[(&str, &str)],
) -> Result<ResolvedProject, ProjectError> {
    resolve_on(yaml, files, variables)
}

fn resolved(yaml: &str, files: &Memory) -> ResolvedProject {
    resolve_with(yaml, files, &[]).unwrap()
}

fn error_on(yaml: &str, files: &dyn ProjectFiles, variables: &[(&str, &str)]) -> String {
    resolve_on(yaml, files, variables).unwrap_err().to_string()
}

fn error_with(yaml: &str, files: &Memory, variables: &[(&str, &str)]) -> String {
    error_on(yaml, files, variables)
}

fn error(yaml: &str, files: &Memory) -> String {
    error_with(yaml, files, &[])
}

fn section<'a>(found: &'a ResolvedProject, name: &str) -> &'a Value {
    &found.project.sections[name]
}

fn labels(found: &ResolvedProject, name: &str) -> Vec<String> {
    section(found, name)
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect()
}

// ------------------------------------------------------------- where `$include` goes

#[test]
fn a_label_takes_its_resource_from_the_file_its_include_names() {
    let files = Memory::new(&[(
        "maps/forest/map.place.yml",
        "name: Forest Run\nfile: forest.rbxl\n",
    )]);
    let found = resolved(
        "places:\n  start:\n    $include: maps/forest/map.place.yml\n",
        &files,
    );
    assert_eq!(
        section(&found, "places"),
        &json!({"start": {"name": "Forest Run", "file": "maps/forest/forest.rbxl"}})
    );
    assert_eq!(
        found.origins.get("places.start"),
        Some("maps/forest/map.place.yml")
    );
    assert!(found.notes.is_empty());
    assert!(!found.project.has_includes());
}

#[test]
fn the_label_is_the_one_written_in_the_project_whatever_the_file_is_called() {
    let files = Memory::new(&[("elsewhere/forest.place.yml", "name: Forest Run\n")]);
    let found = resolved(
        "places:\n  start:\n    $include: elsewhere/forest.place.yml\n",
        &files,
    );
    assert_eq!(labels(&found, "places"), ["start"]);
}

#[test]
fn a_section_takes_the_labels_a_section_file_holds() {
    let files = Memory::new(&[(
        "shop.passes.yml",
        "vip:\n  price: 499\ngold:\n  price: 999\n  name: Gold\n",
    )]);
    let found = resolved("passes:\n  $include: shop.passes.yml\n", &files);
    assert_eq!(
        section(&found, "passes"),
        &json!({"vip": {"price": 499}, "gold": {"price": 999, "name": "Gold"}})
    );
    // The labels are in the order the file has them.
    assert_eq!(labels(&found, "passes"), ["vip", "gold"]);
    assert_eq!(found.origins.get("passes.vip"), Some("shop.passes.yml"));
    assert_eq!(found.origins.get("passes.gold"), Some("shop.passes.yml"));
}

#[test]
fn a_section_takes_one_label_from_a_file_named_for_it() {
    let files = Memory::new(&[("passes/vip.pass.yml", "price: 499\nname: VIP\n")]);
    let found = resolved("passes:\n  $include: passes/vip.pass.yml\n", &files);
    assert_eq!(
        section(&found, "passes"),
        &json!({"vip": {"price": 499, "name": "VIP"}})
    );
    assert_eq!(found.origins.get("passes.vip"), Some("passes/vip.pass.yml"));
}

#[test]
fn a_section_include_sits_among_the_labels_and_keeps_the_order_they_are_written_in() {
    let files = Memory::new(&[(
        "shop.passes.yml",
        "middle:\n  price: 2\nsecond:\n  price: 3\n",
    )]);
    let found = resolved(
        "passes:\n  first:\n    price: 1\n  $include: shop.passes.yml\n  last:\n    price: 4\n",
        &files,
    );
    assert_eq!(
        labels(&found, "passes"),
        ["first", "middle", "second", "last"]
    );
    // What is written in the project has no fragment, and says so.
    assert_eq!(found.origins.get("passes.first"), None);
    assert_eq!(found.origins.get("passes.last"), None);
    assert_eq!(found.origins.get("passes.middle"), Some("shop.passes.yml"));
}

#[test]
fn a_singleton_takes_its_properties_from_a_file() {
    let files = Memory::new(&[(
        "game.experience.yml",
        "visibility: public\ndevices: [desktop, mobile]\n",
    )]);
    let found = resolved("experience:\n  $include: game.experience.yml\n", &files);
    assert_eq!(
        section(&found, "experience"),
        &json!({"visibility": "public", "devices": ["desktop", "mobile"]})
    );
    assert_eq!(found.origins.get("experience"), Some("game.experience.yml"));
}

#[test]
fn a_project_may_use_every_position_at_once() {
    let files = Memory::new(&[
        ("game.experience.yml", "visibility: private\n"),
        ("maps/forest.place.yml", "name: Forest\n"),
        ("shop.passes.yml", "vip:\n  price: 1\n"),
        ("badges/a/first.badge.yml", "name: First\n"),
    ]);
    let found = resolved(
        "experience:\n  $include: game.experience.yml\nplaces:\n  start:\n    $include: maps/forest.place.yml\n  other:\n    name: Other\npasses:\n  $include: shop.passes.yml\nbadges:\n  $include: badges/*/*.badge.yml\n",
        &files,
    );
    assert_eq!(
        found.project.sections.keys().collect::<Vec<_>>(),
        ["experience", "places", "passes", "badges"]
    );
    assert_eq!(labels(&found, "places"), ["start", "other"]);
    assert_eq!(labels(&found, "badges"), ["first"]);
    // The experience, the place with a file, the pass and the badge. The place written in the
    // project is not among them.
    assert_eq!(found.origins.iter().count(), 4);
    assert_eq!(found.origins.get("places.other"), None);
}

#[test]
fn a_yaml_extension_works_as_yml_does() {
    let files = Memory::new(&[
        ("shop.passes.yaml", "vip:\n  price: 1\n"),
        ("extra/gold.pass.yaml", "price: 2\n"),
    ]);
    let found = resolved(
        "passes:\n  $include:\n    - shop.passes.yaml\n    - extra/gold.pass.yaml\n",
        &files,
    );
    assert_eq!(labels(&found, "passes"), ["vip", "gold"]);
}

// ------------------------------------------------------------------- the value

#[test]
fn the_value_is_a_path_a_map_with_a_path_or_a_list_of_those() {
    let files = Memory::new(&[
        ("a.passes.yml", "a:\n  price: 1\n"),
        ("b.passes.yml", "b:\n  price: 2\n"),
        ("c/c.pass.yml", "price: 3\n"),
    ]);
    // A path.
    let found = resolved("passes:\n  $include: a.passes.yml\n", &files);
    assert_eq!(labels(&found, "passes"), ["a"]);
    // A map with a path.
    let found = resolved("passes:\n  $include:\n    path: b.passes.yml\n", &files);
    assert_eq!(labels(&found, "passes"), ["b"]);
    // A map with a path and optional.
    let found = resolved(
        "passes:\n  $include:\n    path: b.passes.yml\n    optional: true\n",
        &files,
    );
    assert_eq!(labels(&found, "passes"), ["b"]);
    // A list of paths and maps, joined in the order written.
    let found = resolved(
        "passes:\n  $include:\n    - b.passes.yml\n    - { path: c/c.pass.yml }\n    - a.passes.yml\n",
        &files,
    );
    assert_eq!(labels(&found, "passes"), ["b", "c", "a"]);
    // The same, under a label: a path, and a map with a path.
    let found = resolved(
        "passes:\n  one:\n    $include: c/c.pass.yml\n  two:\n    $include: { path: c/c.pass.yml }\n",
        &files,
    );
    assert_eq!(labels(&found, "passes"), ["one", "two"]);
}

#[test]
fn a_value_that_is_not_a_path_a_map_or_a_list_is_an_error_where_it_is_written() {
    let files = Memory::new(&[]);
    for (value, wanted) in [
        ("5", "found number"),
        ("true", "found boolean"),
        ("null", "found null"),
        ("[[a.passes.yml]]", "found list"),
        ("{ path: 5 }", "`path` must be text, found number"),
        ("{ optional: true }", "missing `path`"),
        (
            "{ path: a, optional: sure }",
            "`optional` must be true or false",
        ),
        ("{ path: a, glob: b }", "unknown key `glob`"),
        ("[]", "an empty list includes nothing"),
    ] {
        let message = error(&format!("passes:\n  $include: {value}\n"), &files);
        assert!(message.contains("passes.$include"), "{value}: {message}");
        assert!(message.contains(wanted), "{value}: {message}");
    }
    // A position in a list is named by its number.
    let message = error(
        "passes:\n  $include:\n    - a.passes.yml\n    - 7\n",
        &files,
    );
    assert!(message.contains("passes.$include.1:"), "{message}");
}

// ----------------------------------------------------------------------- variables

#[test]
fn a_variable_in_a_path_is_filled_in_from_the_environment() {
    let files = Memory::new(&[("maps/forest/map.place.yml", "name: Forest\n")]);
    let found = resolve_with(
        "places:\n  start:\n    $include: maps/${MAP}/map.place.yml\n",
        &files,
        &[("MAP", "forest")],
    )
    .unwrap();
    assert_eq!(
        found.origins.get("places.start"),
        Some("maps/forest/map.place.yml")
    );
    // Written back, it is still the variable: the project as written is not changed by this.
    let written = parse("places:\n  start:\n    $include: maps/${MAP}/map.place.yml\n");
    assert_eq!(
        written.sections["places"]["start"][INCLUDE_KEY],
        json!("maps/${MAP}/map.place.yml")
    );
}

#[test]
fn a_default_is_used_when_the_variable_is_not_set_or_is_empty_and_never_otherwise() {
    let files = Memory::new(&[
        ("maps/forest/map.place.yml", "name: Forest\n"),
        ("maps/desert/map.place.yml", "name: Desert\n"),
    ]);
    let yaml = "places:\n  start:\n    $include: maps/${MAP:-forest}/map.place.yml\n";
    for variables in [&[][..], &[("MAP", "")]] {
        let found = resolve_with(yaml, &files, variables).unwrap();
        assert_eq!(
            found.origins.get("places.start"),
            Some("maps/forest/map.place.yml")
        );
    }
    let found = resolve_with(yaml, &files, &[("MAP", "desert")]).unwrap();
    assert_eq!(
        found.origins.get("places.start"),
        Some("maps/desert/map.place.yml")
    );
}

#[test]
fn a_default_may_be_empty_and_holds_whatever_comes_before_the_first_closing_brace() {
    let files = Memory::new(&[
        ("shop.passes.yml", "a:\n  price: 1\n"),
        ("shop-extra.passes.yml", "b:\n  price: 2\n"),
        ("deep/er/x.passes.yml", "c:\n  price: 3\n"),
    ]);
    // `${SUFFIX:-}` is nothing when SUFFIX is not set.
    let found = resolved("passes:\n  $include: shop${SUFFIX:-}.passes.yml\n", &files);
    assert_eq!(labels(&found, "passes"), ["a"]);
    let found = resolve_with(
        "passes:\n  $include: shop${SUFFIX:-}.passes.yml\n",
        &files,
        &[("SUFFIX", "-extra")],
    )
    .unwrap();
    assert_eq!(labels(&found, "passes"), ["b"]);
    // The text of a default may hold a slash, which makes folders, and a `$`.
    let found = resolved(
        "passes:\n  $include: ${WHERE:-deep/er}/x.passes.yml\n",
        &files,
    );
    assert_eq!(labels(&found, "passes"), ["c"]);
    // A default is not filled in again.
    let message = error(
        "passes:\n  $include: ${A:-${B}}/x.passes.yml\n",
        &Memory::new(&[]),
    );
    assert!(message.contains("no such file"), "{message}");
    assert!(message.contains("${B}/x.passes.yml"), "{message}");
}

#[test]
fn a_variable_that_is_not_set_and_has_no_default_is_an_error_that_names_it_and_the_include() {
    let files = Memory::new(&[("maps/forest/map.place.yml", "name: Forest\n")]);
    let message = error(
        "places:\n  start:\n    $include: maps/${MAP}/map.place.yml\n",
        &files,
    );
    assert!(message.contains("places.start.$include"), "{message}");
    assert!(message.contains("maps/${MAP}/map.place.yml"), "{message}");
    assert!(
        message.contains("the environment variable `MAP` is not set, or is empty"),
        "{message}"
    );
    assert!(message.contains("${MAP:-text}"), "{message}");
}

#[test]
fn an_empty_variable_counts_as_not_set_so_it_cannot_quietly_change_what_a_path_names() {
    let files = Memory::new(&[("maps/map.place.yml", "name: Maps\n")]);
    let message = error_with(
        "places:\n  start:\n    $include: maps/${MAP}/map.place.yml\n",
        &files,
        &[("MAP", "")],
    );
    assert!(
        message.contains("`MAP` is not set, or is empty"),
        "{message}"
    );
    assert_eq!(files.touched(), 0);
}

#[test]
fn every_variable_is_checked_before_any_file_is_read() {
    // The first include names a file that is not there, which would be an error once it is
    // read; the second names a variable that is not set. The variable comes first, because
    // nothing is read until every include has its path.
    let files = Memory::new(&[]);
    let message = error(
        "passes:\n  $include:\n    - missing.passes.yml\n    - seasonal/${SEASON}/x.pass.yml\n",
        &files,
    );
    assert!(message.contains("`SEASON`"), "{message}");
    assert!(message.contains("passes.$include.1"), "{message}");
    assert_eq!(files.touched(), 0, "a file was looked for first");
}

#[test]
fn a_variable_that_is_written_wrong_is_an_error_that_says_how() {
    let files = Memory::new(&[]);
    for (path, wanted) in [
        ("maps/${MAP/x.place.yml", "has no closing `}`"),
        ("maps/${}/x.place.yml", "`${}` does not name a variable"),
        (
            "maps/${1MAP}/x.place.yml",
            "`${1MAP}` does not name a variable",
        ),
        (
            "maps/${MAP-x}/x.place.yml",
            "`${MAP-x}` does not name a variable",
        ),
        (
            "maps/${MA P}/x.place.yml",
            "`${MA P}` does not name a variable",
        ),
    ] {
        let message = error(&format!("places:\n  $include: \"{path}\"\n"), &files);
        assert!(message.contains(wanted), "{path}: {message}");
        assert!(message.contains("places.$include"), "{path}: {message}");
    }
}

#[test]
fn a_dollar_sign_that_does_not_open_a_variable_is_a_dollar_sign() {
    let files = Memory::new(&[("a$b/x.passes.yml", "vip:\n  price: 1\n")]);
    let found = resolved("passes:\n  $include: a$b/x.passes.yml\n", &files);
    assert_eq!(labels(&found, "passes"), ["vip"]);
}

#[test]
fn a_value_with_white_space_at_an_end_or_a_control_character_is_an_error_that_names_the_variable() {
    // A trailing newline from a pasted CI secret, a space from a quoted line of `.env`, a stray
    // control character: none of them can be meant, and trimmed silently or used as they are, each
    // would make the path find nothing (an `optional` include then plans to remove what its
    // fragments hold). Each is an error that names the variable and says what is wrong with the
    // value, and what kind of character and where, and does not print the value.
    let files = Memory::new(&[("seasonal/winter/gold.pass.yml", "name: Gold\n")]);
    for yaml in [
        "passes:\n  $include: { path: 'seasonal/${SEASON}/*.pass.yml', optional: true }\n",
        "passes:\n  $include: 'seasonal/${SEASON}/*.pass.yml'\n",
        "passes:\n  gold:\n    $include: 'seasonal/${SEASON}/gold.pass.yml'\n",
    ] {
        for (value, wanted) in [
            ("winter ", "has a space at its end"),
            (" winter", "has a space at its start"),
            ("winter\n", "has a line break at its end"),
            ("winter\r\n", "has a line break at its end"),
            ("\nwinter", "has a line break at its start"),
            ("\twinter", "has a tab at its start"),
            ("winter\t", "has a tab at its end"),
            (" ", "has a space at its start"),
            (
                "win\u{7}ter",
                "has a control character (U+0007) at position 4",
            ),
            ("win\tter", "has a tab at position 4"),
            ("win\nter", "has a line break at position 4"),
            (
                "win\u{7f}ter",
                "has a control character (U+007F) at position 4",
            ),
            (
                "winter\u{a0}",
                "has a white space character (U+00A0) at its end",
            ),
        ] {
            let message = error_with(yaml, &files, &[("SEASON", value)]);
            assert!(
                message.contains("the environment variable `SEASON` "),
                "{value:?}: {message}"
            );
            assert!(message.contains(wanted), "{value:?}: {message}");
            // It says where the include is and that the value is not trimmed.
            assert!(message.contains("$include"), "{value:?}: {message}");
            assert!(message.contains("not trimmed"), "{value:?}: {message}");
            // The value is not printed, whatever the variable is called.
            assert!(!message.contains("winter"), "{value:?}: {message}");
        }
    }
    // Nothing was read for it: the variables are checked before any file is.
    assert_eq!(files.touched(), 0);
}

#[test]
fn a_value_with_a_format_character_anywhere_is_an_error_that_names_the_variable_the_code_point_and_where()
 {
    // The nineteenth reading's second finding: a character that Unicode calls a format is neither
    // white space nor a control, and nobody can see most of them. A zero-width space is what chat and
    // web pages put in pasted text, and a byte order mark is what a file saved by a Windows editor
    // starts with. The path finds nothing, and an `optional` include turned that into a note that
    // reads like the right path and a plan that removed what the fragments hold.
    let files = Memory::new(&[("seasonal/winter/gold.pass.yml", "name: Gold\n")]);
    for yaml in [
        "passes:\n  $include: { path: 'seasonal/${SEASON}/*.pass.yml', optional: true }\n",
        "passes:\n  $include: 'seasonal/${SEASON}/*.pass.yml'\n",
        "passes:\n  gold:\n    $include: 'seasonal/${SEASON}/gold.pass.yml'\n",
    ] {
        for (value, wanted) in [
            (
                "winter\u{200B}",
                "has a format character (U+200B) at its end",
            ),
            (
                "\u{FEFF}winter",
                "has a format character (U+FEFF) at its start",
            ),
            (
                "winter\u{2060}",
                "has a format character (U+2060) at its end",
            ),
            (
                "winter\u{200E}",
                "has a format character (U+200E) at its end",
            ),
            (
                "win\u{00AD}ter",
                "has a format character (U+00AD) at position 4",
            ),
            (
                "win\u{200C}ter",
                "has a format character (U+200C) at position 4",
            ),
            (
                "wint\u{202E}er",
                "has a format character (U+202E) at position 5",
            ),
            // The code point is four digits at least, and five or six where it needs them.
            (
                "win\u{E0020}ter",
                "has a format character (U+E0020) at position 4",
            ),
            ("\u{200B}", "has a format character (U+200B) at its start"),
            // The first of two is the one that is said.
            (
                "\u{200D}winter\u{200B}",
                "has a format character (U+200D) at its start",
            ),
        ] {
            let message = error_with(yaml, &files, &[("SEASON", value)]);
            assert!(
                message.contains("the environment variable `SEASON` "),
                "{value:?}: {message}"
            );
            assert!(message.contains(wanted), "{value:?}: {message}");
            // It says where the include is and that the value is not trimmed, and never shows it.
            assert!(message.contains("$include"), "{value:?}: {message}");
            assert!(message.contains("not trimmed"), "{value:?}: {message}");
            assert!(!message.contains("winter"), "{value:?}: {message}");
            assert!(!message.contains(value), "{value:?}: {message}");
        }
    }
    // Nothing was read for it: the variables are checked before any file is.
    assert_eq!(files.touched(), 0);
}

/// The category Cf (Format) of Unicode 16.0, as the Unicode Character Database lists it, the first
/// and the last code point of each range: typed here once more, from the list and not from the code,
/// so that a slip in either shows.
const FORMAT_RANGES: [(u32, u32); 21] = [
    (0x00AD, 0x00AD),
    (0x0600, 0x0605),
    (0x061C, 0x061C),
    (0x06DD, 0x06DD),
    (0x070F, 0x070F),
    (0x0890, 0x0891),
    (0x08E2, 0x08E2),
    (0x180E, 0x180E),
    (0x200B, 0x200F),
    (0x202A, 0x202E),
    (0x2060, 0x2064),
    (0x2066, 0x206F),
    (0xFEFF, 0xFEFF),
    (0xFFF9, 0xFFFB),
    (0x110BD, 0x110BD),
    (0x110CD, 0x110CD),
    (0x13430, 0x1343F),
    (0x1BCA0, 0x1BCA3),
    (0x1D173, 0x1D17A),
    (0xE0001, 0xE0001),
    (0xE0020, 0xE007F),
];

#[test]
fn every_character_of_unicodes_format_category_is_refused_and_the_characters_beside_it_are_not() {
    // The project and the definitions are made once: a value is tried for each of 170 code points.
    let project =
        parse("passes:\n  $include: { path: 'seasonal/${SEASON}/*.pass.yml', optional: true }\n");
    let definitions = definitions();
    let files = Memory::new(&[]);
    // Whether a value that has this character in the middle of it is refused as one with a format
    // character.
    let refused = |character: char| {
        let value = format!("win{character}ter");
        let lookup = |name: &str| (name == "SEASON").then(|| value.clone());
        match project.resolve_includes(&definitions, &files, &lookup) {
            Err(error) => error.to_string().contains("has a format character"),
            Ok(_) => false,
        }
    };
    for (first, last) in FORMAT_RANGES {
        for code in first..=last {
            let character = char::from_u32(code).unwrap();
            assert!(
                refused(character),
                "U+{code:04X} is a format character and is not refused"
            );
        }
        // The code points on either side of a range are other characters (a space, a hyphen, a mark
        // that is shown, one nobody has assigned), unless another range starts there.
        for code in [first - 1, last + 1] {
            if FORMAT_RANGES
                .iter()
                .any(|(other_first, other_last)| (*other_first..=*other_last).contains(&code))
            {
                continue;
            }
            let character = char::from_u32(code).unwrap();
            assert!(
                !refused(character),
                "U+{code:04X} is no format character and is refused"
            );
        }
    }
}

#[test]
fn a_value_with_letters_of_other_scripts_marks_and_emoji_is_part_of_the_path_as_it_is() {
    // Only the category of formats is refused, and nothing beside it: a letter of another script, a
    // mark that combines with the letter before it, a variation selector and an emoji are part of a
    // name, and so is a space inside it, or the unassigned code point between two ranges.
    let files = Memory::new(&[
        ("seasonal/été/gold.pass.yml", "name: Gold\n"),
        (
            "seasonal/e\u{301}te\u{301}/silver.pass.yml",
            "name: Silver\n",
        ),
        ("seasonal/شتاء/bronze.pass.yml", "name: Bronze\n"),
        ("seasonal/\u{1F384}/tree.pass.yml", "name: Tree\n"),
        ("seasonal/\u{2764}\u{FE0F}/heart.pass.yml", "name: Heart\n"),
        ("seasonal/new\u{200A}year/spaced.pass.yml", "name: Spaced\n"),
        ("seasonal/a\u{2065}b/gap.pass.yml", "name: Gap\n"),
    ]);
    let yaml = "passes:\n  $include: 'seasonal/${SEASON}/*.pass.yml'\n";
    for (value, label) in [
        ("été", "gold"),
        ("e\u{301}te\u{301}", "silver"),
        ("شتاء", "bronze"),
        ("\u{1F384}", "tree"),
        ("\u{2764}\u{FE0F}", "heart"),
        ("new\u{200A}year", "spaced"),
        ("a\u{2065}b", "gap"),
    ] {
        let found = resolve_with(yaml, &files, &[("SEASON", value)]).unwrap();
        assert_eq!(labels(&found, "passes"), [label], "{value:?}");
    }
}

#[test]
fn the_value_of_a_variable_named_like_a_credential_is_never_printed() {
    let files = Memory::new(&[]);
    for name in ["ROLLOUT_API_KEY", "ROBLOSECURITY", "DEPLOY_TOKEN", "season"] {
        let secret = "sk-test-key-123456\n";
        let message = error_with(
            &format!("passes:\n  $include: 'x/${{{name}}}/*.pass.yml'\n"),
            &files,
            &[(name, secret)],
        );
        assert!(
            message.contains(&format!(
                "the environment variable `{name}` has a line break at its end"
            )),
            "{message}"
        );
        assert!(!message.contains("sk-test-key"), "{message}");
        assert!(!message.contains("123456"), "{message}");
    }
}

#[test]
fn a_value_with_a_space_inside_or_text_that_is_not_ascii_is_part_of_the_path_as_it_is() {
    let files = Memory::new(&[
        ("seasonal/new year/gold.pass.yml", "name: Gold\n"),
        ("seasonal/été/silver.pass.yml", "name: Silver\n"),
    ]);
    let yaml = "passes:\n  $include: 'seasonal/${SEASON}/*.pass.yml'\n";
    let found = resolve_with(yaml, &files, &[("SEASON", "new year")]).unwrap();
    assert_eq!(labels(&found, "passes"), ["gold"]);
    let found = resolve_with(yaml, &files, &[("SEASON", "été")]).unwrap();
    assert_eq!(labels(&found, "passes"), ["silver"]);
    // An empty value is still not set, and a default is still the author's own text.
    let message = error_with(yaml, &files, &[("SEASON", "")]);
    assert!(message.contains("is not set, or is empty"), "{message}");
    let found = resolve_with(
        "passes:\n  $include: 'seasonal/${SEASON:-new year}/*.pass.yml'\n",
        &files,
        &[],
    )
    .unwrap();
    assert_eq!(labels(&found, "passes"), ["gold"]);
}

#[test]
fn what_a_variable_holds_is_part_of_the_path_so_a_slash_in_it_makes_folders() {
    let files = Memory::new(&[("maps/forest/summer/map.place.yml", "name: Summer\n")]);
    let found = resolve_with(
        "places:\n  start:\n    $include: maps/${MAP}/map.place.yml\n",
        &files,
        &[("MAP", "forest/summer")],
    )
    .unwrap();
    assert_eq!(
        found.origins.get("places.start"),
        Some("maps/forest/summer/map.place.yml")
    );
}

// ------------------------------------------------------------------------- paths

#[test]
fn a_path_is_relative_to_the_project_folder_and_never_absolute() {
    let files = Memory::new(&[]);
    for path in [
        "/etc/x.passes.yml",
        "C:/x.passes.yml",
        "c:x.passes.yml",
        "\\\\server\\x",
    ] {
        let message = error(&format!("passes:\n  $include: '{path}'\n"), &files);
        assert!(
            message.contains("an absolute path is not allowed")
                || message.contains("written with `/`"),
            "{path}: {message}"
        );
    }
    // An absolute path that a variable brings in is just as absolute.
    let message = error_with(
        "passes:\n  $include: ${WHERE}/x.passes.yml\n",
        &files,
        &[("WHERE", "/etc")],
    );
    assert!(
        message.contains("an absolute path is not allowed"),
        "{message}"
    );
    assert!(message.contains("(as /etc/x.passes.yml)"), "{message}");
}

#[test]
fn a_path_is_written_with_a_slash_on_every_system() {
    let files = Memory::new(&[]);
    let message = error("passes:\n  $include: 'shop\\x.passes.yml'\n", &files);
    assert!(
        message.contains("written with `/` on every system"),
        "{message}"
    );
}

#[test]
fn an_empty_path_and_a_double_star_are_errors() {
    let files = Memory::new(&[]);
    for path in ["''", "'.'", "'./'"] {
        let message = error(&format!("passes:\n  $include: {path}\n"), &files);
        assert!(message.contains("the path is empty"), "{path}: {message}");
    }
    let message = error("passes:\n  $include: 'shop/**/x.pass.yml'\n", &files);
    assert!(message.contains("`**` is not supported"), "{message}");
    assert!(
        message.contains("one `*` for each folder level"),
        "{message}"
    );
}

#[test]
fn dots_and_doubled_slashes_in_a_path_are_folded_and_a_project_can_name_a_folder_beside_it() {
    let files = Memory::new(&[
        ("shop/vip.pass.yml", "price: 1\n"),
        ("../shared/gold.pass.yml", "price: 2\n"),
    ]);
    let found = resolved(
        "passes:\n  $include:\n    - ./shop//x/../vip.pass.yml\n    - ../shared/gold.pass.yml\n",
        &files,
    );
    assert_eq!(labels(&found, "passes"), ["vip", "gold"]);
    assert_eq!(found.origins.get("passes.vip"), Some("shop/vip.pass.yml"));
    assert_eq!(
        found.origins.get("passes.gold"),
        Some("../shared/gold.pass.yml")
    );
}

// --------------------------------------------------------------------------- globs

#[test]
fn a_glob_finds_the_files_in_the_order_of_their_paths_and_each_names_its_label() {
    let files = Memory::new(&[
        ("badges/b/second.badge.yml", "name: Second\n"),
        ("badges/a/first.badge.yml", "name: First\n"),
        ("badges/a/zeta.badge.yml", "name: Zeta\n"),
        ("badges/c/third.badge.yml", "name: Third\n"),
        ("badges/a/notes.txt", "not a fragment"),
    ]);
    let found = resolved("badges:\n  $include: badges/*/*.badge.yml\n", &files);
    // By path: folder `a` before `b` before `c`, and within `a` by name.
    assert_eq!(
        labels(&found, "badges"),
        ["first", "zeta", "second", "third"]
    );
    assert_eq!(
        found.origins.get("badges.second"),
        Some("badges/b/second.badge.yml")
    );
}

#[test]
fn paths_are_compared_name_by_name_so_a_folder_comes_before_a_folder_whose_name_starts_with_its_own()
 {
    // Name by name, `a/z` comes before `a-b/y`; compared as text, `a-b/y` would come first, since
    // `-` is before `/`.
    let files = Memory::new(&[
        ("p/a-b/y.pass.yml", "price: 1\n"),
        ("p/a/z.pass.yml", "price: 2\n"),
    ]);
    let found = resolved("passes:\n  $include: p/*/*.pass.yml\n", &files);
    assert_eq!(labels(&found, "passes"), ["z", "y"]);
}

#[test]
fn a_star_matches_within_one_name_and_a_question_mark_one_character() {
    let files = Memory::new(&[
        ("badges/a/one.badge.yml", "name: One\n"),
        ("badges/a/deeper/two.badge.yml", "name: Two\n"),
        ("badges/b1.badge.yml", "name: B1\n"),
        ("badges/b22.badge.yml", "name: B22\n"),
    ]);
    // The star stops at a slash: the file two folders down is not found, and the one folder down
    // is.
    let found = resolved("badges:\n  $include: badges/*/*.badge.yml\n", &files);
    assert_eq!(labels(&found, "badges"), ["one"]);
    // A question mark is one character.
    let found = resolved("badges:\n  $include: badges/b?.badge.yml\n", &files);
    assert_eq!(labels(&found, "badges"), ["b1"]);
    let found = resolved("badges:\n  $include: badges/b*.badge.yml\n", &files);
    assert_eq!(labels(&found, "badges"), ["b1", "b22"]);
}

#[test]
fn a_star_does_not_match_a_name_that_starts_with_a_dot_unless_the_pattern_does() {
    let files = Memory::new(&[
        ("badges/.hidden/x.badge.yml", "name: Hidden\n"),
        ("badges/shown/y.badge.yml", "name: Shown\n"),
        ("badges/shown/.z.badge.yml", "name: Dotted\n"),
    ]);
    let found = resolved("badges:\n  $include: badges/*/*.badge.yml\n", &files);
    assert_eq!(labels(&found, "badges"), ["y"]);
    let found = resolved("badges:\n  $include: badges/.*/*.badge.yml\n", &files);
    assert_eq!(labels(&found, "badges"), ["x"]);
}

#[test]
fn a_glob_matches_files_and_a_folder_with_a_matching_name_is_not_one() {
    let files = Memory::new(&[
        (
            "badges/odd.badge.yml/inside.txt",
            "a folder with a file's name",
        ),
        ("badges/real.badge.yml", "name: Real\n"),
    ]);
    let found = resolved("badges:\n  $include: badges/*.badge.yml\n", &files);
    assert_eq!(labels(&found, "badges"), ["real"]);
}

#[test]
fn a_pattern_may_be_in_any_name_of_the_path_including_a_folder_that_is_a_variable() {
    let files = Memory::new(&[
        ("seasons/winter/a.pass.yml", "price: 1\n"),
        ("seasons/summer/b.pass.yml", "price: 2\n"),
    ]);
    let found = resolve_with(
        "passes:\n  $include: seasons/${SEASON:-*}/*.pass.yml\n",
        &files,
        &[],
    )
    .unwrap();
    assert_eq!(labels(&found, "passes"), ["b", "a"]);
    let found = resolve_with(
        "passes:\n  $include: seasons/${SEASON:-*}/*.pass.yml\n",
        &files,
        &[("SEASON", "winter")],
    )
    .unwrap();
    assert_eq!(labels(&found, "passes"), ["a"]);
}

#[test]
fn two_includes_that_find_the_same_file_define_its_labels_twice() {
    let files = Memory::new(&[("shop/vip.pass.yml", "price: 1\n")]);
    let message = error(
        "passes:\n  $include:\n    - shop/*.pass.yml\n    - shop/vip.pass.yml\n",
        &files,
    );
    assert!(message.contains("passes.vip"), "{message}");
    assert!(
        message.contains("shop/vip.pass.yml is included more than once"),
        "{message}"
    );
}

// ------------------------------------------------------------ the case of a name

#[test]
fn a_folder_written_in_another_case_is_not_found_even_where_the_system_would_find_it() {
    // `Seasonal/*.pass.yml`, where the folder is `seasonal/`, on a system that ignores case.
    let files = IgnoresCase::new(&[("seasonal/snowball.pass.yml", "name: Snowball\n")]);
    // Not found, and since the miss is by case alone it is not the absence `optional` allows: it is
    // an error that says what it would have found.
    let message = error_on(
        "passes:\n  $include: { path: 'Seasonal/*.pass.yml', optional: true }\n",
        &files,
        &[],
    );
    assert!(
        message.contains("Seasonal/*.pass.yml matched no files; did you mean seasonal/*.pass.yml?"),
        "{message}"
    );
}

#[test]
fn one_path_finds_the_same_files_on_a_system_that_ignores_case_and_on_one_that_does_not() {
    let files = [
        ("seasonal/winter/snow.pass.yml", "price: 1\n"),
        ("Shop/vip.pass.yml", "price: 2\n"),
        ("Shop/gold.pass.yml", "price: 3\n"),
    ];
    for yaml in [
        // Each name written as the files have it.
        "passes:\n  $include: [seasonal/winter/*.pass.yml, Shop/*.pass.yml]\n",
        // A folder at the start, in the middle, and in a pattern's place; a file name at the end.
        "passes:\n  $include: { path: 'SEASONAL/winter/*.pass.yml', optional: true }\n",
        "passes:\n  $include: { path: 'seasonal/Winter/*.pass.yml', optional: true }\n",
        "passes:\n  $include: { path: 'shop/*.pass.yml', optional: true }\n",
        "passes:\n  $include: { path: 'Shop/VIP.pass.yml', optional: true }\n",
        "passes:\n  $include: { path: '*/vip.pass.yml', optional: true }\n",
        "passes:\n  vip:\n    $include: shop/vip.pass.yml\n",
    ] {
        let sensitive = resolve_on(yaml, &Memory::new(&files), &[]);
        let insensitive = resolve_on(yaml, &IgnoresCase::new(&files), &[]);
        assert_eq!(sensitive, insensitive, "{yaml}");
    }
}

#[test]
fn a_name_that_differs_only_in_case_is_no_match_and_the_error_says_what_it_would_have_found() {
    let files = Memory::new(&[
        ("seasonal/snowball.pass.yml", "price: 1\n"),
        ("Maps/Forest/map.place.yml", "name: Forest\n"),
    ]);
    // A folder with no pattern in the path, under a label.
    let message = error(
        "passes:\n  snow:\n    $include: Seasonal/snowball.pass.yml\n",
        &files,
    );
    assert!(message.contains("passes.snow.$include"), "{message}");
    assert!(
        message.contains(
            "Seasonal/snowball.pass.yml: no such file; did you mean seasonal/snowball.pass.yml?"
        ),
        "{message}"
    );
    // A folder in the middle of the path, and then the last name.
    let message = error(
        "places:\n  start:\n    $include: Maps/forest/map.place.yml\n",
        &files,
    );
    assert!(
        message.contains("no such file; did you mean Maps/Forest/map.place.yml?"),
        "{message}"
    );
    let message = error(
        "places:\n  start:\n    $include: Maps/Forest/Map.place.yml\n",
        &files,
    );
    assert!(
        message.contains("no such file; did you mean Maps/Forest/map.place.yml?"),
        "{message}"
    );
    // Under a section the error also says how to allow finding nothing, after the guess.
    let message = error("passes:\n  $include: Seasonal/*.pass.yml\n", &files);
    assert!(
        message.contains(
            "Seasonal/*.pass.yml matched no files; did you mean seasonal/*.pass.yml? If finding nothing is all right, write it as { path: ..., optional: true }"
        ),
        "{message}"
    );
}

#[test]
fn the_error_names_what_each_folder_would_have_found_and_guesses_nothing_when_nothing_is_near() {
    let files = Memory::new(&[
        ("a/Shop/x.pass.yml", "price: 1\n"),
        ("b/Shop/x.pass.yml", "price: 2\n"),
    ]);
    let message = error("passes:\n  $include: '*/shop/x.pass.yml'\n", &files);
    assert!(
        message.contains("did you mean a/Shop/x.pass.yml, b/Shop/x.pass.yml?"),
        "{message}"
    );
    // More than three: the first three, and how many more there are.
    let many = Memory::new(&[
        ("a/Shop/x.pass.yml", "price: 1\n"),
        ("b/Shop/x.pass.yml", "price: 1\n"),
        ("c/Shop/x.pass.yml", "price: 1\n"),
        ("d/Shop/x.pass.yml", "price: 1\n"),
    ]);
    let message = error("passes:\n  $include: '*/shop/x.pass.yml'\n", &many);
    assert!(
        message.contains(
            "did you mean a/Shop/x.pass.yml, b/Shop/x.pass.yml, c/Shop/x.pass.yml (and 1 more)?"
        ),
        "{message}"
    );
    // Nothing is near, so nothing is guessed, and the message is what it was.
    let message = error("passes:\n  $include: 'other/*.pass.yml'\n", &files);
    assert!(!message.contains("did you mean"), "{message}");
    assert!(
        message.contains(
            "other/*.pass.yml matched no files; if that is all right, write it as { path: ..., optional: true }"
        ),
        "{message}"
    );
}

#[test]
fn a_variable_that_brings_in_a_folder_in_another_case_finds_no_match_either() {
    let files = Memory::new(&[("seasonal/winter/x.pass.yml", "price: 1\n")]);
    // Without `optional`, and with it: the folder is not found, and an include that may find
    // nothing does not take a miss by case for an absence.
    for yaml in [
        "passes:\n  $include: 'seasonal/${SEASON}/*.pass.yml'\n",
        "passes:\n  $include: { path: 'seasonal/${SEASON}/*.pass.yml', optional: true }\n",
    ] {
        let message = error_with(yaml, &files, &[("SEASON", "Winter")]);
        assert!(
            message.contains(
                "seasonal/${SEASON}/*.pass.yml (as seasonal/Winter/*.pass.yml) matched no files; did you mean seasonal/winter/*.pass.yml?"
            ),
            "{message}"
        );
    }
    // Written as the folder is called, it is found.
    let found = resolve_with(
        "passes:\n  $include: { path: 'seasonal/${SEASON}/*.pass.yml', optional: true }\n",
        &files,
        &[("SEASON", "winter")],
    )
    .unwrap();
    assert_eq!(labels(&found, "passes"), ["x"]);
}

#[test]
fn an_optional_include_that_misses_only_by_case_is_an_error_with_the_guess_and_not_a_note() {
    // `SEASON=Winter`, where the folder is `winter`. The include finds nothing and knows why: a
    // name differs from one that is there only in case. A note let the plan go on with no fragment,
    // and apply removed every pass the folder holds.
    let files = Memory::new(&[("seasonal/winter/gold.pass.yml", "name: Gold\n")]);
    let yaml =
        "passes:\n  $include: { path: 'seasonal/${SEASON:-none}/*.pass.yml', optional: true }\n";
    let message = error_with(yaml, &files, &[("SEASON", "Winter")]);
    assert!(message.contains("passes.$include"), "{message}");
    assert!(
        message.contains(
            "seasonal/${SEASON:-none}/*.pass.yml (as seasonal/Winter/*.pass.yml) matched no files; did you mean seasonal/winter/*.pass.yml?"
        ),
        "{message}"
    );
    // It is optional already, so it is not told to write that; it is told why this is not the
    // absence that `optional` allows.
    assert!(!message.contains("write it as"), "{message}");
    assert!(message.contains("`optional` allows"), "{message}");

    // The same on a system that ignores case: one path, one answer.
    let sensitive = resolve_on(yaml, &files, &[("SEASON", "Winter")]);
    let insensitive = resolve_on(
        yaml,
        &IgnoresCase::new(&[("seasonal/winter/gold.pass.yml", "name: Gold\n")]),
        &[("SEASON", "Winter")],
    );
    assert!(sensitive.is_err());
    assert_eq!(sensitive, insensitive);

    // Whatever the shape of the path: a name with no pattern, a folder, or the file's own name.
    let extras = Memory::new(&[("extras/staging.passes.yml", "vip:\n  price: 1\n")]);
    for (path, wanted) in [
        (
            "extras/Staging.passes.yml",
            "extras/Staging.passes.yml: no such file; did you mean extras/staging.passes.yml?",
        ),
        (
            "Extras/staging.passes.yml",
            "Extras/staging.passes.yml: no such file; did you mean extras/staging.passes.yml?",
        ),
        (
            "Extras/*.passes.yml",
            "Extras/*.passes.yml matched no files; did you mean extras/*.passes.yml?",
        ),
    ] {
        let message = error(
            &format!("passes:\n  $include: {{ path: '{path}', optional: true }}\n"),
            &extras,
        );
        assert!(message.contains(wanted), "{path}: {message}");
        assert!(!message.contains("write it as"), "{path}: {message}");
    }
}

#[test]
fn an_optional_include_that_finds_nothing_for_no_such_reason_is_still_a_note() {
    // `optional` is for an absence: nothing is near the name, so nothing is a mistake of case.
    let files = Memory::new(&[("seasonal/winter/gold.pass.yml", "name: Gold\n")]);
    let found = resolve_with(
        "passes:\n  $include: { path: 'seasonal/${SEASON:-none}/*.pass.yml', optional: true }\n",
        &files,
        &[("SEASON", "spring")],
    )
    .unwrap();
    assert!(labels(&found, "passes").is_empty());
    assert_eq!(
        found.notes,
        ["seasonal/spring/*.pass.yml (optional) matched no files"]
    );
}

// ------------------------------------------- the case of a name that is a pattern

/// A season's folder and a season's file whose name starts with the season: what the nineteenth
/// reading's first scenario names with a pattern.
fn seasonal_files() -> Memory {
    Memory::new(&[
        ("seasonal/winter/gold.pass.yml", "name: Gold\n"),
        ("seasonal/winter-silver.pass.yml", "name: Silver\n"),
    ])
}

/// The two includes of that scenario with the variable inside a name that is a pattern, the
/// folder's (`winter*`) and the file's (`winter-*.pass.yml`): each is the path as written, the label
/// it finds under `SEASON=winter`, the path as it is searched under `SEASON=Winter`, and the guess
/// that makes.
const PATTERNS_WITH_A_VARIABLE: [(&str, &str, &str, &str); 2] = [
    (
        "seasonal/${SEASON}*/*.pass.yml",
        "gold",
        "seasonal/Winter*/*.pass.yml",
        "seasonal/winter/*.pass.yml",
    ),
    (
        "seasonal/${SEASON}-*.pass.yml",
        "winter-silver",
        "seasonal/Winter-*.pass.yml",
        "seasonal/winter-silver.pass.yml",
    ),
];

#[test]
fn a_miss_only_by_case_at_a_level_with_a_pattern_is_an_error_with_the_guess_and_not_a_note() {
    // `SEASON=Winter` where the folder is `winter`, with the variable inside a name that is a
    // pattern. Round 21 found a near match only for a name with no `*` or `?` in it, so this was a
    // note, the plan went on with no fragment and applied what its files' removal came to.
    let files = seasonal_files();
    for (path, label, searched, guess) in PATTERNS_WITH_A_VARIABLE {
        for optional in [true, false] {
            let yaml = format!("passes:\n  $include: {{ path: '{path}', optional: {optional} }}\n");
            // Written as the files have it, the path finds them, and says nothing.
            let found = resolve_with(&yaml, &files, &[("SEASON", "winter")]).unwrap();
            assert_eq!(labels(&found, "passes"), [label], "{path}");
            assert!(found.notes.is_empty(), "{path}: {:?}", found.notes);
            // In another case it finds nothing and knows why: an error with the guess, as a name with
            // no pattern in it gives, whether or not the include is optional.
            let message = error_with(&yaml, &files, &[("SEASON", "Winter")]);
            assert!(message.contains("passes.$include"), "{path}: {message}");
            assert!(
                message.contains(&format!(
                    "{path} (as {searched}) matched no files; did you mean {guess}?"
                )),
                "{path} (optional {optional}): {message}"
            );
            if optional {
                // It is optional already: it is told why this is not the absence `optional` allows.
                assert!(!message.contains("write it as"), "{message}");
                assert!(message.contains("`optional` allows"), "{message}");
            } else {
                assert!(
                    message.contains(
                        "If finding nothing is all right, write it as { path: ..., optional: true }"
                    ),
                    "{message}"
                );
            }
        }
    }
}

#[test]
fn under_a_label_a_pattern_that_misses_only_by_case_gives_the_guess_too() {
    let files = Memory::new(&[("maps/forest-run/map.place.yml", "name: Forest Run\n")]);
    let folder = "places:\n  start:\n    $include: 'maps/${MAP}*/map.place.yml'\n";
    let found = resolve_with(folder, &files, &[("MAP", "forest")]).unwrap();
    assert_eq!(
        found.origins.get("places.start"),
        Some("maps/forest-run/map.place.yml")
    );
    let message = error_with(folder, &files, &[("MAP", "Forest")]);
    assert!(message.contains("places.start.$include"), "{message}");
    assert!(
        message.contains(
            "maps/${MAP}*/map.place.yml (as maps/Forest*/map.place.yml) matched no files; did you mean maps/forest-run/map.place.yml?"
        ),
        "{message}"
    );
    // The file's own name, as a pattern.
    let file = "places:\n  start:\n    $include: 'maps/forest-run/${KIND}*.place.yml'\n";
    let found = resolve_with(file, &files, &[("KIND", "map")]).unwrap();
    assert_eq!(
        found.origins.get("places.start"),
        Some("maps/forest-run/map.place.yml")
    );
    let message = error_with(file, &files, &[("KIND", "Map")]);
    assert!(
        message.contains("matched no files; did you mean maps/forest-run/map.place.yml?"),
        "{message}"
    );
}

#[test]
fn a_pattern_whose_own_letters_are_in_another_case_is_a_miss_by_case_too() {
    // No variable in it: the letters written beside the `*`.
    let files = Memory::new(&[
        ("shop/vip.pass.yml", "price: 1\n"),
        ("shop/gold.pass.yml", "price: 2\n"),
    ]);
    let message = error(
        "passes:\n  $include: { path: 'shop/*.PASS.yml', optional: true }\n",
        &files,
    );
    assert!(
        message.contains(
            "shop/*.PASS.yml matched no files; did you mean shop/gold.pass.yml, shop/vip.pass.yml?"
        ),
        "{message}"
    );
    // A `?` stands for one character, in whatever case.
    let message = error(
        "passes:\n  $include: { path: 'shop/V?P.pass.yml', optional: true }\n",
        &files,
    );
    assert!(
        message.contains("shop/V?P.pass.yml matched no files; did you mean shop/vip.pass.yml?"),
        "{message}"
    );
    // A name with no pattern in it at the level above still gives the folder as it is there, and
    // the rest of the path as written.
    let message = error(
        "passes:\n  $include: { path: 'SHOP/v?p.pass.yml', optional: true }\n",
        &files,
    );
    assert!(
        message.contains("did you mean shop/v?p.pass.yml?"),
        "{message}"
    );
}

#[test]
fn a_pattern_that_misses_by_case_gives_one_answer_on_a_system_that_ignores_case_and_on_one_that_does_not()
 {
    let files = [
        ("seasonal/winter/gold.pass.yml", "name: Gold\n"),
        ("seasonal/winter-silver.pass.yml", "name: Silver\n"),
    ];
    for (path, _, _, _) in PATTERNS_WITH_A_VARIABLE {
        for optional in [true, false] {
            let yaml = format!("passes:\n  $include: {{ path: '{path}', optional: {optional} }}\n");
            // As the files have it, in another case (an error, whatever the system), and a season
            // that is not there at all (an absence, which `optional` allows and the other does not).
            for (season, is_error) in [
                ("winter", false),
                ("Winter", true),
                ("WINTER", true),
                ("spring", !optional),
            ] {
                let variables = [("SEASON", season)];
                let sensitive = resolve_on(&yaml, &Memory::new(&files), &variables);
                let insensitive = resolve_on(&yaml, &IgnoresCase::new(&files), &variables);
                assert_eq!(
                    sensitive.is_err(),
                    is_error,
                    "{path} (optional {optional}) {season}"
                );
                assert_eq!(
                    sensitive, insensitive,
                    "{path} (optional {optional}) {season}"
                );
            }
        }
    }
}

#[test]
fn a_pattern_that_matches_nothing_even_when_case_is_ignored_is_an_absence_and_a_note() {
    let files = seasonal_files();
    for (path, _, _, _) in PATTERNS_WITH_A_VARIABLE {
        let yaml = format!("passes:\n  $include: {{ path: '{path}', optional: true }}\n");
        let found = resolve_with(&yaml, &files, &[("SEASON", "spring")]).unwrap();
        assert!(labels(&found, "passes").is_empty(), "{path}");
        let searched = path.replace("${SEASON}", "spring");
        assert_eq!(
            found.notes,
            [format!("{searched} (optional) matched no files")],
            "{path}"
        );
    }
}

#[test]
fn a_pattern_misses_by_case_only_for_an_entry_of_the_kind_it_wants_that_it_could_match() {
    let yaml = "passes:\n  $include: { path: 'seasonal/${SEASON}*/*.pass.yml', optional: true }\n";
    for files in [
        // A file where a folder is wanted is nothing the path could have found.
        Memory::new(&[("seasonal/winter", "a file, not a folder")]),
        // A name that starts with a dot is not matched by a pattern that does not start with one,
        // as in a shell, with or without case.
        Memory::new(&[("seasonal/.winter/gold.pass.yml", "name: Gold\n")]),
    ] {
        let found = resolve_with(yaml, &files, &[("SEASON", "Winter")]).unwrap();
        assert_eq!(
            found.notes,
            ["seasonal/Winter*/*.pass.yml (optional) matched no files"]
        );
    }
    // A pattern that starts with a `*` does not match a name that starts with a dot either, as it
    // would if case were all it lacked: `*INTER` is not near `.winter`, and is near `winter`.
    let star = "passes:\n  $include: { path: 'seasonal/*INTER/*.pass.yml', optional: true }\n";
    let hidden = Memory::new(&[("seasonal/.winter/gold.pass.yml", "name: Gold\n")]);
    let found = resolve_with(star, &hidden, &[]).unwrap();
    assert_eq!(
        found.notes,
        ["seasonal/*INTER/*.pass.yml (optional) matched no files"]
    );
    let shown = Memory::new(&[("seasonal/winter/gold.pass.yml", "name: Gold\n")]);
    let message = error_with(star, &shown, &[]);
    assert!(
        message.contains("did you mean seasonal/winter/*.pass.yml?"),
        "{message}"
    );
    // A pattern that starts with a dot may match one, so it is near.
    let files = Memory::new(&[("seasonal/.winter/gold.pass.yml", "name: Gold\n")]);
    let dotted =
        "passes:\n  $include: { path: 'seasonal/.${SEASON}*/*.pass.yml', optional: true }\n";
    let found = resolve_with(dotted, &files, &[("SEASON", "winter")]).unwrap();
    assert_eq!(labels(&found, "passes"), ["gold"]);
    let message = error_with(dotted, &files, &[("SEASON", "Winter")]);
    assert!(
        message.contains("did you mean seasonal/.winter/*.pass.yml?"),
        "{message}"
    );
}

#[test]
fn an_entry_that_cannot_be_examined_and_matches_a_pattern_only_without_case_gives_no_guess() {
    // `spring*` would match `Spring-sale` had case been ignored, but nothing can be seen of the
    // entry (what it is, or what lies behind it), so nothing is guessed from it: the include finds
    // nothing, as it did before, and says so in a note. Written with its case, the pattern matches
    // it, and the walk stops there.
    let files = WithUnexaminable {
        files: Memory::new(&[("seasonal/winter/gold.pass.yml", "name: Gold\n")]),
        entries: vec![("seasonal", "Spring-sale")],
    };
    let yaml = "passes:\n  $include: { path: 'seasonal/${SEASON}*/*.pass.yml', optional: true }\n";
    let found = resolve_on(yaml, &files, &[("SEASON", "spring")]).unwrap();
    assert_eq!(
        found.notes,
        ["seasonal/spring*/*.pass.yml (optional) matched no files"]
    );
    let message = error_on(yaml, &files, &[("SEASON", "Spring")]);
    assert!(
        message.contains(
            "cannot read the folder seasonal: seasonal/Spring-sale is a link that cannot be followed"
        ),
        "{message}"
    );
}

#[test]
fn the_guess_at_a_level_with_a_pattern_names_up_to_three_folders_and_how_many_more() {
    let files = Memory::new(&[
        ("seasonal/Winter-1/a.pass.yml", "price: 1\n"),
        ("seasonal/Winter-2/a.pass.yml", "price: 1\n"),
        ("seasonal/Winter-3/a.pass.yml", "price: 1\n"),
        ("seasonal/Winter-4/a.pass.yml", "price: 1\n"),
    ]);
    let message = error(
        "passes:\n  $include: 'seasonal/winter*/*.pass.yml'\n",
        &files,
    );
    assert!(
        message.contains(
            "did you mean seasonal/Winter-1/*.pass.yml, seasonal/Winter-2/*.pass.yml, seasonal/Winter-3/*.pass.yml (and 1 more)?"
        ),
        "{message}"
    );
}

#[test]
fn the_guess_at_a_level_with_a_pattern_is_made_from_the_listings_the_walk_has_already_read() {
    // No further read: the folders listed are the ones the walk lists, whether it comes to a guess,
    // to a note or to the files, and no file is read for a path that finds none.
    for (path, listed) in [
        ("seasonal/${SEASON}*/*.pass.yml", vec!["", "seasonal"]),
        ("seasonal/${SEASON}-*.pass.yml", vec!["", "seasonal"]),
    ] {
        let yaml = format!("passes:\n  $include: {{ path: '{path}', optional: true }}\n");
        for season in ["Winter", "spring"] {
            let files = seasonal_files();
            let _ = resolve_with(&yaml, &files, &[("SEASON", season)]);
            assert_eq!(*files.lists.borrow(), listed, "{path} {season}");
            assert!(files.reads.borrow().is_empty(), "{path} {season}");
        }
    }
}

#[test]
fn a_folder_beside_the_project_is_matched_with_its_case_too() {
    let files = Memory::new(&[("../shared/gold.pass.yml", "price: 2\n")]);
    let message = error("passes:\n  $include: ../Shared/gold.pass.yml\n", &files);
    assert!(
        message.contains("did you mean ../shared/gold.pass.yml?"),
        "{message}"
    );
    // Written as the folder is called, it is found.
    let found = resolved("passes:\n  $include: ../shared/gold.pass.yml\n", &files);
    assert_eq!(labels(&found, "passes"), ["gold"]);
}

#[test]
fn a_path_of_dots_alone_names_a_folder_and_not_a_file_that_is_missing() {
    let files = Memory::new(&[("../shared/gold.pass.yml", "price: 2\n")]);
    for path in ["..", "../.."] {
        let message = error(&format!("passes:\n  $include: '{path}'\n"), &files);
        assert!(
            message.contains(&format!("{path} is a folder, not a file")),
            "{path}: {message}"
        );
    }
}

#[test]
fn a_file_with_the_name_of_a_folder_of_the_path_is_not_that_folder() {
    let files = Memory::new(&[("shop", "a file, not a folder")]);
    let message = error("passes:\n  $include: shop/vip.pass.yml\n", &files);
    assert!(
        message.contains("shop/vip.pass.yml: no such file"),
        "{message}"
    );
}

#[test]
fn every_folder_on_the_way_is_listed_so_one_that_cannot_be_listed_stops_the_walk() {
    // A folder that cannot be listed at all, as one nobody may read: nothing in it can be found,
    // and the path goes through it, so this is the plan's end wherever it is.
    let files = |folder| CannotList {
        files: Memory::new(&[("shop/main/vip.pass.yml", "price: 1\n")]),
        folder,
    };
    // A path of names alone: the folders above the file are looked at to match each name exactly.
    for (folder, yaml) in [
        (
            "",
            "passes:\n  vip:\n    $include: shop/main/vip.pass.yml\n",
        ),
        (
            "shop",
            "passes:\n  vip:\n    $include: shop/main/vip.pass.yml\n",
        ),
        (
            "shop/main",
            "passes:\n  vip:\n    $include: shop/main/vip.pass.yml\n",
        ),
        // With a pattern, wherever it is.
        ("", "passes:\n  $include: '*/main/vip.pass.yml'\n"),
        ("shop", "passes:\n  $include: 'shop/*/vip.pass.yml'\n"),
        ("shop/main", "passes:\n  $include: 'shop/main/*.pass.yml'\n"),
        // And an include that may find nothing does not turn it into a note.
        (
            "shop",
            "passes:\n  $include: { path: 'shop/*/vip.pass.yml', optional: true }\n",
        ),
    ] {
        let message = error_on(yaml, &files(folder), &[]);
        let shown = if folder.is_empty() { "." } else { folder };
        assert!(
            message.contains(&format!("cannot read the folder {shown}: ")),
            "{folder}: {message}"
        );
        assert!(message.contains("cannot be listed"), "{message}");
    }
}

/// Files in memory with entries that cannot be examined beside them: an editor's lock file and a
/// `result` link in the project folder, a link in `shop/` and one in `seasonal/`.
fn with_links_that_cannot_be_followed() -> WithUnexaminable {
    WithUnexaminable {
        files: Memory::new(&[
            ("shop.passes.yml", "vip:\n  price: 499\n"),
            ("shop/main/vip.pass.yml", "price: 1\n"),
            ("seasonal/winter/gold.pass.yml", "name: Gold\n"),
        ]),
        entries: vec![
            ("", ".#rollout.yml"),
            ("", "result"),
            ("shop", "extra"),
            ("seasonal", "bazel-out"),
        ],
    }
}

#[test]
fn an_entry_that_cannot_be_examined_is_passed_over_where_its_name_could_not_be_looked_for() {
    // Each path names, or matches, only entries that can be examined at its level: nothing it could
    // find is behind a link that no name or pattern of it reaches, and each finds what it did.
    let files = with_links_that_cannot_be_followed();
    for (yaml, wanted) in [
        ("passes:\n  $include: shop.passes.yml\n", vec!["vip"]),
        ("passes:\n  $include: '*.passes.yml'\n", vec!["vip"]),
        ("passes:\n  $include: 'shop/m*/vip.pass.yml'\n", vec!["vip"]),
        ("passes:\n  $include: 's*/main/vip.pass.yml'\n", vec!["vip"]),
        (
            "passes:\n  $include: { path: 'seasonal/winter/*.pass.yml', optional: true }\n",
            vec!["gold"],
        ),
    ] {
        let found = resolve_on(yaml, &files, &[]).unwrap();
        assert_eq!(labels(&found, "passes"), wanted, "{yaml}");
    }
    // A name that starts with a dot is not matched by a pattern that does not start with one, as in
    // a shell, so `*rollout.yml` could not be looking for the lock file: it finds nothing, says so,
    // and says nothing of a link.
    let message = error_on("passes:\n  $include: '*rollout.yml'\n", &files, &[]);
    assert!(message.contains("matched no files"), "{message}");
    assert!(!message.contains("link"), "{message}");
    // Under a label too.
    let found = resolve_on(
        "passes:\n  vip:\n    $include: shop/main/vip.pass.yml\n",
        &files,
        &[],
    )
    .unwrap();
    assert_eq!(
        found.origins.get("passes.vip"),
        Some("shop/main/vip.pass.yml")
    );
}

#[test]
fn an_entry_that_cannot_be_examined_stops_a_path_where_its_name_could_be_the_one_it_looks_for() {
    // A pattern that matches its name, or the name written out, at the level where it is listed:
    // whatever is behind it could be what the path is meant to find, and the plan would read it as
    // taken out. The message names the entry and the folder, and an `optional` include is stopped
    // too: this is not an absence.
    let files = with_links_that_cannot_be_followed();
    for (path, folder, entry) in [
        // A `*` matches `result`, which has no dot in its name; one folder down, `extra`.
        ("*/main/vip.pass.yml", ".", "result"),
        ("shop/*/vip.pass.yml", "shop", "shop/extra"),
        ("seasonal/*/*.pass.yml", "seasonal", "seasonal/bazel-out"),
        // A name written out is equal to it.
        (
            "seasonal/bazel-out/*.pass.yml",
            "seasonal",
            "seasonal/bazel-out",
        ),
        ("shop/extra/vip.pass.yml", "shop", "shop/extra"),
        ("result", ".", "result"),
        // A pattern that starts with a dot is allowed to match a name that starts with one.
        (".#rollout.*", ".", ".#rollout.yml"),
        (".#*", ".", ".#rollout.yml"),
        // At the last name, where a file is wanted: it could be one.
        ("res*", ".", "result"),
        ("shop/e?tra", "shop", "shop/extra"),
    ] {
        for optional in [false, true] {
            let yaml = format!("passes:\n  $include: {{ path: '{path}', optional: {optional} }}\n");
            let message = error_on(&yaml, &files, &[]);
            assert!(
                message.contains(&format!(
                    "cannot read the folder {folder}: {entry} is a link that cannot be followed"
                )),
                "{path} (optional {optional}): {message}"
            );
            assert!(message.contains("passes.$include"), "{path}: {message}");
            assert!(!message.contains("matched no files"), "{path}: {message}");
        }
    }
    // Under a label, where the file is named by its names.
    let message = error_on(
        "passes:\n  vip:\n    $include: shop/extra/vip.pass.yml\n",
        &files,
        &[],
    );
    assert!(
        message.contains("passes.vip.$include: shop/extra/vip.pass.yml: cannot read the folder shop: shop/extra is a link"),
        "{message}"
    );
}

#[test]
fn a_name_that_is_not_text_is_decided_on_its_lossy_form() {
    // The names that are not text come from the file system as U+FFFD for each part that is not
    // text (here a name with the character in it), and a pattern is matched against that form.
    let files = WithUnexaminable {
        files: Memory::new(&[("shop/vip.pass.yml", "price: 1\n")]),
        entries: vec![("shop", "gold\u{fffd}.pass.yml"), ("", "notes\u{fffd}.txt")],
    };
    // `*.pass.yml` matches `gold\u{fffd}.pass.yml`: it could be a fragment the path is looking for.
    let message = error_on("passes:\n  $include: 'shop/*.pass.yml'\n", &files, &[]);
    assert!(
        message.contains("cannot read the folder shop: shop/gold\u{fffd}.pass.yml"),
        "{message}"
    );
    // The other names in the listing could not be matched by these: nothing is stopped.
    for yaml in [
        "passes:\n  $include: 'shop/v*.pass.yml'\n",
        "passes:\n  $include: shop/vip.pass.yml\n",
        "passes:\n  $include: 's*/vip.pass.yml'\n",
    ] {
        let found = resolve_on(yaml, &files, &[]).unwrap();
        assert_eq!(labels(&found, "passes"), ["vip"], "{yaml}");
    }
    // At the project folder: `*.txt` could match `notes\u{fffd}.txt` and `*.passes.yml` could not.
    let message = error_on(
        "passes:\n  $include: { path: '*.txt', optional: true }\n",
        &files,
        &[],
    );
    assert!(
        message.contains("cannot read the folder .: notes\u{fffd}.txt"),
        "{message}"
    );
    let found = resolve_on(
        "passes:\n  $include: { path: '*.passes.yml', optional: true }\n",
        &files,
        &[],
    )
    .unwrap();
    assert!(labels(&found, "passes").is_empty());
}

// --------------------------------------------------------------- finding nothing

#[test]
fn a_path_that_names_no_file_is_an_error_and_so_is_a_glob_that_finds_none() {
    let files = Memory::new(&[("shop.passes.yml", "vip:\n  price: 1\n")]);
    let message = error("passes:\n  $include: shop-2.passes.yml\n", &files);
    assert!(message.contains("passes.$include"), "{message}");
    assert!(
        message.contains("shop-2.passes.yml: no such file"),
        "{message}"
    );
    // It says how to allow it, under a section.
    assert!(message.contains("optional: true"), "{message}");

    let message = error("passes:\n  $include: badges/*/*.pass.yml\n", &files);
    assert!(
        message.contains("badges/*/*.pass.yml matched no files"),
        "{message}"
    );
    assert!(message.contains("optional: true"), "{message}");
}

#[test]
fn under_a_label_a_missing_file_is_an_error_that_does_not_offer_optional() {
    let files = Memory::new(&[]);
    let message = error(
        "places:\n  start:\n    $include: maps/forest/map.place.yml\n",
        &files,
    );
    assert!(message.contains("places.start.$include"), "{message}");
    assert!(
        message.contains("maps/forest/map.place.yml: no such file"),
        "{message}"
    );
    assert!(!message.contains("optional"), "{message}");

    let message = error("experience:\n  $include: game.experience.yml\n", &files);
    assert!(message.contains("experience.$include"), "{message}");
    assert!(!message.contains("optional"), "{message}");
}

#[test]
fn a_path_that_names_a_folder_is_not_a_missing_file() {
    let files = Memory::new(&[("shop/vip.pass.yml", "price: 1\n")]);
    let message = error("passes:\n  $include: shop\n", &files);
    assert!(
        message.contains("shop is a folder, not a file"),
        "{message}"
    );
    // Even when the include is optional: that is not a file that may be missing.
    let message = error(
        "passes:\n  $include: { path: shop, optional: true }\n",
        &files,
    );
    assert!(
        message.contains("shop is a folder, not a file"),
        "{message}"
    );
}

#[test]
fn an_optional_include_that_finds_nothing_adds_no_labels_and_leaves_a_note() {
    let files = Memory::new(&[]);
    let found = resolved(
        "badges:\n  $include:\n    path: badges/*/*.badge.yml\n    optional: true\n",
        &files,
    );
    assert_eq!(section(&found, "badges"), &json!({}));
    assert_eq!(
        found.notes,
        ["badges/*/*.badge.yml (optional) matched no files"]
    );
    assert!(found.origins.is_empty());
}

/// An include under a section as data, for the tests of what is kept.
fn kept(
    section: &str,
    (written, searched): (&str, &str),
    variables: &[&str],
    (optional, found): (bool, bool),
) -> SectionInclude {
    SectionInclude {
        section: section.to_owned(),
        written: written.to_owned(),
        searched: searched.to_owned(),
        variables: variables.iter().map(|name| (*name).to_owned()).collect(),
        optional,
        found,
    }
}

#[test]
fn every_include_under_a_section_is_kept_as_data_with_its_paths_its_variables_and_what_it_found() {
    let files = Memory::new(&[("shop.passes.yml", "vip:\n  price: 1\n")]);
    let found = resolved(
        "passes:\n  $include:\n    - shop.passes.yml\n    - { path: 'seasonal/${SEASON:-none}/*.pass.yml', optional: true }\n    - { path: 'extra.passes.yml', optional: true }\nbadges:\n  $include: { path: 'badges/*/*.badge.yml', optional: true }\n",
        &files,
    );
    // In the order of the sections and, in one, of its includes: the order of the notes comes from
    // those of them that found nothing.
    assert_eq!(
        found.section_includes,
        [
            kept(
                "passes",
                ("shop.passes.yml", "shop.passes.yml"),
                &[],
                (false, true)
            ),
            kept(
                "passes",
                (
                    "seasonal/${SEASON:-none}/*.pass.yml",
                    "seasonal/none/*.pass.yml"
                ),
                &["SEASON"],
                (true, false)
            ),
            kept(
                "passes",
                ("extra.passes.yml", "extra.passes.yml"),
                &[],
                (true, false)
            ),
            kept(
                "badges",
                ("badges/*/*.badge.yml", "badges/*/*.badge.yml"),
                &[],
                (true, false)
            ),
        ]
    );
    assert_eq!(found.notes.len(), 3);
}

#[test]
fn an_include_that_found_files_is_kept_too_with_the_variables_it_names() {
    // What import needs to warn of a label that this include may hold under other values: the
    // include found `beach`, so it is not one that found nothing, and it names `SEASON`.
    let files = Memory::new(&[("seasonal/summer/beach.pass.yml", "name: Beach\n")]);
    let found = resolve_with(
        "passes:\n  $include: { path: 'seasonal/${SEASON:-none}/*.pass.yml', optional: true }\n",
        &files,
        &[("SEASON", "summer")],
    )
    .unwrap();
    assert_eq!(
        found.section_includes,
        [kept(
            "passes",
            (
                "seasonal/${SEASON:-none}/*.pass.yml",
                "seasonal/summer/*.pass.yml"
            ),
            &["SEASON"],
            (true, true)
        )]
    );
    assert!(found.notes.is_empty());
    let include = &found.section_includes[0];
    assert!(include.names_a_variable());
    assert!(!include.found_nothing());
    // An include that is not optional is kept as well, and never `found_nothing`.
    let found = resolved("passes:\n  $include: seasonal/summer/*.pass.yml\n", &files);
    assert!(!found.section_includes[0].names_a_variable());
    assert!(!found.section_includes[0].found_nothing());
}

#[test]
fn an_include_under_a_label_or_a_singleton_adds_no_label_and_is_not_kept_and_a_project_without_one_has_none()
 {
    let files = Memory::new(&[
        ("maps/forest/map.place.yml", "name: Forest\n"),
        ("game.experience.yml", "visibility: public\n"),
    ]);
    let found = resolved(
        "places:\n  start:\n    $include: maps/${MAP:-forest}/map.place.yml\nexperience:\n  $include: game.experience.yml\n",
        &files,
    );
    assert!(found.section_includes.is_empty());
    // A project with no include has none to keep.
    let found = resolved("passes:\n  vip:\n    price: 1\n", &files);
    assert!(found.section_includes.is_empty());
}

#[test]
fn the_variables_a_path_names_are_each_kept_once_in_the_order_they_are_written() {
    let files = Memory::new(&[("a/b/a.passes.yml", "vip:\n  price: 1\n")]);
    // `MAP` twice, and a variable that is not set and has a default: three names, two paths.
    let found = resolve_with(
        "passes:\n  $include: '${MAP}/${SEASON:-b}/${MAP}${KIND:-.passes.yml}'\n",
        &files,
        &[("MAP", "a")],
    )
    .unwrap();
    assert_eq!(labels(&found, "passes"), ["vip"]);
    assert_eq!(
        found.section_includes[0].variables,
        ["MAP", "SEASON", "KIND"]
    );
    // A default runs to the first `}` and is not read again, so `${Y` is text; and a `$` that opens
    // no variable is no variable.
    let found = resolve_with(
        "passes:\n  $include: { path: 'a$b/${X:-${Y}/x.passes.yml', optional: true }\n",
        &files,
        &[],
    )
    .unwrap();
    assert_eq!(found.section_includes[0].variables, ["X"]);
    let found = resolved(
        "passes:\n  $include: { path: 'a$b/x.passes.yml', optional: true }\n",
        &files,
    );
    assert!(found.section_includes[0].variables.is_empty());
}

// ------------------------------- the include that found each resource's file (round 22)

/// A project that has a fragment in each position, found by a path that names a variable or by one
/// that names none: `gold` is a label whose file `TIER` names, a section's includes find a file of
/// several labels (no variable), a file of one by a pattern (`SEASON`), and `experience` has a file
/// that `TIER` names. `own` is written in `rollout.yml`.
const CHOSEN_BY_VARIABLES: &str = "passes:\n  own:\n    price: 5\n  gold:\n    $include: shop/${TIER}/gold.pass.yml\n  $include:\n    - shop.passes.yml\n    - 'seasonal/${SEASON:-none}/*.pass.yml'\nexperience:\n  $include: game/${TIER}.experience.yml\n";

fn files_chosen_by_variables() -> Memory {
    Memory::new(&[
        ("shop/silver/gold.pass.yml", "name: Gold\n"),
        ("shop.passes.yml", "vip:\n  price: 1\nfresh:\n  price: 2\n"),
        ("seasonal/summer/beach.pass.yml", "name: Beach\n"),
        ("game/silver.experience.yml", "visibility: public\n"),
    ])
}

fn found_by(written: &str, searched: &str, variables: &[&str]) -> FoundBy {
    FoundBy {
        written: written.to_owned(),
        searched: searched.to_owned(),
        variables: variables.iter().map(|name| (*name).to_owned()).collect(),
    }
}

#[test]
fn every_resource_of_a_fragment_keeps_the_include_that_found_its_file() {
    // In every position: under a label, under a section (a file of several labels, and a file of
    // one that a pattern found), and under `experience`. What was written, what was searched, and
    // the variables the path names: the data an import that writes overrides needs to say which
    // resources a variable chose.
    let found = resolve_with(
        CHOSEN_BY_VARIABLES,
        &files_chosen_by_variables(),
        &[("TIER", "silver"), ("SEASON", "summer")],
    )
    .unwrap();
    let origins = &found.origins;
    assert_eq!(
        origins.found_by("passes.gold"),
        Some(&found_by(
            "shop/${TIER}/gold.pass.yml",
            "shop/silver/gold.pass.yml",
            &["TIER"]
        ))
    );
    for label in ["passes.vip", "passes.fresh"] {
        assert_eq!(
            origins.found_by(label),
            Some(&found_by("shop.passes.yml", "shop.passes.yml", &[])),
            "{label}"
        );
    }
    assert_eq!(
        origins.found_by("passes.beach"),
        Some(&found_by(
            "seasonal/${SEASON:-none}/*.pass.yml",
            "seasonal/summer/*.pass.yml",
            &["SEASON"]
        ))
    );
    assert_eq!(
        origins.found_by("experience"),
        Some(&found_by(
            "game/${TIER}.experience.yml",
            "game/silver.experience.yml",
            &["TIER"]
        ))
    );
    // A resource that `rollout.yml` holds was found by no include, and an address that is not a
    // resource has none either.
    assert_eq!(origins.found_by("passes.own"), None);
    assert_eq!(origins.found_by("passes.gold.name"), None);
    assert_eq!(origins.found_by("places.start"), None);
    assert!(!origins.found_by("passes.vip").unwrap().names_a_variable());
    assert!(origins.found_by("passes.gold").unwrap().names_a_variable());
    // What `section_includes` keeps is as it was: the includes under a section, and not the one
    // under a label or under `experience`, which add no label.
    assert_eq!(found.section_includes.len(), 2);
}

#[test]
fn chosen_among_names_each_resource_a_variable_chose_once_with_the_locations_inside_it() {
    let found = resolve_with(
        CHOSEN_BY_VARIABLES,
        &files_chosen_by_variables(),
        &[("TIER", "silver"), ("SEASON", "summer")],
    )
    .unwrap();
    let asked: Vec<String> = [
        "passes.gold.price",
        "passes.vip.price",
        "passes.beach.name",
        "passes.gold.name",
        "experience.visibility",
        "passes.own.price",
        "places.start.name",
        "passes.fresh.price",
    ]
    .iter()
    .map(|location| (*location).to_owned())
    .collect();
    let chosen = found.origins.chosen_among(&asked);
    // In the order of the addresses, once each; `vip` and `fresh` were found by a path with no
    // variable, `own` is in no fragment and `places.start` in no resource.
    assert_eq!(
        chosen
            .iter()
            .map(|resource| resource.address.as_str())
            .collect::<Vec<_>>(),
        ["experience", "passes.beach", "passes.gold"]
    );
    assert_eq!(
        chosen[2],
        ChosenFragment {
            address: "passes.gold".to_owned(),
            fragment: "shop/silver/gold.pass.yml".to_owned(),
            found_by: found_by(
                "shop/${TIER}/gold.pass.yml",
                "shop/silver/gold.pass.yml",
                &["TIER"]
            ),
            // In the order they were asked, and as they were asked.
            locations: vec![
                "passes.gold.price".to_owned(),
                "passes.gold.name".to_owned()
            ],
        }
    );
    assert_eq!(chosen[1].fragment, "seasonal/summer/beach.pass.yml");
    assert_eq!(chosen[1].locations, ["passes.beach.name"]);
    assert_eq!(chosen[0].fragment, "game/silver.experience.yml");
    assert_eq!(chosen[0].locations, ["experience.visibility"]);
    // The address itself is inside the resource, and nothing asked is nothing chosen.
    let whole = found.origins.chosen_among(&["passes.gold".to_owned()]);
    assert_eq!(whole.len(), 1);
    assert_eq!(whole[0].locations, ["passes.gold"]);
    assert!(found.origins.chosen_among(&[]).is_empty());
    // A project with no fragment, or none that a variable chose, has none.
    let files = Memory::new(&[("shop.passes.yml", "vip:\n  price: 1\n")]);
    let plain = resolved(
        "passes:\n  own:\n    price: 5\n  $include: shop.passes.yml\n",
        &files,
    );
    assert!(
        plain
            .origins
            .chosen_among(&["passes.vip.price".to_owned(), "passes.own.price".to_owned()])
            .is_empty()
    );
    assert!(
        resolved("passes:\n  vip:\n    price: 1\n", &files)
            .origins
            .chosen_among(&["passes.vip.price".to_owned()])
            .is_empty()
    );
}

#[test]
fn an_optional_include_that_finds_something_says_nothing() {
    let files = Memory::new(&[("badges/a/first.badge.yml", "name: First\n")]);
    let found = resolved(
        "badges:\n  $include: { path: badges/*/*.badge.yml, optional: true }\n",
        &files,
    );
    assert_eq!(labels(&found, "badges"), ["first"]);
    assert!(found.notes.is_empty());
}

#[test]
fn each_optional_include_that_finds_nothing_leaves_its_own_note_and_the_others_still_count() {
    let files = Memory::new(&[("shop.passes.yml", "vip:\n  price: 1\n")]);
    let found = resolved(
        "passes:\n  $include:\n    - shop.passes.yml\n    - { path: 'seasonal/*/*.pass.yml', optional: true }\n    - { path: 'extra.passes.yml', optional: true }\n",
        &files,
    );
    assert_eq!(labels(&found, "passes"), ["vip"]);
    assert_eq!(
        found.notes,
        [
            "seasonal/*/*.pass.yml (optional) matched no files",
            "extra.passes.yml (optional) matched no files"
        ]
    );
}

#[test]
fn the_note_names_the_path_that_was_searched_with_its_variables_filled_in() {
    let files = Memory::new(&[]);
    let found = resolved(
        "passes:\n  $include: { path: 'seasonal/${SEASON:-none}/*.pass.yml', optional: true }\n",
        &files,
    );
    assert_eq!(
        found.notes,
        ["seasonal/none/*.pass.yml (optional) matched no files"]
    );
}

#[test]
fn optional_applies_to_a_path_with_no_pattern_too_it_names_at_most_one_file() {
    let files = Memory::new(&[]);
    let found = resolved(
        "passes:\n  $include: { path: extras/staging.passes.yml, optional: true }\n",
        &files,
    );
    assert_eq!(section(&found, "passes"), &json!({}));
    assert_eq!(
        found.notes,
        ["extras/staging.passes.yml (optional) matched no files"]
    );
}

#[test]
fn optional_under_a_label_or_a_singleton_is_an_error_since_a_label_needs_its_properties() {
    let files = Memory::new(&[
        ("maps/forest/map.place.yml", "name: Forest\n"),
        ("game.experience.yml", "visibility: public\n"),
    ]);
    let message = error(
        "places:\n  start:\n    $include: { path: maps/forest/map.place.yml, optional: true }\n",
        &files,
    );
    assert!(message.contains("places.start.$include"), "{message}");
    assert!(
        message.contains("`optional` is for an include under a section"),
        "{message}"
    );
    assert!(message.contains("needs its properties"), "{message}");
    let message = error(
        "experience:\n  $include: { path: game.experience.yml, optional: true }\n",
        &files,
    );
    assert!(message.contains("experience.$include"), "{message}");
    assert!(
        message.contains("`optional` is for an include"),
        "{message}"
    );
    // Saying `optional: false` says what is so anyway.
    let found = resolved(
        "places:\n  start:\n    $include: { path: maps/forest/map.place.yml, optional: false }\n",
        &files,
    );
    assert_eq!(labels(&found, "places"), ["start"]);
}

// ---------------------------------------------------------------- one file for a label

#[test]
fn under_a_label_the_include_names_one_file_so_a_list_is_an_error() {
    let files = Memory::new(&[("a.place.yml", "name: A\n"), ("b.place.yml", "name: B\n")]);
    let message = error(
        "places:\n  start:\n    $include: [a.place.yml, b.place.yml]\n",
        &files,
    );
    assert!(message.contains("places.start.$include"), "{message}");
    assert!(
        message.contains("takes the properties of one file"),
        "{message}"
    );
    assert!(message.contains("this is a list"), "{message}");
    let message = error("experience:\n  $include: [a.experience.yml]\n", &files);
    assert!(message.contains("experience.$include"), "{message}");
    assert!(message.contains("this is a list"), "{message}");
}

#[test]
fn under_a_label_a_glob_is_fine_when_it_finds_exactly_one_file() {
    let files = Memory::new(&[
        ("maps/forest/forest.place.yml", "name: Forest\n"),
        ("maps/desert/desert.place.yml", "name: Desert\n"),
    ]);
    let found = resolve_with(
        "places:\n  start:\n    $include: maps/${MAP}/*.place.yml\n",
        &files,
        &[("MAP", "forest")],
    )
    .unwrap();
    assert_eq!(
        found.origins.get("places.start"),
        Some("maps/forest/forest.place.yml")
    );
    let message = error(
        "places:\n  start:\n    $include: maps/*/*.place.yml\n",
        &files,
    );
    assert!(message.contains("matched 2 files"), "{message}");
    assert!(
        message.contains("maps/desert/desert.place.yml, maps/forest/forest.place.yml"),
        "{message}"
    );
    assert!(message.contains("`places.start` takes one"), "{message}");
    let message = error(
        "places:\n  start:\n    $include: maps/none/*.place.yml\n",
        &files,
    );
    assert!(message.contains("matched no files"), "{message}");
}

#[test]
fn an_include_beside_other_keys_under_a_label_or_a_singleton_is_an_error() {
    let files = Memory::new(&[
        ("maps/forest/map.place.yml", "name: Forest\n"),
        ("game.experience.yml", "visibility: public\n"),
    ]);
    let message = error(
        "places:\n  start:\n    $include: maps/forest/map.place.yml\n    name: Mine\n    maxPlayers: 5\n",
        &files,
    );
    assert!(message.contains("places.start:"), "{message}");
    assert!(
        message.contains("`$include` is the only key under a label"),
        "{message}"
    );
    assert!(message.contains("`name` and `maxPlayers`"), "{message}");
    let message = error(
        "experience:\n  visibility: private\n  $include: game.experience.yml\n",
        &files,
    );
    assert!(message.contains("experience:"), "{message}");
    assert!(
        message.contains("`$include` is the only key under `experience`"),
        "{message}"
    );
    assert!(message.contains("`visibility`"), "{message}");
}

// ----------------------------------------------------------- where it is not allowed

#[test]
fn an_include_at_the_top_of_the_file_or_under_an_environment_is_an_error_when_the_file_is_read() {
    let message = Project::from_yaml_str(&format!("{HEADER}$include: other.yml\n"))
        .unwrap_err()
        .to_string();
    assert!(
        message.contains("$include: `$include` is not allowed at the top"),
        "{message}"
    );
    let message = Project::from_yaml_str(
        "environments:\n  production:\n    universe: 100\n    $include: env.yml\n",
    )
    .unwrap_err()
    .to_string();
    assert!(
        message.contains("environments.production.$include"),
        "{message}"
    );
    assert!(
        message.contains("not allowed under `environments`"),
        "{message}"
    );
}

#[test]
fn an_include_in_overrides_is_an_error_when_the_file_is_read_and_says_where() {
    // Where an include would go if overrides could have one: a section's own key, a label's, the
    // experience's (a section that is one resource), and the overrides' own.
    for (overrides, at) in [
        (
            "      passes:\n        $include: a.passes.yml\n",
            "passes.$include",
        ),
        (
            "      passes:\n        vip:\n          $include: vip.pass.yml\n",
            "passes.vip.$include",
        ),
        (
            "      experience:\n        $include: game.experience.yml\n",
            "experience.$include",
        ),
        ("      $include: other.yml\n", "$include"),
    ] {
        let text =
            format!("environments:\n  production:\n    universe: 100\n    overrides:\n{overrides}");
        let message = Project::from_yaml_str(&text).unwrap_err().to_string();
        assert!(
            message.contains(&format!("environments.production.overrides.{at}: ")),
            "{message}"
        );
        assert!(
            message.contains("`$include` is not allowed in overrides"),
            "{message}"
        );
    }
}

#[test]
fn a_key_named_include_deeper_in_overrides_than_where_an_include_goes_is_data() {
    // Under a label's property, inside a list, and inside a config's entries (a whole value whose
    // keys are the person's): not an include, as before fragments.
    let text = "\
environments:
  production:
    universe: 100
    overrides:
      passes:
        vip:
          deep:
            - $include: x
          socialLinks:
            $include: x.yml
      configs:
        InExperienceConfig:
          entries:
            $include: some value
configs:
  InExperienceConfig:
    entries:
      enabled: true
";
    let project = Project::from_yaml_str(text).unwrap();
    let production = project.environment("production").unwrap();
    let overrides = Value::Object(production.overrides.clone().unwrap());
    assert_eq!(
        overrides["passes"]["vip"]["deep"],
        json!([{"$include": "x"}])
    );
    assert_eq!(
        overrides["passes"]["vip"]["socialLinks"],
        json!({"$include": "x.yml"})
    );
    // Merged as any other value, and nothing in the project is an include to be read.
    let sections = project.resolved_sections(&production.name);
    assert_eq!(
        sections["configs"]["InExperienceConfig"]["entries"],
        json!({"enabled": true, "$include": "some value"})
    );
    assert!(!project.has_includes());
}

#[test]
fn a_key_named_include_deeper_than_a_label_is_the_values_own_and_stops_nothing() {
    let files = Memory::new(&[("x.yml", "a: 1\n")]);
    for yaml in [
        // Under a label's property, and inside a list.
        "passes:\n  vip:\n    name: VIP\n    socialLinks:\n      $include: x.yml\n",
        "passes:\n  vip:\n    devices:\n      - $include: x.yml\n",
        // A config's entries are a whole value, whose keys are the person's.
        "configs:\n  InExperienceConfig:\n    entries:\n      $include: some value\n",
        "configs:\n  InExperienceConfig:\n    entries:\n      nested:\n        - { $include: [a, b] }\n",
    ] {
        let project = parse(yaml);
        assert!(!project.has_includes(), "{yaml}");
        let found = resolve_with(yaml, &files, &[]).unwrap();
        // The section is as it was written, and nothing was read.
        assert_eq!(found.project.sections, project.sections, "{yaml}");
        assert!(found.origins.is_empty(), "{yaml}");
        assert!(found.notes.is_empty(), "{yaml}");
    }
    // Under the experience, whose properties sit where a label would, it is the property's own
    // too: resolving leaves it, and the checks of properties name it, as they did.
    let yaml = "experience:\n  socialLinks:\n    $include: x.yml\n";
    let found = resolve_with(yaml, &files, &[]).unwrap();
    assert_eq!(found.project.sections, parse(yaml).sections);
    assert_eq!(files.touched(), 0);
}

#[test]
fn an_include_where_it_goes_resolves_beside_a_value_that_holds_the_key_as_data() {
    let files = Memory::new(&[("others.configs.yml", "Other:\n  entries: { a: 1 }\n")]);
    let found = resolved(
        "configs:\n  $include: others.configs.yml\n  InExperienceConfig:\n    entries:\n      $include: some value\n",
        &files,
    );
    assert_eq!(labels(&found, "configs"), ["Other", "InExperienceConfig"]);
    assert_eq!(
        section(&found, "configs")["InExperienceConfig"]["entries"],
        json!({"$include": "some value"})
    );
}

#[test]
fn an_include_under_a_section_that_is_not_one_is_an_error_naming_the_sections() {
    let files = Memory::new(&[]);
    let message = error("bogus:\n  $include: x.yml\n", &files);
    assert!(
        message.contains("bogus: unknown section; known sections:"),
        "{message}"
    );
    assert!(message.contains("passes"), "{message}");
    assert_eq!(files.touched(), 0);
}

#[test]
fn a_fragment_that_includes_another_is_an_error_in_every_kind_of_file() {
    // Where an include would go: the top of a file of one resource, of the experience or of several,
    // and a label of a file of several.
    let files = Memory::new(&[
        ("vip.pass.yml", "price: 1\n$include: other.pass.yml\n"),
        ("shop.passes.yml", "vip:\n  $include: vip.pass.yml\n"),
        (
            "top.passes.yml",
            "$include: more.passes.yml\nvip:\n  price: 1\n",
        ),
        ("game.experience.yml", "$include: more.experience.yml\n"),
    ]);
    let message = error("passes:\n  $include: vip.pass.yml\n", &files);
    assert!(message.contains("vip.pass.yml:"), "{message}");
    assert!(
        message.contains("`$include` is not allowed inside a fragment"),
        "{message}"
    );
    assert!(message.contains("found at $include"), "{message}");
    let message = error("passes:\n  $include: shop.passes.yml\n", &files);
    assert!(message.contains("shop.passes.yml:"), "{message}");
    assert!(message.contains("found at vip.$include"), "{message}");
    let message = error("passes:\n  $include: top.passes.yml\n", &files);
    assert!(message.contains("top.passes.yml:"), "{message}");
    assert!(message.contains("found at $include"), "{message}");
    let message = error("experience:\n  $include: game.experience.yml\n", &files);
    assert!(message.contains("game.experience.yml:"), "{message}");
}

#[test]
fn a_key_named_include_inside_a_value_in_a_fragment_is_data_as_it_is_in_the_project() {
    let files = Memory::new(&[
        (
            "InExperienceConfig.config.yml",
            "entries:\n  $include: some value\n",
        ),
        (
            "deep.passes.yml",
            "vip:\n  socialLinks:\n    $include: x.yml\n",
        ),
        ("list.pass.yml", "devices:\n  - $include: x.yml\n"),
    ]);
    let found = resolved(
        "configs:\n  $include: InExperienceConfig.config.yml\n",
        &files,
    );
    assert_eq!(
        section(&found, "configs")["InExperienceConfig"]["entries"],
        json!({"$include": "some value"})
    );
    let found = resolved("passes:\n  $include: deep.passes.yml\n", &files);
    assert_eq!(
        section(&found, "passes")["vip"]["socialLinks"],
        json!({"$include": "x.yml"})
    );
    let found = resolved("passes:\n  $include: list.pass.yml\n", &files);
    assert_eq!(
        section(&found, "passes")["list"]["devices"],
        json!([{"$include": "x.yml"}])
    );
}

// ------------------------------------------------------------------ the wrong file

#[test]
fn a_fragment_of_the_wrong_type_is_an_error_that_says_what_the_position_takes() {
    let files = Memory::new(&[
        ("map.place.yml", "name: Forest\n"),
        ("shop.passes.yml", "vip:\n  price: 1\n"),
        ("vip.pass.yml", "price: 1\n"),
        ("game.experience.yml", "visibility: public\n"),
    ]);
    // A place file where passes go.
    let message = error("passes:\n  $include: map.place.yml\n", &files);
    assert!(message.contains("passes.$include"), "{message}");
    assert!(
        message.contains("map.place.yml: it is a `place` fragment, and `passes` takes"),
        "{message}"
    );
    assert!(message.contains("<name>.pass.yml (one pass"), "{message}");
    assert!(message.contains("<name>.passes.yml (several"), "{message}");
    // A file of several under a label: a label takes the one resource of its kind.
    let message = error("passes:\n  vip:\n    $include: shop.passes.yml\n", &files);
    assert!(message.contains("passes.vip.$include"), "{message}");
    assert!(
        message.contains(
            "it is a `passes` fragment, and `passes.vip` takes a file named <name>.pass.yml"
        ),
        "{message}"
    );
    // A pass under a place's label.
    let message = error("places:\n  start:\n    $include: vip.pass.yml\n", &files);
    assert!(
        message.contains(
            "it is a `pass` fragment, and `places.start` takes a file named <name>.place.yml"
        ),
        "{message}"
    );
    // Under the experience.
    let message = error("experience:\n  $include: vip.pass.yml\n", &files);
    assert!(
        message.contains(
            "it is a `pass` fragment, and `experience` takes a file named <name>.experience.yml"
        ),
        "{message}"
    );
    // The experience is not a section of several.
    let message = error("experience:\n  $include: game.experiences.yml\n", &files);
    assert!(message.contains("no such file"), "{message}");
}

#[test]
fn a_file_whose_name_does_not_say_what_it_holds_is_an_error_not_a_file_that_is_skipped() {
    let files = Memory::new(&[
        ("shop/vip.pass.yml", "price: 1\n"),
        ("shop/README.yml", "not a fragment\n"),
        ("shop/notes.pass.txt", "x"),
        ("shop/odd.widget.yml", "x: 1\n"),
        ("shop/UPPER.Pass.yml", "price: 2\n"),
    ]);
    // Without a type in the name.
    let message = error("passes:\n  $include: shop/README.yml\n", &files);
    assert!(
        message
            .contains("shop/README.yml: its name does not say what it holds, and `passes` takes"),
        "{message}"
    );
    // Not a YAML file.
    let message = error("passes:\n  $include: shop/notes.pass.txt\n", &files);
    assert!(
        message.contains("its name does not end in .yml or .yaml"),
        "{message}"
    );
    // Neither a kind nor a section.
    let message = error("passes:\n  $include: shop/odd.widget.yml\n", &files);
    assert!(
        message.contains("`widget` is not a kind or a section"),
        "{message}"
    );
    // The name of a kind is written as the definition writes it, with its letters in that case.
    let message = error("passes:\n  $include: shop/UPPER.Pass.yml\n", &files);
    assert!(
        message.contains("`Pass` is not a kind or a section"),
        "{message}"
    );
    // A glob that takes in such a file is an error too, and names the file.
    let message = error("passes:\n  $include: shop/*.yml\n", &files);
    assert!(message.contains("shop/README.yml"), "{message}");
}

#[test]
fn a_kind_in_camel_case_names_its_file_as_its_definition_does() {
    let files = Memory::new(&[(
        "casualSkill.customSignal.yml",
        "name: skill\nscoringConfiguration: cfg-1\n",
    )]);
    let found = resolved(
        "customSignals:\n  $include: casualSkill.customSignal.yml\n",
        &files,
    );
    assert_eq!(labels(&found, "customSignals"), ["casualSkill"]);
    let files = Memory::new(&[("signals.customSignals.yml", "casualSkill:\n  name: skill\n")]);
    let found = resolved(
        "customSignals:\n  $include: signals.customSignals.yml\n",
        &files,
    );
    assert_eq!(labels(&found, "customSignals"), ["casualSkill"]);
}

// ---------------------------------------------------------- one file for each label

#[test]
fn a_label_defined_in_the_project_and_in_a_fragment_is_an_error_that_names_both_files() {
    let files = Memory::new(&[("shop.passes.yml", "vip:\n  price: 1\n")]);
    let message = error(
        "passes:\n  vip:\n    price: 2\n  $include: shop.passes.yml\n",
        &files,
    );
    assert!(message.contains("passes.vip:"), "{message}");
    assert!(
        message.contains("this label is defined in rollout.yml and in shop.passes.yml"),
        "{message}"
    );
    // The same when the label is written after the include.
    let message = error(
        "passes:\n  $include: shop.passes.yml\n  vip:\n    price: 2\n",
        &files,
    );
    assert!(
        message.contains("defined in shop.passes.yml and in rollout.yml"),
        "{message}"
    );
}

#[test]
fn a_label_defined_in_two_fragments_is_an_error_that_names_both_files() {
    let files = Memory::new(&[
        ("a/vip.pass.yml", "price: 1\n"),
        ("b/shop.passes.yml", "vip:\n  price: 2\n"),
        ("c/vip.pass.yml", "price: 3\n"),
    ]);
    let message = error(
        "passes:\n  $include: [a/vip.pass.yml, b/shop.passes.yml]\n",
        &files,
    );
    assert!(
        message.contains("this label is defined in a/vip.pass.yml and in b/shop.passes.yml"),
        "{message}"
    );
    // Two files named alike in two folders, found by a glob: say so by their paths.
    let message = error("passes:\n  $include: '*/vip.pass.yml'\n", &files);
    assert!(
        message.contains("defined in a/vip.pass.yml and in c/vip.pass.yml"),
        "{message}"
    );
}

#[test]
fn a_label_whose_resource_is_a_file_and_a_section_include_that_adds_it_are_two_definitions() {
    let files = Memory::new(&[
        ("vip.pass.yml", "price: 1\n"),
        ("shop.passes.yml", "vip:\n  price: 2\n"),
    ]);
    let message = error(
        "passes:\n  vip:\n    $include: vip.pass.yml\n  $include: shop.passes.yml\n",
        &files,
    );
    assert!(
        message.contains("defined in vip.pass.yml and in shop.passes.yml"),
        "{message}"
    );
}

#[test]
fn one_fragment_may_be_the_resource_of_two_labels() {
    let files = Memory::new(&[("map.place.yml", "name: Same\n")]);
    let found = resolved(
        "places:\n  one:\n    $include: map.place.yml\n  two:\n    $include: map.place.yml\n",
        &files,
    );
    assert_eq!(found.origins.get("places.one"), Some("map.place.yml"));
    assert_eq!(found.origins.get("places.two"), Some("map.place.yml"));
}

#[test]
fn a_label_that_a_file_name_gives_must_be_one_the_project_could_write() {
    let files = Memory::new(&[
        ("vip.gold.pass.yml", "price: 1\n"),
        (".pass.yml", "price: 1\n"),
        ("$include.pass.yml", "price: 1\n"),
    ]);
    let message = error("passes:\n  $include: vip.gold.pass.yml\n", &files);
    assert!(
        message.contains("`vip.gold` has a dot in it; a label has none"),
        "{message}"
    );
    let message = error("passes:\n  $include: '.pass.yml'\n", &files);
    assert!(message.contains("nothing before .pass.yml"), "{message}");
    let message = error("passes:\n  $include: '$include.pass.yml'\n", &files);
    assert!(message.contains("cannot be a label"), "{message}");
}

#[test]
fn a_label_inside_a_section_file_cannot_be_empty() {
    let files = Memory::new(&[("shop.passes.yml", "'': {price: 1}\n")]);
    let message = error("passes:\n  $include: shop.passes.yml\n", &files);
    assert!(
        message.contains("shop.passes.yml: a label cannot be empty"),
        "{message}"
    );
}

// -------------------------------------------------------------- what a file holds

#[test]
fn an_empty_fragment_is_an_empty_map_and_a_fragment_that_is_not_a_map_is_an_error() {
    let files = Memory::new(&[
        ("es.language.yml", ""),
        ("none.passes.yml", "# nothing yet\n"),
        ("list.pass.yml", "- a\n- b\n"),
        ("scalar.pass.yml", "just text\n"),
    ]);
    let found = resolved(
        "languages:\n  $include: es.language.yml\npasses:\n  $include: none.passes.yml\n",
        &files,
    );
    assert_eq!(section(&found, "languages"), &json!({"es": {}}));
    assert_eq!(section(&found, "passes"), &json!({}));
    let message = error("passes:\n  $include: list.pass.yml\n", &files);
    assert!(
        message.contains("list.pass.yml: a fragment is a map, found list"),
        "{message}"
    );
    let message = error("passes:\n  $include: scalar.pass.yml\n", &files);
    assert!(
        message.contains("scalar.pass.yml: a fragment is a map, found string"),
        "{message}"
    );
}

#[test]
fn a_fragment_that_is_not_yaml_names_the_file_and_what_the_parser_found() {
    let files = Memory::new(&[("bad.pass.yml", "price: [1, 2\n")]);
    let message = error("passes:\n  $include: bad.pass.yml\n", &files);
    assert!(message.contains("passes.$include"), "{message}");
    assert!(message.contains("bad.pass.yml: invalid YAML"), "{message}");
}

#[test]
fn a_fragment_that_cannot_be_read_names_the_file_and_the_reason() {
    struct Unreadable;
    impl ProjectFiles for Unreadable {
        fn list(&self, _: &str) -> Result<Vec<(String, EntryKind)>, String> {
            Ok(vec![("vip.pass.yml".to_owned(), EntryKind::File)])
        }
        fn read(&self, _: &str) -> Result<String, String> {
            Err("permission denied".to_owned())
        }
    }
    let project = parse("passes:\n  $include: vip.pass.yml\n");
    let message = project
        .resolve_includes(&definitions(), &Unreadable, &|_| None)
        .unwrap_err()
        .to_string();
    assert!(
        message.contains("vip.pass.yml: cannot read it: permission denied"),
        "{message}"
    );
}

#[test]
fn a_folder_that_cannot_be_listed_names_the_folder_and_the_reason() {
    // Every folder on the way is listed, to match its names exactly: the project folder lists, and
    // `shop` is the one that does not.
    struct NoFolders;
    impl ProjectFiles for NoFolders {
        fn list(&self, folder: &str) -> Result<Vec<(String, EntryKind)>, String> {
            if folder.is_empty() {
                return Ok(vec![("shop".to_owned(), EntryKind::Folder)]);
            }
            Err("permission denied".to_owned())
        }
        fn read(&self, _: &str) -> Result<String, String> {
            Err("never".to_owned())
        }
    }
    let project = parse("passes:\n  $include: shop/*.pass.yml\n");
    let message = project
        .resolve_includes(&definitions(), &NoFolders, &|_| None)
        .unwrap_err()
        .to_string();
    assert!(
        message.contains("shop/*.pass.yml: cannot read the folder shop: permission denied"),
        "{message}"
    );
}

#[test]
fn a_map_key_that_is_a_number_is_a_label_in_a_fragment_as_it_is_in_the_project() {
    let files = Memory::new(&[("who.translators.yml", "156: {}\n'157': {}\n")]);
    let found = resolved("translators:\n  $include: who.translators.yml\n", &files);
    assert_eq!(labels(&found, "translators"), ["156", "157"]);
}

#[test]
fn a_key_that_is_neither_text_nor_a_whole_number_in_a_fragment_names_the_file() {
    let files = Memory::new(&[("shop.passes.yml", "1.5:\n  price: 1\n")]);
    let message = error("passes:\n  $include: shop.passes.yml\n", &files);
    assert!(message.contains("shop.passes.yml:"), "{message}");
    assert!(message.contains("text or whole numbers"), "{message}");
}

// ----------------------------------------------------- paths inside a fragment

#[test]
fn a_file_property_in_a_fragment_is_relative_to_the_fragments_folder() {
    let files = Memory::new(&[(
        "maps/forest/map.place.yml",
        "name: Forest\nfile: forest.rbxl\n",
    )]);
    let found = resolved(
        "places:\n  start:\n    $include: maps/forest/map.place.yml\n",
        &files,
    );
    assert_eq!(
        section(&found, "places")["start"]["file"],
        json!("maps/forest/forest.rbxl")
    );
    // The same from a file that holds several, and from one named for its label.
    let files = Memory::new(&[
        (
            "shop/shop.passes.yml",
            "vip:\n  icon: icons/vip.png\ngold:\n  icon: gold.png\n",
        ),
        ("shop/silver.pass.yml", "icon: ./silver.png\n"),
    ]);
    let found = resolved(
        "passes:\n  $include: [shop/shop.passes.yml, shop/silver.pass.yml]\n",
        &files,
    );
    assert_eq!(
        section(&found, "passes"),
        &json!({
            "vip": {"icon": "shop/icons/vip.png"},
            "gold": {"icon": "shop/gold.png"},
            "silver": {"icon": "shop/silver.png"},
        })
    );
}

#[test]
fn a_file_property_in_a_fragment_may_go_up_a_folder_and_goes_as_far_up_as_it_says() {
    let files = Memory::new(&[
        ("maps/forest/map.place.yml", "file: ../shared/forest.rbxl\n"),
        ("maps/deep.place.yml", "file: ../../../x.rbxl\n"),
    ]);
    let found = resolved(
        "places:\n  one:\n    $include: maps/forest/map.place.yml\n  two:\n    $include: maps/deep.place.yml\n",
        &files,
    );
    assert_eq!(
        section(&found, "places")["one"]["file"],
        json!("maps/shared/forest.rbxl")
    );
    assert_eq!(
        section(&found, "places")["two"]["file"],
        json!("../../x.rbxl")
    );
}

#[test]
fn an_absolute_path_a_path_that_is_not_text_and_a_property_that_is_not_a_file_are_left_as_they_are()
{
    let files = Memory::new(&[
        (
            "maps/a.place.yml",
            "file: /abs/a.rbxl\nname: ../looks-like-a-path\n",
        ),
        ("maps/b.place.yml", "file: C:/abs/b.rbxl\n"),
        ("maps/c.place.yml", "file: 7\n"),
        ("maps/d.place.yml", "file: ''\n"),
        ("maps/e.place.yml", "file: null\n"),
    ]);
    let found = resolved("places:\n  $include: maps/*.place.yml\n", &files);
    let places = section(&found, "places");
    assert_eq!(places["a"]["file"], json!("/abs/a.rbxl"));
    assert_eq!(places["a"]["name"], json!("../looks-like-a-path"));
    assert_eq!(places["b"]["file"], json!("C:/abs/b.rbxl"));
    assert_eq!(places["c"]["file"], json!(7));
    assert_eq!(places["d"]["file"], json!(""));
    assert_eq!(places["e"]["file"], Value::Null);
}

#[test]
fn a_fragment_at_the_top_of_the_project_folder_keeps_its_paths_as_written() {
    let files = Memory::new(&[("map.place.yml", "file: ./build/x.rbxl\n")]);
    let found = resolved("places:\n  start:\n    $include: map.place.yml\n", &files);
    assert_eq!(
        section(&found, "places")["start"]["file"],
        json!("./build/x.rbxl")
    );
}

#[test]
fn paths_written_in_the_project_stay_relative_to_the_project_folder() {
    let files = Memory::new(&[("maps/forest/map.place.yml", "file: forest.rbxl\n")]);
    let found = resolved(
        "places:\n  start:\n    $include: maps/forest/map.place.yml\n  other:\n    file: build/other.rbxl\n",
        &files,
    );
    assert_eq!(
        section(&found, "places")["other"]["file"],
        json!("build/other.rbxl")
    );
}

// --------------------------------------------------- the project as written, as read

#[test]
fn the_project_as_written_is_not_changed_by_resolving_it() {
    let files = Memory::new(&[
        (
            "maps/forest/map.place.yml",
            "name: Forest\nfile: forest.rbxl\n",
        ),
        ("shop.passes.yml", "vip:\n  price: 1\n"),
    ]);
    let yaml = "places:\n  start:\n    $include: maps/forest/map.place.yml\npasses:\n  $include: { path: shop.passes.yml }\n  own:\n    price: 2\n";
    let project = parse(yaml);
    let before = project.clone();
    let text_before = project.to_yaml_string().unwrap();
    let found = project
        .resolve_includes(&definitions(), &files, &|_| None)
        .unwrap();
    assert_eq!(project, before);
    assert_eq!(project.to_yaml_string().unwrap(), text_before);
    // And what is written back says the same includes, in the same forms.
    let reread = Project::from_yaml_str(&text_before).unwrap();
    assert_eq!(reread, project);
    assert_eq!(
        reread.sections["places"]["start"],
        json!({"$include": "maps/forest/map.place.yml"})
    );
    assert_eq!(
        reread.sections["passes"]["$include"],
        json!({"path": "shop.passes.yml"})
    );
    // The resolved project is another project, with no include in it.
    assert_ne!(found.project, project);
    assert!(!found.project.to_yaml_string().unwrap().contains("$include"));
    // The environments, the way of authenticating and where state is kept are the same.
    assert_eq!(found.project.environments, project.environments);
    assert_eq!(found.project.auth, project.auth);
    assert_eq!(found.project.state, project.state);
}

#[test]
fn the_example_of_the_design_is_written_and_read_again_as_it_was() {
    // Import writes `rollout.yml` through the serializer, so each form of the value, with its
    // variables and its patterns, must come back as the same data.
    let yaml = "places:\n  start:\n    $include: \"maps/${MAP}/map.place.yml\"\nbadges:\n  $include: \"badges/*/*.badge.yml\"\npasses:\n  $include:\n    - \"shop.passes.yml\"\n    - { path: \"seasonal/${SEASON:-none}/*.pass.yml\", optional: true }\nexperience:\n  $include: \"game.experience.yml\"\n";
    let project = parse(yaml);
    let text = project.to_yaml_string().unwrap();
    assert_eq!(Project::from_yaml_str(&text).unwrap(), project);
    assert_eq!(
        project.sections["passes"]["$include"],
        json!([
            "shop.passes.yml",
            {"path": "seasonal/${SEASON:-none}/*.pass.yml", "optional": true}
        ])
    );
    assert_eq!(
        project.sections["places"]["start"]["$include"],
        json!("maps/${MAP}/map.place.yml")
    );
    // And what is read back resolves as the original does.
    let files = Memory::new(&[
        ("maps/forest/map.place.yml", "name: Forest Run\n"),
        ("game.experience.yml", "visibility: private\n"),
        ("shop.passes.yml", "vip:\n  price: 1\n"),
        ("badges/a/first.badge.yml", "name: First\n"),
    ]);
    let lookup = |name: &str| (name == "MAP").then(|| "forest".to_owned());
    let original = project
        .resolve_includes(&definitions(), &files, &lookup)
        .unwrap();
    let again = Project::from_yaml_str(&text)
        .unwrap()
        .resolve_includes(&definitions(), &files, &lookup)
        .unwrap();
    assert_eq!(original, again);
    assert_eq!(
        original.notes,
        ["seasonal/none/*.pass.yml (optional) matched no files"]
    );
}

#[test]
fn a_project_with_no_include_is_the_project_itself_and_no_file_is_read() {
    let files = Memory::new(&[("shop.passes.yml", "vip:\n  price: 1\n")]);
    let project = parse("passes:\n  vip:\n    price: 1\nexperience:\n  visibility: public\n");
    assert!(!project.has_includes());
    let found = project
        .resolve_includes(&definitions(), &files, &|_| None)
        .unwrap();
    assert_eq!(found.project, project);
    assert!(found.origins.is_empty());
    assert!(found.notes.is_empty());
    assert_eq!(files.touched(), 0);
    // Not even a definition is needed to say so.
    let none = project.resolve_includes(&[], &files, &|_| None).unwrap();
    assert_eq!(none.project, project);
}

#[test]
fn an_unknown_section_without_an_include_is_left_for_the_plan_to_name() {
    let project = parse("bogus:\n  a:\n    b: 1\n");
    let found = project
        .resolve_includes(&definitions(), &Memory::new(&[]), &|_| None)
        .unwrap();
    assert!(found.project.sections.contains_key("bogus"));
}

#[test]
fn has_includes_looks_where_an_include_goes_and_nowhere_deeper() {
    assert!(!parse("passes:\n  vip:\n    price: 1\n").has_includes());
    assert!(parse("passes:\n  $include: a.passes.yml\n").has_includes());
    assert!(parse("passes:\n  vip:\n    $include: vip.pass.yml\n").has_includes());
    assert!(parse("experience:\n  $include: game.experience.yml\n").has_includes());
    // Deeper in is a value's own: under a property, in a list, in a config's entries.
    assert!(!parse("passes:\n  vip:\n    deep:\n      - $include: x\n").has_includes());
    assert!(!parse("passes:\n  vip:\n    deep:\n      $include: x\n").has_includes());
    assert!(
        !parse("configs:\n  InExperienceConfig:\n    entries:\n      $include: x\n").has_includes()
    );
}

// -------------------------------------------------------- overrides on a fragment

#[test]
fn overrides_apply_on_top_of_the_resolved_project_by_address_whichever_file_a_resource_came_from() {
    let files = Memory::new(&[
        (
            "maps/forest/map.place.yml",
            "name: Forest\nmaxPlayers: 10\n",
        ),
        (
            "shop.passes.yml",
            "vip:\n  price: 1\n  name: VIP\ngold:\n  price: 5\n",
        ),
        (
            "game.experience.yml",
            "visibility: private\ndevices: [desktop]\n",
        ),
    ]);
    let yaml = "\
environments:
  production:
    universe: 100
    overrides:
      experience:
        visibility: public
      places:
        start:
          name: Forest (live)
          maxPlayers: null
      passes:
        vip:
          price: 99
        gold: null
        extra:
          price: 7
places:
  start:
    $include: maps/forest/map.place.yml
passes:
  $include: shop.passes.yml
experience:
  $include: game.experience.yml
";
    let project = Project::from_yaml_str(yaml).unwrap();
    let found = project
        .resolve_includes(&definitions(), &files, &|_| None)
        .unwrap();
    let environment = found.project.environment("production").unwrap();
    let sections = found.project.resolved_sections(&environment.name);
    assert_eq!(
        sections["places"],
        json!({"start": {"name": "Forest (live)"}})
    );
    assert_eq!(
        sections["passes"],
        json!({"vip": {"price": 99, "name": "VIP"}, "extra": {"price": 7}})
    );
    assert_eq!(
        sections["experience"],
        json!({"visibility": "public", "devices": ["desktop"]})
    );
}

// ----------------------------------------------------------------------- origins

#[test]
fn origins_find_the_resource_that_holds_a_location_and_the_longest_address_wins() {
    assert!(Origins::default().is_empty());
    let origins = Origins::of(&[
        ("passes.vip", "a.passes.yml"),
        ("passes.vip.gold", "b.pass.yml"),
        ("experience", "game.experience.yml"),
    ]);
    assert!(!origins.is_empty());
    assert_eq!(
        origins.containing("passes.vip.price"),
        Some(("passes.vip", "a.passes.yml"))
    );
    assert_eq!(
        origins.containing("passes.vip"),
        Some(("passes.vip", "a.passes.yml"))
    );
    // A label that holds a dot: the longest address that holds the location.
    assert_eq!(
        origins.containing("passes.vip.gold.price"),
        Some(("passes.vip.gold", "b.pass.yml"))
    );
    assert_eq!(
        origins.containing("experience.visibility"),
        Some(("experience", "game.experience.yml"))
    );
    // Not a prefix of the name, only of whole names.
    assert_eq!(origins.containing("passes.vipper.price"), None);
    assert_eq!(origins.containing("passes"), None);
    assert_eq!(origins.containing("places.start.name"), None);
    assert_eq!(origins.get("passes.vip"), Some("a.passes.yml"));
    assert_eq!(origins.get("passes.vip.price"), None);
    assert_eq!(origins.iter().count(), 3);
}

// ---------------------------------------------------------------------- on disk

/// A folder under the system's temporary folder, removed on drop.
struct Scratch(PathBuf);

impl Scratch {
    fn new(name: &str) -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "rollout-include-{name}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn write(&self, path: &str, text: &str) {
        let at = self.0.join(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, text).unwrap();
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn the_project_folder_on_disk_lists_and_reads_as_the_trait_says() {
    let dir = Scratch::new("disk");
    dir.write("maps/forest/map.place.yml", "name: Forest\n");
    dir.write("maps/readme.txt", "x");
    dir.write("top.passes.yml", "vip:\n  price: 1\n");
    let files = DiskFiles::new(&dir.0);
    let mut root = files.list("").unwrap();
    root.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(
        root.iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>(),
        ["maps", "top.passes.yml"]
    );
    let mut maps = files.list("maps").unwrap();
    maps.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(
        maps,
        [
            ("forest".to_owned(), EntryKind::Folder),
            ("readme.txt".to_owned(), EntryKind::File)
        ]
    );
    // A folder that is not there, and a name that is a file, hold nothing.
    assert_eq!(files.list("nothing").unwrap(), Vec::new());
    assert_eq!(files.list("maps/readme.txt").unwrap(), Vec::new());
    assert_eq!(
        files.read("maps/forest/map.place.yml").unwrap(),
        "name: Forest\n"
    );
    assert!(files.read("maps/forest/none.yml").is_err());
}

#[test]
fn a_project_folder_on_disk_resolves_a_whole_project() {
    let dir = Scratch::new("whole");
    dir.write(
        "maps/forest/map.place.yml",
        "name: Forest Run\nfile: forest.rbxl\n",
    );
    dir.write("badges/a/first.badge.yml", "name: First\n");
    dir.write("badges/b/second.badge.yml", "name: Second\n");
    dir.write("shop.passes.yml", "vip:\n  price: 499\n");
    let project = parse(
        "places:\n  start:\n    $include: maps/${MAP}/map.place.yml\npasses:\n  $include: shop.passes.yml\nbadges:\n  $include: badges/*/*.badge.yml\n",
    );
    let lookup = |name: &str| (name == "MAP").then(|| "forest".to_owned());
    let found = project
        .resolve_includes(&definitions(), &DiskFiles::new(&dir.0), &lookup)
        .unwrap();
    assert_eq!(
        section(&found, "places")["start"],
        json!({"name": "Forest Run", "file": "maps/forest/forest.rbxl"})
    );
    assert_eq!(labels(&found, "badges"), ["first", "second"]);
    assert_eq!(labels(&found, "passes"), ["vip"]);
}

/// A folder that is a name in another case than the one the path gives is not found, whatever the
/// system does with case: this disk is Windows's, macOS's or Linux's, and the answer is the same.
#[test]
fn a_folder_written_in_another_case_is_not_found_on_this_systems_disk_either() {
    let dir = Scratch::new("case");
    dir.write("seasonal/snowball.pass.yml", "name: Snowball\n");
    let files = DiskFiles::new(&dir.0);
    // An include that may find nothing does not take a miss by case for an absence: it is an error
    // that says what the path would have found, as it is without `optional`.
    let message = parse("passes:\n  $include: { path: 'Seasonal/*.pass.yml', optional: true }\n")
        .resolve_includes(&definitions(), &files, &|_| None)
        .unwrap_err()
        .to_string();
    assert!(
        message.contains("Seasonal/*.pass.yml matched no files; did you mean seasonal/*.pass.yml?"),
        "{message}"
    );
    // Written as the folder is called, it is found, and its path is the folder's own.
    let found = parse("passes:\n  $include: { path: 'seasonal/*.pass.yml', optional: true }\n")
        .resolve_includes(&definitions(), &files, &|_| None)
        .unwrap();
    assert_eq!(labels(&found, "passes"), ["snowball"]);
    assert_eq!(
        found.origins.get("passes.snowball"),
        Some("seasonal/snowball.pass.yml")
    );
    // A folder in the middle of a path of names, and the file's own name, are matched the same way.
    for path in [
        "Seasonal/snowball.pass.yml",
        "seasonal/Snowball.pass.yml",
        "SEASONAL/snowball.pass.yml",
    ] {
        let message = parse(&format!("passes:\n  snow:\n    $include: '{path}'\n"))
            .resolve_includes(&definitions(), &files, &|_| None)
            .unwrap_err()
            .to_string();
        assert!(
            message.contains("no such file; did you mean seasonal/snowball.pass.yml?"),
            "{path}: {message}"
        );
    }
}

// ----------------------------------------------- what a walk cannot examine

/// A link at `link` to the folder `target`: a junction on Windows, which needs no privilege, and a
/// symlink elsewhere.
#[cfg(windows)]
fn link_to_folder(link: &Path, target: &Path) {
    let status = std::process::Command::new("cmd")
        .arg("/C")
        .arg("mklink")
        .arg("/J")
        .arg(link)
        .arg(target)
        .stdout(std::process::Stdio::null())
        .status()
        .unwrap();
    assert!(status.success(), "mklink /J failed");
}

#[cfg(unix)]
fn link_to_folder(link: &Path, target: &Path) {
    std::os::unix::fs::symlink(target, link).unwrap();
}

/// A name that is not valid text: `prefix`, a unit that no text has, then `suffix`. An unpaired
/// surrogate on Windows; a byte that is no UTF-8 elsewhere.
#[cfg(windows)]
fn name_that_is_not_text(prefix: &str, suffix: &str) -> std::ffi::OsString {
    use std::os::windows::ffi::OsStringExt;
    let mut units: Vec<u16> = prefix.encode_utf16().collect();
    units.push(0xD800);
    units.extend(suffix.encode_utf16());
    std::ffi::OsString::from_wide(&units)
}

#[cfg(unix)]
fn name_that_is_not_text(prefix: &str, suffix: &str) -> std::ffi::OsString {
    use std::os::unix::ffi::OsStringExt;
    let mut bytes = prefix.as_bytes().to_vec();
    bytes.push(0xFF);
    bytes.extend(suffix.as_bytes());
    std::ffi::OsString::from_vec(bytes)
}

/// A link to `shared/` where `badges/` has its second folder, `badges/b`, and the folders beside it.
#[cfg(any(windows, unix))]
fn badges_with_a_link() -> Scratch {
    let dir = Scratch::new("link");
    dir.write("badges/a/first.badge.yml", "name: First\n");
    dir.write("shared/second.badge.yml", "name: Second\n");
    link_to_folder(&dir.0.join("badges").join("b"), &dir.0.join("shared"));
    dir
}

#[cfg(any(windows, unix))]
#[test]
fn a_link_to_a_folder_is_followed_as_the_folder_it_points_to() {
    let dir = badges_with_a_link();
    let found = parse("badges:\n  $include: badges/*/*.badge.yml\n")
        .resolve_includes(&definitions(), &DiskFiles::new(&dir.0), &|_| None)
        .unwrap();
    assert_eq!(labels(&found, "badges"), ["first", "second"]);
    assert_eq!(
        found.origins.get("badges.second"),
        Some("badges/b/second.badge.yml")
    );
}

#[cfg(any(windows, unix))]
#[test]
fn a_link_whose_target_is_gone_is_an_error_that_names_it_and_not_a_folder_that_is_skipped() {
    let dir = badges_with_a_link();
    // The folder it points to is renamed, or is not checked out: the link is still in `badges/`.
    std::fs::rename(dir.0.join("shared"), dir.0.join("shared-renamed")).unwrap();
    let files = DiskFiles::new(&dir.0);
    let project = parse("badges:\n  $include: badges/*/*.badge.yml\n");
    let message = project
        .resolve_includes(&definitions(), &files, &|_| None)
        .unwrap_err()
        .to_string();
    // It names the include, the folder that was being read and the entry, and says what was at stake.
    assert!(message.contains("badges.$include"), "{message}");
    assert!(
        message.contains("badges/*/*.badge.yml: cannot read the folder badges: badges/b "),
        "{message}"
    );
    assert!(message.contains("link"), "{message}");
    assert!(message.contains("taken out of the project"), "{message}");
    // The listing itself says so: it does not leave the entry out, and says why it cannot be
    // examined; whether that matters is for the walk, which knows the name it wants.
    let listed = files.list("badges").unwrap();
    let Some((_, EntryKind::Unexaminable(reason))) = listed.iter().find(|(name, _)| name == "b")
    else {
        panic!("the link is not listed as an entry that cannot be examined: {listed:?}");
    };
    assert!(reason.starts_with("badges/b "), "{reason}");
    assert!(
        listed.contains(&("a".to_owned(), EntryKind::Folder)),
        "{listed:?}"
    );
    // An include that may find nothing is not a note: the folder could not be read.
    let message = parse("badges:\n  $include: { path: 'badges/*/*.badge.yml', optional: true }\n")
        .resolve_includes(&definitions(), &files, &|_| None)
        .unwrap_err()
        .to_string();
    assert!(message.contains("badges/b "), "{message}");
    // Nor under a label, which would otherwise read as `matched no files`.
    let message = parse("badges:\n  one:\n    $include: badges/b/*.badge.yml\n")
        .resolve_includes(&definitions(), &files, &|_| None)
        .unwrap_err()
        .to_string();
    assert!(message.contains("badges/b "), "{message}");
    assert!(!message.contains("matched no files"), "{message}");
}

#[cfg(any(windows, unix))]
#[test]
fn an_entry_that_cannot_be_examined_stops_the_walk_only_where_its_name_could_be_the_one_looked_for()
{
    let dir = badges_with_a_link();
    std::fs::rename(dir.0.join("shared"), dir.0.join("shared-renamed")).unwrap();
    // The folder is read whole, and the link `b` is in it. A pattern that wants folders that start
    // with `a` could not be looking for `b`, and nothing behind `b` could be what it finds: it
    // finds what is behind `a`, and the link is passed over.
    for yaml in [
        "badges:\n  $include: badges/a*/*.badge.yml\n",
        "badges:\n  $include: badges/a/*.badge.yml\n",
        "badges:\n  $include: badges/a/first.badge.yml\n",
    ] {
        let found = parse(yaml)
            .resolve_includes(&definitions(), &DiskFiles::new(&dir.0), &|_| None)
            .unwrap();
        assert_eq!(labels(&found, "badges"), ["first"], "{yaml}");
    }
    // `[b]` is not a pattern: it is those three characters, which no entry is called, so the link
    // is not what it looks for either, and finding nothing is the only thing said.
    let message = parse("badges:\n  $include: 'badges/[b]/*.badge.yml'\n")
        .resolve_includes(&definitions(), &DiskFiles::new(&dir.0), &|_| None)
        .unwrap_err()
        .to_string();
    assert!(message.contains("matched no files"), "{message}");
    assert!(!message.contains("link"), "{message}");
    // A pattern that `b` matches, and a name that is `b`, are stopped by it: what lies behind it
    // could be a fragment the path is meant to find.
    for yaml in [
        "badges:\n  $include: badges/b*/*.badge.yml\n",
        "badges:\n  $include: badges/?/*.badge.yml\n",
        "badges:\n  $include: badges/*/*.badge.yml\n",
        "badges:\n  $include: badges/b/second.badge.yml\n",
        "badges:\n  $include: { path: 'badges/b/*.badge.yml', optional: true }\n",
    ] {
        let message = parse(yaml)
            .resolve_includes(&definitions(), &DiskFiles::new(&dir.0), &|_| None)
            .unwrap_err()
            .to_string();
        assert!(
            message.contains("cannot read the folder badges: badges/b "),
            "{yaml}: {message}"
        );
        assert!(!message.contains("matched no files"), "{yaml}: {message}");
    }
}

/// Makes `parent/<name>` with `contents` when the file system accepts the name, and says whether
/// it did: macOS's refuses a name that is not valid text.
#[cfg(any(windows, unix))]
fn write_named(parent: &Path, name: &std::ffi::OsStr, contents: &str) -> bool {
    // The name that is not text may be the folder's, which macOS refuses to make (seen in CI:
    // `Illegal byte sequence`), or the file's.
    let made =
        std::fs::create_dir_all(parent).and_then(|()| std::fs::write(parent.join(name), contents));
    match made {
        Ok(()) => true,
        Err(error) => {
            eprintln!("this file system refuses a name that is not text ({error}); not tested");
            false
        }
    }
}

#[cfg(any(windows, unix))]
#[test]
fn a_name_that_is_not_text_is_an_error_that_names_it_and_not_an_entry_that_is_skipped() {
    let dir = Scratch::new("not-text");
    dir.write("badges/a/first.badge.yml", "name: First\n");
    // A folder whose name is not text, with a badge in it: no pattern can match it, and a path
    // cannot name it, but what it holds would read as taken out of the project.
    let folder = name_that_is_not_text("bad", "");
    if !write_named(
        &dir.0.join("badges").join(&folder),
        "second.badge.yml".as_ref(),
        "name: Second\n",
    ) {
        return;
    }
    let files = DiskFiles::new(&dir.0);
    let message = parse("badges:\n  $include: badges/*/*.badge.yml\n")
        .resolve_includes(&definitions(), &files, &|_| None)
        .unwrap_err()
        .to_string();
    assert!(message.contains("badges.$include"), "{message}");
    assert!(
        message.contains("cannot read the folder badges: badges/bad"),
        "{message}"
    );
    assert!(message.contains("not valid text"), "{message}");
    assert!(message.contains("taken out of the project"), "{message}");

    // A file whose name is not text, where a pattern looks for files.
    let dir = Scratch::new("not-text-file");
    dir.write("shop/vip.pass.yml", "price: 1\n");
    let file = name_that_is_not_text("gold", ".pass.yml");
    if !write_named(&dir.0.join("shop"), &file, "price: 2\n") {
        return;
    }
    let message = parse("passes:\n  $include: { path: 'shop/*.pass.yml', optional: true }\n")
        .resolve_includes(&definitions(), &DiskFiles::new(&dir.0), &|_| None)
        .unwrap_err()
        .to_string();
    assert!(
        message.contains("cannot read the folder shop: shop/gold"),
        "{message}"
    );
    assert!(message.contains("not valid text"), "{message}");
}

/// A link at `link` that cannot be followed: a link to a folder that is then removed. What a sparse
/// checkout, a cleaned build tree (Bazel's `bazel-*`, Nix's `result`) or an editor's lock file
/// (`.#rollout.yml`, which Emacs makes a link that never resolves) leaves.
#[cfg(any(windows, unix))]
fn dangling_link(link: &Path) {
    let name = link.file_name().unwrap().to_string_lossy().into_owned();
    let target = link.with_file_name(format!("{name}-target"));
    std::fs::create_dir_all(&target).unwrap();
    link_to_folder(link, &target);
    std::fs::remove_dir(&target).unwrap();
    assert!(link.symlink_metadata().is_ok());
    assert!(std::fs::metadata(link).is_err());
}

/// What an include of `yaml` does with these files, as the message that stops it or the labels it
/// finds in `passes`.
#[cfg(any(windows, unix))]
fn on_disk(yaml: &str, root: &Path) -> Result<Vec<String>, String> {
    parse(yaml)
        .resolve_includes(&definitions(), &DiskFiles::new(root), &|_| None)
        .map(|found| {
            found
                .project
                .sections
                .get("passes")
                .and_then(Value::as_object)
                .map(|labels| labels.keys().cloned().collect())
                .unwrap_or_default()
        })
        .map_err(|error| error.to_string())
}

/// The eighteenth reading's first case: an editor's lock file beside `rollout.yml`. No path of any
/// include names it, and no `*` matches a name that starts with a dot, yet every include listed the
/// project folder, and an entry the listing could not examine stopped every command that reads the
/// project. Only an entry whose name could be the one being looked for at that level stops the walk.
#[cfg(any(windows, unix))]
#[test]
fn an_entry_that_cannot_be_examined_stops_no_path_that_could_not_be_looking_for_its_name() {
    let dir = Scratch::new("lock");
    dir.write("shop.passes.yml", "vip:\n  price: 499\n");
    dir.write("maps/forest/map.place.yml", "name: Forest\n");
    dir.write("seasonal/winter/gold.pass.yml", "name: Gold\n");
    dangling_link(&dir.0.join(".#rollout.yml"));
    for (yaml, labels) in [
        // A path of names that are not it.
        ("passes:\n  $include: shop.passes.yml\n", vec!["vip"]),
        (
            "passes:\n  $include: { path: 'seasonal/winter/*.pass.yml', optional: true }\n",
            vec!["gold"],
        ),
        // A `*` does not match a name that starts with a dot, so it could not be that either.
        ("passes:\n  $include: '*.passes.yml'\n", vec!["vip"]),
        ("passes:\n  $include: '*/*/*.pass.yml'\n", vec!["gold"]),
        (
            "passes:\n  $include: '?*/winter/*.pass.yml'\n",
            vec!["gold"],
        ),
    ] {
        assert_eq!(
            on_disk(yaml, &dir.0),
            Ok(labels.into_iter().map(str::to_owned).collect()),
            "{yaml}"
        );
    }
    // Under a label too, which reads one file by its names.
    let found = parse("places:\n  start:\n    $include: maps/forest/map.place.yml\n")
        .resolve_includes(&definitions(), &DiskFiles::new(&dir.0), &|_| None)
        .unwrap();
    assert_eq!(
        found.origins.get("places.start"),
        Some("maps/forest/map.place.yml")
    );
    // A path that starts with a dot could be looking for it, and a pattern that matches it is.
    let message = on_disk(
        "passes:\n  $include: { path: '.#rollout.*', optional: true }\n",
        &dir.0,
    )
    .unwrap_err();
    assert!(
        message
            .contains("cannot read the folder .: .#rollout.yml is a link that cannot be followed"),
        "{message}"
    );
    let message = on_disk(
        "passes:\n  $include: { path: '.#rollout.yml', optional: true }\n",
        &dir.0,
    )
    .unwrap_err();
    assert!(
        message
            .contains("cannot read the folder .: .#rollout.yml is a link that cannot be followed"),
        "{message}"
    );
}

/// The same for a file whose name is not text (a lone surrogate on NTFS, a byte that is no UTF-8
/// elsewhere), beside `rollout.yml`.
#[cfg(any(windows, unix))]
#[test]
fn a_name_that_is_not_text_stops_no_path_that_could_not_match_its_lossy_form() {
    let dir = Scratch::new("not-text-stray");
    dir.write("shop.passes.yml", "vip:\n  price: 499\n");
    let stray = name_that_is_not_text("notes", ".txt");
    if !write_named(&dir.0, &stray, "x") {
        return;
    }
    for yaml in [
        "passes:\n  $include: shop.passes.yml\n",
        "passes:\n  $include: '*.passes.yml'\n",
        "passes:\n  $include: { path: 'shop.pass?.yml', optional: true }\n",
    ] {
        assert!(on_disk(yaml, &dir.0).is_ok(), "{yaml}");
    }
    // Decided on its lossy form, in which each part that is not text is the one character U+FFFD:
    // `notes*` matches `notes\u{FFFD}.txt`, so a name like it could be what the path looks for.
    for yaml in [
        "passes:\n  $include: { path: 'notes*', optional: true }\n",
        "passes:\n  $include: { path: '*.txt', optional: true }\n",
        "passes:\n  $include: { path: 'notes?.txt', optional: true }\n",
    ] {
        let message = on_disk(yaml, &dir.0).unwrap_err();
        assert!(
            message.contains("cannot read the folder .: notes"),
            "{yaml}: {message}"
        );
        assert!(message.contains("not valid text"), "{yaml}: {message}");
    }
}

/// `../shared/*.pass.yml` lists `..` to find `shared`, the folder that holds the project (a
/// monorepo's root, a person's folder of checkouts). An entry there that cannot be examined and is
/// not called `shared` is none of this path's business.
#[cfg(any(windows, unix))]
#[test]
fn a_link_in_the_folder_above_the_project_stops_no_path_that_only_goes_through_another_folder() {
    let dir = Scratch::new("beside");
    dir.write("project/placeholder.txt", "");
    dir.write("shared/gold.pass.yml", "name: Gold\n");
    dangling_link(&dir.0.join("another-checkout"));
    let project = dir.0.join("project");
    let yaml = "passes:\n  $include: ../shared/*.pass.yml\n";
    assert_eq!(on_disk(yaml, &project), Ok(vec!["gold".to_owned()]));
    // A path that does name it, or a pattern that matches it, is stopped by it.
    for yaml in [
        "passes:\n  $include: ../another-checkout/*.pass.yml\n",
        "passes:\n  $include: ../another*/*.pass.yml\n",
        "passes:\n  $include: ../*/*.pass.yml\n",
    ] {
        let message = on_disk(yaml, &project).unwrap_err();
        assert!(
            message.contains("cannot read the folder ..: ../another-checkout is a link"),
            "{yaml}: {message}"
        );
    }
}

// ------------------------------------------------------------------- import

fn imported(sections: Value) -> Map<String, Value> {
    sections.as_object().unwrap().clone()
}

/// A project with a place from a fragment, a pass from a section file and a pass of its own, and
/// the sections as written.
fn split_project() -> (Project, ResolvedProject) {
    let files = Memory::new(&[
        ("maps/x.place.yml", "name: X\n"),
        ("shop.passes.yml", "vip:\n  price: 5\n"),
        ("game.experience.yml", "visibility: private\n"),
    ]);
    let project = parse(
        "experience:\n  $include: game.experience.yml\nplaces:\n  start:\n    $include: maps/x.place.yml\npasses:\n  $include: shop.passes.yml\n  own:\n    price: 1\n",
    );
    let found = project
        .resolve_includes(&definitions(), &files, &|_| None)
        .unwrap();
    (project, found)
}

#[test]
fn import_adds_to_the_project_as_written_and_leaves_what_a_fragment_holds_as_it_is() {
    let (project, found) = split_project();
    let mut written = project.sections.clone();
    let result = imported(json!({
        "experience": {"visibility": "public", "description": "d"},
        "places": {"start": {"name": "X", "description": "a place"}},
        "passes": {
            "vip": {"price": 5, "name": "VIP"},
            "own": {"price": 1, "name": "Own"},
            "fresh": {"price": 7}
        }
    }));
    let merged = merge_into_written_for(
        &definitions(),
        &mut written,
        &found.project.sections,
        &found.origins,
        &result,
    );
    // What went into `rollout.yml`: the property of a label it holds, and a new label.
    assert_eq!(merged.added, ["passes.own.name", "passes.fresh.price"]);
    assert_eq!(
        written["passes"],
        json!({
            "$include": "shop.passes.yml",
            "own": {"price": 1, "name": "Own"},
            "fresh": {"price": 7}
        })
    );
    // Every `$include` is as it was written, and no resource of a fragment has a property beside it.
    assert_eq!(
        written["places"],
        json!({"start": {"$include": "maps/x.place.yml"}})
    );
    assert_eq!(
        written["experience"],
        json!({"$include": "game.experience.yml"})
    );
    // And what import left alone is named, once each, in the order of the addresses, with the
    // fragment that holds it.
    let left: Vec<(&str, &str)> = merged
        .left_alone
        .iter()
        .map(|left| (left.address.as_str(), left.path.as_str()))
        .collect();
    assert_eq!(
        left,
        [
            ("experience", "game.experience.yml"),
            ("passes.vip", "shop.passes.yml"),
            ("places.start", "maps/x.place.yml"),
        ]
    );
}

#[test]
fn import_says_nothing_of_a_fragment_it_has_nothing_to_add_to() {
    let (project, found) = split_project();
    let mut written = project.sections.clone();
    // Everything Roblox has for these is what the fragments say.
    let result = imported(json!({
        "places": {"start": {"name": "X"}},
        "passes": {"vip": {"price": 5}},
        "experience": {"visibility": "private"}
    }));
    let merged = merge_into_written_for(
        &definitions(),
        &mut written,
        &found.project.sections,
        &found.origins,
        &result,
    );
    assert!(merged.added.is_empty());
    assert!(merged.left_alone.is_empty());
    assert_eq!(written, project.sections);
}

#[test]
fn import_names_each_label_it_adds_to_the_project_as_written_and_no_other() {
    let (project, found) = split_project();
    let mut written = project.sections.clone();
    let result = imported(json!({
        "experience": {"visibility": "public"},
        "places": {"start": {"name": "X"}, "fresh": {"name": "F"}},
        "passes": {
            "vip": {"price": 5},
            "own": {"price": 1, "name": "Own"},
            "new1": {"price": 7},
            "new2": {"price": 8}
        },
        "badges": {"first": {"name": "First"}}
    }));
    let merged = merge_into_written_for(
        &definitions(),
        &mut written,
        &found.project.sections,
        &found.origins,
        &result,
    );
    // Each label `rollout.yml` did not have and now has, the sections in the order written and a
    // section import made last. A property added to a label that was there is not one (`own`'s
    // name), nor is a resource of a fragment (`vip`), which is not copied, nor the experience's
    // properties, which are no labels.
    assert_eq!(
        merged.new_labels,
        ["places.fresh", "passes.new1", "passes.new2", "badges.first"]
    );
}

#[test]
fn import_names_the_labels_it_adds_when_no_fragment_was_found_too() {
    // An include that may find nothing and found nothing leaves no resource of a fragment, and the
    // labels import adds beside it are the ones that may be in a fragment somewhere else.
    let project = parse(
        "passes:\n  $include: { path: 'seasonal/*/*.pass.yml', optional: true }\n  own:\n    price: 1\n",
    );
    let found = project
        .resolve_includes(&definitions(), &Memory::new(&[]), &|_| None)
        .unwrap();
    assert!(found.origins.is_empty());
    let mut written = project.sections.clone();
    let result = imported(json!({"passes": {"own": {"price": 1}, "gold": {"price": 2}}}));
    let merged = merge_into_written_for(
        &definitions(),
        &mut written,
        &found.project.sections,
        &found.origins,
        &result,
    );
    assert_eq!(merged.new_labels, ["passes.gold"]);
    assert_eq!(merged.added, ["passes.gold.price"]);
}

#[test]
fn import_into_a_project_with_no_fragment_merges_as_it_always_did() {
    let project = parse("passes:\n  own:\n    price: 1\n");
    let mut with = project.sections.clone();
    let mut without = project.sections.clone();
    let result = imported(json!({
        "passes": {"own": {"price": 1, "name": "Own"}, "fresh": {"price": 7}},
        "experience": {"visibility": "public"}
    }));
    let merged = merge_into_written_for(
        &definitions(),
        &mut with,
        &project.sections,
        &Origins::default(),
        &result,
    );
    let added = crate::merge_into_sections_for(&definitions(), &mut without, &result);
    assert_eq!(merged.added, added);
    assert_eq!(with, without);
    assert!(merged.left_alone.is_empty());
}

#[test]
fn a_section_whose_every_label_is_a_fragments_is_not_added_empty_to_the_file() {
    // Only a place, which a fragment holds: the section must not come back as `places: {}`.
    let files = Memory::new(&[("maps/x.place.yml", "name: X\n")]);
    let project = parse("places:\n  start:\n    $include: maps/x.place.yml\n");
    let found = project
        .resolve_includes(&definitions(), &files, &|_| None)
        .unwrap();
    let mut written = project.sections.clone();
    let result = imported(json!({"places": {"start": {"name": "X", "description": "d"}}}));
    let merged = merge_into_written_for(
        &definitions(),
        &mut written,
        &found.project.sections,
        &found.origins,
        &result,
    );
    assert!(merged.added.is_empty());
    assert_eq!(
        written["places"],
        json!({"start": {"$include": "maps/x.place.yml"}})
    );
    assert_eq!(merged.left_alone.len(), 1);
    // The helper that strips the sections says the same.
    let kept = found.origins.without(&result);
    assert!(kept.is_empty(), "{kept:?}");
}

#[test]
fn the_resources_of_fragments_are_stripped_from_an_import_and_nothing_else() {
    let (_, found) = split_project();
    let result = imported(json!({
        "experience": {"visibility": "public"},
        "places": {"start": {"name": "X"}, "other": {"name": "O"}},
        "passes": {"vip": {"price": 5}, "fresh": {"price": 7}},
        "badges": {}
    }));
    let kept = found.origins.without(&result);
    assert_eq!(
        Value::Object(kept),
        json!({
            "places": {"other": {"name": "O"}},
            "passes": {"fresh": {"price": 7}},
            "badges": {}
        })
    );
}

#[test]
fn the_include_key_is_the_dollar_include_that_every_message_names() {
    assert_eq!(INCLUDE_KEY, "$include");
}

// ------------------------------------------------------------------ `~` is reserved in labels (round 26)

/// A label that holds `~` is refused, whether a file's name gives it or a section file's key: rollout keeps the
/// record of a replacement left half done under the label with `~old` after it.
#[test]
fn a_label_that_holds_a_tilde_is_refused_in_a_fragment() {
    let files = Memory::new(&[
        ("play~old.pass.yml", "price: 1\n"),
        ("shop.passes.yml", "'vip~old': {price: 1}\n"),
    ]);
    let message = error("passes:\n  $include: play~old.pass.yml\n", &files);
    assert!(message.contains("play~old.pass.yml"), "{message}");
    assert!(message.contains("a label cannot hold `~`"), "{message}");
    let message = error("passes:\n  $include: shop.passes.yml\n", &files);
    assert!(message.contains("shop.passes.yml"), "{message}");
    assert!(message.contains("vip~old"), "{message}");
    assert!(message.contains("a label cannot hold `~`"), "{message}");
}

/// A label that holds `~` is told how to be renamed, in state too: renaming it only in the file would make the next
/// plan a removal and a create.
#[test]
fn a_label_that_holds_a_tilde_in_a_fragment_is_told_how_to_rename_it() {
    let files = Memory::new(&[
        ("vip~gold.pass.yml", "price: 1\n"),
        ("shop.passes.yml", "'vip~gold': {price: 1}\n"),
    ]);
    for yaml in [
        "passes:\n  $include: vip~gold.pass.yml\n",
        "passes:\n  $include: shop.passes.yml\n",
    ] {
        let message = error(yaml, &files);
        assert!(
            message.contains("rollout state mv passes.vip~gold passes.vip-gold --env <name>"),
            "{message}"
        );
    }
}

// ------------------------------------------------------------------ other environments' tables (round 27)

const PROD_TABLE: &str = "aaaaaaaa-0000-4000-8000-000000000001";
const STAGE_TABLE: &str = "bbbbbbbb-0000-4000-8000-000000000002";

fn two_environments(tail: &str) -> Project {
    Project::from_yaml_str(&format!(
        "environments:\n  production:\n    universe: 100\n  staging:\n    universe: 200\n{tail}"
    ))
    .unwrap()
}

fn localization_files() -> Memory {
    Memory::new(&[
        (
            "l10n/staging/play.localizationEntry.yml",
            &format!("table: {STAGE_TABLE}\nkey: Play\nsource: Play\n"),
        ),
        (
            "l10n/production/play.localizationEntry.yml",
            &format!("table: {PROD_TABLE}\nkey: Play\nsource: Play\n"),
        ),
    ])
}

fn resolved_for(project: &Project, files: &Memory, set: &str) -> ResolvedProject {
    let lookup = |name: &str| (name == "SET").then(|| set.to_owned());
    project
        .resolve_includes(&definitions(), files, &lookup)
        .unwrap()
}

// A localization include whose path names a variable is resolved for this run's value only: another environment's
// own run would find other files. Working its tables out from this run's resolution made every environment appear
// to name this run's table, and every entry was held everywhere.
#[test]
fn another_environments_tables_are_not_worked_out_from_a_fragment_a_variable_chose() {
    let project =
        two_environments("localizationEntries:\n  $include: l10n/${SET}/*.localizationEntry.yml\n");
    let found = resolved_for(&project, &localization_files(), "staging");
    let staging = found.project.environment("staging").unwrap().clone();
    let other = crate::tables_of_other_environments_from(&definitions(), &found, &staging);
    assert!(other.tables.is_empty(), "{:?}", other.tables);
    assert_eq!(other.unknown, vec!["localizationEntries.play".to_owned()]);
    let said = other.note().unwrap_or_default();
    assert!(said.contains("localizationEntries.play"), "{said}");
    assert!(
        said.contains("environment variable") && said.contains("override"),
        "{said}"
    );
    // The other environment's run sees the same from its side.
    let production = found.project.environment("production").unwrap().clone();
    let other = crate::tables_of_other_environments_from(&definitions(), &found, &production);
    assert!(other.tables.is_empty(), "{:?}", other.tables);
}

// What an environment's own override says does not depend on a variable, so it is worked out.
#[test]
fn another_environments_override_of_the_table_is_still_worked_out() {
    let mut project =
        two_environments("localizationEntries:\n  $include: l10n/${SET}/*.localizationEntry.yml\n");
    for each in &mut project.environments {
        if each.name == "production" {
            each.overrides = Some(
                json!({"localizationEntries": {"play": {"table": PROD_TABLE}}})
                    .as_object()
                    .cloned()
                    .unwrap(),
            );
        }
    }
    let found = resolved_for(&project, &localization_files(), "staging");
    let staging = found.project.environment("staging").unwrap().clone();
    let other = crate::tables_of_other_environments_from(&definitions(), &found, &staging);
    assert_eq!(
        other.tables,
        vec![(
            PROD_TABLE.to_owned(),
            "the environment production".to_owned()
        )]
    );
    assert!(other.unknown.is_empty(), "{:?}", other.unknown);
}

// A fragment whose path names no variable is the same file for every environment, and is worked out as it was.
#[test]
fn a_fragment_that_names_no_variable_is_worked_out_for_every_environment() {
    let project =
        two_environments("localizationEntries:\n  $include: l10n/shared/*.localizationEntry.yml\n");
    let files = Memory::new(&[(
        "l10n/shared/play.localizationEntry.yml",
        &format!("table: {PROD_TABLE}\nkey: Play\nsource: Play\n"),
    )]);
    let found = resolved_for(&project, &files, "staging");
    let staging = found.project.environment("staging").unwrap().clone();
    let other = crate::tables_of_other_environments_from(&definitions(), &found, &staging);
    assert_eq!(
        other.tables,
        vec![(
            PROD_TABLE.to_owned(),
            "the environments production and staging".to_owned()
        )]
    );
    assert!(other.unknown.is_empty());
    assert_eq!(other.note(), None);
}
