//! The project schema: the validator the tests use, what the generator writes, and what the schema accepts and
//! refuses. Offline. The examples are read from the documents under `docs/`.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::schema_validator::{Pattern, unknown_keywords, validate};
use crate::{CookieFacts, Definition, PropertyKind, builtin, fragment_schemas, project_schema};

fn definitions() -> Vec<Definition> {
    builtin().unwrap()
}

fn schema() -> Value {
    project_schema(&definitions(), &CookieFacts::default()).unwrap()
}

fn yaml(text: &str) -> Value {
    serde_yaml_ng::from_str(text).unwrap()
}

const ENV: &str = "environments:\n  production:\n    universe: 5678901234\n";

fn errors_of(text: &str) -> Vec<String> {
    validate(&schema(), &yaml(text))
}

fn accepts(text: &str) {
    let errors = errors_of(text);
    assert!(errors.is_empty(), "{text}\n{errors:#?}");
}

fn refuses(text: &str, containing: &str) {
    let errors = errors_of(text);
    assert!(
        errors.iter().any(|error| error.contains(containing)),
        "{text}\nexpected an error containing {containing:?}, got {errors:#?}"
    );
}

fn docs() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs")
}

/// Each fenced `yaml` block of a document.
fn yaml_blocks(path: &Path) -> Vec<String> {
    let text = std::fs::read_to_string(path).unwrap();
    let mut blocks = Vec::new();
    let mut current: Option<String> = None;
    for line in text.lines() {
        match &mut current {
            None if line.trim_end() == "```yaml" => current = Some(String::new()),
            Some(block) if line.trim_end() == "```" => {
                blocks.push(std::mem::take(block));
                current = None;
            }
            Some(block) => {
                block.push_str(line);
                block.push('\n');
            }
            None => {}
        }
    }
    blocks
}

// ---------------------------------------------------------------- the validator itself

#[test]
fn validator_checks_types_and_enums() {
    let schema = json!({ "type": "object", "properties": {
        "a": { "type": "integer" },
        "b": { "enum": ["x", "y"] },
        "c": { "type": ["string", "null"] },
    }});
    assert!(validate(&schema, &json!({ "a": 1, "b": "x", "c": null })).is_empty());
    assert!(validate(&schema, &json!({ "a": 2.0 })).is_empty());
    assert!(!validate(&schema, &json!({ "a": 1.5 })).is_empty());
    assert!(!validate(&schema, &json!({ "a": "1" })).is_empty());
    assert!(!validate(&schema, &json!({ "b": "z" })).is_empty());
    assert!(!validate(&schema, &json!({ "c": 3 })).is_empty());
    assert!(!validate(&schema, &json!([1])).is_empty());
}

#[test]
fn validator_checks_objects_and_arrays() {
    let schema = json!({
        "type": "object",
        "properties": { "list": { "type": "array", "items": { "type": "string" } } },
        "required": ["list"],
        "additionalProperties": false,
    });
    assert!(validate(&schema, &json!({ "list": ["a"] })).is_empty());
    assert!(
        validate(&schema, &json!({}))
            .iter()
            .any(|e| e.contains("missing list"))
    );
    assert!(
        validate(&schema, &json!({ "list": [1] }))
            .iter()
            .any(|e| e.contains("$.list[0]"))
    );
    assert!(
        validate(&schema, &json!({ "list": [], "more": 1 }))
            .iter()
            .any(|e| e.contains("unknown property"))
    );
    let open = json!({ "additionalProperties": { "type": "number" } });
    assert!(validate(&open, &json!({ "x": 1 })).is_empty());
    assert!(!validate(&open, &json!({ "x": "no" })).is_empty());
}

#[test]
fn validator_checks_any_of_not_ref_pattern_and_minimum() {
    let schema = json!({
        "definitions": { "word": { "type": "string", "pattern": "^[a-c]+$" } },
        "anyOf": [{ "$ref": "#/definitions/word" }, { "type": "integer", "minimum": 5 }],
    });
    assert!(validate(&schema, &json!("abc")).is_empty());
    assert!(validate(&schema, &json!(5)).is_empty());
    assert!(!validate(&schema, &json!("abd")).is_empty());
    assert!(!validate(&schema, &json!(4)).is_empty());
    assert!(!validate(&json!({ "not": {} }), &json!(1)).is_empty());
    assert!(validate(&json!({ "not": { "type": "null" } }), &json!(1)).is_empty());
    assert!(!validate(&json!({ "$ref": "#/definitions/none" }), &json!(1)).is_empty());
}

