//! Project fragments (`$include`) through the binary's entry point: what each command does with a
//! project that is split over files, and what it prints. The rules of finding, typing and joining
//! the files are tested in `rollout-engine` (`project/include_tests.rs`), without a folder; these
//! use folders, since reading them is what is in question. `import` is in `import_tests.rs`, which
//! has the harness for it.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};

use rbx_web::http::HttpRequest;
use rbx_web::http::testing::{FakeClock, FakeTransport};
use rollout_state::{FileStore, LockRecord, State, StateStore};
use serde_json::{Value, json};

use super::run_with_patches;

const KEY: &str = "sk-test-key-123456";
const COOKIE: &str = "_|WARNING:-DO-NOT-SHARE|_cookievalue987";

const BASE: &str = "\
environments:
  production:
    universe: 100
    branches: [no-such-branch-xyz]
  staging:
    universe: 200
    branches: [no-such-branch-abc]
state: local
";

struct Outcome {
    code: i32,
    out: String,
    err: String,
    transport: FakeTransport,
}

impl Outcome {
    fn requests(&self) -> Vec<HttpRequest> {
        self.transport.requests()
    }

    fn urls(&self) -> Vec<String> {
        self.requests().into_iter().map(|r| r.url).collect()
    }
}

/// A fresh project folder under the target directory, removed on drop.
struct Project(PathBuf);

fn base() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/w-cli/test-scratch")
}

