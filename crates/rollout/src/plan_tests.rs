#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};

use rbx_web::http::HttpRequest;
use rbx_web::http::testing::{FakeClock, FakeTransport};
use rollout_state::{FileStore, State, StateStore};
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
}

/// A fresh project directory under the target directory, removed on drop.
struct Project(PathBuf);

impl Project {
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/w-cli/test-scratch")
            .join(format!(
                "plan-{}-{stamp}-{}",
                std::process::id(),
                NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn with_yml(text: &str) -> Self {
        let project = Self::new();
        project.write("rollout.yml", text);
        project
    }

    fn write(&self, name: &str, text: &str) {
        let path = self.0.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn state_dir(&self, environment: &str) -> PathBuf {
        self.0.join(".rollout").join("state").join(environment)
    }

    fn write_state(&self, environment: &str, bindings: &[(&str, &str)]) {
        let mut state = State::new();
        for (label, id) in bindings {
            state.bind(label, id);
        }
        let store = FileStore::new(self.state_dir(environment));
        runtime().block_on(store.write(&state, None)).unwrap();
    }

    fn plan(&self, args: &[&str], transport: FakeTransport) -> Outcome {
        self.plan_with(args, transport, &lookup)
    }

    fn plan_with(
        &self,
        args: &[&str],
        transport: FakeTransport,
        env: &dyn Fn(&str) -> Option<String>,
    ) -> Outcome {
        let dir = self.0.to_str().unwrap();
        let mut argv = vec!["rollout", "plan", "--project", dir];
        argv.extend_from_slice(args);
        let mut out = Vec::new();
        let mut err = Vec::new();
        let clock = FakeClock::new();
        clock.set_wall(1_800_000_000);
        let code = runtime().block_on(run_with_patches(
            argv.into_iter().map(str::to_owned),
            env,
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
}

impl Drop for Project {
    fn drop(&mut self) {
        let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/w-cli/test-scratch");
        if self.0.starts_with(base) {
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

fn lookup(name: &str) -> Option<String> {
    match name {
        "ROLLOUT_API_KEY" => Some(KEY.to_owned()),
        "ROBLOSECURITY" => Some(COOKIE.to_owned()),
        _ => None,
    }
}

fn header<'a>(request: &'a HttpRequest, name: &str) -> Option<&'a str> {
    request
        .headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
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

fn project_text(extra: &str) -> String {
    format!("{BASE}{extra}")
}

const FULL: &str = "\
experience:
  voiceChat: true
  devices: [desktop, mobile, tablet]
  active: true
passes:
  shipOfTheLine:
    name: Ship of the Line
    price: 499
    icon: passes/ship.png
  vip:
    price: 599
";

/// Experience update with a skipped property, a create, a pass update and a remove.
fn full_project() -> Project {
    let project = Project::with_yml(&project_text(FULL));
    project.write("passes/ship.png", "not really a png");
    // A patch puts one write of the experience in doubt, so that this plan shows a doubt and its note.
    project.write("patches/doubt.yml", DOUBT_PATCH);
    project.write_state(
        "production",
        &[("passes.vip", "555"), ("badges.oldBadge", "777")],
    );
    project
}

fn full_transport() -> FakeTransport {
    let transport = FakeTransport::new();
    transport.push_json(200, cloud_body());
    transport.push_json(
        403,
        json!({"code": "PERMISSION_DENIED", "message": "Scope not authorized."}),
    );
    transport.push_json(200, pass_body(499));
    transport
}

const FULL_TEXT: &str = "\
rollout plan: production (universe 100)

~ experience
    voiceChat: false \u{2192} true
        in doubt: Roblox may refuse this.
        caution: Roblox's document says updating this value will not affect active servers.
    devices: [desktop, mobile] \u{2192} [desktop, mobile, tablet]
    ? active: skipped (HTTP 403: Scope not authorized.)

+ passes.shipOfTheLine (create)
    name: \"Ship of the Line\"
    price: 499
    icon: passes/ship.png  (not uploaded by rollout yet)

~ passes.vip
    price: 499 \u{2192} 599

- badges.oldBadge (remove)

Plan: 1 to create, 2 to update, 1 to remove. 1 property skipped.
Some of these writes are in doubt: Roblox may refuse them, or not do what they ask; each says why.
";

// ---------------------------------------------------------- errors

#[test]
fn missing_project_file_says_what_to_do() {
    let project = Project::new();
    let result = project.plan(&[], FakeTransport::new());
    assert_eq!(result.code, 1);
    assert!(
        result.err.contains("error: no rollout.yml in"),
        "{}",
        result.err
    );
    assert!(result.err.contains("rollout import"), "{}", result.err);
    assert!(result.out.is_empty());
    assert!(result.requests().is_empty());
}

#[test]
fn unknown_environment_lists_the_known_ones() {
    let project = Project::with_yml(&project_text(""));
    let result = project.plan(&["--env", "nope"], FakeTransport::new());
    assert_eq!(result.code, 1);
    assert!(
        result
            .err
            .contains("error: unknown environment `nope` (known: production, staging)"),
        "{}",
        result.err
    );
    assert!(result.requests().is_empty());
}

#[test]
fn a_known_branch_that_matches_no_environment_is_a_success_that_says_so() {
    let project = Project::with_yml(&project_text("experience:\n  voiceChat: true\n"));
    crate::apply_tests::git_on_branch(&project.0, "scratch-branch");
    let result = project.plan(&["--detailed-exitcode"], FakeTransport::new());
    assert_eq!(result.code, 0, "{}", result.err);
    assert_eq!(
        result.out,
        "No environment deploys from branch `scratch-branch` (environments: production, staging). Nothing to do. Pass --env to choose one.\n"
    );
    assert!(result.requests().is_empty());
}

#[test]
fn outside_a_git_repository_plan_without_env_is_an_error_that_asks_for_env() {
    let dir = crate::apply_tests::directory_outside_any_repository("plan-no-git");
    let project = Project(dir.clone());
    project.write(
        "rollout.yml",
        &project_text("experience:\n  voiceChat: true\n"),
    );
    let result = project.plan(&[], FakeTransport::new());
    assert_eq!(result.code, 1);
    assert!(
        result.err.contains(
            "error: cannot tell which environment to use: this directory is not in a git repository, or git could not be run. Pass --env to choose one"
        ),
        "{}",
        result.err
    );
    assert!(result.out.is_empty(), "{}", result.out);
    assert!(result.requests().is_empty());
    // Naming the environment is the way out.
    let named = project.plan(&["--env", "production"], FakeTransport::new());
    assert!(
        !named.err.contains("cannot tell which environment"),
        "{}",
        named.err
    );
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn on_a_detached_head_plan_without_env_is_an_error_that_asks_for_env() {
    let project = Project::with_yml(&project_text("experience:\n  voiceChat: true\n"));
    crate::apply_tests::git_detached(&project.0);
    let result = project.plan(&[], FakeTransport::new());
    assert_eq!(result.code, 1);
    assert!(
        result.err.contains(
            "error: cannot tell which environment to use: git is on a detached HEAD, so there is no branch to look up. Pass --env to choose one"
        ),
        "{}",
        result.err
    );
    assert!(result.out.is_empty(), "{}", result.out);
    assert!(result.requests().is_empty());
}

#[test]
fn invalid_value_prints_its_location_before_any_request() {
    let project = Project::with_yml(&project_text("passes:\n  vip:\n    price: abc\n"));
    let result = project.plan(&["--env", "production"], FakeTransport::new());
    assert_eq!(result.code, 1);
    assert!(
        result.err.contains("error: passes.vip.price: "),
        "{}",
        result.err
    );
    assert!(result.out.is_empty());
    assert!(result.requests().is_empty());
}

#[test]
fn invalid_project_file_names_the_file() {
    let project = Project::with_yml("environments: [1]\n");
    let result = project.plan(&["--env", "production"], FakeTransport::new());
    assert_eq!(result.code, 1);
    assert!(result.err.contains("rollout.yml"), "{}", result.err);
}

// ----------------------------------------------------------- output

#[test]
fn no_changes_prints_the_header_and_exits_zero() {
    let project = Project::with_yml(&project_text("experience:\n  voiceChat: false\n"));
    for flags in [
        &["--env", "production"][..],
        &["--env", "production", "--detailed-exitcode"],
    ] {
        let transport = FakeTransport::new();
        transport.push_json(200, cloud_body());
        let result = project.plan(flags, transport);
        assert_eq!(result.code, 0, "{}", result.err);
        assert_eq!(
            result.out,
            "rollout plan: production (universe 100)\n\nPlan: no changes.\n"
        );
        assert_eq!(result.requests().len(), 1);
    }
}

#[test]
fn a_started_create_is_a_change_for_detailed_exitcode_and_nothing_else_does() {
    // Round 10, fix 3. An earlier run started creating `passes.vip` and never recorded the outcome.
    // The plan holds it back, so it has no change to apply; but it is not clean either, and a job
    // that asks for a detailed exit code must not read it as clean. Without the flag the plan
    // completes as it always did.
    let project = Project::with_yml(&project_text("passes:\n  vip:\n    name: VIP\n"));
    let mut state = State::new();
    state.add_pending("passes.vip", "2026-12-01T10:00:00Z");
    state.stamp("an earlier run", "2026-12-01T10:00:00Z");
    runtime()
        .block_on(FileStore::new(project.state_dir("production")).write(&state, None))
        .unwrap();
    let plain = project.plan(&["--env", "production"], FakeTransport::new());
    assert_eq!(plain.code, 0, "{}", plain.err);
    assert!(
        plain
            .out
            .contains("a previous run started creating passes.vip and did not record the outcome."),
        "{}",
        plain.out
    );
    assert!(plain.out.contains("Plan: no changes."), "{}", plain.out);
    let detailed = project.plan(
        &["--env", "production", "--detailed-exitcode"],
        FakeTransport::new(),
    );
    assert_eq!(detailed.code, 2, "{}\n{}", detailed.out, detailed.err);
    assert_eq!(detailed.out, plain.out);
}

#[test]
fn a_started_create_whose_label_left_the_project_is_a_change_for_detailed_exitcode_too() {
    // Round 11, fix 1. The same entry, with the label taken out of rollout.yml: no resource of the
    // plan is the entry's any more, and it used to be counted nowhere (the tenth review).
    let project = Project::with_yml(&project_text(""));
    let mut state = State::new();
    state.add_pending("passes.vip", "2026-12-01T10:00:00Z");
    state.stamp("an earlier run", "2026-12-01T10:00:00Z");
    runtime()
        .block_on(FileStore::new(project.state_dir("production")).write(&state, None))
        .unwrap();
    let plain = project.plan(&["--env", "production"], FakeTransport::new());
    assert_eq!(plain.code, 0, "{}", plain.err);
    // Named, one line under a heading, before the plan's own last line.
    assert!(
        plain.out.contains(
            "\nCreates an earlier run started and never recorded:\n  passes.vip: a create was started by an earlier run and not settled; its label is no longer in rollout.yml. Settle it. If Roblox has the item and rollout.yml names it under another label now: rollout state bind passes.<that label> <id>, then rollout state unbind passes.vip, in that order. If Roblox has it and the project should not: rollout state bind passes.vip <id>, and the next apply removes it as it removes anything taken out of rollout.yml. If Roblox does not have it: rollout state unbind passes.vip.\n\nPlan: no changes.\n"
        ),
        "{}",
        plain.out
    );
    let detailed = project.plan(
        &["--env", "production", "--detailed-exitcode"],
        FakeTransport::new(),
    );
    assert_eq!(detailed.code, 2, "{}\n{}", detailed.out, detailed.err);
    assert_eq!(detailed.out, plain.out);
    // The same in the JSON form, which keeps the entry apart from the resources.
    let json = project.plan(
        &["--env", "production", "--json", "--detailed-exitcode"],
        FakeTransport::new(),
    );
    assert_eq!(json.code, 2, "{}\n{}", json.out, json.err);
    let value: Value = serde_json::from_str(&json.out).unwrap();
    assert_eq!(
        value["unsettledCreates"],
        json!([{
            "address": "passes.vip",
            "reason": "a create was started by an earlier run and not settled; its label is no longer in rollout.yml. Settle it. If Roblox has the item and rollout.yml names it under another label now: rollout state bind passes.<that label> <id>, then rollout state unbind passes.vip, in that order. If Roblox has it and the project should not: rollout state bind passes.vip <id>, and the next apply removes it as it removes anything taken out of rollout.yml. If Roblox does not have it: rollout state unbind passes.vip."
        }])
    );
}

#[test]
fn a_plan_with_no_entry_to_settle_lists_none_and_exits_clean() {
    let project = Project::with_yml(&project_text(""));
    let detailed = project.plan(
        &["--env", "production", "--json", "--detailed-exitcode"],
        FakeTransport::new(),
    );
    assert_eq!(detailed.code, 0, "{}\n{}", detailed.out, detailed.err);
    let value: Value = serde_json::from_str(&detailed.out).unwrap();
    assert_eq!(value["unsettledCreates"], json!([]));
    let text = project.plan(&["--env", "production"], FakeTransport::new());
    assert!(!text.out.contains("never recorded"), "{}", text.out);
}

#[test]
fn full_plan_text_and_exit_codes() {
    let project = full_project();
    let result = project.plan(&["--env", "production"], full_transport());
    assert_eq!(result.code, 0, "{}", result.err);
    assert_eq!(result.out, FULL_TEXT);
    assert!(result.err.contains("state: local"), "{}", result.err);

    let detailed = project.plan(
        &["--env", "production", "--detailed-exitcode"],
        full_transport(),
    );
    assert_eq!(detailed.code, 2, "{}", detailed.err);
    assert_eq!(detailed.out, FULL_TEXT);
}

/// Removals are the last changes the plan lists, in the text and in the JSON alike, because they are the
/// last that `rollout apply` makes: a removal of a kind that comes before another's create is still listed
/// after it. The player attribute's kind comes before the scoring configuration's.
#[test]
fn removals_are_listed_after_every_other_change_in_the_text_and_in_json() {
    let project = Project::with_yml(&project_text(
        "scoringConfigurations:\n  fresh:\n    name: Fresh\n",
    ));
    project.write_state("production", &[("playerAttributes.old", "attr-old")]);
    let result = project.plan(&["--env", "production"], FakeTransport::new());
    assert_eq!(result.code, 0, "{}", result.err);
    assert_eq!(
        result.out,
        "rollout plan: production (universe 100)\n\n+ scoringConfigurations.fresh (create)\n    name: Fresh\n\n- playerAttributes.old (remove)\n\nPlan: 1 to create, 1 to remove.\n"
    );
    let json = project.plan(&["--env", "production", "--json"], FakeTransport::new());
    assert_eq!(json.code, 0, "{}", json.err);
    let value: Value = serde_json::from_str(&json.out).unwrap();
    // The experience is in every plan, with nothing to do: leave it out of the comparison.
    let changes: Vec<(&str, &str)> = value["resources"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["action"] != "none")
        .map(|r| {
            (
                r["address"].as_str().unwrap(),
                r["action"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        changes,
        [
            ("scoringConfigurations.fresh", "create"),
            ("playerAttributes.old", "remove")
        ]
    );
}

#[test]
fn skipped_only_resource_is_listed_with_no_changes_and_exits_zero() {
    let project = Project::with_yml(&project_text("experience:\n  active: true\n"));
    let transport = FakeTransport::new();
    transport.push_json(
        403,
        json!({"code": "PERMISSION_DENIED", "message": "Scope not authorized."}),
    );
    let result = project.plan(&["--env", "production", "--detailed-exitcode"], transport);
    assert_eq!(result.code, 0, "{}", result.err);
    assert_eq!(
        result.out,
        "rollout plan: production (universe 100)\n\n~ experience\n    ? active: skipped (HTTP 403: Scope not authorized.)\n\nPlan: no changes. 1 property skipped.\n"
    );
}

#[test]
fn json_output_holds_only_the_plan_with_environment_and_summary() {
    let project = full_project();
    let result = project.plan(&["--env", "production", "--json"], full_transport());
    assert_eq!(result.code, 0, "{}", result.err);
    let value: Value = serde_json::from_str(&result.out).unwrap();
    assert_eq!(value["environment"], "production");
    assert_eq!(value["universe"], "100");
    assert_eq!(
        value["summary"],
        json!({"create": 1, "replace": 0, "update": 2, "remove": 1, "order": 0, "skipped": 1})
    );
    let addresses: Vec<&str> = value["resources"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["address"].as_str().unwrap())
        .collect();
    assert!(addresses.contains(&"passes.vip"));
    assert!(addresses.contains(&"badges.oldBadge"));
    assert!(value["warnings"].is_array());
    assert!(!result.out.contains("rollout plan:"));

    let detailed = project.plan(
        &["--env", "production", "--json", "--detailed-exitcode"],
        full_transport(),
    );
    assert_eq!(detailed.code, 2);
}

#[test]
fn prose_required_fields_skip_incomplete_creates_but_allow_complete_projects() {
    for (section, complete, parent, field, property) in [
        (
            "assets",
            json!({"name": "Logo", "description": "Logo image", "type": "decal", "file": "logo.png"}),
            "",
            "description",
            "description",
        ),
        (
            "analyticsAlerts",
            json!({
                "name": "Traffic", "metric": "dau", "severity": "SEV_0",
                "interval": "OneHour", "consecutiveOccurrences": 1,
                "condition": {"operator": "Gt", "threshold": 1.5, "evaluationMode": "Absolute"}
            }),
            "/condition",
            "threshold",
            "condition.threshold",
        ),
        (
            "events",
            json!({
                "title": "Launch", "subtitle": "Join us",
                "startTime": "2026-12-02T10:00:00.000Z", "endTime": "2026-12-02T11:00:00.000Z"
            }),
            "",
            "subtitle",
            "subtitle",
        ),
    ] {
        let project = Project::new();
        project.write("logo.png", "fake local upload");
        for missing in [false, true] {
            let mut desired = complete.clone();
            if missing {
                assert!(
                    desired
                        .pointer_mut(parent)
                        .unwrap()
                        .as_object_mut()
                        .unwrap()
                        .remove(field)
                        .is_some()
                );
            }
            let sections = serde_yaml_ng::to_string(&json!({section: {"new": desired}})).unwrap();
            project.write("rollout.yml", &project_text(&sections));
            let result = project.plan(&["--env", "production", "--json"], FakeTransport::new());
            assert_eq!(result.code, 0, "{section}: {}", result.err);
            assert!(
                result.requests().is_empty(),
                "{section}: plan needs no calls"
            );
            let plan: Value = serde_json::from_str(&result.out).unwrap();
            assert_eq!(
                plan["summary"]["create"],
                json!(usize::from(!missing)),
                "{section}: {plan}"
            );
            assert_eq!(
                plan["summary"]["skipped"],
                json!(usize::from(missing)),
                "{section}: {plan}"
            );
            if missing {
                assert!(
                    result
                        .out
                        .contains(&format!("set {section}.new.{property}")),
                    "{}",
                    result.out
                );
            }
        }
    }
}

#[test]
fn values_are_shown_bare_or_as_json() {
    use super::plan::show_value;
    assert_eq!(show_value(&json!("public"), false), "public");
    assert_eq!(show_value(&json!("Two words"), false), "\"Two words\"");
    assert_eq!(show_value(&json!("499"), false), "\"499\"");
    assert_eq!(show_value(&json!("true"), false), "\"true\"");
    assert_eq!(show_value(&json!(499), false), "499");
    assert_eq!(show_value(&json!(false), false), "false");
    assert_eq!(show_value(&json!(null), false), "null");
    assert_eq!(show_value(&json!(["a", "b"]), false), "[a, b]");
    assert_eq!(show_value(&json!({"a": 1}), false), "{\"a\":1}");
    assert_eq!(show_value(&json!("a/b.png"), true), "a/b.png");
    assert_eq!(show_value(&json!("123"), true), "123");
    assert_eq!(show_value(&json!("a b.png"), true), "\"a b.png\"");
}

// ------------------------------------------------- what is planned

#[test]
fn environment_overrides_change_what_is_planned() {
    let text = "\
environments:
  production:
    universe: 100
    overrides:
      experience:
        voiceChat: false
state: local
experience:
  voiceChat: true
";
    let project = Project::with_yml(text);
    let transport = FakeTransport::new();
    transport.push_json(200, cloud_body());
    let result = project.plan(&["--env", "production", "--detailed-exitcode"], transport);
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(
        result.out.ends_with("Plan: no changes.\n"),
        "{}",
        result.out
    );

    // Without the override the same live values differ.
    let plain = Project::with_yml(
        "environments:\n  production:\n    universe: 100\nstate: local\nexperience:\n  voiceChat: true\n",
    );
    let transport = FakeTransport::new();
    transport.push_json(200, cloud_body());
    let result = plain.plan(&["--env", "production", "--detailed-exitcode"], transport);
    assert_eq!(result.code, 2, "{}", result.err);
    assert!(result.out.contains("voiceChat: false \u{2192} true"));
}

const COOKIE_ONLY_PATCH: &str = "rollout-patch: {reason: Needs a cookie}
operations:
  'GET develop/v1/universes/{universeId}': {security: [{roblox-legacy-cookie: []}]}
";
const KEY_PATCH: &str = "rollout-patch: {reason: Takes an API key}
operations:
  'GET develop/v1/universes/{universeId}': {security: [{roblox-api-key: []}]}
";

#[test]
fn key_only_skips_a_cookie_only_read_with_the_reason() {
    let text = project_text(
        "auth: key-only
experience:
  active: true
",
    );
    let project = Project::with_yml(&text);
    project.write("patches/cookie-only.yml", COOKIE_ONLY_PATCH);
    let result = project.plan(&["--env", "production"], FakeTransport::new());
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(result.requests().is_empty());
    assert!(result.out.contains("? active: skipped ("), "{}", result.out);
    assert!(result.out.contains("key-only"), "{}", result.out);

    // Without key-only the cookie is used.
    let project = Project::with_yml(&project_text(
        "experience:
  active: true
",
    ));
    project.write("patches/cookie-only.yml", COOKIE_ONLY_PATCH);
    let transport = FakeTransport::new();
    transport.push_json(200, json!({"isActive": true}));
    let result = project.plan(&["--env", "production"], transport);
    assert_eq!(result.code, 0, "{}", result.err);
    let requests = result.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(
        header(&requests[0], "cookie"),
        Some(format!(".ROBLOSECURITY={COOKIE}").as_str())
    );
}

#[test]
fn project_overlay_changes_the_credential_of_a_request() {
    let project = Project::with_yml(&project_text(
        "experience:
  active: true
",
    ));
    let transport = FakeTransport::new();
    transport.push_json(200, json!({"isActive": true}));
    let before = project.plan(&["--env", "production"], transport);
    assert_eq!(before.requests().len(), 1);
    assert_eq!(header(&before.requests()[0], "x-api-key"), None);
    assert_eq!(header(&before.requests()[0], "cookie"), None);

    project.write("patches/key.yml", KEY_PATCH);
    let transport = FakeTransport::new();
    transport.push_json(200, json!({"isActive": true}));
    let after = project.plan(&["--env", "production"], transport);
    assert_eq!(after.code, 0, "{}", after.err);
    let requests = after.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(header(&requests[0], "x-api-key"), Some(KEY));
    assert_eq!(header(&requests[0], "cookie"), None);
}

#[test]
fn broken_project_overlay_is_an_error_before_any_request() {
    let project = Project::with_yml(&project_text("experience:\n  active: true\n"));
    project.write("patches/broken.yml", "[");
    let result = project.plan(&["--env", "production"], FakeTransport::new());
    assert_eq!(result.code, 1);
    assert!(result.err.contains("broken.yml"), "{}", result.err);
    assert!(result.requests().is_empty());
}

/// A project patch that puts the custom signal list's `id` back to the key alone leaves a create that makes
/// its ID of two properties against a list that gives it of one piece: every create would bind an ID the
/// list never gives. `plan` and `apply` do not run the contract check, so the definition's own load refuses
/// it, with the location and the reason, before any request.
#[test]
fn a_project_patch_that_breaks_a_creates_id_pieces_is_refused_before_any_request() {
    let project = Project::with_yml(&project_text("experience:\n  active: true\n"));
    project.write(
        "patches/signal-id.yml",
        "rollout-patch: {reason: The older form of the list's id}\nresources:\n  customSignal:\n    list:\n      id: $key\n",
    );
    for args in [
        &["--env", "production"][..],
        &["--env", "production", "--json"][..],
    ] {
        let result = project.plan(args, FakeTransport::new());
        assert_eq!(result.code, 1, "{}", result.out);
        assert!(
            result.err.contains(
                "create.id: the new item's ID is made of 2 properties and the list's `id` of 1 pieces: they are one ID, so they have as many pieces"
            ),
            "{}",
            result.err
        );
        assert!(result.requests().is_empty());
    }
}

// ------------------------------------------------------------ state

fn directory_listing(dir: &Path) -> Vec<(String, Vec<u8>)> {
    let mut found = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(path) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&path) else {
            continue;
        };
        for entry in entries {
            let path = entry.unwrap().path();
            if path.is_dir() {
                stack.push(path);
            } else {
                let name = path.strip_prefix(dir).unwrap().display().to_string();
                found.push((name, std::fs::read(&path).unwrap()));
            }
        }
    }
    found.sort();
    found
}

#[test]
fn state_is_read_from_the_environment_path_and_never_written() {
    let project = Project::with_yml(&project_text("passes:\n  vip:\n    price: 599\n"));
    project.write_state("production", &[("passes.vip", "555")]);
    // Another environment's state must not be used.
    project.write_state("staging", &[("passes.vip", "999")]);
    let before = directory_listing(&project.0);
    assert!(before.iter().any(|(name, _)| name.contains("production")));

    let transport = FakeTransport::new();
    transport.push_json(200, pass_body(499));
    let result = project.plan(&["--env", "production"], transport);
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(result.out.contains("~ passes.vip"), "{}", result.out);
    let requests = result.requests();
    assert_eq!(requests.len(), 1);
    assert!(requests[0].url.contains("/555/"), "{}", requests[0].url);
    assert!(result.err.contains("state: local"));
    assert!(result.err.contains("production"));

    assert_eq!(directory_listing(&project.0), before);
}

#[test]
fn no_state_means_everything_is_created_and_nothing_is_written() {
    let project = Project::with_yml(&project_text(
        "passes:\n  vip:\n    name: VIP\n    price: 599\n",
    ));
    let result = project.plan(&["--env", "production"], FakeTransport::new());
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(
        result.out.contains("+ passes.vip (create)"),
        "{}",
        result.out
    );
    assert!(result.requests().is_empty());
    assert!(!project.0.join(".rollout").exists());
}

// --------------------------------------------------------- warnings

#[test]
fn warnings_go_to_stderr_after_the_plan_and_are_grouped() {
    let project = Project::with_yml(&project_text(
        "passes:\n  a:\n    price: 1\n  b:\n    price: 1\n",
    ));
    project.write_state("production", &[("passes.a", "1"), ("passes.b", "2")]);
    let transport = FakeTransport::new();
    let bad =
        json!({"gamePassId": 1, "name": "X", "priceInformation": {"defaultPriceInRobux": "free"}});
    transport.push_json(200, bad.clone());
    transport.push_json(200, bad);
    let result = project.plan(&["--env", "production"], transport);
    assert_eq!(result.code, 0, "{}", result.err);
    let warnings: Vec<&str> = result
        .err
        .lines()
        .filter(|line| line.starts_with("warning: "))
        .collect();
    assert!(!warnings.is_empty(), "{}", result.err);
    assert!(result.out.lines().all(|line| !line.starts_with("warning:")));
    assert!(
        result.err.lines().any(|line| line.contains("(x2)")) || warnings.len() == 2,
        "{}",
        result.err
    );
}

const HINT: &str = "If Roblox renamed a field, rollout patch new writes a patch for it.";

#[test]
fn the_rename_hint_follows_the_warnings_and_only_when_there_are_some() {
    let project = Project::with_yml(&project_text("passes:\n  a:\n    price: 1\n"));
    project.write_state("production", &[("passes.a", "1")]);
    let transport = FakeTransport::new();
    transport.push_json(
        200,
        json!({"gamePassId": 1, "name": "X", "priceInformation": {"defaultPriceInRobux": "free"}}),
    );
    let result = project.plan(&["--env", "production"], transport);
    assert_eq!(result.code, 0, "{}", result.err);
    let lines: Vec<&str> = result.err.lines().collect();
    assert_eq!(lines.last(), Some(&HINT), "{}", result.err);
    assert!(lines.iter().filter(|l| l.starts_with("warning: ")).count() >= 1);
    assert!(!result.out.contains(HINT));

    let clean = Project::with_yml(&project_text("experience:\n  voiceChat: false\n"));
    let transport = FakeTransport::new();
    transport.push_json(200, cloud_body());
    let result = clean.plan(&["--env", "production"], transport);
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(!result.err.contains(HINT), "{}", result.err);
}

// ---------------------------------------------------------- undocumented

const TRIAL_PATCH: &str =
    "rollout-patch: {reason: Roblox returns trialDays but does not document it}
resources:
  experience:
    properties:
      trialDays:
        type: integer
        read: cloud:/trialDays
        write: cloud:/trialDays
        undocumented: true
";

fn trial_body(days: i64) -> Value {
    let mut body = cloud_body();
    body["trialDays"] = json!(days);
    body
}

#[test]
fn a_changed_undocumented_property_is_labelled_and_the_plan_says_why() {
    let project = Project::with_yml(&project_text("experience:\n  trialDays: 7\n"));
    project.write("patches/trial.yml", TRIAL_PATCH);
    let transport = FakeTransport::new();
    transport.push_json(200, trial_body(3));
    let result = project.plan(&["--env", "production"], transport);
    assert_eq!(result.code, 0, "{}", result.err);
    assert_eq!(
        result.out,
        concat!(
            "rollout plan: production (universe 100)\n\n",
            "~ experience\n",
            "    trialDays (undocumented): 3 \u{2192} 7\n\n",
            "Plan: 1 to update.\n",
            "Some of these properties use fields or operations Roblox does not document. They may change without notice.\n"
        )
    );
}

#[test]
fn json_marks_each_change_as_undocumented_or_not() {
    let project = Project::with_yml(&project_text(
        "experience:\n  trialDays: 7\n  voiceChat: true\n",
    ));
    project.write("patches/trial.yml", TRIAL_PATCH);
    let transport = FakeTransport::new();
    transport.push_json(200, trial_body(3));
    let result = project.plan(&["--env", "production", "--json"], transport);
    assert_eq!(result.code, 0, "{}", result.err);
    let value: Value = serde_json::from_str(&result.out).unwrap();
    let changes = value["resources"][0]["changes"].as_array().unwrap();
    assert_eq!(changes.len(), 2, "{changes:?}");
    for change in changes {
        let expected = change["name"] == "trialDays";
        assert_eq!(change["undocumented"], json!(expected), "{change}");
    }
}

#[test]
fn a_plan_with_no_undocumented_change_shows_none_of_it() {
    // The patch is in place, but the property it adds does not change.
    let project = Project::with_yml(&project_text(
        "experience:\n  trialDays: 3\n  voiceChat: true\n",
    ));
    project.write("patches/trial.yml", TRIAL_PATCH);
    let transport = FakeTransport::new();
    transport.push_json(200, trial_body(3));
    let result = project.plan(&["--env", "production"], transport);
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(!result.out.contains("undocumented"), "{}", result.out);
    assert!(!result.out.contains("does not document"), "{}", result.out);
    assert!(result.out.contains("voiceChat: false"), "{}", result.out);

    let project = Project::with_yml(&project_text(
        "experience:\n  trialDays: 3\n  voiceChat: true\n",
    ));
    project.write("patches/trial.yml", TRIAL_PATCH);
    let transport = FakeTransport::new();
    transport.push_json(200, trial_body(3));
    let result = project.plan(&["--env", "production", "--json"], transport);
    let value: Value = serde_json::from_str(&result.out).unwrap();
    assert_eq!(value["resources"][0]["changes"][0]["undocumented"], false);
}

const DOUBT_PATCH: &str = "rollout-patch: {reason: Roblox may refuse the write}
resources:
  experience:
    properties:
      voiceChat:
        doubt: Roblox may refuse this.
";

#[test]
fn a_changed_property_in_doubt_says_so_in_the_text_and_in_json() {
    let project = Project::with_yml(&project_text("experience:\n  voiceChat: true\n"));
    project.write("patches/doubt.yml", DOUBT_PATCH);
    let transport = FakeTransport::new();
    transport.push_json(200, cloud_body());
    let result = project.plan(&["--env", "production"], transport);
    assert_eq!(result.code, 0, "{}", result.err);
    assert_eq!(
        result.out,
        concat!(
            "rollout plan: production (universe 100)\n\n",
            "~ experience\n",
            "    voiceChat: false \u{2192} true\n",
            "        in doubt: Roblox may refuse this.\n",
            "        caution: Roblox's document says updating this value will not affect active servers.\n\n",
            "Plan: 1 to update.\n",
            "Some of these writes are in doubt: Roblox may refuse them, or not do what they ask; each says why.\n"
        )
    );

    let project = Project::with_yml(&project_text("experience:\n  voiceChat: true\n"));
    project.write("patches/doubt.yml", DOUBT_PATCH);
    let transport = FakeTransport::new();
    transport.push_json(200, cloud_body());
    let result = project.plan(&["--env", "production", "--json"], transport);
    let value: Value = serde_json::from_str(&result.out).unwrap();
    assert_eq!(
        value["resources"][0]["changes"][0]["doubt"],
        "Roblox may refuse this."
    );
}

#[test]
fn a_property_in_doubt_that_does_not_change_leaves_the_plan_as_it_was() {
    let project = Project::with_yml(&project_text("experience:\n  voiceChat: false\n"));
    project.write("patches/doubt.yml", DOUBT_PATCH);
    let transport = FakeTransport::new();
    transport.push_json(200, cloud_body());
    let result = project.plan(&["--env", "production"], transport);
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(!result.out.contains("doubt"), "{}", result.out);
}

const TRIAL_OPERATION_PATCH: &str =
    "rollout-patch: {reason: Read the trial days from an endpoint Roblox does not document}
spec:
  paths:
    /v1/rollout-trial:
      get:
        operationId: RolloutTrial
        servers: [{url: https://develop.roblox.com}]
        security: []
        x-rollout-source: undocumented
";

const TRIAL_READ_PATCH: &str = "resources:
  experience:
    read:
      trial: {op: 'GET develop/v1/rollout-trial'}
    properties:
      trialDays:
        type: integer
        read: trial:/trialDays
";

/// The same, with a call that writes the trial days, which Roblox does not document either.
const TRIAL_WRITE_PATCH: &str =
    "rollout-patch: {reason: Write the trial days with an endpoint Roblox does not document}
spec:
  paths:
    /v1/rollout-trial:
      patch:
        operationId: RolloutTrialSet
        servers: [{url: https://develop.roblox.com}]
        security: []
        x-rollout-source: undocumented
resources:
  experience:
    update:
      trial:
        op: 'PATCH develop/v1/rollout-trial'
        body: json
    properties:
      trialDays:
        write: trial:/trialDays
";

#[test]
fn a_property_read_through_an_undocumented_operation_is_labelled_too() {
    let project = Project::with_yml(&project_text("experience:\n  trialDays: 7\n"));
    project.write(
        "patches/trial.yml",
        &format!("{TRIAL_OPERATION_PATCH}{TRIAL_READ_PATCH}"),
    );
    project.write("patches/trial-write.yml", TRIAL_WRITE_PATCH);
    let transport = FakeTransport::new();
    transport.push_json(200, json!({"trialDays": 3}));
    let result = project.plan(&["--env", "production"], transport);
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(
        result
            .out
            .contains("    trialDays (undocumented): 3 \u{2192} 7\n"),
        "{}",
        result.out
    );
    assert!(result.out.contains("does not document"), "{}", result.out);
}

#[test]
fn a_property_that_nothing_can_write_is_skipped_not_shown_as_a_change() {
    let project = Project::with_yml(&project_text("experience:\n  trialDays: 7\n"));
    project.write(
        "patches/trial.yml",
        &format!("{TRIAL_OPERATION_PATCH}{TRIAL_READ_PATCH}"),
    );
    let transport = FakeTransport::new();
    transport.push_json(200, json!({"trialDays": 3}));
    let result = project.plan(&["--env", "production", "--detailed-exitcode"], transport);
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(
        result
            .out
            .contains("    ? trialDays: skipped (rollout cannot write trialDays)\n"),
        "{}",
        result.out
    );
    assert!(
        result.out.contains("Plan: no changes. 1 property skipped."),
        "{}",
        result.out
    );
}

#[test]
fn a_property_that_is_sent_with_a_change_is_named_under_it() {
    let project = Project::with_yml(&project_text(
        "experience:\n  paidAccess:\n    enabled: true\n",
    ));
    let transport = FakeTransport::new();
    transport.push_json(200, json!({"isForSale": false, "price": 50}));
    let result = project.plan(&["--env", "production"], transport);
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(
        result.out.contains(
            "    paidAccess.enabled: false \u{2192} true\n        sent with it:\n            paidAccess.price: 50  (from Roblox)\n"
        ),
        "{}",
        result.out
    );
}

// ------------------------------------------------ translators and plugins

const TRANSLATORS: &str = "https://translationroles.roblox.com/v1/game-localization-roles/games/100/roles/translator/assignees";

#[test]
fn a_translator_to_add_is_planned_as_a_create_at_its_address_and_nothing_is_written() {
    // The key is a whole number in YAML, which is read as its digits.
    let project = Project::with_yml(&project_text("translators:\n  200: {}\n"));
    let transport = FakeTransport::new();
    transport.push_json(
        200,
        json!({"data": [{"id": 156, "type": "user", "name": "alice"}]}),
    );
    let result = project.plan(&["--env", "production", "--detailed-exitcode"], transport);
    assert_eq!(result.code, 2, "{}", result.err);
    assert_eq!(
        result.out,
        "rollout plan: production (universe 100)\n\n+ translators.200 (create)\n\nPlan: 1 to create.\n"
    );
    // One read of the list, and nothing that changes anything.
    let requests = result.requests();
    assert_eq!(requests.len(), 1, "{requests:?}");
    assert_eq!(requests[0].method, rbx_web::http::Method::Get);
    assert_eq!(requests[0].url, TRANSLATORS);
}

#[test]
fn an_icon_to_add_is_planned_as_a_create_at_its_language_and_nothing_is_written() {
    let project = Project::with_yml(&project_text(
        "icons:
  fr:
    image: assets/icon-fr.png
",
    ));
    project.write("assets/icon-fr.png", "not really a png");
    let transport = FakeTransport::new();
    // The source language, then the list of icons, which leaves it out.
    transport.push_json(200, json!({"languageCode": "en"}));
    transport.push_json(
        200,
        json!({"data": [
            {"languageCode": "en", "imageId": "100", "imageUrl": "https://t0.rbxcdn.com/a"},
            {"languageCode": "es", "imageId": "555", "imageUrl": "https://t0.rbxcdn.com/b"}
        ]}),
    );
    let result = project.plan(&["--env", "production", "--detailed-exitcode"], transport);
    assert_eq!(result.code, 2, "{}", result.err);
    assert_eq!(
        result.out,
        "rollout plan: production (universe 100)

+ icons.fr (create)
    image: assets/icon-fr.png  (not uploaded by rollout yet)

Plan: 1 to create.
"
    );
    let requests = result.requests();
    assert_eq!(requests.len(), 2, "{requests:?}");
    assert!(
        requests
            .iter()
            .all(|r| r.method == rbx_web::http::Method::Get)
    );
}

#[test]
fn a_plugin_bound_by_hand_is_read_by_its_id_and_its_change_is_planned() {
    let project = Project::with_yml(&project_text(
        "plugins:\n  editor:\n    name: Editor 2\n    commentsEnabled: false\n",
    ));
    // Binding is a command of its own, with no request.
    let dir = project.0.to_str().unwrap();
    let mut out = Vec::new();
    let mut err = Vec::new();
    let code = runtime().block_on(run_with_patches(
        [
            "rollout",
            "state",
            "bind",
            "plugins.editor",
            "4242",
            "--project",
            dir,
            "--env",
            "production",
        ]
        .into_iter()
        .map(str::to_owned),
        &lookup,
        FakeTransport::new(),
        FakeClock::new(),
        &mut out,
        &mut err,
        None,
    ));
    assert_eq!(code, 0, "{}", String::from_utf8_lossy(&err));

    let transport = FakeTransport::new();
    transport.push_json(
        200,
        json!({"data": [
            {"id": 1, "name": "Other", "description": "x", "commentsEnabled": true,
             "versionId": 1, "created": "2026-01-01T00:00:00Z", "updated": "2026-01-01T00:00:00Z"},
            {"id": 4242, "name": "Editor", "description": "x", "commentsEnabled": true,
             "versionId": 9, "created": "2026-01-01T00:00:00Z", "updated": "2026-02-01T00:00:00Z"}
        ]}),
    );
    let result = project.plan(&["--env", "production"], transport);
    assert_eq!(result.code, 0, "{}", result.err);
    assert_eq!(
        result.out,
        "rollout plan: production (universe 100)\n\n~ plugins.editor\n    name: Editor \u{2192} \"Editor 2\"\n    commentsEnabled: true \u{2192} false\n\nPlan: 1 to update.\n"
    );
    let requests = result.requests();
    assert_eq!(requests.len(), 1, "{requests:?}");
    assert!(
        requests[0].url.ends_with("/v1/plugins?pluginIds=4242"),
        "{}",
        requests[0].url
    );
}

#[test]
fn a_plan_under_a_lock_another_apply_holds_warns_once_and_still_prints_its_plan() {
    let p = Project::with_yml(&format!(
        "{BASE}experience:
  voiceChat: true
"
    ));
    runtime()
        .block_on(rollout_state::acquire_lock(
            &FileStore::new(p.state_dir("production")),
            "other-run",
            1_800_000_000,
            600,
            None,
        ))
        .unwrap();
    let t = FakeTransport::new();
    t.push_response(200, vec![], r#"{"voiceChatEnabled":false}"#);
    let held = p.plan(&["--env", "production"], t);
    assert_eq!(held.code, 0, "{}", held.err);
    assert_eq!(
        held.err
            .matches("warning: another apply is running on production; this plan may be out of date before it is read")
            .count(),
        1,
        "{}",
        held.err
    );
    assert!(held.out.contains("voiceChat: false"), "{}", held.out);
    // The exit code is the one the plan alone would give.
    let t = FakeTransport::new();
    t.push_response(200, vec![], r#"{"voiceChatEnabled":false}"#);
    let q = Project::with_yml(&format!(
        "{BASE}experience:
  voiceChat: true
"
    ));
    let free = q.plan(&["--env", "production", "--detailed-exitcode"], t);
    assert!(!free.err.contains("another apply"));
    let t = FakeTransport::new();
    t.push_response(200, vec![], r#"{"voiceChatEnabled":false}"#);
    let held_exit = p.plan(&["--env", "production", "--detailed-exitcode"], t);
    assert_eq!(held_exit.code, free.code);
}

#[test]
fn a_plan_under_an_expired_lock_does_not_warn() {
    let p = Project::with_yml(&format!(
        "{BASE}experience:
  voiceChat: true
"
    ));
    runtime()
        .block_on(rollout_state::acquire_lock(
            &FileStore::new(p.state_dir("production")),
            "dead-run",
            1_800_000_000 - 2000,
            600,
            None,
        ))
        .unwrap();
    let t = FakeTransport::new();
    t.push_response(200, vec![], r#"{"voiceChatEnabled":false}"#);
    let outcome = p.plan(&["--env", "production"], t);
    assert_eq!(outcome.code, 0, "{}", outcome.err);
    assert!(!outcome.err.contains("another apply"), "{}", outcome.err);
}

// ------------------------------------------------ round 8, fix 5: where a carried value is from

/// A config whose `conditionalRules` Roblox returns as null, planned through the real planner and
/// printed by the binary.
fn config_plan(args: &[&str]) -> Outcome {
    let project = Project::with_yml(&project_text(
        "configs:\n  InExperienceConfig:\n    entries: { enabled: true }\n",
    ));
    let transport = FakeTransport::new();
    // The published repository, then its draft: both say the same.
    for _ in 0..4 {
        transport.push_json(
            200,
            json!({"metadata": {"configVersion": 1}, "entries": {}, "conditionalRules": null}),
        );
    }
    let mut argv = vec!["--env", "production"];
    argv.extend_from_slice(args);
    project.plan(&argv, transport)
}

#[test]
fn values_the_definition_supplied_are_printed_as_defaults_not_as_from_roblox() {
    let result = config_plan(&[]);
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(
        result
            .out
            .contains("            conditionalRules.rules: {}  (default)\n"),
        "{}",
        result.out
    );
    assert!(
        result
            .out
            .contains("            conditionalRules.rulesOrder: []  (default)\n"),
        "{}",
        result.out
    );
    assert!(!result.out.contains("(from Roblox)"), "{}", result.out);
}

#[test]
fn the_json_of_a_plan_says_default_for_those_values() {
    let result = config_plan(&["--json"]);
    assert_eq!(result.code, 0, "{}", result.err);
    let value: Value = serde_json::from_str(&result.out).unwrap();
    let config = value["resources"]
        .as_array()
        .and_then(|all| {
            all.iter()
                .find(|r| r["address"] == "configs.InExperienceConfig")
        })
        .unwrap_or_else(|| panic!("no config resource: {value}"));
    let sent = config["changes"][0]["sentWith"]
        .as_array()
        .unwrap_or_else(|| panic!("no sentWith: {value}"));
    assert_eq!(sent.len(), 2, "{value}");
    assert!(
        sent.iter().all(|entry| entry["from"] == "default"),
        "{value}"
    );
}

#[test]
fn a_carried_value_longer_than_eighty_characters_is_printed_whole() {
    let project = Project::with_yml(&project_text(
        "configs:\n  InExperienceConfig:\n    entries: { enabled: true }\n",
    ));
    let transport = FakeTransport::new();
    let long = "x".repeat(200);
    let body = json!({"metadata": {"configVersion": 1}, "entries": {}, "conditionalRules": {"rules": {"r": {"note": long}}, "rulesOrder": ["r"]}});
    for _ in 0..4 {
        transport.push_json(200, body.clone());
    }
    let result = project.plan(&["--env", "production"], transport);
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(result.out.contains(&long), "{}", result.out);
    assert!(!result.out.contains('\u{2026}'), "{}", result.out);
}

#[test]
fn a_changed_value_that_is_cut_says_so_on_its_line() {
    // `categories` is a JSON property of an event; both sides are long.
    let project = Project::with_yml(&project_text(
        "configs:\n  InExperienceConfig:\n    entries: { enabled: true }\n",
    ));
    let transport = FakeTransport::new();
    let long = "y".repeat(200);
    for _ in 0..4 {
        transport.push_json(
            200,
            json!({"metadata": {"configVersion": 1}, "entries": {"old": long}, "conditionalRules": null}),
        );
    }
    let result = project.plan(&["--env", "production"], transport);
    assert_eq!(result.code, 0, "{}", result.err);
    let line = result
        .out
        .lines()
        .find(|line| line.starts_with("    entries:"))
        .unwrap();
    assert!(line.contains('\u{2026}'), "{line}");
    assert!(
        line.ends_with("\u{2026} (cut; rollout plan --json has all of it)"),
        "{line}"
    );
    // The JSON has all of it.
    let (json_project, transport) = (
        Project::with_yml(&project_text(
            "configs:\n  InExperienceConfig:\n    entries: { enabled: true }\n",
        )),
        FakeTransport::new(),
    );
    for _ in 0..4 {
        transport.push_json(
            200,
            json!({"metadata": {"configVersion": 1}, "entries": {"old": long}, "conditionalRules": null}),
        );
    }
    let as_json = json_project.plan(&["--env", "production", "--json"], transport);
    assert!(as_json.out.contains(&long), "{}", as_json.out);
}

// -------------------------------------------------------- ad campaigns

/// A campaign that spends in two ways: its budget, and the credit it reloads by itself.
const CAMPAIGN: &str = "\
adCampaigns:
  summer:
    name: Summer Sale
    objective: plays
    paymentType: creditCard
    budget:
      type: daily
      amountMicros: \"5000000\"
    schedule:
      startTime: \"2027-01-01T00:00:00Z\"
      durationInDays: 7
    autoReloadAdCreditEnabled: true
    creativeAssetIds: [\"111\"]
";

#[test]
fn the_plan_of_a_campaign_create_says_every_money_property_and_ends_with_the_count() {
    let project = Project::with_yml(&project_text(CAMPAIGN));
    let result = project.plan(&["--env", "production"], FakeTransport::new());
    assert_eq!(result.code, 0, "{}", result.err);
    // A create reads nothing from Roblox.
    assert!(result.requests().is_empty());
    let out = &result.out;
    assert!(
        out.starts_with(
            "rollout plan: production (universe 100)\n\n+ adCampaigns.summer (create)\n"
        ),
        "{out}"
    );
    for line in [
        "    name: \"Summer Sale\"\n",
        "    objective: plays\n",
        "    paymentType: creditCard\n",
        "    budget.type: daily\n",
        "    budget.amountMicros: \"5000000\"\n",
        "    schedule.durationInDays: 7\n",
        "    autoReloadAdCreditEnabled: true\n",
        "    creativeAssetIds: [\"111\"]\n",
    ] {
        assert!(out.contains(line), "{line:?} not in {out}");
    }
    // One line for each money property the create carries, with its value, and no other. The
    // schedule and the creatives are among them since round 12, fix 1.
    let spends: Vec<&str> = out
        .lines()
        .filter(|line| line.contains("spends money:"))
        .collect();
    assert_eq!(
        spends,
        [
            "    spends money: budget.amountMicros \"5000000\"",
            "    spends money: schedule.startTime \"2027-01-01T00:00:00Z\"",
            "    spends money: schedule.durationInDays 7",
            "    spends money: autoReloadAdCreditEnabled true",
            "    spends money: creativeAssetIds [\"111\"]"
        ]
    );
    // What Roblox's document says of the budget is under it, and the plan ends with the count.
    assert!(
        out.contains("caution: Roblox's document says a budget increase"),
        "{out}"
    );
    assert!(
        out.ends_with("1 resource would commit money; rollout apply skips it unless --allow-spending is given.\n"),
        "{out}"
    );
    assert_eq!(out.matches("would commit money").count(), 1);
}

#[test]
fn the_json_of_a_campaign_create_marks_the_resource_that_spends() {
    let project = Project::with_yml(&project_text(CAMPAIGN));
    let result = project.plan(&["--env", "production", "--json"], FakeTransport::new());
    assert_eq!(result.code, 0, "{}", result.err);
    let value: Value = serde_json::from_str(&result.out).unwrap();
    let campaign = value["resources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["address"] == "adCampaigns.summer")
        .unwrap();
    assert_eq!(campaign["address"], "adCampaigns.summer");
    assert_eq!(campaign["action"], "create");
    assert_eq!(campaign["spendsMoney"], json!(true));
    let names: Vec<&str> = campaign["changes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"budget.amountMicros"));
    assert_eq!(campaign["notes"], json!([]));
}

#[test]
fn a_plan_that_commits_no_money_says_nothing_of_it() {
    let project = Project::with_yml(&project_text("experience:\n  voiceChat: true\n"));
    let transport = FakeTransport::new();
    transport.push_json(200, cloud_body());
    let result = project.plan(&["--env", "production"], transport);
    assert!(!result.out.contains("money"), "{}", result.out);
}

#[test]
fn a_campaign_taken_out_of_the_project_is_planned_as_a_cancellation_with_its_caution() {
    // The state binds a campaign that the project no longer lists. Roblox cannot delete one:
    // the removal cancels it, and the plan says that is permanent, and that it spends nothing.
    let project = Project::with_yml(&project_text(""));
    project.write_state("production", &[("adCampaigns.summer", "555")]);
    let result = project.plan(&["--env", "production"], FakeTransport::new());
    assert_eq!(result.code, 0, "{}", result.err);
    // A removal reads nothing from Roblox.
    assert!(result.requests().is_empty());
    assert_eq!(
        result.out,
        "rollout plan: production (universe 100)\n\n- adCampaigns.summer (remove)\n    caution: Roblox's document says cancelling a campaign is permanent: any other edit to a cancelled campaign is refused, so it cannot be undone.\n\nPlan: 1 to remove.\n"
    );
    assert!(!result.out.contains("money"), "{}", result.out);

    let as_json = project.plan(&["--env", "production", "--json"], FakeTransport::new());
    assert_eq!(as_json.code, 0, "{}", as_json.err);
    let value: Value = serde_json::from_str(&as_json.out).unwrap();
    let campaign = value["resources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["address"] == "adCampaigns.summer")
        .unwrap();
    assert_eq!(campaign["action"], "remove");
    assert_eq!(
        campaign["caution"],
        json!(
            "Roblox's document says cancelling a campaign is permanent: any other edit to a cancelled campaign is refused, so it cannot be undone."
        )
    );
    assert!(campaign.get("spendsMoney").is_none(), "{campaign}");
}

#[test]
fn a_creative_taken_out_of_the_project_is_planned_as_an_archive_with_its_caution() {
    let project = Project::with_yml(&project_text(""));
    project.write_state("production", &[("adCreatives.1234567890", "1234567890")]);
    let result = project.plan(&["--env", "production"], FakeTransport::new());
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(result.requests().is_empty());
    assert_eq!(
        result.out,
        "rollout plan: production (universe 100)\n\n- adCreatives.1234567890 (remove)\n    caution: Roblox's document says archiving a creative returns 409 if an enabled ad uses the asset; pause or archive that ad first.\n\nPlan: 1 to remove.\n"
    );
}

#[test]
fn a_change_that_commits_money_and_could_not_be_judged_is_a_change_for_detailed_exitcode() {
    // Round 14, follow-up. The project says the campaign is paused, and Roblox's answer has no
    // `status`: nothing can be sent for it, and `rollout apply` fails the resource and exits 1. A
    // plan job that asks for a detailed exit code must not read it as clean, as it does not read a
    // create an earlier run started and never recorded. Without the flag the plan completes as it
    // always did.
    let project = Project::with_yml(&project_text(
        "adCampaigns:\n  summer:\n    name: Summer Sale\n    status: paused\n",
    ));
    project.write_state("production", &[("adCampaigns.summer", "555")]);
    let without_status = || {
        let transport = FakeTransport::new();
        transport.push_json(
            200,
            json!({"id": "555", "name": "Summer Sale", "state": "ACTIVE"}),
        );
        transport
    };
    let plain = project.plan(&["--env", "production"], without_status());
    assert_eq!(plain.code, 0, "{}\n{}", plain.out, plain.err);
    assert_eq!(
        plain.out,
        "rollout plan: production (universe 100)\n\n~ adCampaigns.summer\n    ? status: skipped (the live value could not be read)\n    ! status commits money and could not be judged: nothing is sent for it, and rollout apply fails this resource\n\nPlan: no changes. 1 property skipped.\n"
    );
    let detailed = project.plan(
        &["--env", "production", "--detailed-exitcode"],
        without_status(),
    );
    assert_eq!(detailed.code, 2, "{}\n{}", detailed.out, detailed.err);
    assert_eq!(detailed.out, plain.out);
    // The same in the JSON form, which names it under the resource.
    let json = project.plan(
        &["--env", "production", "--json", "--detailed-exitcode"],
        without_status(),
    );
    assert_eq!(json.code, 2, "{}\n{}", json.out, json.err);
    let value: Value = serde_json::from_str(&json.out).unwrap();
    let campaign = value["resources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["address"] == "adCampaigns.summer")
        .unwrap();
    assert_eq!(
        campaign["unjudged"],
        json!([{"name": "status", "reason": "the live value could not be read"}])
    );
}

#[test]
fn what_can_be_judged_or_commits_no_money_is_as_clean_for_detailed_exitcode_as_it_was() {
    let project = Project::with_yml(&project_text(
        "adCampaigns:\n  summer:\n    name: Summer Sale\n    status: paused\n",
    ));
    project.write_state("production", &[("adCampaigns.summer", "555")]);
    let answered = |body: Value| {
        let transport = FakeTransport::new();
        transport.push_json(200, body);
        transport
    };
    // A name that cannot be read is skipped, as ever, and commits no money: exit 0.
    let no_name = project.plan(
        &["--env", "production", "--detailed-exitcode"],
        answered(json!({"id": "555", "status": "PAUSED"})),
    );
    assert_eq!(no_name.code, 0, "{}\n{}", no_name.out, no_name.err);
    assert!(
        no_name.out.contains("    ? name: skipped ("),
        "{}",
        no_name.out
    );
    assert!(
        !no_name.out.contains("could not be judged"),
        "{}",
        no_name.out
    );
    // A campaign that can be read, and has nothing to change: exit 0.
    let same = project.plan(
        &["--env", "production", "--detailed-exitcode"],
        answered(json!({"id": "555", "name": "Summer Sale", "status": "PAUSED"})),
    );
    assert_eq!(same.code, 0, "{}\n{}", same.out, same.err);
    assert_eq!(
        same.out,
        "rollout plan: production (universe 100)\n\nPlan: no changes.\n"
    );
    // A pause that can be judged is a change: exit 2, as it was.
    let pause = project.plan(
        &["--env", "production", "--detailed-exitcode"],
        answered(json!({"id": "555", "name": "Summer Sale", "status": "ACTIVE"})),
    );
    assert_eq!(pause.code, 2, "{}\n{}", pause.out, pause.err);
    assert!(!pause.out.contains("could not be judged"), "{}", pause.out);
}

/// A localization entry as the plan prints it: a create, a change to the translations (one changed, one
/// added, one taken away) and a removal. The plan reads the table the project names once, and the
/// entry that state holds in a table nothing else names is removed from its ID alone.
#[test]
fn a_plan_of_localization_entries_prints_the_translations_and_what_roblox_keeps() {
    let table = "3f2c0a52-5b0f-4d6a-9c1e-7a5b8e2d4f10";
    let other = "9a8b7c6d-1111-2222-3333-444455556666";
    // Each environment has a table of its own, as the guide says: staging's is given as an override, so
    // production's entries are not held for a table both name.
    let staging_table = "bbbbbbbb-0000-4000-8000-000000000002";
    let base = BASE.replace(
        "    branches: [no-such-branch-abc]\n",
        &format!(
            "    branches: [no-such-branch-abc]\n    overrides:\n      localizationEntries:\n        play: {{ table: \"{staging_table}\" }}\n        fresh: {{ table: \"{staging_table}\" }}\n"
        ),
    );
    let project = Project::with_yml(&format!(
        "{base}localizationEntries:
  play:
    table: \"{table}\"
    key: Play
    context: Menu
    source: Play
    translations:
      es: Juega
      de: Spielen
      fr: null
  fresh:
    table: \"{table}\"
    key: Fresh
    source: A new text
    translations:
      es: Texto nuevo
"
    ));
    project.write_state(
        "production",
        &[
            (
                "localizationEntries.play",
                &format!("{table}/Play/Menu/Play"),
            ),
            ("localizationEntries.old", &format!("{other}/Old//Old")),
        ],
    );
    let transport = FakeTransport::new();
    let listing = |entries: Value| json!({"previousPageCursor": null, "nextPageCursor": null, "data": entries});
    let entry = |key: &str, context: &str, source: &str, translations: Value| {
        json!({
            "identifier": {"key": key, "context": context, "source": source, "entryFormat": "Legacy"},
            "metadata": {"example": "", "gameLocations": [], "entryFormat": "Legacy"},
            "translations": translations,
            "createdTime": "2026-12-01T00:00:00Z"
        })
    };
    let translation = |locale: &str, text: &str| json!({"locale": locale, "translationText": text, "translator": {"id": 1, "agentType": "User"}, "updatedTime": "2026-12-01T00:00:00Z", "feedbackCount": 0});
    // The project's table first, then the table state's entry is in.
    transport.push_json(
        200,
        listing(json!([entry(
            "Play",
            "Menu",
            "Play",
            json!([
                translation("es", "Jugar"),
                translation("fr", "Jouer"),
                translation("it", "Giocare")
            ])
        )])),
    );
    transport.push_json(200, listing(json!([entry("Old", "", "Old", json!([]))])));
    let outcome = project.plan(&["--env", "production"], transport);
    assert_eq!(outcome.code, 0, "{}{}", outcome.out, outcome.err);
    let requests = outcome.requests();
    assert_eq!(requests.len(), 2, "{requests:?}");
    assert!(requests[0].url.contains(table) && requests[1].url.contains(other));
    // Only the reads: the plan sends nothing.
    assert!(
        requests
            .iter()
            .all(|r| r.method == rbx_web::http::Method::Get)
    );
    for line in [
        "~ localizationEntries.play\n",
        "    translations: {\"es\":\"Jugar\",\"fr\":\"Jouer\"} → {\"es\":\"Juega\",\"de\":\"Spielen\",\"fr\":null}  (sets these entries on Roblox and takes away the ones set to null; it keeps every other entry)\n",
        "    note: translations: 1 on Roblox not in the project; Roblox keeps them\n",
        "+ localizationEntries.fresh (create)\n",
        "    table: 3f2c0a52-5b0f-4d6a-9c1e-7a5b8e2d4f10\n",
        "    source: \"A new text\"\n",
        "- localizationEntries.old (remove)\n",
        "    caution: Roblox's document does not say whether a deleted entry can be recovered, or whether its translations go with it.\n",
        "Plan: 1 to create, 1 to update, 1 to remove.\n",
    ] {
        assert!(outcome.out.contains(line), "{line}: {}", outcome.out);
    }
    // The context the project leaves out is not a change and not shown, and every property that is in
    // doubt says so under its line.
    assert!(!outcome.out.contains("context:"), "{}", outcome.out);
    assert!(
        outcome
            .out
            .contains("in doubt: Roblox's document says that creating a table")
    );
}

// ---------------------------------------------------------- one environment's table

const SHARED_TABLE: &str = "aaaaaaaa-0000-4000-8000-000000000001";

fn entry_page() -> Value {
    json!({"previousPageCursor": null, "nextPageCursor": null, "data": [{
        "identifier": {"key": "Play", "context": "", "source": "Play", "entryFormat": "Legacy"},
        "metadata": {"example": "", "gameLocations": [], "entryFormat": "Legacy"},
        "translations": [{"locale": "es", "translationText": "Jugar", "translator": {"id": 1, "agentType": "User"}, "updatedTime": "2026-12-01T00:00:00Z", "feedbackCount": 0}],
        "createdTime": "2026-12-01T00:00:00Z"
    }]})
}

/// A table that the shared section names is every environment's: a plan holds the entries in it in each of them,
/// the first environment in the file included, and says each needs a table of its own.
#[test]
fn an_environment_does_not_plan_changes_in_a_table_another_environment_names() {
    let project = Project::with_yml(&project_text(&format!(
        "localizationEntries:\n  play:\n    table: {SHARED_TABLE}\n    key: Play\n    source: Play\n    translations: {{ es: Jugar ya }}\n"
    )));
    let id = format!("{SHARED_TABLE}/Play//Play");
    project.write_state("production", &[("localizationEntries.play", &id)]);
    project.write_state("staging", &[("localizationEntries.play", &id)]);

    for (environment, other) in [("staging", "production"), ("production", "staging")] {
        let transport = FakeTransport::new();
        transport.push_json(200, entry_page());
        let held = project.plan(&["--env", environment, "--detailed-exitcode"], transport);
        assert_eq!(held.code, 0, "{environment}: {}{}", held.out, held.err);
        assert!(
            held.out
                .contains("a table that is named by the environments production and staging"),
            "{environment} ({other}): {}",
            held.out
        );
        assert!(
            held.out
                .contains("Each environment needs a table of its own"),
            "{environment}: {}",
            held.out
        );
        assert!(
            !held.out.contains("Jugar ya"),
            "{environment}: {}",
            held.out
        );
    }
}

// ---------------------------------------------------------- an asset's history (a kind that is only observed)

/// Two versions of asset 123, as Roblox lists them.
fn versions_body() -> Value {
    json!({"assetVersions": [
        {
            "path": "assets/123/versions/1",
            "createTime": "2026-12-01T10:01:00Z",
            "published": false,
            "moderationResult": {"moderationState": "Approved"},
            "creationContext": {"creator": {"userId": "42"}}
        },
        {
            "path": "assets/123/versions/2",
            "createTime": "2026-12-01T10:02:00Z",
            "published": true,
            "moderationResult": {"moderationState": "Approved"},
            "creationContext": {"creator": {"userId": "42"}}
        }
    ]})
}

/// A project that names the asset `logo` and has nothing to set on it, with state that binds it.
fn history_project() -> Project {
    let project = Project::with_yml(&project_text("assets:\n  logo: {}\n"));
    project.write_state("production", &[("assets.logo", "123")]);
    project
}

const HISTORY_TEXT: &str = "\
rollout plan: production (universe 100)

Observed (rollout reads these and never writes them):
  asset 123: 2 in all
    assets123Versions2 (assets/123/versions/2): published: true, createTime: 2026-12-01T10:02:00Z, moderation: approved, creator.user: 42
    assets123Versions1 (assets/123/versions/1): published: false, createTime: 2026-12-01T10:01:00Z, moderation: approved, creator.user: 42

Plan: no changes.
";

#[test]
fn the_plan_shows_an_assets_versions_newest_first_and_they_are_no_change() {
    let project = history_project();
    let transport = FakeTransport::new();
    transport.push_json(200, versions_body());
    let result = project.plan(&["--env", "production", "--detailed-exitcode"], transport);
    assert_eq!(result.code, 0, "{}{}", result.out, result.err);
    assert_eq!(result.out, HISTORY_TEXT);
    // One call, the list of the asset's versions, and nothing that changes anything.
    let requests = result.requests();
    assert_eq!(requests.len(), 1);
    assert!(
        requests[0]
            .url
            .ends_with("/assets/v1/assets/123/versions?maxPageSize=50")
    );
    assert_eq!(requests[0].method, rbx_web::http::Method::Get);
}

#[test]
fn the_json_form_of_the_plan_has_the_versions_and_no_change() {
    let project = history_project();
    let transport = FakeTransport::new();
    transport.push_json(200, versions_body());
    let result = project.plan(&["--env", "production", "--json"], transport);
    assert_eq!(result.code, 0, "{}", result.err);
    let value: Value = serde_json::from_str(&result.out).unwrap();
    let observed = &value["observed"][0];
    assert_eq!(observed["section"], "assetVersions");
    assert_eq!(
        observed["place"],
        json!({"property": "asset", "value": "123"})
    );
    assert_eq!(observed["total"], 2);
    assert_eq!(observed["shown"][0]["id"], "assets/123/versions/2");
    assert_eq!(observed["shown"][0]["values"]["published"], true);
    assert_eq!(value["summary"]["create"], 0);
    assert_eq!(value["summary"]["update"], 0);
    assert_eq!(value["summary"]["remove"], 0);
}

#[test]
fn a_history_that_cannot_be_listed_is_said_and_is_no_failure_of_the_plan() {
    let project = history_project();
    let transport = FakeTransport::new();
    transport.push_json(
        403,
        json!({"code": "PERMISSION_DENIED", "message": "Scope not authorized."}),
    );
    let result = project.plan(&["--env", "production", "--detailed-exitcode"], transport);
    assert_eq!(result.code, 0, "{}{}", result.out, result.err);
    assert!(
        result.out.contains("  asset 123: could not be listed: "),
        "{}",
        result.out
    );
    assert!(
        result.out.ends_with("Plan: no changes.\n"),
        "{}",
        result.out
    );
}

#[test]
fn a_project_that_names_a_version_is_refused_before_anything_is_read() {
    let project = Project::with_yml(&project_text(
        "assets:\n  logo: {}\nassetVersions:\n  first: {}\n",
    ));
    project.write_state("production", &[("assets.logo", "123")]);
    let result = project.plan(&["--env", "production"], FakeTransport::new());
    assert_eq!(result.code, 1);
    assert!(
        result
            .err
            .contains("error: assetVersions: assetVersions is what Roblox reports of each asset rollout manages, and rollout never writes it"),
        "{}",
        result.err
    );
    assert!(result.out.is_empty());
    assert!(result.requests().is_empty());
}

#[test]
fn a_project_with_no_asset_bound_makes_no_call_for_versions() {
    let project = Project::with_yml(&project_text("assets:\n  logo: {}\n"));
    let result = project.plan(&["--env", "production"], FakeTransport::new());
    assert_eq!(result.code, 0, "{}{}", result.out, result.err);
    assert!(!result.out.contains("Observed"), "{}", result.out);
    assert!(result.requests().is_empty());
}

// ---------------------------------------------------------- a config's history (a kind that is only observed)

/// Two revisions of the config `InExperienceConfig`, as Roblox lists them.
fn revisions_body() -> Value {
    json!({"revisions": [
        {
            "revisionId": "rev-1", "version": 1, "time": "2026-12-01T10:01:00Z",
            "publishedBy": "42", "message": "First", "deploymentResult": "Success",
            "autoRestoreToVersion": -1
        },
        {
            "revisionId": "rev-2", "version": 2, "time": "2026-12-01T10:02:00Z",
            "publishedBy": "42", "message": "Published by rollout", "deploymentResult": "Success",
            "autoRestoreToVersion": -1
        }
    ]})
}

/// The answer to the read of the config itself, which the plan makes before it lists the revisions. It has an entry: a
/// config with nothing at its entries and rules is read again after a wait (round 52), which this queue has no answer for.
fn push_published(transport: &FakeTransport) {
    transport.push_json(
        200,
        json!({"entries": {"a": "1"}, "metadata": {"configVersion": 3}}),
    );
}

/// A project that names the config `InExperienceConfig` and sets nothing on it, with state that binds it.
fn config_history_project() -> Project {
    let project = Project::with_yml(&project_text("configs:\n  InExperienceConfig: {}\n"));
    project.write_state(
        "production",
        &[("configs.InExperienceConfig", "InExperienceConfig")],
    );
    project
}

const CONFIG_HISTORY_TEXT: &str = "\
rollout plan: production (universe 100)

Observed (rollout reads these and never writes them):
  repository InExperienceConfig: 2 in all
    inExperienceConfig2 (InExperienceConfig/rev-2): revisionId: rev-2, version: 2, time: 2026-12-01T10:02:00Z, publishedBy: 42, message: Published by rollout, deploymentResult: Success, autoRestoreToVersion: -1
    inExperienceConfig1 (InExperienceConfig/rev-1): revisionId: rev-1, version: 1, time: 2026-12-01T10:01:00Z, publishedBy: 42, message: First, deploymentResult: Success, autoRestoreToVersion: -1

Plan: no changes.
";

#[test]
fn the_plan_shows_a_configs_revisions_newest_first_and_they_are_no_change() {
    let project = config_history_project();
    let transport = FakeTransport::new();
    push_published(&transport);
    transport.push_json(200, revisions_body());
    let result = project.plan(&["--env", "production", "--detailed-exitcode"], transport);
    assert_eq!(result.code, 0, "{}{}", result.out, result.err);
    assert_eq!(result.out, CONFIG_HISTORY_TEXT);
    // One call, the list of the config's revisions, and nothing that changes anything.
    let requests = result.requests();
    assert_eq!(requests.len(), 2);
    assert!(requests[1].url.ends_with(
        "/configs/universes/100/repositories/InExperienceConfig/revisions?MaxPageSize=100"
    ));
    assert!(
        requests
            .iter()
            .all(|r| r.method == rbx_web::http::Method::Get)
    );
}

#[test]
fn the_json_form_of_the_plan_has_the_revisions_and_no_change() {
    let project = config_history_project();
    let transport = FakeTransport::new();
    push_published(&transport);
    transport.push_json(200, revisions_body());
    let result = project.plan(&["--env", "production", "--json"], transport);
    assert_eq!(result.code, 0, "{}", result.err);
    let value: Value = serde_json::from_str(&result.out).unwrap();
    let observed = &value["observed"][0];
    assert_eq!(observed["section"], "configRevisions");
    assert_eq!(
        observed["place"],
        json!({"property": "repository", "value": "InExperienceConfig"})
    );
    assert_eq!(observed["total"], 2);
    assert_eq!(observed["shown"][0]["id"], "InExperienceConfig/rev-2");
    assert_eq!(observed["shown"][0]["values"]["version"], 2);
    assert_eq!(value["summary"]["create"], 0);
    assert_eq!(value["summary"]["update"], 0);
    assert_eq!(value["summary"]["remove"], 0);
}

#[test]
fn a_config_history_of_a_full_page_is_one_call_and_the_plan_says_at_least() {
    let project = config_history_project();
    let transport = FakeTransport::new();
    push_published(&transport);
    let rows: Vec<Value> = (1..=100u32)
        .map(|number| {
            json!({
                "revisionId": number.to_string(), "version": number,
                "time": format!("2026-12-01T{:02}:{:02}:00Z", number / 60, number % 60),
                "autoRestoreToVersion": -1
            })
        })
        .collect();
    transport.push_json(200, json!({ "revisions": rows }));
    let result = project.plan(&["--env", "production", "--detailed-exitcode"], transport);
    assert_eq!(result.code, 0, "{}{}", result.out, result.err);
    assert!(
        result.out.contains(
            "  repository InExperienceConfig: at least 100 in all (the list is read as one page of 100 and this page was full (100 rows)"
        ),
        "{}",
        result.out
    );
    // The config and its one page of revisions: no second page is asked for.
    let urls: Vec<String> = result.requests().iter().map(|r| r.url.clone()).collect();
    assert_eq!(urls.len(), 2, "{urls:?}");
    assert!(urls.iter().all(|u| !u.contains("Skip")), "{urls:?}");
}

#[test]
fn a_configs_history_that_cannot_be_listed_is_said_and_is_no_failure_of_the_plan() {
    let project = config_history_project();
    let transport = FakeTransport::new();
    push_published(&transport);
    transport.push_json(
        403,
        json!({"code": "PERMISSION_DENIED", "message": "Scope not authorized."}),
    );
    let result = project.plan(&["--env", "production", "--detailed-exitcode"], transport);
    assert_eq!(result.code, 0, "{}{}", result.out, result.err);
    assert!(
        result
            .out
            .contains("  repository InExperienceConfig: could not be listed: "),
        "{}",
        result.out
    );
    assert!(
        result.out.ends_with("Plan: no changes.\n"),
        "{}",
        result.out
    );
}

#[test]
fn a_project_that_names_a_revision_is_refused_before_anything_is_read() {
    let project = Project::with_yml(&project_text(
        "configs:\n  InExperienceConfig: {}\nconfigRevisions:\n  first: {}\n",
    ));
    project.write_state(
        "production",
        &[("configs.InExperienceConfig", "InExperienceConfig")],
    );
    let result = project.plan(&["--env", "production"], FakeTransport::new());
    assert_eq!(result.code, 1);
    assert!(
        result.err.contains(
            "error: configRevisions: configRevisions is what Roblox reports of each config rollout manages, and rollout never writes it"
        ),
        "{}",
        result.err
    );
    assert!(result.out.is_empty());
    assert!(result.requests().is_empty());
}

#[test]
fn a_project_with_no_config_bound_makes_no_call_for_revisions() {
    let project = Project::with_yml(&project_text("configs:\n  InExperienceConfig: {}\n"));
    let result = project.plan(&["--env", "production"], FakeTransport::new());
    assert_eq!(result.code, 0, "{}{}", result.out, result.err);
    assert!(!result.out.contains("Observed"), "{}", result.out);
    assert!(
        result
            .requests()
            .iter()
            .all(|r| !r.url.contains("/revisions")),
        "{:?}",
        result.requests()
    );
}

// ------------------------------------- the experience's visibility is read-only (round 77)

const VISIBILITY_REFUSAL: &str = "rollout cannot write this property: it is read-only (Roblox only reports it, or is known to refuse a write to it); remove it from the project. Roblox accepts a write of visibility and does not apply it: its document says so, and a write on 2026-12-07 answered 200 and changed nothing. Whether an experience is public or private is set in Creator Hub.";

const ACTIVE_DOUBT: &str = "On 2026-12-07 Roblox refused the activate call for a test experience with a 403 (\"You are not authorized to configure this universe.\"), though the API key had the scope and could manage the experience. Why is not known. Deactivate was not tried.";

#[test]
fn a_project_that_sets_the_experiences_visibility_is_refused_before_any_request() {
    for value in ["public", "private"] {
        let project = Project::with_yml(&project_text(&format!(
            "experience:\n  visibility: {value}\n"
        )));
        let result = project.plan(&["--env", "production"], FakeTransport::new());
        assert_eq!(result.code, 1, "{}", result.out);
        // The line that says where state is kept comes first; the error is the last line.
        assert!(
            result.err.ends_with(&format!(
                "\nerror: experience.visibility: {VISIBILITY_REFUSAL}\n"
            )),
            "{}",
            result.err
        );
        assert!(result.out.is_empty(), "{}", result.out);
        assert!(result.requests().is_empty());
    }
}

#[test]
fn an_environments_override_of_the_experiences_visibility_is_refused_too() {
    let text = "\
environments:
  production:
    universe: 100
    overrides:
      experience:
        visibility: public
state: local
experience:
  voiceChat: true
";
    let project = Project::with_yml(text);
    let result = project.plan(&["--env", "production"], FakeTransport::new());
    assert_eq!(result.code, 1, "{}", result.out);
    // The error says the line is under the overrides: the shared section has no such line to remove.
    assert!(
        result.err.ends_with(&format!(
            "\nerror: experience.visibility (under environments.production.overrides): {VISIBILITY_REFUSAL}\n"
        )),
        "{}",
        result.err
    );
    assert!(result.out.is_empty(), "{}", result.out);
    assert!(result.requests().is_empty());
}

// ------------------------------------- what an environment's overrides set or take away (round 77b)

/// A project with one environment, `production`, whose overrides are `overrides` (indented for
/// their place) and whose shared sections are `sections`.
fn overridden(overrides: &str, sections: &str) -> Project {
    Project::with_yml(&format!(
        "environments:\n  production:\n    universe: 100\n    overrides:\n{overrides}state: local\n{sections}"
    ))
}

/// What standard error says of a section that the overrides take away, as one line.
fn emptied_warning(section: &str) -> String {
    format!(
        "warning: environments.production.overrides.{section} is null or has nothing under it. That takes the whole `{section}` section out of production, as if the project had none. If that is not meant, remove the line.\n"
    )
}

#[test]
fn an_override_that_leaves_a_section_with_nothing_under_it_is_a_warning_in_every_plan() {
    // The first is what is left when the one line under `overrides.experience` is deleted; the
    // others are the same value written out.
    for empty in ["experience:", "experience: null", "experience: ~"] {
        let project = overridden(
            &format!("      {empty}\n"),
            "experience:\n  voiceChat: false\n",
        );
        let warning = emptied_warning("experience");
        for _ in 0..2 {
            let result = project.plan(&["--env", "production"], FakeTransport::new());
            assert_eq!(result.code, 0, "{empty}: {}", result.err);
            // The plan itself is the plan of a project with no experience: nothing is read.
            assert_eq!(
                result.out, "rollout plan: production (universe 100)\n\nPlan: no changes.\n",
                "{empty}"
            );
            assert!(result.requests().is_empty(), "{empty}");
            assert_eq!(result.err.matches("warning: ").count(), 1, "{}", result.err);
            assert!(result.err.contains(&warning), "{empty}: {}", result.err);
        }

        // With `--json` it is on standard error too. It is no note: a job stops on a plan that
        // has `notes`, and a section may be left out of an environment on purpose.
        let result = project.plan(
            &["--env", "production", "--json", "--detailed-exitcode"],
            FakeTransport::new(),
        );
        assert_eq!(result.code, 0, "{empty}: {}", result.err);
        assert!(result.err.contains(&warning), "{empty}: {}", result.err);
        let plan: Value = serde_json::from_str(&result.out).unwrap();
        assert!(plan.get("notes").is_none(), "{empty}: {plan}");
        assert_eq!(plan["warnings"], json!([]), "{empty}");
    }
}

#[test]
fn each_section_an_override_takes_away_has_its_own_warning() {
    let project = overridden(
        "      experience:\n      passes:\n",
        "experience:\n  voiceChat: false\npasses:\n  vip:\n    name: VIP\n",
    );
    let result = project.plan(&["--env", "production"], FakeTransport::new());
    assert_eq!(result.code, 0, "{}", result.err);
    assert_eq!(result.err.matches("warning: ").count(), 2, "{}", result.err);
    assert!(
        result.err.contains(&format!(
            "{}{}",
            emptied_warning("experience"),
            emptied_warning("passes")
        )),
        "{}",
        result.err
    );
}

#[test]
fn an_override_that_takes_no_whole_section_away_is_no_warning() {
    // A section with a value under it is merged, not removed.
    let merged = overridden(
        "      experience:\n        voiceChat: true\n",
        "experience:\n  voiceChat: false\n",
    );
    // A null for a section the project does not have removes nothing.
    let absent = overridden("      passes:\n", "experience:\n  voiceChat: false\n");
    // A null under a section removes one key of it, which is what an override is for.
    let one_key = overridden(
        "      experience:\n        voiceChat:\n",
        "experience:\n  voiceChat: false\n  active: true\n",
    );
    // A map with nothing in it is no null: it merges nothing in and takes nothing away.
    let empty_map = overridden(
        "      experience: {}\n",
        "experience:\n  voiceChat: false\n",
    );
    // What Roblox answers the one read each plan makes: `voiceChat` is read from the cloud API, and
    // `active`, which is all the third project has left, from the legacy one.
    for (name, project, body) in [
        ("merged", merged, cloud_body()),
        ("absent", absent, cloud_body()),
        ("one key", one_key, json!({"isActive": true})),
        ("empty map", empty_map, cloud_body()),
    ] {
        let transport = FakeTransport::new();
        transport.push_json(200, body);
        let result = project.plan(&["--env", "production"], transport);
        assert_eq!(result.code, 0, "{name}: {}", result.err);
        assert!(!result.err.contains("warning: "), "{name}: {}", result.err);
        assert!(!result.out.contains("note: "), "{name}: {}", result.out);
        // The experience is still planned: it is read.
        assert_eq!(result.requests().len(), 1, "{name}");
    }
}

#[test]
fn an_error_in_a_value_the_overrides_set_names_the_overrides() {
    // An unknown property, as any other error at an address: the address alone is the shared
    // section's too, where a person would find nothing wrong.
    let project = overridden(
        "      experience:\n        voiceChatt: true\n",
        "experience:\n  voiceChat: false\n",
    );
    let result = project.plan(&["--env", "production"], FakeTransport::new());
    assert_eq!(result.code, 1, "{}", result.out);
    assert!(
        result.err.ends_with(
            "\nerror: experience.voiceChatt (under environments.production.overrides): unknown property; did you mean `voiceChat`?\n"
        ),
        "{}",
        result.err
    );
    assert!(result.requests().is_empty());
}

#[test]
fn an_error_in_a_shared_value_names_no_overrides_though_they_set_another_value_of_the_section() {
    let project = overridden(
        "      experience:\n        active: true\n",
        "experience:\n  voiceChatt: false\n",
    );
    let result = project.plan(&["--env", "production"], FakeTransport::new());
    assert_eq!(result.code, 1, "{}", result.out);
    assert!(
        result.err.ends_with(
            "\nerror: experience.voiceChatt: unknown property; did you mean `voiceChat`?\n"
        ),
        "{}",
        result.err
    );
}

#[test]
fn an_error_in_a_fragments_value_names_the_fragment_and_one_the_overrides_set_names_them() {
    let text = "\
environments:
  production:
    universe: 100
  staging:
    universe: 200
    overrides:
      experience:
        visibility: public
state: local
experience:
  $include: game.experience.yml
";
    let project = Project::with_yml(text);
    project.write("game.experience.yml", "visibility: private\n");
    // Production reads the fragment's line, and is told the file. The message does not send a
    // person to `rollout.yml`, where the line is not.
    let result = project.plan(&["--env", "production"], FakeTransport::new());
    assert_eq!(result.code, 1, "{}", result.out);
    assert!(
        result.err.ends_with(&format!(
            "\nerror: experience.visibility (from game.experience.yml): {VISIBILITY_REFUSAL}\n"
        )),
        "{}",
        result.err
    );
    assert!(!VISIBILITY_REFUSAL.contains("rollout.yml"));
    // Staging's override replaces it, and staging is told the overrides.
    let result = project.plan(&["--env", "staging"], FakeTransport::new());
    assert_eq!(result.code, 1, "{}", result.out);
    assert!(
        result.err.ends_with(&format!(
            "\nerror: experience.visibility (under environments.staging.overrides): {VISIBILITY_REFUSAL}\n"
        )),
        "{}",
        result.err
    );
}

#[test]
fn a_project_that_does_not_set_visibility_plans_no_change_whatever_the_live_value_is() {
    for wire in ["PUBLIC", "PRIVATE"] {
        let project = Project::with_yml(&project_text("experience:\n  voiceChat: false\n"));
        let transport = FakeTransport::new();
        let mut body = cloud_body();
        body["visibility"] = json!(wire);
        transport.push_json(200, body);
        let result = project.plan(&["--env", "production", "--detailed-exitcode"], transport);
        assert_eq!(result.code, 0, "{}", result.err);
        assert!(
            result.out.ends_with("Plan: no changes.\n"),
            "{}",
            result.out
        );
        assert!(!result.out.contains("visibility"), "{}", result.out);
    }
}

#[test]
fn a_change_to_active_says_it_is_in_doubt_in_the_text_and_in_json() {
    let project = Project::with_yml(&project_text("experience:\n  active: true\n"));
    let transport = FakeTransport::new();
    transport.push_json(200, json!({"isActive": false}));
    let result = project.plan(&["--env", "production"], transport);
    assert_eq!(result.code, 0, "{}", result.err);
    assert_eq!(
        result.out,
        format!(
            "rollout plan: production (universe 100)\n\n~ experience\n    active: false \u{2192} true\n        in doubt: {ACTIVE_DOUBT}\n\nPlan: 1 to update.\nSome of these writes are in doubt: Roblox may refuse them, or not do what they ask; each says why.\n"
        )
    );

    let transport = FakeTransport::new();
    transport.push_json(200, json!({"isActive": false}));
    let result = project.plan(&["--env", "production", "--json"], transport);
    let value: Value = serde_json::from_str(&result.out).unwrap();
    assert_eq!(value["resources"][0]["changes"][0]["name"], "active");
    assert_eq!(value["resources"][0]["changes"][0]["doubt"], ACTIVE_DOUBT);
}

// ------------------------------------- an empty `overrides:`, and the address of an error where a key has a dot (round 78)

/// What a plan prints first on standard error for a project that keeps its state in its folder.
fn state_line(project: &Project, environment: &str) -> String {
    format!(
        "state: local ({})\n",
        project
            .0
            .join(".rollout")
            .join("state")
            .join(environment)
            .display()
    )
}

fn urls_of(result: &Outcome) -> Vec<String> {
    result
        .requests()
        .iter()
        .map(|r| format!("{:?} {}", r.method, r.url))
        .collect()
}

#[test]
fn an_overrides_key_with_nothing_under_it_plans_as_a_project_without_the_key() {
    let shared = "experience:\n  voiceChat: false\n";
    let without = Project::with_yml(&format!(
        "environments:\n  production:\n    universe: 100\nstate: local\n{shared}"
    ));
    let transport = FakeTransport::new();
    transport.push_json(200, cloud_body());
    let plain = without.plan(&["--env", "production"], transport);
    assert_eq!(plain.code, 0, "{}", plain.err);
    assert_eq!(plain.err, state_line(&without, "production"));
    assert_eq!(plain.requests().len(), 1);
    for empty in ["overrides:", "overrides: null", "overrides: ~"] {
        let project = Project::with_yml(&format!(
            "environments:\n  production:\n    universe: 100\n    {empty}\nstate: local\n{shared}"
        ));
        let transport = FakeTransport::new();
        transport.push_json(200, cloud_body());
        let result = project.plan(&["--env", "production"], transport);
        assert_eq!(result.code, plain.code, "{empty}");
        assert_eq!(result.out, plain.out, "{empty}");
        // The state line holds this project's own folder; nothing else is said, and no warning.
        assert_eq!(result.err, state_line(&project, "production"), "{empty}");
        assert_eq!(urls_of(&result), urls_of(&plain), "{empty}");
    }
}

#[test]
fn an_overrides_key_that_is_no_map_is_still_refused_with_its_words() {
    for (written, kind) in [("5", "number"), ("[]", "list")] {
        let project = Project::with_yml(&format!(
            "environments:\n  production:\n    universe: 100\n    overrides: {written}\nstate: local\n"
        ));
        let result = project.plan(&["--env", "production"], FakeTransport::new());
        assert_eq!(result.code, 1, "{written}");
        assert!(result.out.is_empty(), "{written}");
        assert_eq!(
            result.err,
            format!(
                "error: {}: invalid project: environments.production.overrides: expected a map, found {kind}\n",
                project.0.join("rollout.yml").display()
            ),
            "{written}"
        );
        assert!(result.requests().is_empty(), "{written}");
    }
}

const PASS_LABELS: &str = "vip:\n  name: VIP\nvip.gold:\n  pric: 5\n";

#[test]
fn n15_a_null_on_the_way_does_not_make_the_overrides_the_cause_of_an_error_in_a_fragment() {
    // The fragment holds the labels `vip` and `vip.gold`, and `vip.gold` has a misspelled property. The
    // overrides take away `vip`, which is another label.
    let project = Project::with_yml(
        "environments:\n  production:\n    universe: 100\n    overrides:\n      passes:\n        vip:\nstate: local\npasses:\n  $include: shop.passes.yml\n",
    );
    project.write("shop.passes.yml", PASS_LABELS);
    let result = project.plan(&["--env", "production"], FakeTransport::new());
    assert_eq!(result.code, 1, "{}", result.out);
    assert_eq!(
        result.err,
        format!(
            "{}error: passes.vip.gold.pric (from shop.passes.yml): unknown property; did you mean `price`?\n",
            state_line(&project, "production")
        )
    );
    assert!(result.requests().is_empty());
}

#[test]
fn n14_the_same_error_in_rollout_yml_is_bare() {
    let project = Project::with_yml(
        "environments:\n  production:\n    universe: 100\n    overrides:\n      passes:\n        vip:\nstate: local\npasses:\n  vip:\n    name: VIP\n  vip.gold:\n    pric: 5\n",
    );
    let result = project.plan(&["--env", "production"], FakeTransport::new());
    assert_eq!(result.code, 1, "{}", result.out);
    assert_eq!(
        result.err,
        format!(
            "{}error: passes.vip.gold.pric: unknown property; did you mean `price`?\n",
            state_line(&project, "production")
        )
    );
    assert!(result.requests().is_empty());
}

#[test]
fn a_dotted_key_at_the_top_of_the_overrides_is_read_as_the_overrides_own() {
    let project = overridden(
        "      experience.visibility: public\n",
        "experience:\n  voiceChat: false\n",
    );
    let result = project.plan(&["--env", "production"], FakeTransport::new());
    assert_eq!(result.code, 1, "{}", result.out);
    let known = result
        .err
        .strip_prefix(&state_line(&project, "production"))
        .unwrap()
        .to_owned();
    assert_eq!(
        known,
        "error: experience.visibility (under environments.production.overrides): unknown section; known sections: experience, places, passes, products, badges, secrets, notifications, events, playerAttributes, serverAttributes, scoringConfigurations, customSignals, analyticsAlerts, logAttributeRules, thumbnails, assets, assetVersions, configs, configRevisions, languages, translations, translators, translatorGroups, translatorGroupRoles, plugins, dashboards, icons, groupEvents, adCreatives, adCampaigns, homepageThumbnails, homepagePersonalizations, creatorStoreProducts, localizedThumbnails, localizationEntries, experiments, autoGeneratedLogRules, ignoredLogRules, videoThumbnails, assetQuotas
"
    );
    assert!(result.requests().is_empty());
}

#[test]
fn a_label_with_dots_that_the_overrides_add_names_the_overrides() {
    let project = overridden(
        "      passes:\n        v.i.p:\n          pric: 5\n",
        "experience:\n  voiceChat: false\n",
    );
    let result = project.plan(&["--env", "production"], FakeTransport::new());
    assert_eq!(result.code, 1, "{}", result.out);
    assert_eq!(
        result.err,
        format!(
            "{}error: passes.v.i.p.pric (under environments.production.overrides): unknown property; did you mean `price`?\n",
            state_line(&project, "production")
        )
    );
    assert!(result.requests().is_empty());
}

#[test]
fn an_error_in_an_observe_list_the_overrides_set_names_the_overrides_as_one_at_observe_does() {
    let project = overridden(
        "      observe: [nonsense]\n",
        "experience:\n  voiceChat: false\n",
    );
    let result = project.plan(&["--env", "production"], FakeTransport::new());
    assert_eq!(result.code, 1, "{}", result.out);
    let known = result
        .err
        .strip_prefix(&state_line(&project, "production"))
        .unwrap()
        .to_owned();
    assert_eq!(
        known,
        "error: observe[0] (under environments.production.overrides): `nonsense` is not a section of any kind; the sections rollout can observe are: assetVersions, configRevisions, autoGeneratedLogRules, ignoredLogRules, videoThumbnails, assetQuotas
"
    );
    assert!(result.requests().is_empty());
}