#[test]
fn validator_reports_a_keyword_it_does_not_know() {
    let schema = json!({ "type": "object", "properties": { "a": { "format": "date-time" } } });
    assert_eq!(unknown_keywords(&schema), vec!["format".to_owned()]);
    assert!(!validate(&schema, &json!({ "a": "x" })).is_empty());
}

#[test]
fn pattern_matcher_covers_what_the_generator_writes() {
    assert!(Pattern::new("^[pP][uU]$").is_match("Pu"));
    assert!(!Pattern::new("^[pP][uU]$").is_match("pux"));
    assert!(Pattern::new("^[pP]$|^[qQ]$").is_match("Q"));
    assert!(Pattern::new("\\S").is_match("  a "));
    assert!(!Pattern::new("\\S").is_match("   "));
    assert!(Pattern::new("^[A-Za-z_][A-Za-z0-9_]*$").is_match("MY_VAR1"));
    assert!(!Pattern::new("^[A-Za-z_][A-Za-z0-9_]*$").is_match("1A"));
    assert!(Pattern::new("^[0-9]*[1-9][0-9]*$").is_match("0070"));
    assert!(!Pattern::new("^[0-9]*[1-9][0-9]*$").is_match("000"));
    assert!(!Pattern::new("^[0-9]*[1-9][0-9]*$").is_match(""));
    assert!(Pattern::new("^a\\.b$").is_match("a.b"));
    assert!(!Pattern::new("^a\\.b$").is_match("axb"));
}

// ------------------------------------------------------------------------- generation

#[test]
fn generator_uses_only_the_keywords_the_validator_knows() {
    let definitions = definitions();
    let cookies = CookieFacts::default();
    let project = project_schema(&definitions, &cookies).unwrap();
    assert_eq!(unknown_keywords(&project), Vec::<String>::new());
    for (name, fragment) in fragment_schemas(&definitions, &cookies).unwrap() {
        assert_eq!(unknown_keywords(&fragment), Vec::<String>::new(), "{name}");
    }
    assert_eq!(
        project["$schema"],
        "http://json-schema.org/draft-07/schema#"
    );
    assert!(project.get("$id").is_none());
}

#[test]
fn every_writable_section_and_property_is_in_the_schema_with_a_description() {
    let definitions = definitions();
    let schema = schema();
    for definition in &definitions {
        let key = if definition.singleton {
            definition.kind.as_str()
        } else {
            definition.section.as_deref().unwrap_or(&definition.kind)
        };
        let section = &schema["properties"][key];
        if definition.observed.is_some() {
            assert!(
                section.is_null(),
                "{key} is a report: a project does not write it"
            );
            continue;
        }
        let description = section["description"].as_str().unwrap_or_default();
        assert!(!description.is_empty(), "{key} has no description");
        // The section's item: the singleton's own schema, or what a label holds.
        let item = if definition.singleton {
            &section["anyOf"][0]
        } else {
            &section["additionalProperties"]["anyOf"][0]
        };
        for (name, property) in &definition.properties {
            let mut node = item;
            for part in name.split('.') {
                // A node that is also a value is `anyOf: [leaf, object]`.
                if node["properties"].is_null() && node["anyOf"].is_array() {
                    node = &node["anyOf"][1];
                }
                node = &node["properties"][part];
            }
            assert!(!node.is_null(), "{key}.{name} is not in the schema");
            let text = node["description"].as_str().unwrap_or_default();
            assert!(!text.is_empty(), "{key}.{name} has no description");
            if property.read_only {
                assert!(text.contains("Read-only"), "{key}.{name}: {text}");
                assert_eq!(node["not"], json!({}), "{key}.{name} is not refused");
            }
        }
    }
}