impl Project {
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = base().join(format!(
            "include-{}-{stamp}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    /// A folder whose `rollout.yml` is the base, with `sections` after it.
    fn with(sections: &str) -> Self {
        let project = Self::new();
        project.write("rollout.yml", &format!("{BASE}{sections}"));
        project
    }

    fn write(&self, name: &str, text: &str) {
        let path = self.0.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn read(&self, name: &str) -> String {
        std::fs::read_to_string(self.0.join(name)).unwrap()
    }

    fn write_state(&self, environment: &str, bindings: &[(&str, &str)]) {
        let mut state = State::new();
        for (label, id) in bindings {
            state.bind(label, id);
        }
        let store = FileStore::new(self.0.join(".rollout").join("state").join(environment));
        runtime().block_on(store.write(&state, None)).unwrap();
    }

    /// The store of the production environment's state folder, which holds its lock.
    fn store(&self) -> FileStore {
        FileStore::new(self.0.join(".rollout").join("state").join("production"))
    }

    /// Runs `rollout <args> --project <this folder>` with credentials and these variables.
    fn run(&self, args: &[&str], transport: FakeTransport, variables: &[(&str, &str)]) -> Outcome {
        let lookup = |name: &str| -> Option<String> {
            match name {
                "ROLLOUT_API_KEY" => Some(KEY.to_owned()),
                "ROBLOSECURITY" => Some(COOKIE.to_owned()),
                other => variables
                    .iter()
                    .find(|(known, _)| *known == other)
                    .map(|(_, value)| (*value).to_owned()),
            }
        };
        self.run_with_lookup(args, transport, &lookup)
    }

    /// As [`Project::run`], with the whole environment the command reads given as a lookup, the
    /// credentials in it or not.
    fn run_with_lookup(
        &self,
        args: &[&str],
        transport: FakeTransport,
        lookup: &dyn Fn(&str) -> Option<String>,
    ) -> Outcome {
        let mut argv = vec!["rollout"];
        argv.extend_from_slice(args);
        argv.extend_from_slice(&["--project", self.0.to_str().unwrap()]);
        let mut out = Vec::new();
        let mut err = Vec::new();
        let clock = FakeClock::new();
        clock.set_wall(1_800_000_000);
        let code = runtime().block_on(run_with_patches(
            argv.into_iter().map(str::to_owned),
            lookup,
            transport.clone(),
            clock,
            &mut out,
            &mut err,
            None,
        ));
        let outcome = Outcome {
            code,
            out: String::from_utf8_lossy(&out).into_owned(),
            err: String::from_utf8_lossy(&err).into_owned(),
            transport,
        };
        for secret in [KEY, COOKIE] {
            assert!(!outcome.out.contains(secret), "credential on stdout");
            assert!(!outcome.err.contains(secret), "credential on stderr");
        }
        outcome
    }

    fn plan(&self, args: &[&str], transport: FakeTransport) -> Outcome {
        let mut argv = vec!["plan"];
        argv.extend_from_slice(args);
        self.run(&argv, transport, &[])
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        if self.0.starts_with(base()) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
}

fn cloud_body() -> Value {
    json!({
        "path": "universes/100",
        "displayName": "My Game",
        "visibility": "PRIVATE",
        "desktopEnabled": true,
        "mobileEnabled": true,
        "tabletEnabled": false,
        "consoleEnabled": false,
        "vrEnabled": false,
        "voiceChatEnabled": false
    })
}

fn pass_body(price: i64) -> Value {
    json!({
        "gamePassId": 555,
        "name": "VIP",
        "isForSale": true,
        "priceInformation": {"defaultPriceInRobux": price},
        "iconAssetId": 123
    })
}

fn one_pass_transport(price: i64) -> FakeTransport {
    let transport = FakeTransport::new();
    transport.push_json(200, pass_body(price));
    transport
}

// ---------------------------------------------------------------- plan

#[test]
fn a_pass_from_a_fragment_is_planned_exactly_as_if_it_were_written_in_rollout_yml() {
    let split = Project::with("passes:\n  vip:\n    $include: shop/vip.pass.yml\n");
    split.write("shop/vip.pass.yml", "price: 599\n");
    split.write_state("production", &[("passes.vip", "555")]);
    let inline = Project::with("passes:\n  vip:\n    price: 599\n");
    inline.write_state("production", &[("passes.vip", "555")]);

    let from_fragment = split.plan(&["--env", "production"], one_pass_transport(499));
    let from_rollout_yml = inline.plan(&["--env", "production"], one_pass_transport(499));
    assert_eq!(from_fragment.code, 0, "{}", from_fragment.err);
    assert_eq!(
        from_fragment.out,
        "rollout plan: production (universe 100)\n\n~ passes.vip\n    price: 499 \u{2192} 599\n\nPlan: 1 to update.\n"
    );
    assert_eq!(from_fragment.out, from_rollout_yml.out);
    assert_eq!(from_fragment.urls(), from_rollout_yml.urls());
    // Standard error is the same too, but for the line that says where the state is kept, which
    // names each project's own folder.
    let without_state_line = |err: &str| -> Vec<String> {
        err.lines()
            .filter(|line| !line.starts_with("state: local"))
            .map(str::to_owned)
            .collect()
    };
    assert_eq!(
        without_state_line(&from_fragment.err),
        without_state_line(&from_rollout_yml.err)
    );
}

/// The line of standard error that is the command's error: what follows `error: `. Standard error
/// begins with the line that says where state is kept.
fn error_line(err: &str) -> &str {
    err.lines()
        .find_map(|line| line.strip_prefix("error: "))
        .unwrap_or_else(|| panic!("no error line in {err:?}"))
}

#[test]
fn every_position_and_form_of_include_reaches_the_plan() {
    let project = Project::with(
        "\
experience:
  $include: game.experience.yml
places:
  start:
    $include: maps/forest/map.place.yml
passes:
  $include:
    - shop.passes.yml
    - { path: 'seasonal/*/*.pass.yml', optional: true }
badges:
  $include: badges/*/*.badge.yml
",
    );
    project.write("game.experience.yml", "voiceChat: false\n");
    project.write("maps/forest/map.place.yml", "name: Forest\n");
    project.write("shop.passes.yml", "vip:\n  name: VIP\n  price: 499\n");
    project.write("badges/a/first.badge.yml", "name: First\n");
    project.write("badges/b/second.badge.yml", "name: Second\n");
    let transport = FakeTransport::new();
    transport.push_json(200, cloud_body());
    let result = project.plan(&["--env", "production", "--json"], transport);
    assert_eq!(result.code, 0, "{}", result.err);
    let plan: Value = serde_json::from_str(&result.out).unwrap();
    let addresses: Vec<&str> = plan["resources"]
        .as_array()
        .unwrap()
        .iter()
        .map(|resource| resource["address"].as_str().unwrap())
        .collect();
    // The kinds in their order, and in a section the labels in the order of the files' paths.
    for address in [
        "places.start",
        "passes.vip",
        "badges.first",
        "badges.second",
    ] {
        assert!(addresses.contains(&address), "{address}: {addresses:?}");
    }
    let first = addresses.iter().position(|a| *a == "badges.first").unwrap();
    let second = addresses
        .iter()
        .position(|a| *a == "badges.second")
        .unwrap();
    assert!(first < second, "{addresses:?}");
    // The optional pattern found nothing, and the plan says so.
    assert_eq!(
        plan["notes"],
        json!(["seasonal/*/*.pass.yml (optional) matched no files"])
    );
}

#[test]
fn a_project_with_no_include_prints_what_it_always_did_and_reads_no_fragment_looking_file() {
    let project = Project::with("experience:\n  voiceChat: false\n");
    // Files named like fragments are nothing to a project that includes none.
    project.write("badges/a/first.badge.yml", "this: [is not\n");
    project.write("shop.passes.yml", "vip: 5\n");
    let transport = FakeTransport::new();
    transport.push_json(200, cloud_body());
    let result = project.plan(&["--env", "production", "--detailed-exitcode"], transport);
    assert_eq!(result.code, 0, "{}", result.err);
    assert_eq!(
        result.out,
        "rollout plan: production (universe 100)\n\nPlan: no changes.\n"
    );
    assert_eq!(result.requests().len(), 1);
    // And its JSON has no key that a project with no include did not have.
    let transport = FakeTransport::new();
    transport.push_json(200, cloud_body());
    let result = project.plan(&["--env", "production", "--json"], transport);
    let plan: Value = serde_json::from_str(&result.out).unwrap();
    let mut keys: Vec<&str> = plan
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        [
            "environment",
            "orders",
            "resources",
            "summary",
            "universe",
            "unsettledCreates",
            "warnings"
        ]
    );
}

#[test]
fn an_optional_include_that_finds_nothing_is_a_note_in_every_plan_and_in_apply() {
    let project =
        Project::with("badges:\n  $include:\n    path: badges/*/*.badge.yml\n    optional: true\n");
    let note = "note: badges/*/*.badge.yml (optional) matched no files\n";
    let expected =
        format!("rollout plan: production (universe 100)\n\n{note}\nPlan: no changes.\n");
    for _ in 0..2 {
        let result = project.plan(&["--env", "production"], FakeTransport::new());
        assert_eq!(result.code, 0, "{}", result.err);
        assert_eq!(result.out, expected);
        assert!(result.requests().is_empty());
    }
    // Apply prints the plan it would apply, and so says it too; with nothing to do it exits 0.
    let result = project.run(
        &["apply", "--env", "production", "--yes"],
        FakeTransport::new(),
        &[],
    );
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(result.out.contains(note), "{}", result.out);
    assert!(result.requests().is_empty());
    // In JSON it is in `notes`, in the plan and in apply's copy of it.
    let result = project.plan(&["--env", "production", "--json"], FakeTransport::new());
    let plan: Value = serde_json::from_str(&result.out).unwrap();
    assert_eq!(
        plan["notes"],
        json!(["badges/*/*.badge.yml (optional) matched no files"])
    );
    let result = project.run(
        &["apply", "--env", "production", "--yes", "--json"],
        FakeTransport::new(),
        &[],
    );
    assert_eq!(result.code, 0, "{}", result.err);
    let applied: Value = serde_json::from_str(&result.out).unwrap();
    assert_eq!(
        applied["plan"]["notes"],
        json!(["badges/*/*.badge.yml (optional) matched no files"])
    );
}

#[test]
fn a_root_and_two_fragments_print_the_note_and_the_change_in_one_plan() {
    // The shape of the live check on the sandbox: a pass whose resource is a fragment under its
    // label, and a glob of badges under a section that may find nothing.
    let project = Project::with(
        "passes:\n  vip:\n    $include: passes/vip.pass.yml\nbadges:\n  $include: { path: 'badges/*/*.badge.yml', optional: true }\n",
    );
    project.write("passes/vip.pass.yml", "price: 599\n");
    project.write_state("production", &[("passes.vip", "555")]);
    let result = project.plan(&["--env", "production"], one_pass_transport(499));
    assert_eq!(result.code, 0, "{}", result.err);
    assert_eq!(
        result.out,
        "rollout plan: production (universe 100)\n\nnote: badges/*/*.badge.yml (optional) matched no files\n\n~ passes.vip\n    price: 499 \u{2192} 599\n\nPlan: 1 to update.\n"
    );
    // With a badge file there, the note is gone: the include found something.
    project.write("badges/a/first.badge.yml", "name: First\n");
    let result = project.plan(&["--env", "production"], one_pass_transport(499));
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(!result.out.contains("note:"), "{}", result.out);
    assert!(result.out.contains("badges.first"), "{}", result.out);
    assert!(result.out.contains("~ passes.vip"), "{}", result.out);
}

#[test]
fn an_optional_include_that_finds_files_prints_no_note() {
    let project =
        Project::with("badges:\n  $include: { path: 'badges/*/*.badge.yml', optional: true }\n");
    project.write("badges/a/first.badge.yml", "name: First\n");
    let result = project.plan(&["--env", "production"], FakeTransport::new());
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(!result.out.contains("note:"), "{}", result.out);
    assert!(
        result.out.contains("+ badges.first (create)"),
        "{}",
        result.out
    );
}

#[test]
fn a_missing_fragment_a_glob_that_finds_nothing_and_a_missing_variable_stop_the_plan_before_any_request()
 {
    let missing = Project::with("passes:\n  vip:\n    $include: shop/vip.pass.yml\n");
    let result = missing.plan(&["--env", "production"], FakeTransport::new());
    assert_eq!(result.code, 1);
    assert!(result.out.is_empty(), "{}", result.out);
    assert!(result.requests().is_empty());
    // It names rollout.yml, the include and the file.
    assert!(
        result.err.starts_with("error: ") && result.err.contains("rollout.yml: invalid project: "),
        "{}",
        result.err
    );
    assert!(
        result
            .err
            .contains("passes.vip.$include: shop/vip.pass.yml: no such file"),
        "{}",
        result.err
    );

    let glob = Project::with("badges:\n  $include: badges/*/*.badge.yml\n");
    let result = glob.plan(&["--env", "production"], FakeTransport::new());
    assert_eq!(result.code, 1);
    assert!(
        result.err.contains(
            "badges.$include: badges/*/*.badge.yml matched no files; if that is all right, write it as { path: ..., optional: true }"
        ),
        "{}",
        result.err
    );
    assert!(result.requests().is_empty());

    let unset = Project::with("places:\n  start:\n    $include: maps/${MAP}/map.place.yml\n");
    unset.write("maps/forest/map.place.yml", "name: Forest\n");
    let result = unset.plan(&["--env", "production"], FakeTransport::new());
    assert_eq!(result.code, 1);
    assert!(
        result.err.contains(
            "places.start.$include: maps/${MAP}/map.place.yml: the environment variable `MAP` is not set, or is empty"
        ),
        "{}",
        result.err
    );
    assert!(result.requests().is_empty());
}

/// The eighteenth reading's third scenario: the guide's own example, with CI's matrix value written
/// `Winter` where the folder is `winter`. Round 20 knew the include missed by case alone, said so in
/// a note, and went on with no fragment: the plan removed `gold`, and `apply --yes` took it off sale.
/// It must stop, say what it would have found, and send nothing.
#[test]
fn an_optional_include_that_misses_by_case_stops_plan_and_apply_and_removes_nothing() {
    let project = Project::with(
        "passes:\n  vip:\n    price: 499\n  $include: { path: 'seasonal/${SEASON:-none}/*.pass.yml', optional: true }\n",
    );
    project.write("seasonal/winter/gold.pass.yml", "name: Gold\nprice: 999\n");
    project.write_state(
        "production",
        &[("passes.vip", "555"), ("passes.gold", "556")],
    );
    let capital = [("SEASON", "Winter")];
    for args in [
        &["plan", "--env", "production"][..],
        &["apply", "--env", "production", "--yes"],
    ] {
        let result = project.run(args, FakeTransport::new(), &capital);
        assert_eq!(result.code, 1, "{args:?}: {}{}", result.out, result.err);
        assert!(
            result.err.contains(
                "passes.$include: seasonal/${SEASON:-none}/*.pass.yml (as seasonal/Winter/*.pass.yml) matched no files; did you mean seasonal/winter/*.pass.yml?"
            ),
            "{args:?}: {}",
            result.err
        );
        assert!(!result.out.contains("remove"), "{args:?}: {}", result.out);
        assert!(
            result.requests().is_empty(),
            "{args:?}: {:?}",
            result.urls()
        );
    }
}

/// The nineteenth reading's first scenario: the same stop where the variable is inside a name that
/// is a pattern (`seasonal/${SEASON}*/*.pass.yml`, which takes `winter` and `winter-2027`, or
/// `seasonal/${SEASON}-*.pass.yml`). Round 21 gave the guess, and stopped, only at a name with no
/// pattern in it: here the include was a note, the plan removed `gold` with exit 0, and `apply --yes`
/// took it off sale.
#[test]
fn an_optional_include_that_misses_by_case_at_a_level_with_a_pattern_stops_plan_and_apply_and_removes_nothing()
 {
    for (path, bound, guess) in [
        (
            "seasonal/${SEASON}*/*.pass.yml",
            "passes.gold",
            "did you mean seasonal/winter/*.pass.yml?",
        ),
        (
            "seasonal/${SEASON}-*.pass.yml",
            "passes.winter-silver",
            "did you mean seasonal/winter-silver.pass.yml?",
        ),
    ] {
        let project = Project::with(&format!(
            "passes:\n  vip:\n    price: 499\n  $include: {{ path: '{path}', optional: true }}\n"
        ));
        project.write("seasonal/winter/gold.pass.yml", "name: Gold\nprice: 999\n");
        project.write(
            "seasonal/winter-silver.pass.yml",
            "name: Silver\nprice: 5\n",
        );
        project.write_state("production", &[("passes.vip", "555"), (bound, "556")]);
        let capital = [("SEASON", "Winter")];
        for args in [
            &["plan", "--env", "production"][..],
            &["apply", "--env", "production", "--yes"],
        ] {
            let result = project.run(args, FakeTransport::new(), &capital);
            assert_eq!(
                result.code, 1,
                "{path} {args:?}: {}{}",
                result.out, result.err
            );
            assert!(
                result.err.contains(&format!(
                    "passes.$include: {path} (as {}) matched no files; {guess}",
                    path.replace("${SEASON}", "Winter")
                )),
                "{path} {args:?}: {}",
                result.err
            );
            assert!(
                !result.out.contains("remove"),
                "{path} {args:?}: {}",
                result.out
            );
            assert!(
                result.requests().is_empty(),
                "{path} {args:?}: {:?}",
                result.urls()
            );
        }
    }
}

/// The nineteenth reading's second scenario, end to end: `SEASON` pasted into CI settings with a
/// zero-width space at its end, or a byte order mark at its start (a file saved by a Windows
/// editor). Round 21 stopped a newline or a space there; these passed, the note read like the right
/// path, and the plan removed `gold`.
#[test]
fn a_variable_with_a_format_character_stops_the_plan_and_names_the_variable_and_the_code_point_not_its_value()
 {
    let project = Project::with(
        "passes:\n  $include: { path: 'seasonal/${SEASON:-none}/*.pass.yml', optional: true }\n",
    );
    project.write("seasonal/winter/gold.pass.yml", "name: Gold\nprice: 999\n");
    project.write_state("production", &[("passes.gold", "556")]);
    for (value, wanted) in [
        ("winter\u{200B}", "a format character (U+200B) at its end"),
        ("\u{FEFF}winter", "a format character (U+FEFF) at its start"),
    ] {
        let result = project.run(
            &["plan", "--env", "production"],
            FakeTransport::new(),
            &[("SEASON", value)],
        );
        assert_eq!(result.code, 1, "{value:?}: {}{}", result.out, result.err);
        assert!(
            result.err.contains(&format!(
                "passes.$include: seasonal/${{SEASON:-none}}/*.pass.yml: the environment variable `SEASON` has {wanted}"
            )),
            "{value:?}: {}",
            result.err
        );
        // The value is not shown, and nothing was planned or sent.
        assert!(!result.err.contains("winter"), "{value:?}: {}", result.err);
        assert!(result.out.is_empty(), "{value:?}: {}", result.out);
        assert!(result.requests().is_empty(), "{value:?}");
    }
}

/// A value with a trailing line break (a secret pasted into CI settings with its newline) is not
/// trimmed and not used: the include would find nothing, and `optional` would plan the removal.
#[test]
fn a_variable_with_a_trailing_line_break_stops_the_plan_and_names_the_variable_not_its_value() {
    let project = Project::with(
        "passes:\n  $include: { path: 'seasonal/${SEASON:-none}/*.pass.yml', optional: true }\n",
    );
    project.write("seasonal/winter/gold.pass.yml", "name: Gold\nprice: 999\n");
    let result = project.run(
        &["plan", "--env", "production"],
        FakeTransport::new(),
        &[("SEASON", "winter\n")],
    );
    assert_eq!(result.code, 1, "{}{}", result.out, result.err);
    assert!(
        result.err.contains(
            "passes.$include: seasonal/${SEASON:-none}/*.pass.yml: the environment variable `SEASON` has a line break at its end"
        ),
        "{}",
        result.err
    );
    assert!(!result.err.contains("winter"), "{}", result.err);
    assert!(result.requests().is_empty());
}

#[test]
fn a_variable_from_the_environment_picks_the_file_and_a_default_is_used_when_it_is_not_set() {
    let project =
        Project::with("experience:\n  $include: maps/${MAP:-forest}/game.experience.yml\n");
    project.write("maps/forest/game.experience.yml", "voiceChat: false\n");
    project.write("maps/desert/game.experience.yml", "voiceChat: true\n");
    let plan = |variables: &[(&str, &str)]| {
        let transport = FakeTransport::new();
        transport.push_json(200, cloud_body());
        project.run(&["plan", "--env", "production"], transport, variables)
    };
    // The default: forest, which is what Roblox has.
    let result = plan(&[]);
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(
        result.out.ends_with("Plan: no changes.\n"),
        "{}",
        result.out
    );
    // The environment: desert, which changes the voiceChat setting.
    let result = plan(&[("MAP", "desert")]);
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(
        result.out.contains("voiceChat: false \u{2192} true"),
        "{}",
        result.out
    );
    // The project's own text is as written: nothing in the folder changed.
    assert!(
        project
            .read("rollout.yml")
            .contains("maps/${MAP:-forest}/game.experience.yml")
    );
}

#[test]
fn a_file_property_in_a_fragment_is_found_from_the_fragments_folder_and_planned_from_the_project() {
    let project = Project::with("passes:\n  vip:\n    $include: passes/vip.pass.yml\n");
    project.write(
        "passes/vip.pass.yml",
        "name: VIP\nprice: 499\nicon: vip.png\n",
    );
    project.write("passes/vip.png", "not really a png");
    let result = project.plan(&["--env", "production"], FakeTransport::new());
    assert_eq!(result.code, 0, "{}", result.err);
    assert_eq!(
        result.out,
        "rollout plan: production (universe 100)\n\n+ passes.vip (create)\n    name: VIP\n    price: 499\n    icon: passes/vip.png  (not uploaded by rollout yet)\n\nPlan: 1 to create.\n"
    );
    // A file that is not where the fragment says, but where the project folder would look, is
    // not found: the path is the fragment's own.
    let elsewhere = Project::with("passes:\n  vip:\n    $include: passes/vip.pass.yml\n");
    elsewhere.write(
        "passes/vip.pass.yml",
        "name: VIP\nprice: 499\nicon: vip.png\n",
    );
    elsewhere.write("vip.png", "in the project folder");
    let result = elsewhere.plan(&["--env", "production"], FakeTransport::new());
    assert_eq!(result.code, 1);
    assert!(result.err.contains("passes"), "{}", result.err);
    assert!(result.err.contains("vip.png"), "{}", result.err);
}

#[test]
fn a_path_in_rollout_yml_stays_relative_to_the_project_folder() {
    let project = Project::with(
        "passes:\n  inline:\n    name: Inline\n    price: 1\n    icon: art/inline.png\n  vip:\n    $include: passes/vip.pass.yml\n",
    );
    project.write(
        "passes/vip.pass.yml",
        "name: VIP\nprice: 499\nicon: vip.png\n",
    );
    project.write("passes/vip.png", "a");
    project.write("art/inline.png", "b");
    let result = project.plan(&["--env", "production"], FakeTransport::new());
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(
        result.out.contains("icon: art/inline.png"),
        "{}",
        result.out
    );
    assert!(
        result.out.contains("icon: passes/vip.png"),
        "{}",
        result.out
    );
}

#[test]
fn overrides_apply_to_a_resource_from_a_fragment_by_its_address() {
    let text = "\
environments:
  production:
    universe: 100
    overrides:
      experience:
        voiceChat: false
  staging:
    universe: 200
state: local
experience:
  $include: game.experience.yml
";
    let project = Project::new();
    project.write("rollout.yml", text);
    project.write("game.experience.yml", "voiceChat: true\n");
    // Production's override puts it back to what Roblox has: nothing to change.
    let transport = FakeTransport::new();
    transport.push_json(200, cloud_body());
    let production = project.plan(&["--env", "production", "--detailed-exitcode"], transport);
    assert_eq!(production.code, 0, "{}", production.err);
    assert!(
        production.out.ends_with("Plan: no changes.\n"),
        "{}",
        production.out
    );
    // Staging has none, so the fragment's own value is planned.
    let transport = FakeTransport::new();
    transport.push_json(200, cloud_body());
    let staging = project.plan(&["--env", "staging", "--detailed-exitcode"], transport);
    assert_eq!(staging.code, 2, "{}", staging.err);
    assert!(
        staging.out.contains("voiceChat: false \u{2192} true"),
        "{}",
        staging.out
    );
}

// --------------------------------------------------- errors that name the fragment

#[test]
fn an_unknown_property_in_a_fragment_names_the_address_and_the_fragment() {
    let project = Project::with("passes:\n  $include: shop.passes.yml\n");
    project.write("shop.passes.yml", "vip:\n  pric: 5\n");
    let result = project.plan(&["--env", "production"], FakeTransport::new());
    assert_eq!(result.code, 1);
    assert_eq!(
        error_line(&result.err),
        "passes.vip.pric (from shop.passes.yml): unknown property; did you mean `price`?"
    );
    assert!(result.out.is_empty());
    assert!(result.requests().is_empty());
}

#[test]
fn a_value_of_the_wrong_type_in_a_fragment_names_the_fragment_in_its_folder() {
    let project = Project::with("passes:\n  vip:\n    $include: shop/vip.pass.yml\n");
    project.write("shop/vip.pass.yml", "price: abc\n");
    let result = project.plan(&["--env", "production"], FakeTransport::new());
    assert_eq!(result.code, 1);
    assert!(
        error_line(&result.err).starts_with("passes.vip.price (from shop/vip.pass.yml): "),
        "{}",
        result.err
    );
    assert!(result.requests().is_empty());
}

#[test]
fn a_read_only_property_set_in_a_fragment_names_the_fragment() {
    let project = Project::with("experience:\n  $include: game.experience.yml\n");
    project.write("game.experience.yml", "name: Renamed\n");
    let result = project.plan(&["--env", "production"], FakeTransport::new());
    assert_eq!(result.code, 1);
    assert!(
        error_line(&result.err).starts_with(
            "experience.name (from game.experience.yml): rollout cannot write this property: it is read-only"
        ),
        "{}",
        result.err
    );
}

#[test]
fn apply_names_the_fragment_too() {
    let project = Project::with("passes:\n  $include: shop.passes.yml\n");
    project.write("shop.passes.yml", "vip:\n  pric: 5\n");
    let result = project.run(
        &["apply", "--env", "production", "--yes"],
        FakeTransport::new(),
        &[],
    );
    assert_eq!(result.code, 1);
    assert!(
        result.err.contains(
            "error: passes.vip.pric (from shop.passes.yml): unknown property; did you mean `price`?"
        ),
        "{}",
        result.err
    );
    assert!(result.requests().is_empty());
}

#[test]
fn an_error_about_a_value_written_in_rollout_yml_names_no_fragment() {
    // A neighbour of a resource from a fragment, written in rollout.yml itself.
    let project =
        Project::with("passes:\n  vip:\n    $include: vip.pass.yml\n  gold:\n    pric: 1\n");
    project.write("vip.pass.yml", "price: 1\n");
    let result = project.plan(&["--env", "production"], FakeTransport::new());
    assert_eq!(result.code, 1);
    assert!(
        error_line(&result.err).starts_with("passes.gold.pric: unknown property"),
        "{}",
        result.err
    );
    assert!(!result.err.contains("(from"), "{}", result.err);
}

#[test]
fn an_error_about_a_value_an_override_set_names_the_overrides_and_no_fragment() {
    let text = "\
environments:
  production:
    universe: 100
    overrides:
      passes:
        vip:
          pric: 1
state: local
passes:
  vip:
    $include: vip.pass.yml
";
    let project = Project::new();
    project.write("rollout.yml", text);
    project.write("vip.pass.yml", "price: 1\n");
    let result = project.plan(&["--env", "production"], FakeTransport::new());
    assert_eq!(result.code, 1);
    assert!(
        error_line(&result.err).starts_with(
            "passes.vip.pric (under environments.production.overrides): unknown property"
        ),
        "{}",
        result.err
    );
    assert!(!result.err.contains("(from"), "{}", result.err);
}

#[test]
fn a_fragment_that_is_not_yaml_a_label_in_two_files_and_a_wrong_type_say_where() {
    let broken = Project::with("passes:\n  $include: shop.passes.yml\n");
    broken.write("shop.passes.yml", "vip: [1, 2\n");
    let result = broken.plan(&["--env", "production"], FakeTransport::new());
    assert_eq!(result.code, 1);
    assert!(
        result
            .err
            .contains("passes.$include: shop.passes.yml: invalid YAML"),
        "{}",
        result.err
    );

    let twice = Project::with("passes:\n  vip:\n    price: 1\n  $include: shop.passes.yml\n");
    twice.write("shop.passes.yml", "vip:\n  price: 2\n");
    let result = twice.plan(&["--env", "production"], FakeTransport::new());
    assert_eq!(result.code, 1);
    assert!(
        result.err.contains(
            "passes.vip: this label is defined in rollout.yml and in shop.passes.yml; a label is defined in one file"
        ),
        "{}",
        result.err
    );

    let wrong = Project::with("passes:\n  $include: map.place.yml\n");
    wrong.write("map.place.yml", "name: Forest\n");
    let result = wrong.plan(&["--env", "production"], FakeTransport::new());
    assert_eq!(result.code, 1);
    assert!(
        result
            .err
            .contains("map.place.yml: it is a `place` fragment, and `passes` takes"),
        "{}",
        result.err
    );
}

#[test]
fn an_include_where_it_is_not_allowed_is_an_error_from_the_file_the_command_reads() {
    for (text, wanted) in [
        (
            format!("{BASE}$include: more.yml\n"),
            "$include: `$include` is not allowed at the top of the file",
        ),
        (
            "environments:\n  production:\n    universe: 100\n    overrides:\n      passes:\n        $include: a.passes.yml\nstate: local\n"
                .to_owned(),
            "environments.production.overrides.passes.$include: `$include` is not allowed in overrides",
        ),
        (
            "environments:\n  production:\n    universe: 100\n    overrides:\n      passes:\n        vip:\n          $include: vip.pass.yml\nstate: local\n"
                .to_owned(),
            "environments.production.overrides.passes.vip.$include: `$include` is not allowed in overrides",
        ),
    ] {
        let project = Project::new();
        project.write("rollout.yml", &text);
        let result = project.plan(&["--env", "production"], FakeTransport::new());
        assert_eq!(result.code, 1, "{text}");
        assert!(result.err.contains("rollout.yml: invalid project: "), "{}", result.err);
        assert!(result.err.contains(wanted), "{}", result.err);
        assert!(result.requests().is_empty());
    }
}

#[test]
fn a_key_named_include_under_a_property_is_checked_as_a_property_and_is_no_include() {
    // Deeper than a label it is not where an include goes: the plan names it as it names any key
    // the resource does not have, and not as an include that is out of place.
    let project = Project::with("passes:\n  vip:\n    socialLinks:\n      $include: x.yml\n");
    let result = project.plan(&["--env", "production"], FakeTransport::new());
    assert_eq!(result.code, 1, "{}", result.out);
    assert!(
        error_line(&result.err).starts_with("passes.vip.socialLinks"),
        "{}",
        result.err
    );
    assert!(result.err.contains("unknown property"), "{}", result.err);
    assert!(!result.err.contains("not allowed here"), "{}", result.err);
    assert!(result.requests().is_empty());
}

#[test]
fn a_config_whose_entries_hold_a_key_named_include_is_a_project_with_no_include() {
    // A config's entries are a whole value whose keys are the person's. Every command that reads the
    // project resolved used to stop at this key, as at an include that is out of place.
    let project = Project::with(
        "configs:\n  InExperienceConfig:\n    entries:\n      $include: some value\n",
    );
    project.write_state(
        "production",
        &[("configs.InExperienceConfig", "InExperienceConfig")],
    );
    let result = project.run(
        &["outputs", "--env", "production"],
        FakeTransport::new(),
        &[],
    );
    assert_eq!(result.code, 0, "{}", result.err);
    assert_eq!(
        serde_json::from_str::<Value>(&result.out).unwrap(),
        json!({"configs": {"InExperienceConfig": "InExperienceConfig"}})
    );
    let result = project.run(
        &["doctor", "--env", "production", "--offline", "--json"],
        FakeTransport::new(),
        &[],
    );
    assert!(!result.err.contains("$include"), "{}", result.err);
}

// ------------------------------------------- what a folder holds that cannot be examined

/// A link at `link` to the folder `target`: a junction on Windows, which needs no privilege, and a
/// symlink elsewhere.
#[cfg(windows)]
fn link_to_folder(link: &Path, target: &Path) {
    // `mklink` takes `/` for a switch, and the scratch folder has `../..` in its path.
    let windows = |path: &Path| path.to_string_lossy().replace('/', "\\");
    let status = std::process::Command::new("cmd")
        .arg("/C")
        .arg("mklink")
        .arg("/J")
        .arg(windows(link))
        .arg(windows(target))
        .stdout(std::process::Stdio::null())
        .status()
        .unwrap();
    assert!(status.success(), "mklink /J failed");
}

#[cfg(unix)]
fn link_to_folder(link: &Path, target: &Path) {
    std::os::unix::fs::symlink(target, link).unwrap();
}

/// The seventeenth reading's end-to-end case: `shop/extra` is a link to `shared/`, which holds the
/// pass `gold`. The folder it points to is renamed (a sparse checkout leaves it out as well), the
/// pattern found `vip` alone, `gold` read as taken out of the project, and `apply --yes` took the
/// pass off sale. It must stop instead, and send nothing.
#[cfg(any(windows, unix))]
#[test]
fn a_link_whose_target_is_gone_stops_plan_and_apply_and_nothing_behind_it_is_removed() {
    let project = Project::with("passes:\n  $include: shop/*/*.pass.yml\n");
    project.write("shop/main/vip.pass.yml", "name: VIP\nprice: 499\n");
    project.write("shared/gold.pass.yml", "name: Gold\nprice: 999\n");
    link_to_folder(
        &project.0.join("shop").join("extra"),
        &project.0.join("shared"),
    );
    project.write_state(
        "production",
        &[("passes.vip", "555"), ("passes.gold", "556")],
    );
    std::fs::rename(project.0.join("shared"), project.0.join("shared-renamed")).unwrap();
    for args in [
        &["plan", "--env", "production"][..],
        &["apply", "--env", "production", "--yes"],
    ] {
        let result = project.run(args, FakeTransport::new(), &[]);
        assert_eq!(result.code, 1, "{args:?}: {}", result.out);
        assert!(
            result.err.contains(
                "passes.$include: shop/*/*.pass.yml: cannot read the folder shop: shop/extra "
            ),
            "{args:?}: {}",
            result.err
        );
        assert!(
            result.err.contains("taken out of the project"),
            "{args:?}: {}",
            result.err
        );
        assert!(result.out.is_empty(), "{args:?}: {}", result.out);
        // Nothing was asked of Roblox, so nothing was removed.
        assert!(
            result.requests().is_empty(),
            "{args:?}: {:?}",
            result.urls()
        );
    }
}

/// The eighteenth reading's fifth case, through a command: an include's variable is in `.env`, and
/// the shell has a variable of the same name in another case. On Windows `dotenvy::dotenv()` took
/// that for the same variable and did not set `.env`'s, and the exact lookup found neither, so the
/// include read its default there and nowhere else. The shell's variable is another name; `.env`'s
/// is read, and a variable the shell has by the exact name still wins over it.
#[test]
fn an_include_reads_dot_envs_variable_when_the_shell_has_the_name_in_another_case() {
    let project = Project::with("passes:\n  $include: seasonal/${SEASON}/*.pass.yml\n");
    project.write("seasonal/winter/gold.pass.yml", "name: Gold\nprice: 999\n");
    project.write_state("production", &[("passes.gold", "556")]);
    let dot_env = crate::DotEnv::parse(b"SEASON=winter\n");
    let outputs = |shell: &[(&str, &str)]| {
        let process: Vec<(std::ffi::OsString, std::ffi::OsString)> = shell
            .iter()
            .map(|(name, value)| ((*name).into(), (*value).into()))
            .collect();
        let lookup = |name: &str| dot_env.variable_over(process.clone(), name);
        project.run_with_lookup(
            &["outputs", "--env", "production"],
            FakeTransport::new(),
            &lookup,
        )
    };
    // Nothing in the shell: `.env`'s `SEASON` is the season.
    let result = outputs(&[]);
    assert_eq!(result.code, 0, "{}", result.err);
    // A stale `season` in the shell is not `SEASON`, whatever the system does with case.
    let result = outputs(&[("season", "summer")]);
    assert_eq!(result.code, 0, "{}", result.err);
    // The shell's own `SEASON` wins over `.env`'s, by that name: there is no folder for summer.
    let result = outputs(&[("SEASON", "summer")]);
    assert_eq!(result.code, 1, "{}", result.out);
    assert!(
        result.err.contains(
            "seasonal/${SEASON}/*.pass.yml (as seasonal/summer/*.pass.yml) matched no files"
        ),
        "{}",
        result.err
    );
}

/// A link at `link` that cannot be followed: a link to a folder that is then removed. What a sparse
/// checkout, a cleaned build tree or an editor's lock file (`.#rollout.yml`) leaves.
#[cfg(any(windows, unix))]
fn dangling_link(link: &Path) {
    let name = link.file_name().unwrap().to_string_lossy().into_owned();
    let target = link.with_file_name(format!("{name}-target"));
    std::fs::create_dir_all(&target).unwrap();
    link_to_folder(link, &target);
    std::fs::remove_dir(&target).unwrap();
}

/// The eighteenth reading's fourth case: `vip` takes its resource from `vip.pass.yml` beside
/// `rollout.yml`, as a project that resolved before. Then an editor's lock file appears there (a link
/// that never resolves, for as long as the buffer has unsaved edits). No path names it and no `*`
/// could match it, yet `plan`, `outputs` and `state unlock --force` all stopped.
#[cfg(any(windows, unix))]
#[test]
fn a_link_that_cannot_be_followed_beside_rollout_yml_stops_no_command_whose_paths_could_not_reach_it()
 {
    let project = Project::with("passes:\n  vip:\n    $include: vip.pass.yml\n");
    project.write("vip.pass.yml", "price: 599\n");
    project.write_state("production", &[("passes.vip", "555")]);
    dangling_link(&project.0.join(".#rollout.yml"));

    let plan = project.plan(&["--env", "production"], one_pass_transport(499));
    assert_eq!(plan.code, 0, "{}", plan.err);
    assert!(plan.out.contains("~ passes.vip"), "{}", plan.out);
    let outputs = project.run(
        &["outputs", "--env", "production"],
        FakeTransport::new(),
        &[],
    );
    assert_eq!(outputs.code, 0, "{}", outputs.err);
    assert_eq!(
        serde_json::from_str::<Value>(&outputs.out).unwrap(),
        json!({"passes": {"vip": "555"}})
    );
    let unlock = project.run(
        &["state", "unlock", "--env", "production", "--force"],
        FakeTransport::new(),
        &[],
    );
    assert_eq!(unlock.code, 0, "{}", unlock.err);
}

/// A project whose fragments do not resolve, as a folder that was renamed leaves it: the include
/// finds nothing. It stops everything that reads the sections; the `state` commands that need no
/// label read the environments, which are `rollout.yml`'s own, and so a project in that state can
/// still be unlocked, looked at and rolled back.
#[test]
fn the_state_commands_that_name_no_label_do_not_resolve_the_fragments() {
    let project = Project::with("passes:\n  $include: shop/*.pass.yml\n");
    let store = project.store();
    let lock = LockRecord {
        owner: "ci-runner".to_owned(),
        acquired_at: 1_799_999_000,
        expires_at: 1_800_003_000,
        note: Some("apply".to_owned()),
    };
    runtime().block_on(store.create_lock(&lock)).unwrap();
    project.write_state("production", &[("passes.vip", "555")]);
    let include_error = "passes.$include: shop/*.pass.yml matched no files";

    // The one that matters: a job that died holding the lock, in a project that does not resolve.
    let unlock = project.run(
        &["state", "unlock", "--env", "production", "--force"],
        FakeTransport::new(),
        &[],
    );
    assert_eq!(unlock.code, 0, "{}", unlock.err);
    assert!(
        unlock.out.contains("removed lock on production"),
        "{}",
        unlock.out
    );
    assert_eq!(runtime().block_on(store.read_lock()).unwrap(), None);

    let show = project.run(
        &["state", "show", "--env", "production"],
        FakeTransport::new(),
        &[],
    );
    assert_eq!(show.code, 0, "{}", show.err);
    assert!(show.out.contains("passes.vip"), "{}", show.out);
    let history = project.run(
        &["state", "history", "--env", "production"],
        FakeTransport::new(),
        &[],
    );
    assert_eq!(history.code, 0, "{}", history.err);
    // Rollback, push and pull get as far as what they are for, and none of them is stopped by the
    // fragments: each says what is wrong with its own request. The rollback has no such revision;
    // the push has local state to copy and reaches the data store, where the transport has no
    // answer for it.
    for (args, said) in [
        (
            &[
                "state",
                "rollback",
                "no-such-revision",
                "--env",
                "production",
            ][..],
            "there is no revision no-such-revision for production",
        ),
        (
            &["state", "push", "--env", "production"][..],
            "state storage I/O error",
        ),
    ] {
        let result = project.run(args, FakeTransport::new(), &[]);
        assert_eq!(result.code, 1, "{args:?}: {}", result.out);
        assert!(result.err.contains(said), "{args:?}: {}", result.err);
        assert!(
            !result.err.contains(include_error),
            "{args:?}: {}",
            result.err
        );
    }
    let pull = project.run(
        &["state", "pull", "--env", "production"],
        FakeTransport::new(),
        &[],
    );
    assert!(!pull.err.contains(include_error), "{}", pull.err);
    assert!(!pull.err.contains("$include"), "{}", pull.err);

    // The commands that name a label read the project as `plan` does, and stop at the same place.
    for args in [
        &["state", "bind", "passes.vip", "555", "--env", "production"][..],
        &["state", "unbind", "passes.vip", "--env", "production"],
        &[
            "state",
            "mv",
            "passes.vip",
            "passes.vip2",
            "--env",
            "production",
        ],
    ] {
        let result = project.run(args, FakeTransport::new(), &[]);
        assert_eq!(result.code, 1, "{args:?}: {}", result.out);
        assert!(
            result.err.contains(include_error),
            "{args:?}: {}",
            result.err
        );
    }
    // So do `outputs` and `plan`.
    for args in [
        &["outputs", "--env", "production"][..],
        &["plan", "--env", "production"],
    ] {
        let result = project.run(args, FakeTransport::new(), &[]);
        assert_eq!(result.code, 1, "{args:?}: {}", result.out);
        assert!(
            result.err.contains(include_error),
            "{args:?}: {}",
            result.err
        );
    }
}

// ------------------------------------------------------- every other command

#[test]
fn doctor_reads_the_project_with_its_fragments_in_and_says_what_an_inline_project_says() {
    let split = Project::with("experience:\n  $include: game.experience.yml\n");
    split.write(
        "game.experience.yml",
        "voiceChat: false\ngenre: adventure\n",
    );
    let inline = Project::with("experience:\n  voiceChat: false\n  genre: adventure\n");
    let args = ["doctor", "--env", "production", "--offline", "--json"];
    let from_fragment = split.run(&args, FakeTransport::new(), &[]);
    let from_rollout_yml = inline.run(&args, FakeTransport::new(), &[]);
    assert_eq!(
        from_fragment.code, from_rollout_yml.code,
        "{}",
        from_fragment.err
    );
    assert_eq!(from_fragment.out, from_rollout_yml.out);
    // Genre is a cookie-only write, and it is in the fragment: doctor sees it.
    let report: Value = serde_json::from_str(&from_fragment.out).unwrap();
    assert!(
        !report["cookieWrites"].as_array().unwrap().is_empty(),
        "{report}"
    );
    // A project that does not resolve is an error from doctor too.
    let unset = Project::with("experience:\n  $include: ${WHERE}/game.experience.yml\n");
    let result = unset.run(&args, FakeTransport::new(), &[]);
    assert_eq!(result.code, 1);
    assert!(result.err.contains("`WHERE`"), "{}", result.err);
    let result = unset.run(&args, FakeTransport::new(), &[("WHERE", "elsewhere")]);
    assert_eq!(result.code, 1);
    assert!(
        result
            .err
            .contains("(as elsewhere/game.experience.yml): no such file"),
        "{}",
        result.err
    );
}

#[test]
fn check_with_a_project_reads_the_items_a_fragment_names() {
    // A config repository is named by the project: the label is its name.
    let split = Project::with("configs:\n  $include: configs/*.config.yml\n");
    split.write(
        "configs/InExperienceConfig.config.yml",
        "entries: { enabled: true }\n",
    );
    let inline = Project::with("configs:\n  InExperienceConfig:\n    entries: { enabled: true }\n");
    let args = ["check", "--env", "production", "--kind", "config", "--json"];
    let from_fragment = split.run(&args, FakeTransport::new(), &[]);
    let from_rollout_yml = inline.run(&args, FakeTransport::new(), &[]);
    assert_eq!(
        from_fragment.code, from_rollout_yml.code,
        "{}",
        from_fragment.err
    );
    let urls = from_fragment.urls();
    assert!(
        urls.iter().any(|url| url.contains("InExperienceConfig")),
        "{urls:?}"
    );
    assert_eq!(urls, from_rollout_yml.urls());
    // An unresolved project is an error, not a check of less.
    let missing = Project::with("configs:\n  $include: configs/*.config.yml\n");
    let result = missing.run(&args, FakeTransport::new(), &[]);
    assert_eq!(result.code, 1);
    assert!(result.err.contains("configs.$include"), "{}", result.err);
    assert!(result.err.contains("matched no files"), "{}", result.err);
    assert!(result.requests().is_empty());
    // Without --project nothing of the sections is read, and nothing is resolved.
}

#[test]
fn outputs_and_the_state_commands_that_name_a_label_read_the_project_resolved_too() {
    let project = Project::with("passes:\n  $include: ${WHERE}/shop.passes.yml\n");
    project.write("here/shop.passes.yml", "vip:\n  price: 1\n");
    project.write_state("production", &[("passes.vip", "555")]);
    for args in [
        &["outputs", "--env", "production"][..],
        &["state", "bind", "passes.gold", "556", "--env", "production"],
        &["state", "unbind", "passes.vip", "--env", "production"],
        &[
            "state",
            "mv",
            "passes.vip",
            "passes.vip2",
            "--env",
            "production",
        ],
    ] {
        // Not resolved: the variable is not set.
        let result = project.run(args, FakeTransport::new(), &[]);
        assert_eq!(result.code, 1, "{args:?}: {}", result.out);
        assert!(result.err.contains("`WHERE`"), "{args:?}: {}", result.err);
        // Not resolved: the file is not there.
        let result = project.run(args, FakeTransport::new(), &[("WHERE", "there")]);
        assert_eq!(result.code, 1, "{args:?}: {}", result.out);
        assert!(
            result
                .err
                .contains("(as there/shop.passes.yml): no such file"),
            "{args:?}: {}",
            result.err
        );
        assert!(result.requests().is_empty());
    }
    // Resolved: they work as for any project.
    let result = project.run(
        &["outputs", "--env", "production"],
        FakeTransport::new(),
        &[("WHERE", "here")],
    );
    assert_eq!(result.code, 0, "{}", result.err);
    assert_eq!(
        serde_json::from_str::<Value>(&result.out).unwrap(),
        json!({"passes": {"vip": "555"}})
    );
    let result = project.run(
        &["state", "bind", "passes.gold", "556", "--env", "production"],
        FakeTransport::new(),
        &[("WHERE", "here")],
    );
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(
        result.out.contains("Bound passes.gold to 556"),
        "{}",
        result.out
    );
}

#[test]
fn a_project_with_no_include_has_outputs_and_state_read_no_definition() {
    // The overlays of a project are loaded for `outputs`, and for the `state` commands that take a
    // label, only to resolve fragments (the other `state` commands resolve nothing). With none, a
    // patch file that cannot be read is not noticed by `outputs`, as it never was.
    let project = Project::with("passes:\n  vip:\n    price: 1\n");
    project.write("patches/broken.yml", "this: [is not\n");
    project.write_state("production", &[("passes.vip", "555")]);
    let result = project.run(
        &["outputs", "--env", "production"],
        FakeTransport::new(),
        &[],
    );
    assert_eq!(result.code, 0, "{}", result.err);
    // With an include, the definitions are needed, and the broken patch is an error as it is for
    // `plan`.
    let split = Project::with("passes:\n  $include: shop.passes.yml\n");
    split.write("shop.passes.yml", "vip:\n  price: 1\n");
    split.write("patches/broken.yml", "this: [is not\n");
    let result = split.run(
        &["outputs", "--env", "production"],
        FakeTransport::new(),
        &[],
    );
    assert_eq!(result.code, 1, "{}", result.out);
}

// ------------------------------------------------------------------- `$json`, in every command

const CONFIG_INLINE: &str =
    "configs:\n  InExperienceConfig:\n    entries: { enabled: true, nested: [1, 2.5, null] }\n";
const CONFIG_FROM_FILE: &str =
    "configs:\n  InExperienceConfig:\n    entries: { $json: configs/entries.json }\n";
const ENTRIES: &str = "{\"enabled\": true, \"nested\": [1, 2.5, null]}\n";

#[test]
fn doctor_check_and_outputs_read_a_json_file_as_the_value_written_inline() {
    let split = Project::with(CONFIG_FROM_FILE);
    split.write("configs/entries.json", ENTRIES);
    split.write_state(
        "production",
        &[("configs.InExperienceConfig", "InExperienceConfig")],
    );
    let inline = Project::with(CONFIG_INLINE);
    inline.write_state(
        "production",
        &[("configs.InExperienceConfig", "InExperienceConfig")],
    );

    let doctor = ["doctor", "--env", "production", "--offline", "--json"];
    let from_file = split.run(&doctor, FakeTransport::new(), &[]);
    let from_yml = inline.run(&doctor, FakeTransport::new(), &[]);
    assert_eq!(from_file.code, from_yml.code, "{}", from_file.err);
    assert_eq!(from_file.out, from_yml.out);

    let check = ["check", "--env", "production", "--kind", "config", "--json"];
    let from_file = split.run(&check, FakeTransport::new(), &[]);
    let from_yml = inline.run(&check, FakeTransport::new(), &[]);
    assert_eq!(from_file.code, from_yml.code, "{}", from_file.err);
    assert!(
        from_file
            .urls()
            .iter()
            .any(|url| url.contains("InExperienceConfig")),
        "{:?}",
        from_file.urls()
    );
    assert_eq!(from_file.urls(), from_yml.urls());

    let outputs = ["outputs", "--env", "production"];
    let from_file = split.run(&outputs, FakeTransport::new(), &[]);
    let from_yml = inline.run(&outputs, FakeTransport::new(), &[]);
    assert_eq!(from_file.code, 0, "{}", from_file.err);
    assert_eq!(from_file.out, from_yml.out);

    // A file that is not there is an error from each, before anything is read from Roblox.
    std::fs::remove_file(split.0.join("configs/entries.json")).unwrap();
    for args in [&doctor[..], &check[..], &outputs[..]] {
        let result = split.run(args, FakeTransport::new(), &[]);
        assert_eq!(result.code, 1, "{args:?}: {}", result.out);
        assert!(
            result.err.contains(
                "configs.InExperienceConfig.entries.$json: configs/entries.json: no such file"
            ),
            "{args:?}: {}",
            result.err
        );
        assert!(result.requests().is_empty(), "{args:?}");
    }
}

#[test]
fn a_plan_names_the_json_file_that_is_broken_and_reads_nothing_from_roblox() {
    let project = Project::with(CONFIG_FROM_FILE);
    project.write("configs/entries.json", "{\"enabled\": tru}\n");
    let result = project.plan(&["--env", "production"], FakeTransport::new());
    assert_eq!(result.code, 1, "{}", result.out);
    let line = error_line(&result.err);
    assert!(
        line.contains("configs.InExperienceConfig.entries.$json: configs/entries.json: not JSON:")
            && line.contains("at line 1 column"),
        "{line}"
    );
    assert!(result.requests().is_empty());
    // A property that is not a `json` one is refused too, with its type.
    let project = Project::with("passes:\n  vip:\n    price: { $json: price.json }\n");
    project.write("price.json", "5\n");
    let result = project.plan(&["--env", "production"], FakeTransport::new());
    assert_eq!(result.code, 1, "{}", result.out);
    assert!(
        error_line(&result.err).contains("passes.vip.price")
            && error_line(&result.err).contains("`price` is of type integer"),
        "{}",
        result.err
    );
    assert!(result.requests().is_empty());
}
