//! Tests of `$json`: a `json` property's whole value taken from a JSON file. The files are in memory,
//! as bytes, so that a file that is not text can be one. The same rules, run through the plan and
//! the calls apply makes, are in `json_file_plan_tests.rs`.

use std::cell::RefCell;
use std::collections::BTreeMap;

use serde_json::{Value, json};

use super::{DiskFiles, EntryKind, JSON_KEY, Project, ProjectError, ProjectFiles, ResolvedProject};

const ENVIRONMENTS: &str =
    "environments:\n  production:\n    universe: 100\n  staging:\n    universe: 200\n";

/// Files in memory, with the paths that were read.
struct Bytes {
    files: BTreeMap<String, Vec<u8>>,
    read: RefCell<Vec<String>>,
}

impl Bytes {
    fn new(files: &[(&str, &[u8])]) -> Self {
        Self {
            files: files
                .iter()
                .map(|(path, bytes)| ((*path).to_owned(), bytes.to_vec()))
                .collect(),
            read: RefCell::new(Vec::new()),
        }
    }

    fn text(files: &[(&str, &str)]) -> Self {
        Self::new(
            &files
                .iter()
                .map(|(path, text)| (*path, text.as_bytes()))
                .collect::<Vec<_>>(),
        )
    }

    fn reads(&self) -> Vec<String> {
        self.read.borrow().clone()
    }
}

impl ProjectFiles for Bytes {
    fn list(&self, folder: &str) -> Result<Vec<(String, EntryKind)>, String> {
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
        Ok(names.into_iter().collect())
    }

    fn read(&self, path: &str) -> Result<String, String> {
        let bytes = self.read_bytes(path)?;
        String::from_utf8(bytes).map_err(|error| error.to_string())
    }

    fn read_bytes(&self, path: &str) -> Result<Vec<u8>, String> {
        self.read.borrow_mut().push(path.to_owned());
        self.files
            .get(path)
            .cloned()
            .ok_or_else(|| "no such file".to_owned())
    }
}

fn parse(sections: &str) -> Project {
    Project::from_yaml_str(&format!("{ENVIRONMENTS}{sections}")).unwrap()
}

fn resolve(
    sections: &str,
    files: &dyn ProjectFiles,
    variables: &[(&str, &str)],
) -> Result<ResolvedProject, ProjectError> {
    let lookup = |name: &str| {
        variables
            .iter()
            .find(|(known, _)| *known == name)
            .map(|(_, value)| (*value).to_owned())
    };
    parse(sections).resolve_includes(&rollout_resources::builtin().unwrap(), files, &lookup)
}

fn resolved(sections: &str, files: &dyn ProjectFiles) -> ResolvedProject {
    resolve(sections, files, &[]).unwrap()
}

fn error(sections: &str, files: &dyn ProjectFiles) -> String {
    resolve(sections, files, &[]).unwrap_err().to_string()
}

const CONFIG: &str =
    "configs:\n  InExperienceConfig:\n    entries: { $json: configs/in-experience.json }\n";

// ------------------------------------------------------------------------- the value is the file's

#[test]
fn the_value_is_the_files() {
    let files = Bytes::text(&[(
        "configs/in-experience.json",
        r#"{"greeting": {"value": "hello", "n": [1, 2.5, null, true]}}"#,
    )]);
    let found = resolved(CONFIG, &files);
    assert_eq!(
        found.project.sections["configs"]["InExperienceConfig"]["entries"],
        json!({"greeting": {"value": "hello", "n": [1, 2.5, null, true]}})
    );
    assert_eq!(files.reads(), ["configs/in-experience.json"]);
}

#[test]
fn the_project_as_written_keeps_its_json_map() {
    let project = parse(CONFIG);
    assert_eq!(
        project.sections["configs"]["InExperienceConfig"]["entries"],
        json!({"$json": "configs/in-experience.json"})
    );
    assert!(project.has_json_files());
    assert!(!parse("configs:\n  A:\n    entries: { a: 1 }\n").has_json_files());
}