#[test]
fn a_property_that_needs_the_cookie_says_so_in_its_description() {
    let definitions = definitions();
    // The first property that has a read and a write, as the engine would find them cookie-only.
    let (kind, name) = definitions
        .iter()
        .filter(|d| d.observed.is_none() && d.section.is_some())
        .flat_map(|d| {
            d.properties
                .iter()
                .filter(|(_, p)| {
                    !p.read_only
                        && p.read_refs().next().is_some()
                        && !crate::write_targets(p).is_empty()
                })
                .map(move |(name, p)| (d, name, p))
        })
        .map(|(d, name, _)| (d.kind.clone(), name.clone()))
        .next()
        .unwrap();
    let definition = definitions.iter().find(|d| d.kind == kind).unwrap();
    let property = definition.property(&name).unwrap();
    let targets: Vec<String> = crate::write_targets(property)
        .iter()
        .map(|t| (*t).to_owned())
        .collect();
    let cookies = CookieFacts {
        reads: vec![(kind.clone(), name.clone())],
        writes: targets
            .iter()
            .map(|target| (kind.clone(), name.clone(), target.clone()))
            .collect(),
    };
    let schema = project_schema(&definitions, &cookies).unwrap();
    let text = schema.to_string();
    assert!(text.contains("\u{1f36a} needs a cookie to read"));
    assert!(text.contains("\u{1f36a} needs a cookie to write"));
    let plain = project_schema(&definitions, &CookieFacts::default())
        .unwrap()
        .to_string();
    assert!(!plain.contains('\u{1f36a}'));
}

#[test]
fn a_fragment_schema_exists_for_each_form_and_none_for_a_report() {
    let definitions = definitions();
    let files = fragment_schemas(&definitions, &CookieFacts::default()).unwrap();
    let names: Vec<&str> = files.iter().map(|(name, _)| name.as_str()).collect();
    for name in [
        "pass.schema.json",
        "passes.schema.json",
        "experience.schema.json",
        "customSignal.schema.json",
        "customSignals.schema.json",
        "place.schema.json",
        "places.schema.json",
    ] {
        assert!(names.contains(&name), "{name} is missing");
    }
    // The experience is one resource: no file of several.
    assert!(!names.contains(&"experiences.schema.json"));
    // A report is not written.
    assert!(!names.iter().any(|name| name.starts_with("videoThumbnail")));
    let mut sorted = names.clone();
    sorted.sort_unstable();
    sorted.dedup();
    assert_eq!(sorted.len(), names.len());
}

#[test]
fn a_property_that_is_not_in_the_definitions_is_not_in_the_schema() {
    let mut definitions = definitions();
    let pass = definitions.iter_mut().find(|d| d.kind == "pass").unwrap();
    let before = project_schema(std::slice::from_ref(pass), &CookieFacts::default()).unwrap();
    assert!(before.to_string().contains("\"price\""));
    pass.properties.retain(|(name, _)| name != "price");
    let after = project_schema(std::slice::from_ref(pass), &CookieFacts::default()).unwrap();
    assert!(
        !after["properties"]["passes"]
            .to_string()
            .contains("\"price\"")
    );
}

// ---------------------------------------------------------------------------- accepted

#[test]
fn accepts_every_complete_example_project_in_the_documents() {
    let mut found = 0;
    let pages = [
        "guide/continuous-deployment.md",
        "guide/getting-started.md",
        "guide/migrating-from-mantle.md",
        "guide/project-file.md",
        "07-project-and-cli.md",
    ];
    for page in pages {
        for block in yaml_blocks(&docs().join(page)) {
            if block.lines().any(|line| line.starts_with("environments:")) {
                found += 1;
                let errors = validate(&schema(), &yaml(&block));
                assert!(errors.is_empty(), "{page}\n{block}\n{errors:#?}");
            }
        }
    }
    assert!(found >= 6, "only {found} example projects were found");
}

#[test]
fn accepts_every_generated_example_of_the_reference() {
    let blocks = yaml_blocks(&docs().join("guide/reference.md"));
    assert!(blocks.len() >= 30, "{} blocks", blocks.len());
    for block in blocks {
        // A report's example is a comment, or the `observe` list.
        let text = format!("{ENV}{block}");
        let errors = validate(&schema(), &yaml(&text));
        assert!(errors.is_empty(), "{block}\n{errors:#?}");
    }
}

