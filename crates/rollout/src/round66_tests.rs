#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Round 66: the fifty-second reading's limits. An import keeps the schema line of a file whose lines end in a lone
//! CR (L1); an import for a second environment writes an override the project still loads, and an empty group is
//! refused with a message that says what to do (L2); the way-out command is quoted and carries `--project` (L4).
//! Each case runs through the command's own entry point over a `RoutedTransport`, with made-up credentials: nothing
//! here can open a connection. Nothing here has been run against Roblox.

use std::path::{Path, PathBuf};

use rbx_web::http::testing::{FakeClock, RoutedTransport};
use rbx_web::http::{HttpRequest, Method};
use rollout_state::{FileStore, State, StateStore};
use serde_json::{Value, json};

use crate::run_with_input_and_patches;

const NOW: u64 = 1_800_000_000;

const KEY: &str = "r66-placeholder-key-not-a-credential";

fn key_only(name: &str) -> Option<String> {
    (name == "ROLLOUT_API_KEY").then(|| KEY.to_owned())
}

/// A project folder of its own, removed on drop.
struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/w-b/test-scratch")
            .join(format!(
                "round66-{name}-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn write(&self, name: &str, text: &str) {
        let path = self.0.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn read(&self, name: &str) -> String {
        std::fs::read_to_string(self.0.join(name)).unwrap()
    }

    fn bind(&self, environment: &str, bindings: &[(&str, &str)]) {
        let mut state = State::new();
        for (label, id) in bindings {
            state.bind(label, id);
        }
        let store = FileStore::new(self.0.join(".rollout").join("state").join(environment));
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(store.write(&state, None)).unwrap();
    }

    fn run(&self, args: &[&str], transport: &RoutedTransport) -> Ran {
        let mut argv = vec!["rollout".to_owned()];
        argv.extend(args.iter().map(|a| (*a).to_owned()));
        argv.push("--project".to_owned());
        argv.push(self.0.to_str().unwrap().to_owned());
        let mut out = Vec::new();
        let mut err = Vec::new();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let before = transport.requests().len();
        let clock = FakeClock::new();
        clock.set_wall(NOW);
        let code = runtime.block_on(run_with_input_and_patches(
            argv,
            &key_only,
            transport.clone(),
            clock,
            &mut std::io::empty(),
            &mut out,
            &mut err,
            Some(&self.0.join("no-patches")),
            &|| NOW,
        ));
        Ran {
            code,
            out: String::from_utf8(out)
                .unwrap()
                .replace(self.0.to_str().unwrap(), "<project>"),
            err: String::from_utf8(err)
                .unwrap()
                .replace(self.0.to_str().unwrap(), "<project>"),
            requests: transport.requests()[before..].to_vec(),
        }
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/w-b/test-scratch");
        if self.0.starts_with(&base) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

struct Ran {
    code: i32,
    out: String,
    err: String,
    #[allow(dead_code)]
    requests: Vec<HttpRequest>,
}

/// What Roblox has for the config repository of each universe, and the calls an apply makes. A config with no rules
/// reads `conditionalRules: null`, as Roblox answers.
fn config_routes(live: &[(&str, Value)]) -> RoutedTransport {
    let t = RoutedTransport::new();
    for (universe, entries) in live {
        let repo = format!("configs/universes/{universe}/repositories/InExperienceConfig");
        t.route_json(
            Method::Get,
            &format!("experimentation/universes/{universe}/experiments"),
            200,
            json!({"experiments": [], "total": 0}),
        );
        t.route_json(
            Method::Get,
            &format!("{repo}/revisions"),
            200,
            json!({"revisions": [{"revisionId": "r1"}]}),
        );
        t.route_json(
            Method::Put,
            &format!("{repo}/draft:overwrite"),
            200,
            json!({"draftHash": "h"}),
        );
        t.route_json(
            Method::Post,
            &format!("{repo}/publish"),
            200,
            json!({"configVersion": 4}),
        );
        t.route_json(
            Method::Get,
            &repo,
            200,
            json!({"entries": entries, "conditionalRules": null, "metadata": {"configVersion": 3}}),
        );
    }
    t
}

fn both(entries: &Value) -> RoutedTransport {
    config_routes(&[("100", entries.clone()), ("200", entries.clone())])
}

fn plan_of(ran: &Ran) -> Value {
    serde_json::from_str(&ran.out).unwrap_or(Value::Null)
}

/// The changes a plan offers for the config, as `(property, to)`.
fn changes(ran: &Ran) -> Vec<(String, Value)> {
    plan_of(ran)["resources"]
        .as_array()
        .and_then(|all| {
            all.iter()
                .find(|r| r["address"] == "configs.InExperienceConfig")
        })
        .and_then(|config| config["changes"].as_array().cloned())
        .unwrap_or_default()
        .iter()
        .map(|change| {
            (
                change["name"].as_str().unwrap_or_default().to_owned(),
                change["to"].clone(),
            )
        })
        .collect()
}

const ENVIRONMENTS: &str =
    "environments:\n  production:\n    universe: 100\n  staging:\n    universe: 200\n";

/// A project whose staging environment has these overrides for the config, and the base of the config.
fn project(name: &str, overrides: &str, base: &str) -> Dir {
    let dir = Dir::new(name);
    dir.write(
        "rollout.yml",
        &format!(
            "{ENVIRONMENTS}    overrides:\n      configs:\n        InExperienceConfig:\n{overrides}state: local\nconfigs:\n  InExperienceConfig:\n{base}"
        ),
    );
    dir.bind(
        "staging",
        &[("configs.InExperienceConfig", "InExperienceConfig")],
    );
    dir.bind(
        "production",
        &[("configs.InExperienceConfig", "InExperienceConfig")],
    );
    dir
}

// ------------------------------------------------------------------------------------------------ L1

const SCHEMA: &str = "# yaml-language-server: $schema=./rollout.schema.json";

const SINGLE_BODY: &str = "environments:\n  production:\n    universe: 200\nstate: local\nconfigs:\n  InExperienceConfig: { entries: { a: 1 } }\n";

fn single_environment(name: &str, text: &str) -> Dir {
    let dir = Dir::new(name);
    dir.write("rollout.yml", text);
    dir.bind(
        "production",
        &[("configs.InExperienceConfig", "InExperienceConfig")],
    );
    dir
}

#[test]
fn an_import_keeps_the_schema_line_of_a_file_whose_lines_end_in_cr_alone() {
    let live = || config_routes(&[("200", json!({"a": 2}))]);
    for (name, text) in [
        (
            "cr",
            format!("{SCHEMA}\r{}", SINGLE_BODY.replace('\n', "\r")),
        ),
        (
            "cr-after-lf-line",
            format!("{SCHEMA}\n{}", SINGLE_BODY.replace('\n', "\r")),
        ),
        ("lf", format!("{SCHEMA}\n{SINGLE_BODY}")),
        (
            "crlf",
            format!("{SCHEMA}\r\n{}", SINGLE_BODY.replace('\n', "\r\n")),
        ),
    ] {
        let dir = single_environment(name, &text);
        let before = dir.run(&["plan", "--env", "production"], &live());
        assert_eq!(before.code, 0, "{name}: {}", before.err);
        let import = dir.run(&["import", "--env", "production", "--no-files"], &live());
        assert_eq!(import.code, 0, "{name}: {}\n{}", import.out, import.err);
        let written = dir.read("rollout.yml");
        assert!(
            written.starts_with(&format!("{SCHEMA}\nenvironments:\n")),
            "{name}: {written:?}"
        );
        assert_eq!(written.matches("yaml-language-server").count(), 1, "{name}");
        assert!(!written.contains('\r'), "{name}: {written:?}");
        let after = dir.run(&["plan", "--env", "production"], &live());
        assert_eq!(after.code, 0, "{name}: {}", after.err);
    }
}

#[test]
fn an_import_gives_a_file_with_cr_line_ends_and_no_schema_line_none() {
    let dir = single_environment(
        "cr-none",
        &format!("# my notes\r{}", SINGLE_BODY.replace('\n', "\r")),
    );
    let live = config_routes(&[("200", json!({"a": 2}))]);
    let import = dir.run(&["import", "--env", "production", "--no-files"], &live);
    assert_eq!(import.code, 0, "{}\n{}", import.out, import.err);
    let written = dir.read("rollout.yml");
    assert!(written.starts_with("environments:\n"), "{written:?}");
    assert!(!written.contains("yaml-language-server"), "{written:?}");
    let after = dir.run(
        &["plan", "--env", "production"],
        &config_routes(&[("200", json!({"a": 2}))]),
    );
    assert_eq!(after.code, 0, "{}", after.err);
}

#[test]
fn the_schema_line_is_the_first_line_to_the_first_cr_or_lf() {
    use crate::import::schema_line_for;
    let line = |text: &str| schema_line_for(Some(text.as_bytes()));
    let kept = format!("{SCHEMA}\n");
    assert_eq!(line(&format!("{SCHEMA}\rnext: 1\r")), kept);
    assert_eq!(line(&format!("{SCHEMA}\r\nnext: 1\r\n")), kept);
    assert_eq!(line(&format!("{SCHEMA}\nnext: 1\n")), kept);
    // A file that is one line with no line end keeps that line, and ends it.
    assert_eq!(line(SCHEMA), kept);
    // A byte-order mark is not written.
    assert_eq!(line(&format!("\u{FEFF}{SCHEMA}\rnext: 1")), kept);
    // A first line that is no schema line gives none, whatever the second is.
    assert_eq!(line(&format!("# notes\r{SCHEMA}\r")), "");
    assert_eq!(line("environments: {}\r"), "");
    // A new file gets the line `rollout init` writes.
    assert_eq!(schema_line_for(None), crate::init::SCHEMA_LINE);
}

// ------------------------------------------------------------------------------------------------ L2

const RULE: &str =
    "{ r1: { tokens: [ { type: PlaceId, values: [\"1\"] } ], overrides: { a: 9 } } }";

/// An import for staging, over a project that sets rules which staging's config does not have, leaves a project that
/// loads, whose next plan for staging has no change for the config, and production's plan is the one it was.
fn import_leaves_the_project_loading(name: &str, overrides: &str, base: &str) -> Dir {
    let dir = project(name, overrides, base);
    let live = json!({"a": 1});
    let staging_before = dir.run(&["plan", "--env", "staging", "--json"], &both(&live));
    assert_eq!(staging_before.code, 0, "{name}: {}", staging_before.err);
    assert!(
        changes(&staging_before)
            .iter()
            .any(|(property, _)| property.starts_with("conditionalRules")),
        "{name}: the project sets rules and Roblox has none: {:?}",
        changes(&staging_before)
    );
    let production_before = dir.run(&["plan", "--env", "production", "--json"], &both(&live));
    assert_eq!(
        production_before.code, 0,
        "{name}: {}",
        production_before.err
    );

    let import = dir.run(&["import", "--env", "staging", "--no-files"], &both(&live));
    assert_eq!(import.code, 0, "{name}: {}\n{}", import.out, import.err);

    let staging_after = dir.run(&["plan", "--env", "staging", "--json"], &both(&live));
    assert_eq!(
        staging_after.code,
        0,
        "{name}: the project loads: {}\n{}",
        staging_after.err,
        dir.read("rollout.yml")
    );
    assert_eq!(
        changes(&staging_after),
        Vec::<(String, Value)>::new(),
        "{name}: no change for the config\n{}",
        dir.read("rollout.yml")
    );
    let production_after = dir.run(&["plan", "--env", "production", "--json"], &both(&live));
    assert_eq!(production_after.code, 0, "{name}: {}", production_after.err);
    assert_eq!(production_after.out, production_before.out, "{name}");
    dir
}

#[test]
fn an_import_for_staging_whose_override_set_the_rules_leaves_a_project_that_loads() {
    let dir = import_leaves_the_project_loading(
        "rules-in-the-override",
        &format!(
            "          conditionalRules:\n            rules: {RULE}\n            rulesOrder: [r1]\n"
        ),
        "    entries: { a: 1 }\n    conditionalRules: { rules: {}, rulesOrder: [] }\n",
    );
    let written = dir.read("rollout.yml");
    assert!(
        written.contains("conditionalRules: null"),
        "one null for the group:\n{written}"
    );
    assert!(!written.contains("rulesOrder: null"), "{written}");
}

#[test]
fn an_import_for_staging_whose_shared_section_set_the_rules_leaves_a_project_that_loads() {
    let dir = import_leaves_the_project_loading(
        "rules-in-the-base",
        "          entries: { a: 1 }\n",
        &format!(
            "    entries: {{ a: 1 }}\n    conditionalRules: {{ rules: {RULE}, rulesOrder: [r1] }}\n"
        ),
    );
    let written = dir.read("rollout.yml");
    assert!(
        written.contains("conditionalRules: null"),
        "one null for the group:\n{written}"
    );
    // The shared section is as it was: production still has its rules.
    assert!(written.contains("rulesOrder:"), "{written}");
}

/// A person who nulls every member of a group by hand gets the same empty group, and the message says what happened.
#[test]
fn a_hand_written_override_that_nulls_every_member_of_a_group_gets_the_new_message() {
    let dir = project(
        "hand-written",
        "          conditionalRules:\n            rules: null\n            rulesOrder: null\n",
        &format!(
            "    entries: {{ a: 1 }}\n    conditionalRules: {{ rules: {RULE}, rulesOrder: [r1] }}\n"
        ),
    );
    let ran = dir.run(&["plan", "--env", "staging"], &both(&json!({"a": 1})));
    assert_eq!(ran.code, 1, "{}", ran.out);
    assert!(
        ran.err.contains(
            "`conditionalRules` sets none of its properties (`conditionalRules.rules`, `conditionalRules.rulesOrder`): an override's `null` may have taken them all away. Set one of them, or write `conditionalRules: null` to take the group away."
        ),
        "{}",
        ran.err
    );
    assert!(!ran.err.contains("unknown property"), "{}", ran.err);
    // Production, which has no override, is not affected.
    let production = dir.run(&["plan", "--env", "production"], &both(&json!({"a": 1})));
    assert_eq!(production.code, 0, "{}", production.err);
}

/// A `null` for the group, which the message names as the way out, loads and does what it says: it takes the shared
/// group away, and it is harmless where the shared section has none.
#[test]
fn a_null_for_a_group_in_an_override_loads_and_takes_the_shared_group_away() {
    let live = json!({"a": 1});
    let over = project(
        "group-null-over-a-group",
        "          conditionalRules: null\n",
        &format!(
            "    entries: {{ a: 1 }}\n    conditionalRules: {{ rules: {RULE}, rulesOrder: [r1] }}\n"
        ),
    );
    let staging = over.run(&["plan", "--env", "staging", "--json"], &both(&live));
    assert_eq!(staging.code, 0, "{}", staging.err);
    assert_eq!(changes(&staging), Vec::<(String, Value)>::new());
    // The other environment keeps the shared group, and wants its rules.
    let production = over.run(&["plan", "--env", "production", "--json"], &both(&live));
    assert_eq!(production.code, 0, "{}", production.err);
    assert!(
        changes(&production)
            .iter()
            .any(|(property, _)| property == "conditionalRules.rules"),
        "{:?}",
        changes(&production)
    );

    let none = project(
        "group-null-over-none",
        "          conditionalRules: null\n",
        "    entries: { a: 1 }\n",
    );
    let staging = none.run(&["plan", "--env", "staging", "--json"], &both(&live));
    assert_eq!(staging.code, 0, "{}", staging.err);
    assert_eq!(changes(&staging), Vec::<(String, Value)>::new());
}

/// A `json` property is not a group: a key taken away by an override's `null` leaves the property, with no entries.
#[test]
fn a_json_property_that_an_override_empties_is_not_pruned() {
    let dir = project(
        "entries-null",
        "          entries: { a: null }\n",
        "    entries: { a: 1 }\n",
    );
    let ran = dir.run(
        &["plan", "--env", "staging", "--json"],
        &both(&json!({"a": 1})),
    );
    assert_eq!(ran.code, 0, "{}", ran.err);
    assert_eq!(changes(&ran), vec![("entries".to_owned(), json!({}))]);
}

/// A second import over what the first wrote changes nothing more.
#[test]
fn a_second_import_over_the_collapsed_override_writes_nothing_more() {
    let dir = project(
        "second-import",
        "          entries: { a: 1 }\n",
        &format!(
            "    entries: {{ a: 1 }}\n    conditionalRules: {{ rules: {RULE}, rulesOrder: [r1] }}\n"
        ),
    );
    let live = json!({"a": 1});
    let first = dir.run(&["import", "--env", "staging", "--no-files"], &both(&live));
    assert_eq!(first.code, 0, "{}\n{}", first.out, first.err);
    let after_first = dir.read("rollout.yml");
    let second = dir.run(&["import", "--env", "staging", "--no-files"], &both(&live));
    assert_eq!(second.code, 0, "{}\n{}", second.out, second.err);
    assert_eq!(dir.read("rollout.yml"), after_first);
}

// ------------------------------------------------------------------------------------------------ L4

fn environment(name: &str) -> rollout_engine::Environment {
    rollout_engine::Environment {
        name: name.to_owned(),
        universe: "200".to_owned(),
        branches: Vec::new(),
        overrides: None,
    }
}

fn way_out(name: &str, project: &str) -> String {
    let error = rollout_engine::EngineError::Invalid {
        location: "assets.thing.file".to_owned(),
        message: format!(
            "refused. record it with `rollout state bind {} assets.thing 555 --file-is-current`",
            rollout_engine::THIS_ENVIRONMENT_FLAG
        ),
    };
    crate::plan::engine_message(
        &error,
        &rollout_engine::Origins::default(),
        &environment(name),
        Path::new(project),
    )
}

#[test]
fn a_plain_environment_name_is_not_quoted_and_one_with_a_space_is() {
    assert!(
        way_out("staging", ".")
            .contains("`rollout state bind --env staging assets.thing 555 --file-is-current`"),
        "{}",
        way_out("staging", ".")
    );
    assert!(
        way_out("qa.env_2-b", ".").contains("--env qa.env_2-b assets.thing"),
        "{}",
        way_out("qa.env_2-b", ".")
    );
    assert!(
        way_out("qa env", ".").contains("rollout state bind --env 'qa env' assets.thing 555"),
        "{}",
        way_out("qa env", ".")
    );
    // Anything but ASCII letters, digits, `.`, `_` and `-` is quoted, an accented letter included.
    assert!(way_out("qa$env", ".").contains("--env 'qa$env' "));
    assert!(way_out("caf\u{e9}", ".").contains("--env 'caf\u{e9}' "));
    // A single quote is written the POSIX way.
    assert!(
        way_out("it's", ".").contains(r"--env 'it'\''s' assets.thing"),
        "{}",
        way_out("it's", ".")
    );
}

#[test]
fn the_project_is_carried_when_it_was_given_and_absent_when_it_was_not() {
    let given = way_out("staging", "games/my game");
    assert!(
        given.contains(
            "rollout state bind --env staging --project 'games/my game' assets.thing 555 --file-is-current"
        ),
        "{given}"
    );
    // A path with a separator is quoted too: only letters, digits, `.`, `_` and `-` go bare.
    let plain = way_out("staging", "shop");
    assert!(
        plain.contains("--env staging --project shop assets.thing"),
        "{plain}"
    );
    let nested = way_out("staging", "games/shop");
    assert!(
        nested.contains("--env staging --project 'games/shop' assets.thing"),
        "{nested}"
    );
    let default = way_out("staging", ".");
    assert!(!default.contains("--project"), "{default}");
    assert!(!default.contains("<this environment>"), "{default}");
}

/// The command `state bind` is printed for takes `--project` as a flag, in any place among its arguments.
#[test]
fn state_bind_takes_the_project_flag_the_way_out_prints() {
    let dir = Dir::new("bind-project");
    dir.write(
        "rollout.yml",
        &format!("{ENVIRONMENTS}state: local\nconfigs:\n  InExperienceConfig: {{ entries: {{ a: 1 }} }}\n"),
    );
    let ran = dir.run(
        &[
            "state",
            "bind",
            "--env",
            "staging",
            "configs.InExperienceConfig",
            "InExperienceConfig",
        ],
        &RoutedTransport::new(),
    );
    // `Dir::run` adds `--project <dir>` after the arguments, which is where the printed command has it too.
    assert_eq!(ran.code, 0, "{}\n{}", ran.out, ran.err);
}
