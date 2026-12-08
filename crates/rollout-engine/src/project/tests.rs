use std::path::Path;

use serde_json::{Map, Value, json};

use crate::{
    AuthMode, Head, Project, ProjectError, current_branch, get_path, git_head, glob_match, leaves,
    merge, remove_path, select_environment, select_environment_for_head, set_path,
};

const EXAMPLE_YAML: &str = r#"environments:
  staging:
    universe: 1234567890
    branches: [dev, dev/*]
  production:
    universe: 2345678901
    branches: [main]
    overrides:
      experience:
        visibility: public

auth: key-only

experience:
  visibility: private
  devices: [desktop, mobile, tablet]
  socialLinks:
    discord:
      title: Join the Discord
      uri: https://discord.gg/example

places:
  start:
    file: build/lobby.rbxl
    name: Pirate Wars
    maxPlayers: 30

passes:
  shipOfTheLine:
    name: Ship of the Line
    price: 499
    icon: passes/ship-of-the-line.png
"#;

/// A file that leaves out `state` keeps its state in a data store, and is written back without
/// the key: the file said nothing, and it still says nothing.
#[test]
fn leaving_out_state_means_the_data_store_and_stays_left_out_on_write() {
    let project = Project::from_yaml_str(EXAMPLE_YAML).unwrap();
    assert_eq!(project.state, None);
    assert_eq!(project.state_backend(), super::StateBackend::DataStore);
    assert_eq!(
        super::StateBackend::default(),
        super::StateBackend::DataStore
    );
    assert!(!project.sections.contains_key("state"));
    let saved = project.to_yaml_string().unwrap();
    assert!(!saved.contains("\nstate:"), "{saved}");
    assert_eq!(Project::from_yaml_str(&saved).unwrap(), project);
}

/// `state: local` is a choice, and a file that is written again keeps it. If it were left out, the
/// next read would give the data store: the project would move without being asked.
#[test]
fn explicit_local_is_kept_on_write() {
    let project = Project::from_yaml_str(&format!("{EXAMPLE_YAML}state: local\n")).unwrap();
    assert_eq!(project.state, Some(super::StateBackend::Local));
    assert_eq!(project.state_backend(), super::StateBackend::Local);
    assert!(!project.sections.contains_key("state"));
    let saved = project.to_yaml_string().unwrap();
    assert!(saved.contains("\nstate: local\n"), "{saved}");
    assert!(saved.find("\nauth:").unwrap() < saved.find("\nstate:").unwrap());
    assert!(saved.find("\nstate:").unwrap() < saved.find("\nexperience:").unwrap());
    assert_eq!(Project::from_yaml_str(&saved).unwrap(), project);
}

#[test]
fn datastore_setting_round_trips_after_auth_before_sections() {
    let project = Project::from_yaml_str(&format!("{EXAMPLE_YAML}state: datastore\n")).unwrap();
    assert_eq!(project.state, Some(super::StateBackend::DataStore));
    assert_eq!(project.state_backend(), super::StateBackend::DataStore);
    assert!(!project.sections.contains_key("state"));
    let saved = project.to_yaml_string().unwrap();
    assert!(saved.find("\nauth:").unwrap() < saved.find("\nstate:").unwrap());
    assert!(saved.find("\nstate:").unwrap() < saved.find("\nexperience:").unwrap());
    assert_eq!(Project::from_yaml_str(&saved).unwrap(), project);
    for environment in &project.environments {
        assert!(
            !project
                .resolved_sections(&environment.name)
                .contains_key("state")
        );
    }
}

/// Saying it is not the same as saying nothing, though both use the data store: a file with the
/// key is written with it, and a file without is written without. Neither becomes the other.
#[test]
fn a_file_that_says_datastore_is_not_the_one_that_says_nothing() {
    let silent = Project::from_yaml_str(EXAMPLE_YAML).unwrap();
    let said = Project::from_yaml_str(&format!("{EXAMPLE_YAML}state: datastore\n")).unwrap();
    assert_ne!(silent, said);
    assert_eq!(silent.state_backend(), said.state_backend());
    assert!(!silent.to_yaml_string().unwrap().contains("\nstate:"));
    assert!(
        said.to_yaml_string()
            .unwrap()
            .contains("\nstate: datastore\n")
    );
}

#[test]
fn invalid_state_names_both_accepted_values() {
    for value in ["s3", "DataStore", "null", "42", "true", "{}", "[]"] {
        let message = assert_invalid_at(&format!("{EXAMPLE_YAML}state: {value}\n"), "state");
        assert!(message.contains("`local`"), "{message}");
        assert!(message.contains("`datastore`"), "{message}");
    }
}

#[test]
fn state_is_a_reserved_section_when_writing() {
    let mut project = Project::from_yaml_str(EXAMPLE_YAML).unwrap();
    project.sections.insert("state".to_owned(), json!({}));
    assert!(
        project
            .to_yaml_string()
            .unwrap_err()
            .to_string()
            .contains("reserved")
    );
}

fn assert_invalid_at(yaml: &str, expected_location: &str) -> String {
    let err = Project::from_yaml_str(yaml).unwrap_err();
    match err {
        ProjectError::Invalid { location, message } => {
            assert_eq!(location, expected_location, "unexpected error: {message}");
            message
        }
        other => panic!("expected ProjectError::Invalid at `{expected_location}`, got {other:?}"),
    }
}

#[test]
fn example_project_loads() {
    let project = Project::from_yaml_str(EXAMPLE_YAML).unwrap();

    let env_names: Vec<&str> = project
        .environments
        .iter()
        .map(|env| env.name.as_str())
        .collect();
    assert_eq!(env_names, ["staging", "production"]);

    let staging = project.environment("staging").unwrap();
    assert_eq!(staging.universe, "1234567890");
    assert_eq!(staging.branches, ["dev", "dev/*"]);
    assert_eq!(staging.overrides, None);

    let production = project.environment("production").unwrap();
    assert_eq!(production.universe, "2345678901");
    assert_eq!(production.branches, ["main"]);
    let overrides = production.overrides.as_ref().unwrap();
    assert_eq!(
        overrides.get("experience"),
        Some(&json!({ "visibility": "public" }))
    );

    assert!(project.environment("missing").is_none());
    assert_eq!(project.auth, AuthMode::KeyOnly);

    let section_names: Vec<&str> = project.sections.keys().map(String::as_str).collect();
    assert_eq!(section_names, ["experience", "places", "passes"]);

    let experience = project.sections.get("experience").unwrap();
    assert_eq!(get_path(experience, "visibility"), Some(&json!("private")));
    assert_eq!(
        get_path(experience, "devices"),
        Some(&json!(["desktop", "mobile", "tablet"]))
    );
    assert_eq!(
        get_path(experience, "socialLinks.discord.title"),
        Some(&json!("Join the Discord"))
    );
    assert_eq!(
        get_path(experience, "socialLinks.discord.uri"),
        Some(&json!("https://discord.gg/example"))
    );

    let places = project.sections.get("places").unwrap();
    assert_eq!(
        get_path(places, "start.file"),
        Some(&json!("build/lobby.rbxl"))
    );
    assert_eq!(get_path(places, "start.name"), Some(&json!("Pirate Wars")));
    assert_eq!(get_path(places, "start.maxPlayers"), Some(&json!(30)));

    let passes = project.sections.get("passes").unwrap();
    assert_eq!(
        get_path(passes, "shipOfTheLine.name"),
        Some(&json!("Ship of the Line"))
    );
    assert_eq!(get_path(passes, "shipOfTheLine.price"), Some(&json!(499)));
    assert_eq!(
        get_path(passes, "shipOfTheLine.icon"),
        Some(&json!("passes/ship-of-the-line.png"))
    );
}

#[test]
fn universe_as_digit_string_loads() {
    let yaml = r#"environments:
  staging:
    universe: "1234567890"
  huge:
    universe: "99999999999999999999999999"
"#;
    let project = Project::from_yaml_str(yaml).unwrap();
    assert_eq!(
        project.environment("staging").unwrap().universe,
        "1234567890"
    );
    assert_eq!(
        project.environment("huge").unwrap().universe,
        "99999999999999999999999999"
    );

    let saved = project.to_yaml_string().unwrap();
    let reloaded = Project::from_yaml_str(&saved).unwrap();
    assert_eq!(reloaded, project);
}

#[test]
fn error_missing_environments() {
    assert_invalid_at("experience:\n  visibility: private\n", "environments");
}

#[test]
fn error_empty_environments() {
    assert_invalid_at("environments: {}\n", "environments");
}

#[test]
fn error_environment_not_a_map() {
    assert_invalid_at("environments:\n  staging: 12345\n", "environments.staging");
}

#[test]
fn error_missing_universe() {
    assert_invalid_at(
        "environments:\n  staging:\n    branches: [dev]\n",
        "environments.staging.universe",
    );
}

#[test]
fn error_invalid_universes() {
    let bad_values = [
        "0",
        "-42",
        "12.5",
        "12.0",
        "\"abc\"",
        "\"123abc\"",
        "\"\"",
        "\"0\"",
        "\"000\"",
        "\"-10\"",
        "\"12.3\"",
        "true",
    ];
    for raw in bad_values {
        let yaml = format!("environments:\n  staging:\n    universe: {raw}\n");
        assert_invalid_at(&yaml, "environments.staging.universe");
    }
}

#[test]
fn error_unknown_key_in_environment() {
    let msg = assert_invalid_at(
        "environments:\n  staging:\n    universe: 123\n    region: us-east\n",
        "environments.staging.region",
    );
    assert!(msg.contains("region"), "expected key name in `{msg}`");
}

#[test]
fn error_invalid_auth() {
    assert_invalid_at(
        "environments:\n  staging:\n    universe: 123\nauth: cookie-only\n",
        "auth",
    );
    assert_invalid_at(
        "environments:\n  staging:\n    universe: 123\nauth: 42\n",
        "auth",
    );
}

#[test]
fn error_section_not_a_map() {
    let msg = assert_invalid_at(
        "environments:\n  staging:\n    universe: 123\npasses:\n  - a\n  - b\n",
        "passes",
    );
    assert!(msg.contains("passes"), "expected section name in `{msg}`");
}

#[test]
fn error_document_is_a_list() {
    assert_invalid_at("- one\n- two\n", "");
}

#[test]
fn error_invalid_yaml_text() {
    let err = Project::from_yaml_str("environments:\n  staging: [unclosed\n").unwrap_err();
    assert!(matches!(err, ProjectError::Yaml(_)), "got {err:?}");
}

#[test]
fn error_non_json_yaml_and_invalid_env_fields() {
    // A map key that is neither text nor a whole number, inside a resource section.
    for key in ["1.5", "-3", "true", "[a]"] {
        let message = assert_invalid_at(
            &format!(
                "environments:\n  staging:\n    universe: 123\npasses:\n  {key}:\n    name: Bad\n"
            ),
            "passes",
        );
        assert!(
            message.contains("text or whole numbers"),
            "{key}: {message}"
        );
    }

    // Tagged YAML value.
    assert_invalid_at(
        "environments:\n  staging:\n    universe: 123\nexperience:\n  visibility: !custom private\n",
        "experience.visibility",
    );

    // Non-finite floats cannot be represented in JSON.
    assert_invalid_at(
        "environments:\n  staging:\n    universe: 123\nexperience:\n  score: .nan\n",
        "experience.score",
    );
    assert_invalid_at(
        "environments:\n  staging:\n    universe: 123\nexperience:\n  score: .inf\n",
        "experience.score",
    );

    // Invalid `branches` and `overrides`.
    assert_invalid_at(
        "environments:\n  staging:\n    universe: 123\n    branches: dev\n",
        "environments.staging.branches",
    );
    assert_invalid_at(
        "environments:\n  staging:\n    universe: 123\n    branches: [dev, 42]\n",
        "environments.staging.branches.1",
    );
    assert_invalid_at(
        "environments:\n  production:\n    universe: 123\n    overrides: [not, a, map]\n",
        "environments.production.overrides",
    );
}

#[test]
fn a_key_that_is_a_whole_number_is_read_as_its_digits() {
    // The label of a translator is a user ID. Unquoted, YAML reads it as a number.
    let project = Project::from_yaml_str(
        "environments:\n  staging:\n    universe: 123\ntranslators:\n  156: {}\n  \"789\": {}\n",
    )
    .unwrap();
    let translators = project.sections["translators"].as_object().unwrap();
    let labels: Vec<&str> = translators.keys().map(String::as_str).collect();
    assert_eq!(labels, ["156", "789"]);

    // Written back, the label is text that reads as the same label again.
    let again = Project::from_yaml_str(&project.to_yaml_string().unwrap()).unwrap();
    assert_eq!(again.sections, project.sections);

    // The same label as a number and as text is refused, not merged.
    let message = assert_invalid_at(
        "environments:\n  staging:\n    universe: 123\ntranslators:\n  156: {}\n  \"156\": {}\n",
        "translators.156",
    );
    assert!(message.contains("written twice"), "{message}");
}

#[test]
fn default_auth_and_yaml_serialization() {
    let yaml_without_auth = r#"environments:
  staging:
    universe: 1234567890
experience:
  visibility: private
"#;
    let project = Project::from_yaml_str(yaml_without_auth).unwrap();
    assert_eq!(project.auth, AuthMode::AllowCookie);

    let saved_default = project.to_yaml_string().unwrap();
    assert!(
        !saved_default.contains("auth:"),
        "default auth should be omitted:\n{saved_default}"
    );
    assert_eq!(Project::from_yaml_str(&saved_default).unwrap(), project);

    let yaml_explicit_default = r#"environments:
  staging:
    universe: 1234567890
auth: allow-cookie
"#;
    let explicit_default = Project::from_yaml_str(yaml_explicit_default).unwrap();
    assert_eq!(explicit_default.auth, AuthMode::AllowCookie);
    assert!(!explicit_default.to_yaml_string().unwrap().contains("auth:"));

    let mut key_only = project;
    key_only.auth = AuthMode::KeyOnly;
    let saved_key_only = key_only.to_yaml_string().unwrap();
    assert!(
        saved_key_only.contains("auth: key-only"),
        "non-default auth should be written:\n{saved_key_only}"
    );
    assert_eq!(Project::from_yaml_str(&saved_key_only).unwrap(), key_only);
}

#[test]
fn example_project_round_trip() {
    let original = Project::from_yaml_str(EXAMPLE_YAML).unwrap();
    let saved = original.to_yaml_string().unwrap();
    let reloaded = Project::from_yaml_str(&saved).unwrap();

    assert_eq!(reloaded, original);

    let orig_envs: Vec<&str> = original
        .environments
        .iter()
        .map(|env| env.name.as_str())
        .collect();
    let reloaded_envs: Vec<&str> = reloaded
        .environments
        .iter()
        .map(|env| env.name.as_str())
        .collect();
    assert_eq!(reloaded_envs, orig_envs);

    let orig_sections: Vec<&str> = original.sections.keys().map(String::as_str).collect();
    let reloaded_sections: Vec<&str> = reloaded.sections.keys().map(String::as_str).collect();
    assert_eq!(reloaded_sections, orig_sections);

    // Top-level order: environments, then auth, then sections in order.
    // Match keys at the start of a line: `experience:` also appears nested under an override.
    let env_pos = saved.find("environments:").unwrap();
    let auth_pos = saved
        .find(
            "
auth:",
        )
        .unwrap();
    let exp_pos = saved
        .find(
            "
experience:",
        )
        .unwrap();
    let places_pos = saved
        .find(
            "
places:",
        )
        .unwrap();
    let passes_pos = saved
        .find(
            "
passes:",
        )
        .unwrap();
    assert!(env_pos < auth_pos);
    assert!(auth_pos < exp_pos);
    assert!(exp_pos < places_pos);
    assert!(places_pos < passes_pos);
}

#[test]
fn whole_numbers_stay_integers_through_load_and_save() {
    let yaml = r#"environments:
  staging:
    universe: 1234567890
experience:
  maxPlayers: 30
  price: 0
  offset: -7
  ratio: 1.5
"#;
    let project = Project::from_yaml_str(yaml).unwrap();
    let saved = project.to_yaml_string().unwrap();
    let reloaded = Project::from_yaml_str(&saved).unwrap();

    for p in [&project, &reloaded] {
        let exp = p.sections.get("experience").unwrap();

        let max_players = get_path(exp, "maxPlayers").unwrap().as_number().unwrap();
        assert!(max_players.is_u64());
        assert_eq!(max_players.as_u64(), Some(30));

        let price = get_path(exp, "price").unwrap().as_number().unwrap();
        assert!(price.is_u64());
        assert_eq!(price.as_u64(), Some(0));

        let offset = get_path(exp, "offset").unwrap().as_number().unwrap();
        assert!(offset.is_i64());
        assert!(!offset.is_f64());
        assert_eq!(offset.as_i64(), Some(-7));

        let ratio = get_path(exp, "ratio").unwrap().as_number().unwrap();
        assert!(ratio.is_f64());
        assert_eq!(ratio.as_f64(), Some(1.5));
    }
}

#[test]
fn select_environment_explicit_known_and_unknown() {
    let project = Project::from_yaml_str(EXAMPLE_YAML).unwrap();

    // Explicit known overrides branch.
    let env = select_environment(&project, Some("production"), Some("dev"))
        .unwrap()
        .unwrap();
    assert_eq!(env.name, "production");

    // Explicit unknown returns the known environment names in file order.
    let err = select_environment(&project, Some("qa"), Some("main")).unwrap_err();
    assert_eq!(
        err,
        ProjectError::UnknownEnvironment {
            name: "qa".to_owned(),
            known: vec!["staging".to_owned(), "production".to_owned()],
        }
    );
    let rendered = err.to_string();
    assert!(rendered.contains("qa"));
    assert!(rendered.contains("staging, production"));
}

#[test]
fn select_environment_by_branch() {
    let yaml = r#"environments:
  release:
    universe: 111
    branches: [release-?]
  staging:
    universe: 222
    branches: [dev, dev/*]
  fallback:
    universe: 333
    branches: [dev/*, main]
"#;
    let project = Project::from_yaml_str(yaml).unwrap();

    // Exact match.
    let env = select_environment(&project, None, Some("dev"))
        .unwrap()
        .unwrap();
    assert_eq!(env.name, "staging");

    // `?` pattern match.
    let env = select_environment(&project, None, Some("release-1"))
        .unwrap()
        .unwrap();
    assert_eq!(env.name, "release");
    assert!(
        select_environment(&project, None, Some("release-10"))
            .unwrap()
            .is_none()
    );

    // `*` pattern match: both `staging` and `fallback` match `dev/feature/ui`; first wins.
    let env = select_environment(&project, None, Some("dev/feature/ui"))
        .unwrap()
        .unwrap();
    assert_eq!(env.name, "staging");

    // Later environment matches when earlier ones do not.
    let env = select_environment(&project, None, Some("main"))
        .unwrap()
        .unwrap();
    assert_eq!(env.name, "fallback");

    // No match returns Ok(None).
    assert!(
        select_environment(&project, None, Some("experiment"))
            .unwrap()
            .is_none()
    );

    // Neither explicit nor branch returns Ok(None).
    assert!(select_environment(&project, None, None).unwrap().is_none());
}

#[test]
fn glob_match_patterns() {
    // Literal.
    assert!(glob_match("main", "main"));
    assert!(!glob_match("main", "main2"));
    assert!(!glob_match("main", "pre-main"));

    // `*` at start, middle, and end.
    assert!(glob_match("*-rc", "v1-rc"));
    assert!(glob_match("*-rc", "-rc"));
    assert!(!glob_match("*-rc", "v1-rc2"));
    assert!(glob_match("a*z", "az"));
    assert!(glob_match("a*z", "a-middle-z"));
    assert!(glob_match("dev/*", "dev/"));
    assert!(glob_match("dev/*", "dev/a/b/c"));

    // `?` matches exactly one char.
    assert!(glob_match("v?", "v1"));
    assert!(!glob_match("v?", "v"));
    assert!(!glob_match("v?", "v12"));
    assert!(glob_match("a?c?e", "abcde"));

    // Several `*`.
    assert!(glob_match("*foo*bar*baz*", "xxfooyybarzzbazww"));
    assert!(glob_match("*foo*bar*baz*", "foobarbaz"));
    assert!(!glob_match("*foo*bar*baz*", "foobazbar"));
    assert!(glob_match("***", ""));
    assert!(glob_match("***", "anything/at/all"));

    // Pattern longer than text.
    assert!(!glob_match("abcdef", "abc"));
    assert!(!glob_match("a*b*c*d", "abc"));

    // Empty pattern and text.
    assert!(glob_match("", ""));
    assert!(!glob_match("", "a"));
    assert!(glob_match("*", ""));
    assert!(!glob_match("?", ""));

    // Non-ASCII characters.
    assert!(glob_match("café/*", "café/日本語"));
    assert!(glob_match("???", "日本語"));
    assert!(!glob_match("??", "日本語"));

    // Pathological pattern against a long string must finish without exponential blowup.
    let long_as = "a".repeat(200);
    assert!(!glob_match("*a*a*a*a*a*a*a*a*b", &long_as));
}

#[test]
fn merge_behavior() {
    // Nested maps, null removal preserving order, list replacement, new key added.
    let mut base = json!({
        "first": 1,
        "removeMe": "bye",
        "keepOrder": 2,
        "nested": {
            "a": 1,
            "b": 2,
            "drop": true
        },
        "list": [1, 2, 3],
        "mapToScalar": { "k": "v" },
        "scalarToMap": 10
    });
    let over = json!({
        "removeMe": null,
        "nested": {
            "b": 20,
            "c": 30,
            "drop": null
        },
        "list": [99],
        "mapToScalar": "replaced",
        "scalarToMap": { "now": "map" },
        "added": "fresh",
        "addedNested": { "present": true, "ignored": null }
    });

    merge(&mut base, &over);

    assert_eq!(
        base,
        json!({
            "first": 1,
            "keepOrder": 2,
            "nested": {
                "a": 1,
                "b": 20,
                "c": 30
            },
            "list": [99],
            "mapToScalar": "replaced",
            "scalarToMap": { "now": "map" },
            "added": "fresh",
            "addedNested": { "present": true }
        })
    );

    let keys: Vec<&str> = base
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(
        keys,
        [
            "first",
            "keepOrder",
            "nested",
            "list",
            "mapToScalar",
            "scalarToMap",
            "added",
            "addedNested"
        ]
    );
}

#[test]
fn resolved_sections_with_and_without_overrides() {
    let yaml = r#"environments:
  staging:
    universe: 1234567890
  production:
    universe: 2345678901
    overrides:
      experience:
        visibility: public
        socialLinks:
          discord: null
      badges:
        launch:
          name: Launch Day

experience:
  visibility: private
  devices: [desktop, mobile]
  socialLinks:
    discord:
      title: Join
    twitter:
      title: Follow
"#;
    let project = Project::from_yaml_str(yaml).unwrap();
    let original_sections = project.sections.clone();

    let staging = project.environment("staging").unwrap();
    assert_eq!(project.resolved_sections(&staging.name), original_sections);

    let production = project.environment("production").unwrap();
    let resolved = project.resolved_sections(&production.name);

    let exp = resolved.get("experience").unwrap();
    assert_eq!(get_path(exp, "visibility"), Some(&json!("public")));
    assert_eq!(
        get_path(exp, "devices"),
        Some(&json!(["desktop", "mobile"]))
    );
    assert_eq!(get_path(exp, "socialLinks.discord"), None);
    assert_eq!(
        get_path(exp, "socialLinks.twitter.title"),
        Some(&json!("Follow"))
    );
    assert_eq!(
        resolved.get("badges"),
        Some(&json!({ "launch": { "name": "Launch Day" } }))
    );

    // Original project must not have been mutated.
    assert_eq!(project.sections, original_sections);
}

#[test]
fn path_get_set_remove_and_leaves() {
    let mut doc = json!({
        "visibility": "private",
        "socialLinks": {
            "discord": {
                "title": "Join the Discord",
                "uri": "https://discord.gg/example"
            }
        },
        "emptySection": {}
    });

    // get_path
    assert_eq!(
        get_path(&doc, "socialLinks.discord.title"),
        Some(&json!("Join the Discord"))
    );
    assert_eq!(get_path(&doc, "socialLinks.discord.missing"), None);
    assert_eq!(get_path(&doc, "visibility.nested"), None);
    assert_eq!(get_path(&doc, ""), None);

    // leaves: preserves insertion order and treats empty maps as leaves.
    assert_eq!(
        leaves(&doc),
        [
            ("visibility".to_owned(), json!("private")),
            (
                "socialLinks.discord.title".to_owned(),
                json!("Join the Discord")
            ),
            (
                "socialLinks.discord.uri".to_owned(),
                json!("https://discord.gg/example")
            ),
            ("emptySection".to_owned(), json!({})),
        ]
    );
    assert!(leaves(&json!({})).is_empty());
    assert!(leaves(&json!(42)).is_empty());

    // set_path creating intermediates.
    assert!(set_path(
        &mut doc,
        "privateServers.pricing.robux",
        json!(100)
    ));
    assert_eq!(
        get_path(&doc, "privateServers.pricing.robux"),
        Some(&json!(100))
    );

    // set_path refuses to go through a non-map and changes nothing.
    let before = doc.clone();
    assert!(!set_path(&mut doc, "visibility.child.leaf", json!(1)));
    assert_eq!(doc, before);
    assert!(!set_path(
        &mut doc,
        "socialLinks.discord.title.sub",
        json!(1)
    ));
    assert_eq!(doc, before);

    // set_path refuses non-map root.
    let mut scalar = json!("hello");
    assert!(!set_path(&mut scalar, "a.b", json!(1)));
    assert_eq!(scalar, json!("hello"));

    // remove_path on missing key inside existing empty map does NOT prune it.
    assert_eq!(remove_path(&mut doc, "emptySection.missing"), None);
    assert_eq!(get_path(&doc, "emptySection"), Some(&json!({})));

    // remove_path removes leaf and prunes all maps left empty by that.
    assert_eq!(
        remove_path(&mut doc, "privateServers.pricing.robux"),
        Some(json!(100))
    );
    assert_eq!(get_path(&doc, "privateServers"), None);

    // Removing one sibling keeps the parent map.
    assert_eq!(
        remove_path(&mut doc, "socialLinks.discord.title"),
        Some(json!("Join the Discord"))
    );
    assert_eq!(
        get_path(&doc, "socialLinks.discord"),
        Some(&json!({ "uri": "https://discord.gg/example" }))
    );

    // Removing the last sibling prunes both `discord` and `socialLinks`.
    assert_eq!(
        remove_path(&mut doc, "socialLinks.discord.uri"),
        Some(json!("https://discord.gg/example"))
    );
    assert_eq!(get_path(&doc, "socialLinks"), None);

    // Remaining keys stay in their original order.
    let remaining_keys: Vec<&str> = doc
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(remaining_keys, ["visibility", "emptySection"]);

    // Sanity check empty Map helper works with leaves.
    assert!(leaves(&Value::Object(Map::new())).is_empty());
}

#[test]
fn current_branch_nonexistent_directory_returns_none() {
    let missing = Path::new("this-directory-definitely-does-not-exist-rollout-engine-test");
    assert_eq!(current_branch(missing), None);
}

/// A directory of its own under the system temporary directory, which is not inside this
/// repository, or under the target directory, which is.
fn scratch(name: &str, inside_the_repository: bool) -> std::path::PathBuf {
    let root = if inside_the_repository {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/w-engine-head-tests")
    } else {
        std::env::temp_dir().join("rollout-engine-head-tests")
    };
    let dir = root.join(format!("{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Runs git in `dir`, with an identity and git's automatic maintenance off (as `git` in the CLI's
/// `apply_tests.rs`: after a commit git may start it in the background and write a lock while the test runs).
fn git(dir: &Path, args: &[&str]) {
    let output = std::process::Command::new("git")
        .args([
            "-c",
            "user.name=rollout-test",
            "-c",
            "user.email=test@example.invalid",
            "-c",
            "maintenance.auto=false",
            "-c",
            "gc.auto=0",
        ])
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn git_head_names_the_branch() {
    let dir = scratch("branch", true);
    git(&dir, &["init", "--quiet", "--initial-branch=feature/x"]);
    assert_eq!(git_head(&dir), Head::Branch("feature/x".to_owned()));
    assert_eq!(current_branch(&dir), Some("feature/x".to_owned()));
}

#[test]
fn git_head_tells_a_detached_head_from_no_git() {
    let dir = scratch("detached", true);
    git(&dir, &["init", "--quiet", "--initial-branch=main"]);
    git(&dir, &["commit", "--quiet", "--allow-empty", "-m", "first"]);
    git(&dir, &["checkout", "--quiet", "--detach"]);
    assert_eq!(git_head(&dir), Head::Detached);
    assert_eq!(current_branch(&dir), None);

    let outside = scratch("outside", false);
    assert_eq!(git_head(&outside), Head::Unavailable);
    assert_eq!(current_branch(&outside), None);

    let missing = Path::new("this-directory-definitely-does-not-exist-rollout-engine-head");
    assert_eq!(git_head(missing), Head::Unavailable);
}

#[test]
fn selecting_by_head_errors_when_the_branch_cannot_be_known() {
    let project = Project::from_yaml_str(EXAMPLE_YAML).unwrap();

    let found = select_environment_for_head(&project, None, &Head::Branch("main".to_owned()))
        .unwrap()
        .unwrap();
    assert_eq!(found.name, "production");
    // A known branch that matches nothing is not an error.
    assert!(
        select_environment_for_head(&project, None, &Head::Branch("other".to_owned()))
            .unwrap()
            .is_none()
    );

    let detached = select_environment_for_head(&project, None, &Head::Detached).unwrap_err();
    assert_eq!(detached, ProjectError::DetachedHead);
    assert!(detached.to_string().contains("detached HEAD"));
    assert!(detached.to_string().contains("--env"));
    let no_git = select_environment_for_head(&project, None, &Head::Unavailable).unwrap_err();
    assert_eq!(no_git, ProjectError::NoGit);
    assert!(no_git.to_string().contains("not in a git repository"));
    assert!(no_git.to_string().contains("--env"));

    // An explicit name wins over any head, and an unknown one is still an error.
    for head in [Head::Detached, Head::Unavailable] {
        let found = select_environment_for_head(&project, Some("staging"), &head)
            .unwrap()
            .unwrap();
        assert_eq!(found.name, "staging");
    }
    assert!(matches!(
        select_environment_for_head(&project, Some("qa"), &Head::Detached),
        Err(ProjectError::UnknownEnvironment { .. })
    ));
}

// Finding D (third review): a label cannot be empty.

#[test]
fn an_empty_or_blank_label_is_an_error_with_its_location() {
    for (key, shown) in [("''", "\"\""), ("' '", "\" \""), ("\"\\t\"", "\"\\t\"")] {
        let text = format!(
            "environments:\n  test:\n    universe: '100'\npasses:\n  {key}:\n    name: VIP\n"
        );
        match Project::from_yaml_str(&text).unwrap_err() {
            ProjectError::Invalid { location, message } => {
                assert_eq!(location, format!("passes.{shown}"), "{key}");
                assert_eq!(message, "a label cannot be empty", "{key}");
            }
            other => panic!("{other:?}"),
        }
    }
}

#[test]
fn an_overrides_key_with_nothing_under_it_is_no_overrides() {
    for written in [
        "overrides:
",
        "overrides: null
",
        "overrides: ~
",
    ] {
        let text = format!(
            "environments:
  staging:
    universe: 200
    {written}  production:
    universe: 100
experience:
  name: A
"
        );
        let project =
            Project::from_yaml_str(&text).unwrap_or_else(|error| panic!("{written:?}: {error}"));
        let staging = project.environment("staging").unwrap();
        assert_eq!(staging.overrides, None, "{written:?}");
        // The same as when the key is left out.
        let without = Project::from_yaml_str(
            "environments:
  staging:
    universe: 200
  production:
    universe: 100
experience:
  name: A
",
        )
        .unwrap();
        assert_eq!(project, without, "{written:?}");
        assert_eq!(
            project.resolved_sections("staging"),
            without.resolved_sections("staging"),
            "{written:?}"
        );
    }
}

#[test]
fn an_overrides_key_that_is_no_map_and_no_null_is_still_refused() {
    for (written, found) in [("5", "number"), ("[]", "list"), ("hello", "string")] {
        let text = format!(
            "environments:
  staging:
    universe: 200
    overrides: {written}
"
        );
        match Project::from_yaml_str(&text).unwrap_err() {
            ProjectError::Invalid { location, message } => {
                assert_eq!(location, "environments.staging.overrides", "{written}");
                assert_eq!(
                    message,
                    format!("expected a map, found {found}"),
                    "{written}"
                );
            }
            other => panic!("{other:?}"),
        }
    }
}

#[test]
fn an_empty_label_in_an_environments_overrides_is_an_error_too() {
    let text = "environments:\n  test:\n    universe: '100'\n    overrides:\n      passes:\n        '':\n          name: VIP\n";
    match Project::from_yaml_str(text).unwrap_err() {
        ProjectError::Invalid { location, message } => {
            assert_eq!(location, "environments.test.overrides.passes.\"\"");
            assert_eq!(message, "a label cannot be empty");
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_key_deeper_than_the_labels_may_be_anything_text() {
    // A value of type `json` is the user's: its keys are not labels.
    let text = "environments:\n  test:\n    universe: '100'\nexperience:\n  socialLinks:\n    '':\n      title: x\n";
    assert!(Project::from_yaml_str(text).is_ok());
}