#[test]
fn accepts_each_value_form_of_a_property() {
    // An enum, in the case the definition gives and in another; a flags list; a whole number; a number.
    accepts(&format!("{ENV}experience:\n  genre: adventure\n"));
    accepts(&format!("{ENV}experience:\n  genre: Adventure\n"));
    accepts(&format!(
        "{ENV}experience:\n  devices: [desktop, mobile]\n  voiceChat: false\n"
    ));
    accepts(&format!("{ENV}experience:\n  devices: []\n"));
    accepts(&format!(
        "{ENV}passes:\n  vip:\n    price: 499\n    name: VIP\n"
    ));
    accepts(&format!("{ENV}passes:\n  vip:\n    price: 499.0\n"));
    // null is an unset value, and a label with nothing under it is a resource with no properties.
    accepts(&format!("{ENV}passes:\n  vip:\n    description: null\n"));
    accepts(&format!("{ENV}passes:\n  vip:\n"));
    accepts(&format!("{ENV}passes: {{}}\n"));
    // A nested map written as dotted names is nested maps in the file.
    accepts(&format!(
        "{ENV}experience:\n  privateServers:\n    price: 0\n  socialLinks:\n    discord:\n      title: Join\n      uri: https://example.com\n"
    ));
    // A file, a sealed value, a whole json value, and a numeric label.
    accepts(&format!("{ENV}passes:\n  vip:\n    icon: passes/vip.png\n"));
    accepts(&format!(
        "{ENV}secrets:\n  HOOK:\n    value:\n      env: HOOK_VALUE\n"
    ));
    accepts(&format!("{ENV}translators:\n  156: {{}}\n"));
}

#[test]
fn accepts_an_environment_with_overrides_branches_and_a_string_universe() {
    accepts(
        "environments:\n  staging:\n    universe: \"6789012345\"\n    branches: [dev, dev/*]\n  production:\n    universe: 5678901234\n    branches: [main]\n    overrides:\n      experience:\n        genre: adventure\n        socialLinks:\n          discord: null\n      passes:\n        vip:\n          price: 999\n        gold:\n          name: Gold\n      places: null\n      observe: [videoThumbnails]\nexperience:\n  genre: horror\n",
    );
    accepts(
        "environments:\n  a:\n    universe: 1\n    overrides:\n      observe: []\n      experience:\n        icon: null\n        name: null\n",
    );
}

#[test]
fn accepts_an_overrides_key_with_nothing_under_it_and_refuses_one_that_is_no_map() {
    // The loader reads a null as no overrides (what is left when the lines under it are deleted).
    accepts(
        "environments:
  a:
    universe: 1
    overrides:
",
    );
    accepts(
        "environments:
  a:
    universe: 1
    overrides: null
",
    );
    accepts(
        "environments:
  a:
    universe: 1
    overrides: ~
",
    );
    refuses(
        "environments:
  a:
    universe: 1
    overrides: 5
",
        "overrides",
    );
    refuses(
        "environments:
  a:
    universe: 1
    overrides: []
",
        "overrides",
    );
}

#[test]
fn accepts_the_top_level_settings_and_observe() {
    accepts(&format!(
        "{ENV}auth: key-only\nstate: local\nobserve: [videoThumbnails, autoGeneratedLogRules, ignoredLogRules]\n"
    ));
    accepts(&format!(
        "{ENV}auth: allow-cookie\nstate: datastore\nobserve: []\n"
    ));
}

#[test]
fn accepts_include_where_the_guide_allows_it() {
    accepts(&format!(
        "{ENV}places:\n  start:\n    $include: \"maps/${{MAP}}/map.place.yml\"\nbadges:\n  $include: \"badges/*/*.badge.yml\"\npasses:\n  $include:\n    - \"shop.passes.yml\"\n    - {{ path: \"seasonal/${{SEASON:-none}}/*.pass.yml\", optional: true }}\n  extra1:\n    name: Extra\nexperience:\n  $include: \"game.experience.yml\"\n"
    ));
    accepts(&format!(
        "{ENV}passes:\n  $include: {{ path: a.pass.yml }}\n  vip:\n    $include: {{ path: vip.pass.yml, optional: false }}\n"
    ));
    accepts(&format!("{ENV}passes:\n  $include: \"shop.passes.yml\"\n"));
}

// ---------------------------------------------------------------------------- refused

#[test]
fn refuses_an_unknown_top_level_key_or_section() {
    refuses(
        &format!("{ENV}pases:\n  vip: {{}}\n"),
        "$.pases: unknown property",
    );
    refuses(
        &format!("{ENV}$include: x.yml\n"),
        "$.$include: unknown property",
    );
    // A report is not a section of the project.
    refuses(
        &format!("{ENV}videoThumbnails:\n  a: {{}}\n"),
        "unknown property",
    );
    refuses("auth: key-only\n", "missing environments");
}

