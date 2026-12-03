//! Tests of `$include`: how fragments are found, read, typed and joined into a project, without a
//! project folder and without the real environment. The files are in memory and the variables are
//! a list.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::PathBuf;

use rollout_resources::Definition;
use serde_json::{Map, Value, json};

use super::{
    DiskFiles, EntryKind, INCLUDE_KEY, Origins, Project, ProjectError, ProjectFiles,
    ResolvedProject,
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

fn parse(yaml: &str) -> Project {
    Project::from_yaml_str(&format!("{HEADER}{yaml}")).unwrap()
}

fn resolve_with(
    yaml: &str,
    files: &Memory,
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

fn resolved(yaml: &str, files: &Memory) -> ResolvedProject {
    resolve_with(yaml, files, &[]).unwrap()
}

fn error_with(yaml: &str, files: &Memory, variables: &[(&str, &str)]) -> String {
    resolve_with(yaml, files, variables)
        .unwrap_err()
        .to_string()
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
    for overrides in [
        "      passes:\n        $include: a.passes.yml\n",
        "      passes:\n        vip:\n          $include: vip.pass.yml\n",
        "      experience:\n        $include: game.experience.yml\n",
        "      passes:\n        vip:\n          deep:\n            - $include: x\n",
    ] {
        let text =
            format!("environments:\n  production:\n    universe: 100\n    overrides:\n{overrides}");
        let message = Project::from_yaml_str(&text).unwrap_err().to_string();
        assert!(
            message.contains("environments.production.overrides."),
            "{message}"
        );
        assert!(
            message.contains("`$include` is not allowed in overrides"),
            "{message}"
        );
    }
}

#[test]
fn an_include_deeper_than_a_label_is_an_error_where_it_is() {
    let files = Memory::new(&[("x.yml", "a: 1\n")]);
    let message = error(
        "passes:\n  vip:\n    name: VIP\n    socialLinks:\n      $include: x.yml\n",
        &files,
    );
    assert!(
        message.contains("passes.vip.socialLinks.$include"),
        "{message}"
    );
    assert!(
        message.contains("`$include` is not allowed here"),
        "{message}"
    );
    // Inside a list, too.
    let message = error(
        "passes:\n  vip:\n    devices:\n      - $include: x.yml\n",
        &files,
    );
    assert!(
        message.contains("passes.vip.devices.0.$include"),
        "{message}"
    );
    // Under a singleton's property.
    let message = error("experience:\n  socialLinks:\n    $include: x.yml\n", &files);
    assert!(
        message.contains("experience.socialLinks.$include"),
        "{message}"
    );
    assert!(
        message.contains("`$include` is not allowed here"),
        "{message}"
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
    let files = Memory::new(&[
        ("vip.pass.yml", "price: 1\n$include: other.pass.yml\n"),
        ("shop.passes.yml", "vip:\n  $include: vip.pass.yml\n"),
        (
            "deep.passes.yml",
            "vip:\n  socialLinks:\n    $include: x.yml\n",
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
    let message = error("passes:\n  $include: deep.passes.yml\n", &files);
    assert!(
        message.contains("found at vip.socialLinks.$include"),
        "{message}"
    );
    let message = error("experience:\n  $include: game.experience.yml\n", &files);
    assert!(message.contains("game.experience.yml:"), "{message}");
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
    struct NoFolders;
    impl ProjectFiles for NoFolders {
        fn list(&self, _: &str) -> Result<Vec<(String, EntryKind)>, String> {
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
fn has_includes_looks_at_every_depth() {
    assert!(!parse("passes:\n  vip:\n    price: 1\n").has_includes());
    assert!(parse("passes:\n  $include: a.passes.yml\n").has_includes());
    assert!(parse("passes:\n  vip:\n    $include: vip.pass.yml\n").has_includes());
    assert!(parse("passes:\n  vip:\n    deep:\n      - $include: x\n").has_includes());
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
    let sections = found.project.resolved_sections(environment);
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