#[test]
fn each_kind_of_json_value_is_taken_as_it_is() {
    let cases = [
        ("object", r#"{"a": {"b": [1]}}"#, json!({"a": {"b": [1]}})),
        ("array", r#"[1, "two", null]"#, json!([1, "two", null])),
        ("text", r#""just text""#, json!("just text")),
        ("number", "42", json!(42)),
        ("float", "2.5", json!(2.5)),
        ("true", "true", json!(true)),
        ("false", "false", json!(false)),
        ("null", "null", Value::Null),
    ];
    for (name, text, expected) in cases {
        let files = Bytes::text(&[("v.json", text)]);
        let found = resolved(
            "dashboards:\n  one:\n    document: { $json: v.json }\n",
            &files,
        );
        assert_eq!(
            found.project.sections["dashboards"]["one"]["document"], expected,
            "{name}"
        );
    }
}

#[test]
fn a_json_key_inside_the_file_is_data_and_names_no_other_file() {
    let files = Bytes::text(&[
        ("v.json", r#"{"$json": "other.json"}"#),
        ("other.json", r#"{"wrong": true}"#),
    ]);
    let found = resolved(
        "dashboards:\n  one:\n    document: { $json: v.json }\n",
        &files,
    );
    assert_eq!(
        found.project.sections["dashboards"]["one"]["document"],
        json!({"$json": "other.json"})
    );
    assert_eq!(files.reads(), ["v.json"]);
}

#[test]
fn a_json_key_inside_a_value_is_data_and_reads_no_file() {
    let files = Bytes::text(&[]);
    let found = resolved(
        "dashboards:\n  one:\n    document:\n      inner: { $json: nowhere.json }\n      other: { $json: x.json, more: 1 }\n",
        &files,
    );
    assert_eq!(
        found.project.sections["dashboards"]["one"]["document"],
        json!({"inner": {"$json": "nowhere.json"}, "other": {"$json": "x.json", "more": 1}})
    );
    assert!(files.reads().is_empty());
}

#[test]
fn a_project_with_no_json_key_reads_no_file() {
    let files = Bytes::text(&[]);
    let found = resolved(
        "dashboards:\n  one:\n    name: One\n    document: { a: 1 }\n",
        &files,
    );
    assert_eq!(
        found.project,
        parse("dashboards:\n  one:\n    name: One\n    document: { a: 1 }\n")
    );
    assert!(files.reads().is_empty());
}

#[test]
fn a_byte_order_mark_at_the_start_of_the_file_is_not_part_of_the_document() {
    let files = Bytes::new(&[("v.json", b"\xEF\xBB\xBF{\"a\": 1}")]);
    let found = resolved(
        "dashboards:\n  one:\n    document: { $json: v.json }\n",
        &files,
    );
    assert_eq!(
        found.project.sections["dashboards"]["one"]["document"],
        json!({"a": 1})
    );
}

#[test]
fn a_yaml_fragment_with_a_byte_order_mark_is_read_as_it_is_without_one() {
    // What `$include` does with the mark, which `$json` does the same for.
    let files = Bytes::new(&[("frag/one.dashboard.yml", b"\xEF\xBB\xBFname: One\n")]);
    let found = resolved(
        "dashboards:\n  one:\n    $include: frag/one.dashboard.yml\n",
        &files,
    );
    assert_eq!(
        found.project.sections["dashboards"]["one"]["name"],
        json!("One")
    );
}

// ----------------------------------------------------------------------------- where the path is

#[test]
fn the_path_is_relative_to_the_project_folder_in_rollout_yml_and_to_the_fragment_in_a_fragment() {
    let files = Bytes::text(&[
        ("data/a.json", r#"{"from": "root"}"#),
        ("frag/data/a.json", r#"{"from": "fragment"}"#),
        (
            "frag/one.dashboard.yml",
            "name: One\ndocument: { $json: data/a.json }\n",
        ),
        (
            "frag/many.dashboards.yml",
            "two:\n  name: Two\n  document: { $json: data/a.json }\nthree:\n  document: { $json: ../data/a.json }\n",
        ),
        (
            "frag/four.dashboard.yml",
            "document: { $json: data/a.json }\n",
        ),
    ]);
    let found = resolved(
        "dashboards:\n  $include:\n    - frag/one.dashboard.yml\n    - frag/many.dashboards.yml\n  four:\n    $include: frag/four.dashboard.yml\n  five:\n    document: { $json: data/a.json }\n",
        &files,
    );
    let dashboards = &found.project.sections["dashboards"];
    assert_eq!(dashboards["one"]["document"], json!({"from": "fragment"}));
    assert_eq!(dashboards["two"]["document"], json!({"from": "fragment"}));
    assert_eq!(dashboards["three"]["document"], json!({"from": "root"}));
    assert_eq!(dashboards["four"]["document"], json!({"from": "fragment"}));
    assert_eq!(dashboards["five"]["document"], json!({"from": "root"}));
    // A resource that came from a fragment is still known as one.
    assert_eq!(
        found.origins.get("dashboards.one"),
        Some("frag/one.dashboard.yml")
    );
}

#[test]
fn variables_are_filled_in_as_an_include_fills_them_in() {
    let files = Bytes::text(&[
        ("data/main.json", r#""main""#),
        ("data/winter.json", r#""winter""#),
    ]);
    let yaml = "dashboards:\n  one:\n    document: { $json: \"data/${SET:-main}.json\" }\n";
    let default = resolve(yaml, &files, &[]).unwrap();
    assert_eq!(
        default.project.sections["dashboards"]["one"]["document"],
        json!("main")
    );
    let set = resolve(yaml, &files, &[("SET", "winter")]).unwrap();
    assert_eq!(
        set.project.sections["dashboards"]["one"]["document"],
        json!("winter")
    );

    let unset = resolve(
        "dashboards:\n  one:\n    document: { $json: \"data/${SET}.json\" }\n",
        &files,
        &[],
    )
    .unwrap_err()
    .to_string();
    assert!(
        unset.contains("dashboards.one.document.$json")
            && unset.contains("the environment variable `SET` is not set"),
        "{unset}"
    );
}

#[test]
fn an_environments_override_names_its_own_file() {
    let files = Bytes::text(&[
        ("data/base.json", r#"{"title": "base", "keep": 1}"#),
        ("data/staging.json", r#"{"title": "staging"}"#),
    ]);
    let yaml = "\
environments:
  production:
    universe: 100
  staging:
    universe: 200
    overrides:
      dashboards:
        one:
          document: { $json: data/staging.json }
dashboards:
  one:
    document: { $json: data/base.json }
";
    let project = Project::from_yaml_str(yaml).unwrap();
    assert!(project.has_json_files());
    let lookup = |_: &str| None::<String>;
    let found = project
        .resolve_includes(&rollout_resources::builtin().unwrap(), &files, &lookup)
        .unwrap();
    let staging = found.project.environment("staging").unwrap();
    assert_eq!(
        staging.overrides.as_ref().unwrap()["dashboards"]["one"]["document"],
        json!({"title": "staging"})
    );
    // Merged as overrides are: the maps merge key by key.
    assert_eq!(
        found.project.resolved_sections(&staging.name)["dashboards"]["one"]["document"],
        json!({"title": "staging", "keep": 1})
    );
    let production = found.project.environment("production").unwrap();
    assert_eq!(
        found.project.resolved_sections(&production.name)["dashboards"]["one"]["document"],
        json!({"title": "base", "keep": 1})
    );
    // The written project keeps the maps.
    assert_eq!(
        project
            .environment("staging")
            .unwrap()
            .overrides
            .as_ref()
            .unwrap()["dashboards"]["one"]["document"],
        json!({"$json": "data/staging.json"})
    );
}

#[test]
fn an_override_that_has_no_other_value_to_merge_into_takes_the_file_as_it_is() {
    let files = Bytes::text(&[("data/staging.json", "[1, 2]")]);
    let yaml = "\
environments:
  staging:
    universe: 200
    overrides:
      configs:
        InExperienceConfig:
          conditionalRules:
            rulesOrder: { $json: data/staging.json }
";
    let project = Project::from_yaml_str(yaml).unwrap();
    let lookup = |_: &str| None::<String>;
    let found = project
        .resolve_includes(&rollout_resources::builtin().unwrap(), &files, &lookup)
        .unwrap();
    let staging = found.project.environment("staging").unwrap();
    assert_eq!(
        staging.overrides.as_ref().unwrap()["configs"]["InExperienceConfig"]["conditionalRules"]["rulesOrder"],
        json!([1, 2])
    );
}

// ------------------------------------------------------------------------------------ the errors

#[test]
fn a_missing_file_is_an_error_that_names_the_property_and_the_file() {
    let message = error(CONFIG, &Bytes::text(&[]));
    assert!(
        message.contains("configs.InExperienceConfig.entries.$json")
            && message.contains("configs/in-experience.json: no such file"),
        "{message}"
    );
}

#[test]
fn a_name_that_differs_only_in_case_is_no_match_and_the_error_says_what_is_there() {
    let files = Bytes::text(&[("configs/In-Experience.json", "{}")]);
    let message = error(CONFIG, &files);
    assert!(
        message.contains("no such file; did you mean configs/In-Experience.json?"),
        "{message}"
    );
}

#[test]
fn a_folder_is_not_a_file() {
    let files = Bytes::text(&[("configs/in-experience.json/x.json", "{}")]);
    let message = error(CONFIG, &files);
    assert!(
        message.contains("configs/in-experience.json is a folder, not a file"),
        "{message}"
    );
}

#[test]
fn a_file_that_is_not_json_names_the_property_the_file_and_the_line_and_column() {
    let files = Bytes::text(&[("configs/in-experience.json", "{\n  \"a\": 1,\n  oops\n}")]);
    let message = error(CONFIG, &files);
    assert!(
        message.contains("configs.InExperienceConfig.entries.$json")
            && message.contains("configs/in-experience.json: not JSON:")
            && message.contains("at line 3 column 3"),
        "{message}"
    );
}

#[test]
fn an_empty_file_is_not_json() {
    let files = Bytes::text(&[("configs/in-experience.json", "")]);
    let message = error(CONFIG, &files);
    assert!(
        message.contains("configs/in-experience.json: not JSON:")
            && message.contains("at line 1 column 0"),
        "{message}"
    );
}

#[test]
fn two_documents_in_one_file_are_not_json() {
    let files = Bytes::text(&[("configs/in-experience.json", "{} {}")]);
    let message = error(CONFIG, &files);
    assert!(
        message.contains("not JSON: trailing characters"),
        "{message}"
    );
}

#[test]
fn a_key_written_twice_at_the_top_of_a_file_is_refused_and_named() {
    let files = Bytes::text(&[(
        "configs/in-experience.json",
        "{\n  \"a\": 1,\n  \"b\": 2,\n  \"a\": 3\n}",
    )]);
    let message = error(CONFIG, &files);
    assert!(
        message.contains("configs.InExperienceConfig.entries.$json")
            && message.contains("configs/in-experience.json: duplicate key `a`")
            && message.contains("duplicate key `a` at line 4 column 5"),
        "{message}"
    );
    assert!(!message.contains("not JSON"), "{message}");
}

#[test]
fn a_key_written_twice_inside_a_nested_object_or_a_list_is_refused_and_named() {
    for (text, key) in [
        (r#"{"outer": {"inner": 1, "inner": 2}}"#, "inner"),
        (r#"{"list": [{"x": 1}, {"y": 1, "y": 1}]}"#, "y"),
        (r#"[{"k": null, "k": null}]"#, "k"),
        (r#"{"deep": {"deeper": {"a": 1, "b": 2, "b": 2}}}"#, "b"),
    ] {
        let files = Bytes::text(&[("configs/in-experience.json", text)]);
        let message = error(CONFIG, &files);
        assert!(
            message.contains(&format!("duplicate key `{key}`"))
                && message.contains("at line 1 column"),
            "{text}: {message}"
        );
    }
}

#[test]
fn the_same_key_in_two_objects_is_no_duplicate_and_every_kind_of_value_is_read_as_it_was() {
    let text = r#"{"a": {"x": 1}, "b": {"x": 2}, "list": [{"x": 1}, {"x": 2}], "n": [1, -2, 2.5, 1e3, null, true, false, "s"], "e": {}, "l": []}"#;
    let files = Bytes::text(&[("configs/in-experience.json", text)]);
    let found = resolved(CONFIG, &files);
    assert_eq!(
        found.project.sections["configs"]["InExperienceConfig"]["entries"],
        serde_json::from_str::<Value>(text).unwrap()
    );
    // The order of the keys is the file's.
    let keys: Vec<&String> = found.project.sections["configs"]["InExperienceConfig"]["entries"]
        .as_object()
        .unwrap()
        .keys()
        .collect();
    assert_eq!(keys, ["a", "b", "list", "n", "e", "l"]);
}

#[test]
fn a_key_written_twice_in_an_overrides_file_is_refused_too() {
    let files = Bytes::text(&[("data/staging.json", r#"{"a": 1, "a": 2}"#)]);
    let yaml = "\
environments:
  production:
    universe: 100
  staging:
    universe: 200
    overrides:
      configs:
        InExperienceConfig:
          entries: { $json: data/staging.json }
";
    let lookup = |_: &str| None::<String>;
    let message = Project::from_yaml_str(yaml)
        .unwrap()
        .resolve_includes(&rollout_resources::builtin().unwrap(), &files, &lookup)
        .unwrap_err()
        .to_string();
    assert!(
        message.contains("environments.staging.overrides.configs.InExperienceConfig.entries.$json")
            && message.contains("data/staging.json: duplicate key `a`"),
        "{message}"
    );
}

#[test]
fn resolved_sections_merge_the_projects_own_environment_by_name() {
    let files = Bytes::text(&[("data/staging.json", r#"{"title": "staging"}"#)]);
    let yaml = "\
environments:
  production:
    universe: 100
  staging:
    universe: 200
    overrides:
      dashboards:
        one:
          document: { $json: data/staging.json }
dashboards:
  one:
    document: { title: base, keep: 1 }
";
    let written = Project::from_yaml_str(yaml).unwrap();
    let lookup = |_: &str| None::<String>;
    let found = written
        .resolve_includes(&rollout_resources::builtin().unwrap(), &files, &lookup)
        .unwrap();
    // By name, the resolved project merges what the file holds.
    assert_eq!(
        found.project.resolved_sections("staging")["dashboards"]["one"]["document"],
        json!({"title": "staging", "keep": 1})
    );
    // The project as written merges its own override, the `$json` map, which nothing that plans may read.
    assert_eq!(
        written.resolved_sections("staging")["dashboards"]["one"]["document"],
        json!({"title": "base", "keep": 1, "$json": "data/staging.json"})
    );
    // A name that is no environment's applies no overrides.
    assert_eq!(
        found.project.resolved_sections("nowhere")["dashboards"]["one"]["document"],
        json!({"title": "base", "keep": 1})
    );
}

#[test]
fn a_file_that_is_not_utf_8_is_refused_and_says_so() {
    let files = Bytes::new(&[("configs/in-experience.json", b"{\"a\": \"\xFF\"}")]);
    let message = error(CONFIG, &files);
    assert!(
        message.contains("configs.InExperienceConfig.entries.$json")
            && message.contains("configs/in-experience.json: not UTF-8 text")
            && message.contains("offset 7"),
        "{message}"
    );
}

#[test]
fn a_property_that_is_not_json_cannot_take_a_file_and_the_error_names_it_and_its_type() {
    let files = Bytes::text(&[("n.json", "\"x\"")]);
    let message = error("dashboards:\n  one:\n    name: { $json: n.json }\n", &files);
    assert!(
        message.contains("dashboards.one.name")
            && message.contains("only a `json` property can have one")
            && message.contains("`name` is of type string"),
        "{message}"
    );
    assert!(files.reads().is_empty());

    // A property of another type, in a section that is one resource.
    let message = error("experience:\n  name: { $json: n.json }\n", &files);
    assert!(
        message.contains("experience.name") && message.contains("is of type string"),
        "{message}"
    );

    // In an environment's overrides.
    let yaml = "\
environments:
  staging:
    universe: 200
    overrides:
      dashboards:
        one:
          isPinned: { $json: n.json }
";
    let project = Project::from_yaml_str(yaml).unwrap();
    let lookup = |_: &str| None::<String>;
    let message = project
        .resolve_includes(&rollout_resources::builtin().unwrap(), &files, &lookup)
        .unwrap_err()
        .to_string();
    assert!(
        message.contains("environments.staging.overrides.dashboards.one.isPinned")
            && message.contains("is of type boolean"),
        "{message}"
    );
}

#[test]
fn another_key_beside_json_is_an_error_that_names_the_property() {
    let files = Bytes::text(&[("v.json", "{}")]);
    let message = error(
        "dashboards:\n  one:\n    document: { $json: v.json, extra: 1, more: 2 }\n",
        &files,
    );
    assert!(
        message.contains("dashboards.one.document")
            && message.contains("`$json` is the only key of a property whose value comes from a file; found `extra` and `more` beside it")
            && message.contains("put the whole value in a file, where the key is data"),
        "{message}"
    );
    assert!(files.reads().is_empty());
}

#[test]
fn a_path_that_is_not_text_is_an_error() {
    let message = error(
        "dashboards:\n  one:\n    document: { $json: 5 }\n",
        &Bytes::text(&[]),
    );
    assert!(
        message.contains("dashboards.one.document")
            && message.contains("takes the path of a file, as text; found number"),
        "{message}"
    );
}

#[test]
fn a_glob_is_refused_for_one_value() {
    let files = Bytes::text(&[("data/a.json", "1"), ("data/b.json", "2")]);
    for path in ["data/*.json", "data/?.json"] {
        let message = error(
            &format!("dashboards:\n  one:\n    document: {{ $json: \"{path}\" }}\n"),
            &files,
        );
        assert!(
            message.contains("dashboards.one.document.$json")
                && message.contains("a `*` or a `?` makes a pattern, and `$json` names one file"),
            "{message}"
        );
    }
    assert!(files.reads().is_empty());
}

#[test]
fn a_path_that_cannot_stay_inside_the_project_is_refused_as_an_include_refuses_it() {
    let files = Bytes::text(&[("data/a.json", "1")]);
    for (path, reason) in [
        ("/data/a.json", "an absolute path is not allowed"),
        ("C:/data/a.json", "an absolute path is not allowed"),
        (
            "data\\\\a.json",
            "a path is written with `/` on every system",
        ),
        ("data/**/a.json", "`**` is not supported"),
        ("", "the path is empty"),
    ] {
        let message = error(
            &format!("dashboards:\n  one:\n    document: {{ $json: \"{path}\" }}\n"),
            &files,
        );
        assert!(
            message.contains("dashboards.one.document.$json") && message.contains(reason),
            "{path}: {message}"
        );
    }
    assert!(files.reads().is_empty());
}

#[test]
fn an_error_in_a_fragment_names_the_resource_and_the_file() {
    let files = Bytes::text(&[("frag/one.dashboard.yml", "document: { $json: gone.json }\n")]);
    let message = error(
        "dashboards:\n  one:\n    $include: frag/one.dashboard.yml\n",
        &files,
    );
    assert!(
        message.contains("dashboards.one.document.$json")
            && message.contains("gone.json (as frag/gone.json): no such file"),
        "{message}"
    );
}

#[test]
fn json_key_constant_is_the_key() {
    assert_eq!(JSON_KEY, "$json");
}

// --------------------------------------------------------------------------- the folder on disk

#[test]
fn the_files_of_a_folder_on_disk_are_read_as_bytes() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/w-engine-json-file-tests")
        .join(format!(
            "disk-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("data")).unwrap();
    std::fs::write(dir.join("data/ok.json"), "{\"a\": [1]}").unwrap();
    std::fs::write(dir.join("data/bad.json"), b"\"\xC3\x28\"").unwrap();
    let disk = DiskFiles::new(&dir);
    let found = resolved(
        "dashboards:\n  one:\n    document: { $json: data/ok.json }\n",
        &disk,
    );
    assert_eq!(
        found.project.sections["dashboards"]["one"]["document"],
        json!({"a": [1]})
    );
    let message = error(
        "dashboards:\n  one:\n    document: { $json: data/bad.json }\n",
        &disk,
    );
    assert!(
        message.contains("data/bad.json: not UTF-8 text"),
        "{message}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