#[test]
fn refuses_a_misspelled_property_and_a_pass_through_field() {
    refuses(
        &format!("{ENV}passes:\n  vip:\n    pric: 5\n"),
        "pric: unknown property",
    );
    refuses(
        &format!("{ENV}passes:\n  vip:\n    extra:\n      a: 1\n"),
        "extra: unknown property",
    );
    refuses(
        &format!("{ENV}experience:\n  visibilty: public\n"),
        "visibilty: unknown property",
    );
    refuses(
        &format!("{ENV}experience:\n  socialLinks:\n    discord:\n      titel: x\n"),
        "titel: unknown property",
    );
}

#[test]
fn refuses_a_value_of_the_wrong_type() {
    refuses(
        &format!("{ENV}passes:\n  vip:\n    price: abc\n"),
        "$.passes.vip.price",
    );
    refuses(
        &format!("{ENV}passes:\n  vip:\n    price: 1.5\n"),
        "$.passes.vip.price",
    );
    refuses(
        &format!("{ENV}passes:\n  vip:\n    forSale: yes please\n"),
        "$.passes.vip.forSale",
    );
    refuses(
        &format!("{ENV}experience:\n  devices: desktop\n"),
        "$.experience.devices",
    );
    refuses(&format!("{ENV}passes:\n  vip: 5\n"), "$.passes.vip");
    refuses(&format!("{ENV}passes: []\n"), "$.passes");
    refuses(
        &format!("{ENV}secrets:\n  HOOK:\n    value: not-a-literal\n"),
        "$.secrets.HOOK.value",
    );
    refuses(
        &format!("{ENV}passes:\n  vip:\n    icon: null\n"),
        "$.passes.vip.icon",
    );
    refuses(
        "environments:\n  a:\n    universe: 0\n",
        "$.environments.a.universe",
    );
    refuses(
        "environments:\n  a:\n    universe: abc\n",
        "$.environments.a.universe",
    );
    refuses(
        "environments:\n  a:\n    universe: 1\n    branches: main\n",
        "$.environments.a.branches",
    );
    refuses(
        "environments:\n  a:\n    branches: [main]\n",
        "missing universe",
    );
    refuses(
        "environments:\n  a:\n    universe: 1\n    colour: red\n",
        "colour: unknown property",
    );
}

#[test]
fn refuses_a_value_outside_an_enum() {
    refuses(
        &format!("{ENV}experience:\n  genre: secret\n"),
        "$.experience.genre",
    );
    refuses(
        &format!("{ENV}experience:\n  devices: [desktop, toaster]\n"),
        "$.experience.devices[1]",
    );
    refuses(&format!("{ENV}auth: sometimes\n"), "$.auth");
    refuses(&format!("{ENV}state: cloud\n"), "$.state");
    refuses(&format!("{ENV}observe: [experience]\n"), "$.observe[0]");
    refuses(&format!("{ENV}observe: videoThumbnails\n"), "$.observe");
}

#[test]
fn refuses_a_read_only_property_but_lets_an_override_take_it_away() {
    refuses(
        &format!("{ENV}experience:\n  name: Harbor\n"),
        "$.experience.name",
    );
    refuses(
        &format!("{ENV}passes:\n  vip:\n    $include: x\n    name: VIP\n"),
        "$.passes.vip",
    );
    refuses(
        "environments:\n  a:\n    universe: 1\n    overrides:\n      experience:\n        name: Harbor\n",
        "$.environments.a.overrides.experience.name",
    );
}

#[test]
fn refuses_an_include_where_the_guide_does_not_allow_one() {
    // At the top, under an environment, in overrides, or beside other keys of a label.
    refuses(&format!("{ENV}$include: a.yml\n"), "unknown property");
    refuses(
        "environments:\n  a:\n    $include: a.yml\n    universe: 1\n",
        "$include: unknown property",
    );
    refuses(
        "environments:\n  a:\n    universe: 1\n    overrides:\n      passes:\n        $include: a.yml\n",
        "overrides.passes",
    );
    refuses(
        &format!("{ENV}passes:\n  vip:\n    $include: a.pass.yml\n    price: 5\n"),
        "$.passes.vip",
    );
    refuses(
        &format!("{ENV}passes:\n  vip:\n    $include: [a.pass.yml, b.pass.yml]\n"),
        "$.passes.vip",
    );
    refuses(
        &format!("{ENV}passes:\n  vip:\n    $include: {{ path: a, optional: true }}\n"),
        "$.passes.vip",
    );
    refuses(
        &format!("{ENV}passes:\n  $include: {{ path: a, colour: red }}\n"),
        "$.passes.$include",
    );
    refuses(
        &format!("{ENV}passes:\n  $include: {{ optional: true }}\n"),
        "$.passes.$include",
    );
}

// ---------------------------------------------------------------------------- fragments

fn fragment(name: &str) -> Value {
    fragment_schemas(&definitions(), &CookieFacts::default())
        .unwrap()
        .into_iter()
        .find(|(file, _)| file == name)
        .unwrap()
        .1
}

#[test]
fn a_fragment_of_one_resource_is_checked_as_a_resource() {
    let pass = fragment("pass.schema.json");
    assert!(validate(&pass, &yaml("name: VIP\nprice: 499\nicon: vip.png\n")).is_empty());
    assert!(validate(&pass, &yaml("# nothing\n")).is_empty());
    assert!(!validate(&pass, &yaml("pric: 1\n")).is_empty());
    assert!(!validate(&pass, &yaml("price: abc\n")).is_empty());
    assert!(!validate(&pass, &yaml("$include: a.pass.yml\n")).is_empty());
    let experience = fragment("experience.schema.json");
    assert!(validate(&experience, &yaml("genre: adventure\n")).is_empty());
    assert!(!validate(&experience, &yaml("genre: nowhere\n")).is_empty());
}

#[test]
fn a_fragment_of_several_resources_is_a_map_of_labels() {
    let passes = fragment("passes.schema.json");
    assert!(
        validate(
            &passes,
            &yaml("vip:\n  name: VIP\n  price: 499\ngold:\n  price: 999\n")
        )
        .is_empty()
    );
    assert!(validate(&passes, &yaml("# nothing\n")).is_empty());
    assert!(!validate(&passes, &yaml("vip:\n  pric: 499\n")).is_empty());
    assert!(!validate(&passes, &yaml("vip:\n  price: abc\n")).is_empty());
    assert!(!validate(&passes, &yaml("vip:\n  $include: a.pass.yml\n")).is_empty());
    assert!(!validate(&passes, &yaml("$include: a.passes.yml\n")).is_empty());
}

#[test]
fn every_kind_has_a_description_from_its_definition_file() {
    for definition in definitions() {
        assert!(
            crate::builtin_description(&definition.kind).is_some(),
            "{} has no opening comment",
            definition.kind
        );
    }
    assert!(crate::builtin_description("nothing").is_none());
    let kinds_with_enums = definitions()
        .iter()
        .filter(|d| {
            d.properties
                .iter()
                .any(|(_, p)| matches!(p.kind, PropertyKind::Enum { .. }))
        })
        .count();
    assert!(kinds_with_enums > 3);
}

// -------------------------------------------------------------------------------- `$json`

#[test]
fn a_json_property_accepts_a_map_with_json_as_well_as_what_it_accepted() {
    // The whole value of a `json` property, from a file, in the shared sections and in overrides.
    accepts(&format!(
        "{ENV}dashboards:\n  overview:\n    name: Overview\n    document: {{ $json: dashboards/overview.json }}\n"
    ));
    accepts(&format!(
        "{ENV}configs:\n  InExperienceConfig:\n    entries: {{ $json: configs/in-experience.json }}\n    conditionalRules:\n      rules: {{ $json: configs/rules.json }}\n      rulesOrder: {{ $json: \"configs/${{SET:-main}}/order.json\" }}\n"
    ));
    accepts(
        "environments:\n  production:\n    universe: 5678901234\n    overrides:\n      dashboards:\n        overview:\n          document: { $json: dashboards/production.json }\n",
    );
    // What it accepted before.
    accepts(&format!(
        "{ENV}dashboards:\n  overview:\n    document: {{ schemaVersion: 1 }}\n"
    ));
    accepts(&format!(
        "{ENV}dashboards:\n  overview:\n    document: [1, 2]\n"
    ));
}

#[test]
fn a_property_of_another_type_refuses_a_map_with_json() {
    // A text, a whole number, a true or false, a name from a list, a list of members, a file, and a
    // sealed value are not json properties.
    for text in [
        "dashboards:\n  overview:\n    name: { $json: a.json }\n",
        "passes:\n  vip:\n    price: { $json: a.json }\n",
        "experience:\n  voiceChat: { $json: a.json }\n",
        "experience:\n  genre: { $json: a.json }\n",
        "experience:\n  devices: { $json: a.json }\n",
        "passes:\n  vip:\n    icon: { $json: a.json }\n",
        "secrets:\n  HOOK:\n    value: { $json: a.json }\n",
    ] {
        let errors = errors_of(&format!("{ENV}{text}"));
        assert!(!errors.is_empty(), "{text} was accepted");
    }
}

#[test]
fn a_fragment_may_name_a_json_file_for_a_json_property_and_for_no_other() {
    let dashboard = fragment("dashboard.schema.json");
    assert!(
        validate(
            &dashboard,
            &yaml("name: One\ndocument: { $json: one.json }\n")
        )
        .is_empty()
    );
    assert!(!validate(&dashboard, &yaml("name: { $json: one.json }\n")).is_empty());
    let dashboards = fragment("dashboards.schema.json");
    assert!(
        validate(
            &dashboards,
            &yaml(
                "one:\n  document: { $json: one.json }\ntwo:\n  document: { schemaVersion: 1 }\n"
            )
        )
        .is_empty()
    );
    assert!(!validate(&dashboards, &yaml("one:\n  name: { $json: one.json }\n")).is_empty());
    // The definition the reference names is in the file.
    assert!(dashboard["definitions"]["jsonFile"].is_object());
    assert!(dashboards["definitions"]["jsonFile"].is_object());
}

#[test]
fn the_json_form_names_a_path_as_text_and_nothing_else() {
    let schema = schema();
    let form = &schema["definitions"]["jsonFile"];
    assert_eq!(form["required"], json!(["$json"]));
    assert_eq!(form["additionalProperties"], json!(false));
    assert_eq!(form["properties"]["$json"], json!({ "type": "string" }));
    assert!(validate(form, &json!({ "$json": "a.json" })).is_empty());
    assert!(!validate(form, &json!({ "$json": 5 })).is_empty());
    assert!(!validate(form, &json!({ "$json": "a.json", "other": 1 })).is_empty());
    assert!(!validate(form, &json!({})).is_empty());
}

#[test]
fn a_json_property_refuses_a_map_with_json_that_the_loader_refuses() {
    // The loader refuses a `$json` that is not text, and one with another key beside it.
    for text in [
        "dashboards:\n  overview:\n    document: { $json: 5 }\n",
        "dashboards:\n  overview:\n    document: { $json: \"x.json\", other: 1 }\n",
        "dashboards:\n  overview:\n    document: { other: 1, $json: \"x.json\" }\n",
        "dashboards:\n  overview:\n    document: { $json: { a: 1 } }\n",
        "configs:\n  InExperienceConfig:\n    entries: { $json: 5 }\n",
        "configs:\n  InExperienceConfig:\n    entries: { $json: \"x.json\", other: 1 }\n",
    ] {
        let errors = errors_of(&format!("{ENV}{text}"));
        assert!(!errors.is_empty(), "{text} was accepted");
    }
    refuses(
        &format!(
            "{ENV}dashboards:\n  overview:\n    document: {{ $json: \"x.json\", other: 1 }}\n"
        ),
        "document",
    );
    refuses(
        "environments:\n  production:\n    universe: 5678901234\n    overrides:\n      dashboards:\n        overview:\n          document: { $json: 5 }\n",
        "document",
    );
}

#[test]
fn a_json_property_still_accepts_every_value_the_loader_accepts() {
    accepts(&format!(
        "{ENV}dashboards:\n  overview:\n    document: {{ $json: \"x.json\" }}\n"
    ));
    for value in [
        "{ schemaVersion: 1 }",
        "{}",
        "[1, 2]",
        "[]",
        "\"text\"",
        "7",
        "true",
        "{ nested: { $json: 5 } }",
    ] {
        accepts(&format!(
            "{ENV}dashboards:\n  overview:\n    document: {value}\n"
        ));
    }
    accepts(&format!(
        "{ENV}configs:\n  InExperienceConfig:\n    entries: {{ a: b }}\n    conditionalRules:\n      rules: {{ $json: r.json }}\n"
    ));
    let dashboard = fragment("dashboard.schema.json");
    assert!(validate(&dashboard, &yaml("document: { $json: one.json }\n")).is_empty());
    assert!(validate(&dashboard, &yaml("document: { schemaVersion: 1 }\n")).is_empty());
    assert!(!validate(&dashboard, &yaml("document: { $json: 5 }\n")).is_empty());
    assert!(!validate(&dashboard, &yaml("document: { $json: a, other: 1 }\n")).is_empty());
}
