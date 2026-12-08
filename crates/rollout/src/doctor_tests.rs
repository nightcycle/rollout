#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};

use rollout_http::testing::{FakeClock, FakeTransport};
use serde_json::{Value, json};

use super::*;
use crate::apply_tests::{directory_outside_any_repository, git, git_detached, git_on_branch};
use crate::run_with_patches;

const KEY: &str = "doctor-test-key-placeholder";
const COOKIE: &str = "doctor-test-cookie-placeholder";
const USER_NAME: &str = "doctor-private-test-identity";
const USER_ID: u64 = 987_654_321;
const NOTHING_NO_PROJECT: &str = "Result: nothing was checked against Roblox: no universe is selected. Pass --universe to choose an experience.\n";
const NOTHING_PROJECT: &str = "Result: nothing was checked against Roblox: no universe is selected. Pass --env to choose an environment.\n";
const BASE: &str = "\
environments:
  production:
    universe: 100
    branches: [doctor-test-branch]
  staging:
    universe: 200
    branches: [no-such-branch-abc]
";

struct Outcome {
    code: i32,
    out: String,
    err: String,
    requests: Vec<HttpRequest>,
}

impl Outcome {
    fn json(&self) -> Value {
        serde_json::from_str(&self.out).unwrap()
    }
}

fn base() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/w-spec/doctor-scratch")
}

struct Project(PathBuf);

impl Project {
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = base().join(format!(
            "doctor-{}-{stamp}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path.canonicalize().unwrap())
    }

    fn with_yml(text: &str) -> Self {
        let project = Self::new();
        project.write("rollout.yml", text);
        project
    }

    /// A project that keeps its state in its folder. Doctor reads no state, but a project that
    /// says nothing now has its data store checked too, with a request of its own: these tests are
    /// about the rest, and [`Project::undecided`] is for the data store.
    fn with_sections(text: &str) -> Self {
        Self::with_yml(&format!("{BASE}state: local\n{text}"))
    }

    /// A project whose file says nothing about where its state lives, so the data store is used.
    fn undecided(text: &str) -> Self {
        Self::with_yml(&format!("{BASE}{text}"))
    }

    fn write(&self, name: &str, text: &str) {
        let path = self.0.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn doctor(
        &self,
        args: &[&str],
        transport: FakeTransport,
        env: &dyn Fn(&str) -> Option<String>,
    ) -> Outcome {
        self.doctor_up_to(2, args, transport, env)
    }

    /// As [`Project::doctor`], for a project that also has its state's data store checked: one
    /// more request than a credential each.
    fn doctor_up_to(
        &self,
        most_requests: usize,
        args: &[&str],
        transport: FakeTransport,
        env: &dyn Fn(&str) -> Option<String>,
    ) -> Outcome {
        let before = directory_listing(&self.0);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let mut argv = vec!["rollout", "doctor", "--project", self.0.to_str().unwrap()];
        argv.extend_from_slice(args);
        let mut out = Vec::new();
        let mut err = Vec::new();
        let code = runtime.block_on(run_with_patches(
            argv.into_iter().map(str::to_owned),
            env,
            transport.clone(),
            FakeClock::new(),
            &mut out,
            &mut err,
            // Doctor must use its project's patches, not this unrelated directory.
            Some(&self.0.join("unrelated-patches")),
        ));
        let outcome = Outcome {
            code,
            out: String::from_utf8_lossy(&out).into_owned(),
            err: String::from_utf8_lossy(&err).into_owned(),
            requests: transport.requests(),
        };
        for private in [KEY, COOKIE, USER_NAME, &USER_ID.to_string()] {
            assert!(!outcome.out.contains(private), "private data on stdout");
            assert!(!outcome.err.contains(private), "private data on stderr");
        }
        assert!(outcome.requests.len() <= most_requests, "too many requests");
        assert!(
            outcome
                .requests
                .iter()
                .all(|request| request.method == Method::Get)
        );
        assert_eq!(directory_listing(&self.0), before, "doctor wrote files");
        outcome
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        if let Ok(base) = base().canonicalize()
            && self.0.starts_with(&base)
            && self.0 != base
        {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

fn directory_listing(dir: &Path) -> Vec<(PathBuf, Option<Vec<u8>>)> {
    let mut found = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(path) = stack.pop() {
        for entry in std::fs::read_dir(path).unwrap() {
            let path = entry.unwrap().path();
            let name = path.strip_prefix(dir).unwrap().to_path_buf();
            if path.is_dir() {
                found.push((name, None));
                stack.push(path);
            } else {
                found.push((name, Some(std::fs::read(path).unwrap())));
            }
        }
    }
    found.sort();
    found
}

fn no_credentials(_: &str) -> Option<String> {
    None
}

fn key_only(name: &str) -> Option<String> {
    (name == "ROLLOUT_API_KEY").then(|| KEY.to_owned())
}

fn both_credentials(name: &str) -> Option<String> {
    match name {
        "ROLLOUT_API_KEY" => Some(KEY.to_owned()),
        "ROBLOSECURITY" => Some(COOKIE.to_owned()),
        _ => None,
    }
}

fn success(cookie: bool) -> FakeTransport {
    let transport = FakeTransport::new();
    transport.push_json(200, json!({"path": "universes/100"}));
    if cookie {
        transport.push_json(
            200,
            json!({"id": USER_ID, "name": USER_NAME, "displayName": USER_NAME}),
        );
    }
    transport
}

fn header<'a>(request: &'a HttpRequest, name: &str) -> Option<&'a str> {
    request
        .headers
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.as_str())
}

#[test]
fn no_project_or_universe_checks_nothing_so_it_is_not_ok_unless_offline() {
    let project = Project::new();
    for lookup in [
        &no_credentials as &dyn Fn(&str) -> Option<String>,
        &both_credentials,
    ] {
        let result = project.doctor(&["--json"], FakeTransport::new(), lookup);
        assert_eq!(result.code, 1, "{}", result.err);
        assert!(result.requests.is_empty());
        assert!(result.err.is_empty());
        let value = result.json();
        assert_eq!(value["healthy"], false);
        assert_eq!(value["environment"], Value::Null);
        assert_eq!(value["universe"], Value::Null);
        for check in ["apiKey", "cookie"] {
            assert_eq!(value["credentials"][check]["status"], "notRun");
            assert!(
                value["credentials"][check]["message"]
                    .as_str()
                    .unwrap()
                    .contains("no universe")
            );
        }
        assert!(!value["cookieProperties"].as_array().unwrap().is_empty());
    }
    let result = project.doctor(&[], FakeTransport::new(), &no_credentials);
    assert!(result.out.starts_with("rollout doctor\n\nCredentials\n"));
    assert!(result.out.contains("API key: not run - no universe"));
    assert!(result.out.contains("cookie:  not run - no universe"));
    assert!(result.out.contains("Properties that need a cookie\n"));
    assert!(
        result
            .out
            .contains("places.*.serverFill - GET develop/v2/places/{placeId}")
    );
    // No key and no universe: one line says both.
    assert!(
        result
            .out
            .contains("ROLLOUT_API_KEY is not set and no universe is selected")
    );
    assert_eq!(result.code, 1);
    let result = project.doctor(&[], FakeTransport::new(), &both_credentials);
    assert!(result.out.ends_with(NOTHING_NO_PROJECT), "{}", result.out);
    // Offline, the result is about the files alone.
    let result = project.doctor(&["--offline"], FakeTransport::new(), &no_credentials);
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(result.out.ends_with("Result: ok\n"));
    let offline = ["--offline", "--json"];
    let value = project
        .doctor(&offline, FakeTransport::new(), &no_credentials)
        .json();
    assert_eq!(value["healthy"], true);
}

#[test]
fn no_project_with_a_universe_checks_each_available_credential_once() {
    let project = Project::new();
    for cookie in [false, true] {
        let lookup: &dyn Fn(&str) -> Option<String> =
            if cookie { &both_credentials } else { &key_only };
        let result = project.doctor(&["--universe", "100"], success(cookie), lookup);
        assert_eq!(result.code, 0, "{}", result.out);
        assert!(result.out.starts_with("rollout doctor (universe 100)\n"));
        assert_eq!(result.requests.len(), if cookie { 2 } else { 1 });
        assert_eq!(
            result.requests[0].url,
            "https://apis.roblox.com/cloud/v2/universes/100"
        );
        assert!(header(&result.requests[0], "x-api-key").is_some());
        assert!(header(&result.requests[0], "cookie").is_none());
        if cookie {
            assert_eq!(
                result.requests[1].url,
                "https://users.roblox.com/v1/users/authenticated"
            );
            assert!(header(&result.requests[1], "cookie").is_some());
            assert!(header(&result.requests[1], "x-api-key").is_none());
            assert!(result.out.contains("cookie:  ok - cookie is valid"));
        } else {
            assert!(result.out.contains("cookie:  not set"));
        }
    }
}

#[test]
fn cloud_properties_do_not_require_a_cookie_but_all_scopes_are_reported() {
    let project = Project::with_sections(
        "experience:\n  voiceChat: false\n  devices: [desktop]\nplaces:\n  start:\n    maxPlayers: 20\n",
    );
    let result = project.doctor(&["--env", "production"], success(false), &key_only);
    assert_eq!(result.code, 0, "{}", result.out);
    assert!(
        result
            .out
            .starts_with("rollout doctor: production (universe 100)\n")
    );
    assert!(
        result
            .out
            .contains("nothing this project sets needs a cookie\n")
    );
    let builtin = rollout_overlay::builtin().unwrap().len();
    assert!(result.out.contains(&format!(
        "Overlays ({builtin} built-in, 0 project)\n  all active"
    )));
    assert!(result.out.ends_with("Result: ok\n"));
    let value = project
        .doctor(
            &["--env", "production", "--offline", "--json"],
            FakeTransport::new(),
            &key_only,
        )
        .json();
    let baseline = Project::new()
        .doctor(&["--json"], FakeTransport::new(), &no_credentials)
        .json();
    assert_eq!(value["scopes"], baseline["scopes"]);
    assert_eq!(value["operations"], baseline["operations"]);
    let scopes = value["scopes"].as_array().unwrap();
    assert!(!scopes.is_empty());
    for scope in scopes {
        assert!(
            result
                .out
                .contains(&format!("\n  {}\n", scope.as_str().unwrap()))
        );
    }
}

#[test]
fn genre_requires_a_cookie_and_a_valid_cookie_makes_the_project_healthy() {
    let project = Project::with_sections("experience:\n  genre: adventure\n");
    for cookie in [false, true] {
        let lookup: &dyn Fn(&str) -> Option<String> =
            if cookie { &both_credentials } else { &key_only };
        let result = project.doctor(&["--env", "production"], success(cookie), lookup);
        assert_eq!(result.code, i32::from(!cookie), "{}", result.out);
        assert!(
            result
                .out
                .contains("Needs a cookie (1 property this project sets)")
        );
        assert!(
            result
                .out
                .contains("experience.genre - GET develop/v1/universes/{universeId}/configuration")
        );
        assert!(!result.out.contains("experience.avatar"));
        if cookie {
            assert!(result.out.ends_with("Result: ok\n"));
        } else {
            assert!(
                result
                    .out
                    .ends_with("Result: this project needs a cookie, and none is set.\n")
            );
        }
    }
}

#[test]
fn labeled_properties_use_the_section_wildcard_and_are_deduplicated() {
    let project = Project::with_sections(
        "places:\n  start:\n    serverFill: maximum\n  other:\n    serverFill: maximum\n    reservedSlots: 2\n",
    );
    let result = project.doctor(
        &["--env", "production", "--offline"],
        FakeTransport::new(),
        &both_credentials,
    );
    assert_eq!(result.code, 0);
    assert!(
        result
            .out
            .contains("Needs a cookie (2 properties this project sets)")
    );
    assert_eq!(result.out.matches("places.*.serverFill -").count(), 1);
    assert!(
        result
            .out
            .contains("places.*.reservedSlots - GET develop/v2/places/{placeId}")
    );
}

#[test]
fn key_only_policy_disables_the_cookie_even_when_it_is_set() {
    let project = Project::with_sections("auth: key-only\nexperience:\n  genre: adventure\n");
    for lookup in [
        &key_only as &dyn Fn(&str) -> Option<String>,
        &both_credentials,
    ] {
        let result = project.doctor(&["--env", "production"], success(false), lookup);
        assert_eq!(result.code, 1);
        assert_eq!(result.requests.len(), 1);
        assert!(
            result
                .requests
                .iter()
                .all(|request| header(request, "cookie").is_none())
        );
        assert!(
            result
                .out
                .contains("cookie:  not run - cookie auth is disabled (key-only)")
        );
        assert!(result.out.ends_with(
            "Result: this project needs a cookie, but auth: key-only disables cookie auth.\n"
        ));
    }
}

#[test]
fn failed_key_checks_report_the_message_before_cookie_requirements() {
    let project = Project::with_sections("experience:\n  genre: adventure\n");
    for (status, message) in [
        (401, "API key is not valid (HTTP 401)"),
        (
            403,
            "API key works, but cannot see experience 100 (HTTP 403)",
        ),
        (
            404,
            "API key works, but cannot see experience 100 (HTTP 404)",
        ),
    ] {
        let transport = FakeTransport::new();
        transport.push_json(
            status,
            json!({"message": format!("{KEY} {COOKIE} {USER_NAME} {USER_ID}")}),
        );
        let result = project.doctor(&["--env", "production"], transport, &key_only);
        assert_eq!(result.code, 1);
        assert!(result.out.contains(&format!("API key: failed - {message}")));
        assert!(result.out.ends_with(&format!("Result: {message}\n")));
        assert_eq!(result.requests.len(), 1);
    }
}

#[test]
fn failed_cookie_is_unhealthy_and_never_exposes_its_response_body() {
    let project = Project::with_sections("experience:\n  voiceChat: true\n");
    for status in [401, 403, 418, 500] {
        for json_output in [false, true] {
            let transport = success(false);
            transport.push_json(status, json!({"message": format!("{KEY} {COOKIE} {USER_NAME} {USER_ID}"), "id": USER_ID, "name": USER_NAME}));
            let mut args = vec!["--env", "production"];
            if json_output {
                args.push("--json");
            }
            let result = project.doctor(&args, transport, &both_credentials);
            assert_eq!(result.code, 1);
            assert_eq!(result.requests.len(), 2);
            if json_output {
                let value = result.json();
                assert_eq!(value["healthy"], false);
                assert_eq!(value["credentials"]["cookie"]["status"], "failed");
            } else if status == 401 {
                assert!(
                    result
                        .out
                        .ends_with("Result: cookie is not valid or has expired (HTTP 401)\n")
                );
            }
        }
    }
}

#[test]
fn offline_never_requests_even_with_universe_and_credentials() {
    let project = Project::with_sections("experience:\n  genre: adventure\n");
    for lookup in [
        &both_credentials as &dyn Fn(&str) -> Option<String>,
        &no_credentials,
    ] {
        let result = project.doctor(
            &[
                "--env",
                "production",
                "--universe",
                "300",
                "--offline",
                "--json",
            ],
            FakeTransport::new(),
            lookup,
        );
        assert!(result.requests.is_empty());
        let value = result.json();
        assert_eq!(value["universe"], "300");
        for check in ["apiKey", "cookie"] {
            assert_eq!(value["credentials"][check]["status"], "notRun");
            assert!(
                value["credentials"][check]["message"]
                    .as_str()
                    .unwrap()
                    .contains("--offline")
            );
        }
    }
}

const STALE: &str = "rollout-patch: {reason: Already public}\noperations:\n  'GET badges/v1/badges/{badgeId}': {security: []}\n";

#[test]
fn stale_overlays_are_listed_as_warnings_with_a_success_exit() {
    let project = Project::with_sections("experience:\n  voiceChat: true\n");
    project.write("patches/stale.yml", STALE);
    project.write("unrelated-patches/broken.yml", "[");
    let result = project.doctor(
        &["--env", "production", "--offline"],
        FakeTransport::new(),
        &no_credentials,
    );
    assert_eq!(result.code, 0, "{}", result.err);
    let builtin = rollout_overlay::builtin().unwrap().len();
    assert!(
        result
            .out
            .contains(&format!("Overlays ({builtin} built-in, 1 project)"))
    );
    assert!(
        result
            .out
            .contains("stale (project): stale: can be deleted")
    );
    assert!(result.out.ends_with("Result: ok, with 1 stale overlay\n"));
    project.write("patches/stale-too.yml", STALE);
    // Doctor needs the environment named: the scratch folder is in the checkout, whose HEAD is detached in CI.
    let result = project.doctor(
        &["--env", "production", "--offline"],
        FakeTransport::new(),
        &no_credentials,
    );
    assert!(result.out.ends_with("Result: ok, with 2 stale overlays\n"));
}

#[test]
fn json_is_only_the_engine_report_plus_environment_universe_overlays_and_health() {
    let project = Project::with_sections("experience:\n  genre: adventure\n");
    project.write("patches/stale.yml", STALE);
    let result = project.doctor(
        &["--env", "production", "--json"],
        success(true),
        &both_credentials,
    );
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(result.err.is_empty());
    let value = result.json();
    assert_eq!(value.as_object().unwrap().len(), 13);
    assert_eq!(value["environment"], "production");
    assert_eq!(value["universe"], "100");
    assert_eq!(value["healthy"], true);
    assert_eq!(
        value["overlays"],
        json!([
            {"name": "analytics-alert-create-required", "origin": "built-in", "active": true},
            {"name": "asset-create-required", "origin": "built-in", "active": true},
            {"name": "asset-scopes-are-alternatives", "origin": "built-in", "active": true},
            {"name": "conditional-rule-empty-is-dropped", "origin": "built-in", "active": true},
            {"name": "config-revision-skip-does-not-page", "origin": "built-in", "active": true},
            {"name": "event-create-required", "origin": "built-in", "active": true},
            {"name": "experiment-state-filter-not-deleted", "origin": "built-in", "active": true},
            {"name": "legacy-settings-text", "origin": "built-in", "active": true},
            {"name": "localization-reads-cookie", "origin": "built-in", "active": true},
            {"name": "localization-scope-not-offered", "origin": "built-in", "active": true},
            {"name": "log-rule-list-status", "origin": "built-in", "active": true},
            {"name": "place-list-items", "origin": "built-in", "active": true},
            {"name": "public-reads", "origin": "built-in", "active": true},
            {"name": "repository-names-roblox-allows", "origin": "built-in", "active": true},
            {"name": "target-languages-read-cookie", "origin": "built-in", "active": true},
            {"name": "translation-quota-refresh-text", "origin": "built-in", "active": true},
            {"name": "stale", "origin": "project", "active": false},
        ])
    );
    assert_eq!(
        value["cookieProperties"],
        json!([{
            "kind": "experience", "property": "genre", "operation": "GET develop/v1/universes/{universeId}/configuration"
        }])
    );
    assert_eq!(value["unknownOperations"], json!([]));
    assert_eq!(value["credentials"]["apiKey"]["status"], "ok");
    assert_eq!(value["credentials"]["cookie"]["status"], "ok");
    assert!(value["operations"].is_array());
    assert!(value["scopes"].is_array());
}

#[test]
fn no_matching_environment_uses_base_sections_and_no_universe() {
    let project = Project::with_sections("experience:\n  genre: adventure\n");
    // A branch of its own that no environment names, whatever the checkout is on.
    git_on_branch(&project.0, "no-environment-here");
    let result = project.doctor(&["--json"], FakeTransport::new(), &no_credentials);
    assert_eq!(result.code, 1);
    let value = result.json();
    assert_eq!(value["healthy"], false);
    assert_eq!(value["environment"], Value::Null);
    assert_eq!(value["universe"], Value::Null);
    assert_eq!(value["cookieProperties"][0]["property"], "genre");
    assert!(result.requests.is_empty());
    let result = project.doctor(&["--universe", "300"], success(true), &both_credentials);
    assert_eq!(result.code, 0);
    assert!(result.requests[0].url.ends_with("/300"));
}

#[test]
fn branch_selection_overrides_and_universe_precedence_match_the_project() {
    let project = Project::with_yml(
        "environments:\n  production:\n    universe: 100\n    branches: [doctor-test-branch]\n    overrides:\n      experience:\n        genre: adventure\nstate: local\nexperience:\n  voiceChat: true\n",
    );
    let init = std::process::Command::new("git")
        .args(["init", "--quiet", "--initial-branch=doctor-test-branch"])
        .current_dir(&project.0)
        .output()
        .unwrap();
    assert!(init.status.success());
    let result = project.doctor(&["--universe", "300", "--json"], success(false), &key_only);
    assert_eq!(result.code, 1);
    assert!(result.requests[0].url.ends_with("/300"));
    let value = result.json();
    assert_eq!(value["environment"], "production");
    assert_eq!(value["universe"], "300");
    assert_eq!(value["cookieProperties"][0]["property"], "genre");
}

#[test]
fn resource_patches_change_the_analysis_and_are_active_without_spec_changes() {
    let project = Project::with_sections("experience:\n  genre: adventure\n");
    project.write("patches/resource.yml", "rollout-patch: {reason: Use a public source}\nresources:\n  experience:\n    properties:\n      genre:\n        read: public:/genre\n");
    let result = project.doctor(
        &["--env", "production", "--offline", "--json"],
        FakeTransport::new(),
        &both_credentials,
    );
    assert_eq!(result.code, 0, "{}", result.err);
    let value = result.json();
    assert_eq!(value["cookieProperties"], json!([]));
    assert_eq!(value["overlays"][2]["active"], true);
}

#[test]
fn unknown_operations_take_priority_over_failed_credentials_and_cookie_needs() {
    let project = Project::with_sections("experience:\n  genre: adventure\n");
    project.write("patches/unknown.yml", "rollout-patch: {reason: Unknown source}\nresources:\n  experience:\n    read:\n      cloud:\n        op: GET missing/v1/operation\n");
    let transport = FakeTransport::new();
    transport.push_json(401, json!({}));
    let result = project.doctor(&["--env", "production"], transport, &key_only);
    assert_eq!(result.code, 1);
    assert!(
        result
            .out
            .ends_with("Result: unknown operation `GET missing/v1/operation`\n")
    );
    let result = project.doctor(
        &["--env", "production", "--offline", "--json"],
        FakeTransport::new(),
        &no_credentials,
    );
    assert_eq!(
        result.json()["unknownOperations"],
        json!(["GET missing/v1/operation"])
    );
    assert_eq!(result.json()["healthy"], false);
}

#[test]
fn invalid_project_environment_universe_and_failed_overlays_make_no_requests() {
    let project = Project::with_yml("environments: [1]\n");
    let result = project.doctor(&[], FakeTransport::new(), &both_credentials);
    assert_eq!(result.code, 1);
    assert!(result.out.is_empty());
    assert!(result.err.contains("rollout.yml"));
    assert!(result.requests.is_empty());
    project.write("rollout.yml", BASE);
    let result = project.doctor(&["--env", "nope"], FakeTransport::new(), &both_credentials);
    assert_eq!(result.code, 1);
    assert!(result.err.contains("unknown environment `nope`"));
    assert!(result.requests.is_empty());
    for universe in ["", "abc", "1.5", "+1"] {
        let result = project.doctor(
            &["--universe", universe],
            FakeTransport::new(),
            &both_credentials,
        );
        assert_eq!(result.code, 64);
        assert!(result.err.contains("--universe must be a string of digits"));
        assert!(result.requests.is_empty());
    }
    for patch in [
        "[",
        "rollout-patch: {reason: Missing operation}\noperations:\n  'GET missing/v1/operation': {}\n",
        "rollout-patch: {reason: Bad definition}\nresources:\n  experience:\n    properties:\n      genre: {type: bad-type}\n",
    ] {
        project.write("patches/broken.yml", patch);
        let result = project.doctor(
            &["--env", "production", "--json"],
            FakeTransport::new(),
            &both_credentials,
        );
        assert_eq!(result.code, 1);
        assert!(result.out.is_empty());
        assert!(result.err.starts_with("error: "));
        assert!(result.requests.is_empty());
    }
}

#[test]
fn transient_failures_and_csrf_challenges_cannot_add_requests() {
    let project = Project::new();
    for status in [429, 500, 502, 503, 504] {
        let transport = FakeTransport::new();
        transport.push_json(status, json!({}));
        transport.push_json(status, json!({}));
        let result = project.doctor(&["--universe", "100"], transport, &both_credentials);
        assert_eq!(result.code, 1);
        assert_eq!(result.requests.len(), 2);
    }
    let transport = success(false);
    transport.push_response(
        403,
        vec![("x-csrf-token".to_owned(), "test-csrf-token".to_owned())],
        b"{}".to_vec(),
    );
    transport.push_json(200, json!({}));
    let result = project.doctor(&["--universe", "100"], transport.clone(), &both_credentials);
    assert_eq!(result.code, 1);
    assert_eq!(result.requests.len(), 2);
    assert_eq!(transport.remaining(), 1);
}

#[test]
fn transport_errors_do_not_retry_or_leak_private_details() {
    let project = Project::new();
    for error in [
        TransportError::Timeout,
        TransportError::Connect(format!("{KEY} {COOKIE} {USER_NAME} {USER_ID}")),
        TransportError::Other(format!("{KEY} {COOKIE} {USER_NAME} {USER_ID}")),
    ] {
        let transport = FakeTransport::new();
        transport.push_error(error);
        transport.push_json(200, json!({"id": USER_ID, "name": USER_NAME}));
        let result = project.doctor(
            &["--universe", "100", "--json"],
            transport,
            &both_credentials,
        );
        assert_eq!(result.code, 1);
        assert_eq!(result.requests.len(), 2);
        assert_eq!(result.json()["credentials"]["apiKey"]["status"], "failed");
    }
}

#[test]
fn absent_key_skips_only_the_key_check_when_a_cookie_is_available() {
    let project = Project::new();
    let transport = FakeTransport::new();
    transport.push_json(200, json!({"id": USER_ID, "name": USER_NAME}));
    let result = project.doctor(&["--universe", "100", "--json"], transport, &|name| {
        (name == "ROBLOSECURITY").then(|| COOKIE.to_owned())
    });
    // The cookie is still checked, but without the key the result is not ok.
    assert_eq!(result.code, 1);
    assert_eq!(result.requests.len(), 1);
    assert!(result.requests[0].url.ends_with("/authenticated"));
    assert_eq!(result.json()["credentials"]["apiKey"]["status"], "notRun");
}

#[test]
fn doctor_does_not_read_or_write_state() {
    let project = Project::with_sections("experience:\n  voiceChat: true\n");
    project.write(".rollout/state/production/state.json", "invalid state");
    let result = project.doctor(&["--env", "production"], success(false), &key_only);
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(result.err.is_empty());
}

#[test]
fn empty_scope_and_cookie_lists_have_explicit_text() {
    let mut report = Report {
        state: StateBackend::Local,
        state_store: None,
        doctor: DoctorReport {
            operations: Vec::new(),
            scopes: Vec::new(),
            cookie_properties: Vec::new(),
            unknown_operations: Vec::new(),
            credentials: None,
        },
        environment: None,
        universe: None,
        definitions: Vec::new(),
        overlays: Vec::new(),
        write_scopes: Vec::new(),
        cookie_writes: Vec::new(),
        values: None,
        has_project: false,
        nothing_checked: false,
        no_key: false,
        has_cookie: false,
        policy: CookiePolicy::Allow,
    };
    let mut out = Vec::new();
    print_text(&report, &mut out).unwrap();
    let text = String::from_utf8(out).unwrap();
    assert!(text.contains("Scopes the API key needs (0)\n  none\n"));
    assert!(text.contains("Properties that need a cookie\n  none\n"));
    report.has_project = true;
    let mut out = Vec::new();
    print_text(&report, &mut out).unwrap();
    assert!(
        String::from_utf8(out)
            .unwrap()
            .contains("nothing this project sets needs a cookie\n")
    );
}

#[test]
fn credential_transport_rejects_non_get_without_forwarding() {
    let transport = FakeTransport::new();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let request = HttpRequest::new(Method::Post, "https://example.invalid");
    let error = runtime
        .block_on(CredentialTransport(transport.clone()).send(&request))
        .unwrap_err();
    assert!(error.to_string().contains("only permits GET"));
    assert!(transport.requests().is_empty());
}

const WRITE_SECTIONS: &str = "experience:\n  voiceChat: false\n  genre: adventure\n";
const GENRE_WRITE: &str = "PATCH develop/v2/universes/{universeId}/configuration";

fn offline_json(project: &Project, lookup: &dyn Fn(&str) -> Option<String>) -> Value {
    project
        .doctor(
            &["--env", "production", "--offline", "--json"],
            FakeTransport::new(),
            lookup,
        )
        .json()
}

#[test]
fn apply_sections_list_extra_scopes_and_cookie_only_writes_for_a_project() {
    let project = Project::with_sections(WRITE_SECTIONS);
    let value = offline_json(&project, &both_credentials);
    let read_scopes: Vec<&str> = value["scopes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|scope| scope.as_str().unwrap())
        .collect();
    let write_scopes: Vec<&str> = value["writeScopes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|scope| scope.as_str().unwrap())
        .collect();
    assert!(write_scopes.contains(&"universe:write"), "{write_scopes:?}");
    let extra: Vec<&str> = write_scopes
        .iter()
        .copied()
        .filter(|scope| !read_scopes.contains(scope))
        .collect();
    assert!(!extra.is_empty());

    let result = project.doctor(
        &["--env", "production", "--offline"],
        FakeTransport::new(),
        &both_credentials,
    );
    assert_eq!(result.code, 0, "{}{}", result.out, result.err);
    let heading = format!("\nScopes the API key needs to apply ({})\n", extra.len());
    let start = result.out.find(&heading).expect(&result.out);
    let section = &result.out[start + heading.len()..];
    let section = &section[..section.find("\n\n").unwrap_or(section.len())];
    let listed: Vec<&str> = section.lines().map(str::trim).collect();
    assert_eq!(listed, extra);
    // The section sits after the read scopes and before the cookie section.
    assert!(result.out.find("Scopes the API key needs (").unwrap() < start);
    assert!(start < result.out.find("Needs a cookie (").unwrap());

    assert!(
        result
            .out
            .contains("\nNeeds a cookie to write (1 property this project sets)\n"),
        "{}",
        result.out
    );
    assert!(
        result
            .out
            .contains(&format!("  experience.genre - {GENRE_WRITE}\n"))
    );
    assert!(!result.out.contains("experience.voiceChat -"));
    assert!(
        result.out.find("Needs a cookie to write").unwrap()
            > result.out.find("Needs a cookie (").unwrap()
    );
}

/// The pin of creator-docs 1527460 lists `universe-places:write` and `universe:publish` beside
/// `asset:write` for the asset update and its operation read, as scopes accepted instead of
/// `asset:write` for a place. `asset-scopes-are-alternatives` keeps the base scope, so doctor asks
/// an asset project for what 0.8.0 asked, with the earlier pin: `asset:write` to write, and
/// `asset:read` to read.
#[test]
fn doctor_asks_an_asset_project_for_the_base_asset_scopes_only() {
    let project = Project::with_sections(
        "assets:\n  logo: { type: decal, name: Logo, creator: { user: \"1\" }, file: logo.png }\n",
    );
    project.write("logo.png", "bytes");
    let value = offline_json(&project, &both_credentials);
    let list = |key: &str| -> Vec<String> {
        value[key]
            .as_array()
            .unwrap()
            .iter()
            .map(|scope| scope.as_str().unwrap().to_owned())
            .collect()
    };
    for (key, wanted) in [
        ("scopes", &["asset:read"][..]),
        ("writeScopes", &["asset:write"][..]),
    ] {
        let scopes = list(key);
        assert!(
            !scopes.iter().any(|s| s == "universe-places:write"),
            "{key} {scopes:?}"
        );
        assert!(
            !scopes.iter().any(|s| s == "universe:publish"),
            "{key} {scopes:?}"
        );
        let asset: Vec<&str> = scopes
            .iter()
            .map(String::as_str)
            .filter(|s| s.starts_with("asset:"))
            .collect();
        assert_eq!(asset, wanted, "{key}");
    }
    for operation in value["operations"].as_array().unwrap() {
        let name = operation["operation"].as_str().unwrap();
        if name == "PATCH apis/assets/v1/assets/{assetId}"
            || name == "GET apis/assets/v1/operations/{operationId}"
        {
            assert_eq!(operation["scopes"], json!(["asset:write"]), "{name}");
        }
    }
}

/// A file sent in chunks uses five more operations, all under `asset:write`. Doctor asks for no new scope for them: it
/// lists the operations the definition's ordinary calls name, and the chunked calls are not among them.
#[test]
fn doctor_asks_for_no_new_scope_for_a_file_sent_in_chunks() {
    let project = Project::with_sections(
        "assets:\n  logo: { type: decal, name: Logo, creator: { user: \"1\" }, file: logo.png }\n",
    );
    project.write("logo.png", "bytes");
    let value = offline_json(&project, &both_credentials);
    for operation in value["operations"].as_array().unwrap() {
        let name = operation["operation"].as_str().unwrap();
        assert!(!name.contains("multipartUpload"), "{name}");
    }
    let scopes: Vec<&str> = value["writeScopes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s.as_str().unwrap())
        .filter(|s| s.starts_with("asset:"))
        .collect();
    assert_eq!(scopes, ["asset:write"]);
}

#[test]
fn json_has_write_scopes_and_cookie_writes_and_keeps_the_existing_keys() {
    let project = Project::with_sections(WRITE_SECTIONS);
    let value = offline_json(&project, &both_credentials);
    assert_eq!(value.as_object().unwrap().len(), 13);
    for key in [
        "operations",
        "scopes",
        "cookieProperties",
        "unknownOperations",
        "credentials",
        "environment",
        "universe",
        "overlays",
        "healthy",
    ] {
        assert!(value.get(key).is_some(), "{key}");
    }
    assert_eq!(
        value["cookieWrites"],
        json!([{
            "kind": "experience",
            "property": "genre",
            "operation": GENRE_WRITE,
            "target": "legacy",
        }])
    );
    assert!(
        value["writeScopes"]
            .as_array()
            .unwrap()
            .contains(&json!("universe:write"))
    );
}

#[test]
fn without_a_project_both_apply_sections_cover_every_definition() {
    let project = Project::new();
    let result = project.doctor(&["--offline"], FakeTransport::new(), &no_credentials);
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(
        result.out.contains("\nScopes the API key needs to apply ("),
        "{}",
        result.out
    );
    let heading = result
        .out
        .lines()
        .find(|line| line.starts_with("Needs a cookie to write ("))
        .expect(&result.out);
    assert!(heading.ends_with(" properties)"), "{heading}");
    assert!(!heading.contains("this project sets"));
    let value = project.doctor(
        &["--offline", "--json"],
        FakeTransport::new(),
        &no_credentials,
    );
    let value = value.json();
    let writes = value["cookieWrites"].as_array().unwrap();
    assert!(writes.len() >= 2);
    let kinds: Vec<&str> = writes
        .iter()
        .map(|write| write["kind"].as_str().unwrap())
        .collect();
    assert!(kinds.len() > 1);
    assert!(
        writes
            .iter()
            .any(|write| write["property"] == "genre" && write["kind"] == "experience")
    );
    // The full set for writing, not only the extra scopes.
    assert!(!value["writeScopes"].as_array().unwrap().is_empty());
}

#[test]
fn empty_apply_sections_are_omitted() {
    let project = Project::with_sections("places:\n  start:\n    maxPlayers: 20\n");
    let result = project.doctor(
        &["--env", "production", "--offline"],
        FakeTransport::new(),
        &key_only,
    );
    assert_eq!(result.code, 0, "{}", result.out);
    assert!(!result.out.contains("Needs a cookie to write"));
    let value = offline_json(&project, &key_only);
    assert_eq!(value["cookieWrites"], json!([]));

    let mut report = Report {
        state: StateBackend::Local,
        state_store: None,
        doctor: DoctorReport {
            operations: Vec::new(),
            scopes: vec!["a:read".to_owned()],
            cookie_properties: Vec::new(),
            unknown_operations: Vec::new(),
            credentials: None,
        },
        environment: None,
        universe: None,
        definitions: Vec::new(),
        overlays: Vec::new(),
        write_scopes: vec!["a:read".to_owned()],
        cookie_writes: Vec::new(),
        has_project: true,
        values: None,
        nothing_checked: false,
        no_key: false,
        has_cookie: false,
        policy: CookiePolicy::Allow,
    };
    let mut out = Vec::new();
    print_text(&report, &mut out).unwrap();
    let text = String::from_utf8(out).unwrap();
    assert!(!text.contains("to apply"));
    assert!(!text.contains("to write"));
    report.write_scopes.push("b:write".to_owned());
    let mut out = Vec::new();
    print_text(&report, &mut out).unwrap();
    assert!(
        String::from_utf8(out)
            .unwrap()
            .contains("\nScopes the API key needs to apply (1)\n  b:write\n")
    );
}

#[test]
fn a_cookie_only_write_without_a_cookie_is_reported_like_a_cookie_only_read() {
    // Reading genre from a public source leaves only the write needing a cookie.
    let project = Project::with_sections("experience:\n  genre: adventure\n");
    project.write("patches/resource.yml", "rollout-patch: {reason: Use a public source}\nresources:\n  experience:\n    properties:\n      genre:\n        read: public:/genre\n");
    let value = offline_json(&project, &key_only);
    assert_eq!(value["cookieProperties"], json!([]));
    assert_eq!(value["cookieWrites"][0]["property"], "genre");
    let result = project.doctor(
        &["--env", "production", "--offline"],
        FakeTransport::new(),
        &key_only,
    );
    assert_eq!(result.code, 1, "{}", result.out);
    assert!(
        result
            .out
            .ends_with("Result: this project needs a cookie, and none is set.\n"),
        "{}",
        result.out
    );
    // The same wording and code as a cookie-only read, and a cookie makes it healthy.
    let read_case = Project::with_sections("experience:\n  genre: adventure\n");
    let read = read_case.doctor(
        &["--env", "production", "--offline"],
        FakeTransport::new(),
        &key_only,
    );
    assert_eq!(read.code, result.code);
    assert!(
        read.out
            .ends_with("Result: this project needs a cookie, and none is set.\n")
    );
    let with_cookie = project.doctor(
        &["--env", "production", "--offline"],
        FakeTransport::new(),
        &both_credentials,
    );
    assert_eq!(with_cookie.code, 0);
    assert_eq!(with_cookie.out.lines().last(), Some("Result: ok"));
}

const RESTATES_A_READ: &str = "rollout-patch: {reason: Already so}\nresources:\n  pass:\n    properties:\n      price:\n        read: 'main:/priceInformation/defaultPriceInRobux'\n";
const MOVES_A_READ: &str = "rollout-patch: {reason: Moved}\nresources:\n  pass:\n    properties:\n      description:\n        read: 'main:/description2'\n";

/// The names `rollout patch check` calls stale for this project.
fn stale_by_patch_check(project: &Project) -> Vec<String> {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let mut out = Vec::new();
    let mut err = Vec::new();
    let argv = [
        "rollout",
        "patch",
        "check",
        "--project",
        project.0.to_str().unwrap(),
    ];
    runtime.block_on(run_with_patches(
        argv.into_iter().map(str::to_owned),
        &no_credentials,
        FakeTransport::new(),
        FakeClock::new(),
        &mut out,
        &mut err,
        None,
    ));
    String::from_utf8(out)
        .unwrap()
        .lines()
        .filter(|line| line.contains(": stale - "))
        .map(|line| line.split(' ').next().unwrap().to_owned())
        .collect()
}

#[test]
fn a_definition_patch_that_changes_nothing_is_stale_in_doctor_as_in_patch_check() {
    let project = Project::with_sections("experience:\n  voiceChat: true\n");
    project.write("patches/restates.yml", RESTATES_A_READ);
    project.write("patches/moves.yml", MOVES_A_READ);
    let result = project.doctor(
        &["--env", "production", "--offline"],
        FakeTransport::new(),
        &no_credentials,
    );
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(
        result
            .out
            .contains("restates (project): stale: can be deleted"),
        "{}",
        result.out
    );
    assert!(
        !result.out.contains("moves (project): stale"),
        "{}",
        result.out
    );
    assert!(result.out.ends_with("Result: ok, with 1 stale overlay\n"));
    let json = project.doctor(
        &["--env", "production", "--offline", "--json"],
        FakeTransport::new(),
        &no_credentials,
    );
    let inactive: Vec<String> = json.json()["overlays"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|overlay| overlay["active"] == false)
        .map(|overlay| overlay["name"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(inactive, ["restates"]);
    assert_eq!(stale_by_patch_check(&project), inactive);
}

// ------------------------------------------- the state's data store, when the project uses one

const STATE_ENTRY: &str =
    "https://apis.roblox.com/cloud/v2/universes/100/data-stores/rollout/entries/state";
/// What doctor says to do when the key cannot use the state's data store.
const ADVICE: &str = "grant the key read and write on the experience's data stores, or add `state: local` to rollout.yml to keep state in the project folder";

/// The key check passes and the state's data store then answers `status`, whatever it carries.
fn data_store_answers(status: u16) -> FakeTransport {
    let transport = success(false);
    transport.push_json(
        status,
        json!({"message": format!("{KEY} {COOKIE} {USER_NAME} {USER_ID}"), "value": {"serial": 7}}),
    );
    transport
}

#[test]
fn a_project_that_leaves_out_state_has_its_data_store_read_with_the_key() {
    let project = Project::undecided("");
    for (status, says) in [(200, "holds state"), (404, "holds no state yet")] {
        let result = project.doctor_up_to(
            3,
            &["--env", "production"],
            data_store_answers(status),
            &key_only,
        );
        assert_eq!(result.code, 0, "{}", result.out);
        assert!(result.err.is_empty(), "{}", result.err);
        // One request for the key, one for the state's entry, both reads.
        assert_eq!(result.requests.len(), 2);
        assert_eq!(result.requests[1].method, Method::Get);
        assert_eq!(result.requests[1].url, STATE_ENTRY);
        assert!(header(&result.requests[1], "x-api-key").is_some());
        assert!(header(&result.requests[1], "cookie").is_none());
        let line = result
            .out
            .lines()
            .find(|line| line.starts_with("  state:   "))
            .unwrap_or_else(|| panic!("no state line in\n{}", result.out));
        assert!(line.starts_with("  state:   ok - "), "{line}");
        assert!(
            line.contains("data store `rollout` in universe 100"),
            "{line}"
        );
        assert!(line.contains(says), "{line}");
        // The line is among the credentials, after the key and the cookie.
        let credentials = result.out.find("\nCredentials\n").unwrap();
        let scopes = result.out.find("\nScopes the API key needs (").unwrap();
        let at = result.out.find(line).unwrap();
        assert!(credentials < at && at < scopes, "{}", result.out);
        assert!(result.out.contains("\nstate: data store\n"));
        assert!(result.out.ends_with("Result: ok\n"));
    }
}

#[test]
fn the_data_store_is_checked_after_the_key_and_the_cookie() {
    let project = Project::undecided("");
    let transport = success(true);
    transport.push_json(200, json!({"value": {"serial": 7}}));
    let result = project.doctor_up_to(3, &["--env", "production"], transport, &both_credentials);
    assert_eq!(result.code, 0, "{}", result.out);
    let urls: Vec<&str> = result
        .requests
        .iter()
        .map(|request| request.url.as_str())
        .collect();
    assert_eq!(
        urls,
        [
            "https://apis.roblox.com/cloud/v2/universes/100",
            "https://users.roblox.com/v1/users/authenticated",
            STATE_ENTRY,
        ]
    );
    // The cookie is for the cookie check alone.
    assert!(header(&result.requests[2], "cookie").is_none());
    assert!(header(&result.requests[2], "x-api-key").is_some());
}

#[test]
fn a_key_roblox_refuses_for_the_data_store_fails_doctor_and_says_what_to_do() {
    let project = Project::undecided("");
    for status in [401, 403] {
        let result = project.doctor_up_to(
            3,
            &["--env", "production"],
            data_store_answers(status),
            &key_only,
        );
        assert_eq!(result.code, 1, "{}", result.out);
        assert_eq!(result.requests.len(), 2);
        let message = format!(
            "the API key was refused for data store `rollout` in universe 100 (HTTP {status}): {ADVICE}"
        );
        assert!(
            result
                .out
                .contains(&format!("\n  state:   failed - {message}\n")),
            "{}",
            result.out
        );
        assert!(result.out.ends_with(&format!("Result: {message}\n")));
        // The key itself was fine, and says so.
        assert!(result.out.contains("API key: ok - "));

        let json = project.doctor_up_to(
            3,
            &["--env", "production", "--json"],
            data_store_answers(status),
            &key_only,
        );
        assert_eq!(json.code, 1);
        let value = json.json();
        assert_eq!(value["credentials"]["stateStore"]["status"], "failed");
        assert_eq!(value["credentials"]["stateStore"]["message"], message);
        assert_eq!(value["credentials"]["apiKey"]["status"], "ok");
        assert_eq!(value["healthy"], false);
        assert_eq!(value["state"], "data store");
    }
}

#[test]
fn other_data_store_failures_fail_doctor_with_the_status_and_no_advice_for_a_grant() {
    let project = Project::undecided("");
    for status in [400, 418, 500] {
        let result = project.doctor_up_to(
            3,
            &["--env", "production"],
            data_store_answers(status),
            &key_only,
        );
        assert_eq!(result.code, 1, "{}", result.out);
        let line = result
            .out
            .lines()
            .find(|line| line.starts_with("  state:   "))
            .unwrap();
        assert!(line.starts_with("  state:   failed - "), "{line}");
        assert!(line.contains(&format!("HTTP {status}")), "{line}");
        assert!(!line.contains("grant"), "{line}");
    }
}

#[test]
fn a_transport_error_on_the_data_store_fails_doctor_without_a_retry_or_a_leak() {
    let project = Project::undecided("");
    for error in [
        TransportError::Timeout,
        TransportError::Connect(format!("{KEY} {COOKIE} {USER_NAME} {USER_ID}")),
        TransportError::Other(format!("{KEY} {COOKIE} {USER_NAME} {USER_ID}")),
    ] {
        let transport = success(false);
        transport.push_error(error);
        let result = project.doctor_up_to(3, &["--env", "production"], transport, &key_only);
        assert_eq!(result.code, 1, "{}", result.out);
        assert_eq!(result.requests.len(), 2);
        assert!(
            result.out.contains("\n  state:   failed - "),
            "{}",
            result.out
        );
    }
}

#[test]
fn without_a_key_a_data_store_project_fails_doctor_and_asks_nothing_of_the_data_store() {
    let project = Project::undecided("");
    let transport = FakeTransport::new();
    let result = project.doctor_up_to(3, &["--env", "production"], transport, &no_credentials);
    assert_eq!(result.code, 1, "{}", result.out);
    assert!(result.requests.is_empty());
    let message = format!(
        "ROLLOUT_API_KEY is not set, and state in a data store needs it: set it and {ADVICE}"
    );
    assert!(
        result
            .out
            .contains(&format!("\n  state:   failed - {message}\n")),
        "{}",
        result.out
    );
    assert!(result.out.ends_with(&format!("Result: {message}\n")));
    // The key check says only that it was not run: the state is what fails.
    assert!(
        result
            .out
            .contains("API key: not run - ROLLOUT_API_KEY is not set")
    );
}

#[test]
fn offline_or_with_no_universe_the_data_store_is_not_asked() {
    let project = Project::undecided("");
    let result = project.doctor_up_to(
        3,
        &["--env", "production", "--offline", "--json"],
        FakeTransport::new(),
        &key_only,
    );
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(result.requests.is_empty());
    let value = result.json();
    assert_eq!(value["credentials"]["stateStore"]["status"], "notRun");
    assert!(
        value["credentials"]["stateStore"]["message"]
            .as_str()
            .unwrap()
            .contains("--offline")
    );
    // With no environment chosen by the branch, there is no universe to ask about. The branch is
    // the scratch folder's own, so the answer does not depend on what the checkout has.
    let init = std::process::Command::new("git")
        .args(["init", "--quiet", "--initial-branch=no-environment-here"])
        .current_dir(&project.0)
        .output()
        .unwrap();
    assert!(init.status.success());
    let result = project.doctor_up_to(3, &["--json"], FakeTransport::new(), &key_only);
    assert_eq!(result.code, 1, "{}", result.err);
    assert!(result.requests.is_empty());
    let value = result.json();
    assert_eq!(value["credentials"]["stateStore"]["status"], "notRun");
    assert!(
        value["credentials"]["stateStore"]["message"]
            .as_str()
            .unwrap()
            .contains("no universe")
    );
}

#[test]
fn the_universe_flag_is_the_universe_whose_data_store_is_read() {
    let project = Project::undecided("");
    let transport = success(false);
    transport.push_json(404, json!({}));
    let result = project.doctor_up_to(
        3,
        &["--env", "production", "--universe", "300"],
        transport,
        &key_only,
    );
    assert_eq!(result.code, 0, "{}", result.out);
    assert_eq!(
        result.requests[1].url,
        "https://apis.roblox.com/cloud/v2/universes/300/data-stores/rollout/entries/state"
    );
    assert!(
        result.out.contains("data store `rollout` in universe 300"),
        "{}",
        result.out
    );
}

#[test]
fn an_explicit_datastore_setting_is_checked_the_same_way_and_a_local_one_not_at_all() {
    let datastore = Project::with_yml(&format!("{BASE}state: datastore\n"));
    let result = datastore.doctor_up_to(
        3,
        &["--env", "production", "--json"],
        data_store_answers(200),
        &key_only,
    );
    assert_eq!(result.code, 0, "{}", result.out);
    let value = result.json();
    assert_eq!(value["state"], "data store");
    assert_eq!(value["credentials"]["stateStore"]["status"], "ok");
    assert_eq!(value.as_object().unwrap().len(), 14);

    // `state: local`: no request for the data store, no line for it, and no new key in the report.
    let local = Project::with_yml(&format!("{BASE}state: local\n"));
    let result = local.doctor(&["--env", "production"], success(false), &key_only);
    assert_eq!(result.code, 0, "{}", result.out);
    assert_eq!(result.requests.len(), 1);
    assert!(!result.out.contains("state:"), "{}", result.out);
    let result = local.doctor(
        &["--env", "production", "--json"],
        success(false),
        &key_only,
    );
    let value = result.json();
    assert_eq!(value.as_object().unwrap().len(), 13);
    assert!(value["credentials"].get("stateStore").is_none());
    assert!(value.get("state").is_none());
}

#[test]
fn with_no_project_there_is_no_state_to_check() {
    let project = Project::new();
    let result = project.doctor(&["--universe", "100", "--json"], success(false), &key_only);
    assert_eq!(result.code, 0, "{}", result.out);
    assert_eq!(result.requests.len(), 1);
    let value = result.json();
    assert!(value["credentials"].get("stateStore").is_none());
    assert!(value.get("state").is_none());
}

#[test]
fn doctor_does_not_use_the_state_it_reads_the_entry_of_and_never_writes_it() {
    // The entry's body is thrown away, whatever it holds, and only reads are sent.
    let project = Project::undecided("");
    project.write(".rollout/state/production/state.json", "invalid state");
    let result = project.doctor_up_to(
        3,
        &["--env", "production"],
        data_store_answers(200),
        &key_only,
    );
    assert_eq!(result.code, 0, "{}", result.out);
    assert!(
        result
            .requests
            .iter()
            .all(|request| request.method == Method::Get)
    );
    assert!(!result.out.contains("serial"));
}

/// With the pin of creator-docs 1527460 every built-in overlay still changes the document (the
/// check behind `rollout patch check` and doctor's overlay section), and after them no operation
/// the definitions use makes doctor list a `universe.localization` scope for an API key: the
/// target-language read takes the cookie (`target-languages-read-cookie`) and the others lose
/// the key (`localization-scope-not-offered`).
#[test]
fn the_overlays_are_all_active_and_doctor_lists_no_localization_scope_for_a_key() {
    let loaded = rollout_overlay::load_spec(None).unwrap();
    assert!(loaded.applied.iter().all(|applied| !applied.is_stale()));
    let definitions = rollout_resources::builtin().unwrap();
    let mut keyed = Vec::new();
    for (uses, label) in [
        (
            rollout_engine::operations_used(&definitions, &loaded.spec),
            "read",
        ),
        (
            rollout_engine::write_operations_used(&definitions, &loaded.spec),
            "write",
        ),
    ] {
        for used in uses {
            if used.auth == rollout_engine::AuthNeed::Key
                && used
                    .scopes
                    .iter()
                    .any(|s| s.starts_with("universe.localization"))
            {
                keyed.push(format!("{label} {}", used.operation));
            }
        }
    }
    assert!(keyed.is_empty(), "{keyed:?}");
}

// ---------------------------------------------- choosing the environment, as `check` does

const NO_GIT: &str = "error: cannot tell which environment to use: this directory is not in a git repository, or git could not be run. Pass --env to choose one";
const DETACHED: &str = "error: cannot tell which environment to use: git is on a detached HEAD, so there is no branch to look up. Pass --env to choose one";

/// A project in a folder that is in no repository.
fn outside_git(name: &str) -> Project {
    let dir = directory_outside_any_repository(name);
    let project = Project(dir.clone());
    assert!(
        matches!(
            rollout_engine::git_head(&dir),
            rollout_engine::Head::Unavailable
        ),
        "{} is in a repository",
        dir.display()
    );
    project.write("rollout.yml", &format!("{BASE}state: local\n"));
    project
}

fn remove_outside(project: Project) {
    let _ = std::fs::remove_dir_all(&project.0);
}

#[test]
fn outside_git_without_env_or_universe_doctor_stops_with_the_error_plan_gives() {
    let project = outside_git("doctor-no-git");
    for args in [
        &[][..],
        &["--offline"],
        &["--json"],
        &["--offline", "--json"],
    ] {
        let result = project.doctor(args, success(true), &both_credentials);
        assert_eq!(result.code, 1, "{args:?}");
        assert!(result.err.contains(NO_GIT), "{}", result.err);
        assert!(result.out.is_empty(), "{}", result.out);
        assert!(result.requests.is_empty());
    }
    remove_outside(project);
}

#[test]
fn outside_git_the_env_flag_or_the_universe_flag_lets_doctor_run() {
    let project = outside_git("doctor-no-git-flags");
    let result = project.doctor(&["--env", "production"], success(false), &key_only);
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(result.requests[0].url.ends_with("/100"));
    let result = project.doctor(&["--universe", "300"], success(false), &key_only);
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(result.requests[0].url.ends_with("/300"));
    remove_outside(project);
}

#[test]
fn on_a_detached_head_without_env_or_universe_doctor_stops_with_the_error_plan_gives() {
    let project = Project::with_sections("experience:\n  voiceChat: true\n");
    git_detached(&project.0);
    for args in [&[][..], &["--offline"]] {
        let result = project.doctor(args, success(true), &both_credentials);
        assert_eq!(result.code, 1, "{args:?}");
        assert!(result.err.contains(DETACHED), "{}", result.err);
        assert!(result.out.is_empty(), "{}", result.out);
        assert!(result.requests.is_empty());
    }
    let result = project.doctor(&["--env", "production"], success(false), &key_only);
    assert_eq!(result.code, 0, "{}", result.err);
    let result = project.doctor(&["--universe", "300"], success(false), &key_only);
    assert_eq!(result.code, 0, "{}", result.err);
}

#[test]
fn a_branch_no_environment_names_checks_nothing_so_doctor_is_not_ok() {
    let project = Project::with_sections("experience:\n  voiceChat: true\n");
    git_on_branch(&project.0, "no-environment-here");
    git(
        &project.0,
        &["commit", "--quiet", "--allow-empty", "-m", "first"],
    );
    let result = project.doctor(&[], success(true), &both_credentials);
    assert_eq!(result.code, 1, "{}", result.err);
    assert!(result.requests.is_empty());
    assert!(result.out.contains("API key: not run - no universe"));
    assert!(result.out.ends_with(NOTHING_PROJECT), "{}", result.out);
    let value = project
        .doctor(&["--json"], success(true), &both_credentials)
        .json();
    assert_eq!(value["healthy"], false);
    // Offline, it is about the files alone.
    let result = project.doctor(&["--offline"], FakeTransport::new(), &both_credentials);
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(result.out.ends_with("Result: ok\n"));
    // A universe on the command line is something to check.
    let result = project.doctor(&["--universe", "100"], success(false), &key_only);
    assert_eq!(result.code, 0, "{}", result.err);
    assert_eq!(result.requests.len(), 1);
}

const NO_KEY: &str = "Result: ROLLOUT_API_KEY is not set, so nothing that needs it was checked against Roblox: set it, or pass --offline.\n";

fn cookie_only(name: &str) -> Option<String> {
    (name == "ROBLOSECURITY").then(|| COOKIE.to_owned())
}

#[test]
fn without_the_api_key_doctor_is_not_ok_unless_offline() {
    let project = Project::with_sections("experience:\n  voiceChat: true\n");
    for lookup in [
        &no_credentials as &dyn Fn(&str) -> Option<String>,
        &cookie_only,
    ] {
        let result = project.doctor(&["--env", "production"], success(true), lookup);
        assert_eq!(result.code, 1, "{}", result.err);
        assert!(
            result
                .out
                .contains("API key: not run - ROLLOUT_API_KEY is not set")
        );
        assert!(result.out.ends_with(NO_KEY), "{}", result.out);
        let value = project
            .doctor(&["--env", "production", "--json"], success(true), lookup)
            .json();
        assert_eq!(value["healthy"], false);
    }
    // A cookie that is set is still checked and reported.
    let result = project.doctor(&["--env", "production"], success(true), &cookie_only);
    assert_eq!(result.requests.len(), 1);
    assert!(result.out.contains("cookie:"));
    // Offline is about the files alone.
    let result = project.doctor(
        &["--env", "production", "--offline"],
        FakeTransport::new(),
        &no_credentials,
    );
    assert_eq!(result.code, 0, "{}", result.err);
    // With the key, it is ok.
    let result = project.doctor(&["--env", "production"], success(false), &key_only);
    assert_eq!(result.code, 0, "{}", result.err);
    // With no project, a universe and no key.
    let bare = Project::new();
    let result = bare.doctor(
        &["--universe", "100"],
        FakeTransport::new(),
        &no_credentials,
    );
    assert_eq!(result.code, 1);
    assert!(result.out.ends_with(NO_KEY), "{}", result.out);
}

#[test]
fn with_no_key_and_no_universe_one_line_says_both() {
    let project = Project::with_sections("experience:\n  voiceChat: true\n");
    git_on_branch(&project.0, "no-environment-here");
    let result = project.doctor(&[], FakeTransport::new(), &no_credentials);
    assert_eq!(result.code, 1, "{}", result.err);
    assert!(
        result.out.ends_with("Result: ROLLOUT_API_KEY is not set and no universe is selected, so nothing was checked against Roblox: set the key and pass --env to choose an environment, or pass --offline.\n"),
        "{}",
        result.out
    );
    let bare = Project::new();
    let result = bare.doctor(&[], FakeTransport::new(), &no_credentials);
    assert!(
        result.out.ends_with("Result: ROLLOUT_API_KEY is not set and no universe is selected, so nothing was checked against Roblox: set the key and pass --universe to choose an experience, or pass --offline.\n"),
        "{}",
        result.out
    );
    // With the key set, the line is the one about the universe alone.
    let result = bare.doctor(&[], FakeTransport::new(), &key_only);
    assert!(result.out.ends_with(NOTHING_NO_PROJECT), "{}", result.out);
}

#[test]
fn env_with_no_project_is_the_error_check_gives_and_exits_1() {
    let bare = Project::new();
    for args in [
        &["--env", "production"][..],
        &["--env", "production", "--offline"],
    ] {
        let result = bare.doctor(args, FakeTransport::new(), &key_only);
        assert_eq!(result.code, 1);
        assert!(result.out.is_empty(), "{}", result.out);
        assert_eq!(
            result.err,
            "error: --env requires a project with that environment\n"
        );
        assert!(result.requests.is_empty());
    }
}

#[test]
fn a_matching_branch_still_picks_its_environment_without_flags() {
    let project = Project::with_sections("experience:\n  voiceChat: true\n");
    git_on_branch(&project.0, "doctor-test-branch");
    let result = project.doctor(&["--json"], success(false), &key_only);
    assert_eq!(result.code, 0, "{}", result.err);
    assert_eq!(result.json()["environment"], "production");
    assert_eq!(result.json()["universe"], "100");
}

// ------------------------------------- the project's values, judged for every environment (round 78)

const VISIBILITY_REFUSAL: &str = "rollout cannot write this property: it is read-only (Roblox only reports it, or is known to refuse a write to it); remove it from the project. Roblox accepts a write of visibility and does not apply it: its document says so, and a write on 2026-12-07 answered 200 and changed nothing. Whether an experience is public or private is set in Creator Hub.";

/// What doctor prints from the heading of the project's values to the end of its report.
fn values_block(out: &str) -> &str {
    let start = out
        .find("\nProject values\n")
        .unwrap_or_else(|| panic!("{out}"));
    &out[start..]
}

/// A project with a production and a staging environment, `staging_overrides` under the second's
/// `overrides` (already indented for their place), and `sections` shared.
fn two_environments(staging_overrides: &str, sections: &str) -> Project {
    let overrides = if staging_overrides.is_empty() {
        String::new()
    } else {
        format!("    overrides:\n{staging_overrides}")
    };
    Project::with_yml(&format!(
        "environments:\n  production:\n    universe: 100\n    branches: [doctor-test-branch]\n  staging:\n    universe: 200\n    branches: [no-such-branch-abc]\n{overrides}state: local\n{sections}"
    ))
}

#[test]
fn a_project_that_sets_the_experiences_visibility_fails_doctor_offline_and_online() {
    let project = Project::with_sections("experience:\n  visibility: public\n");
    let expected = format!(
        "\nProject values\n  failed - 2 of 2 environments would be refused by `rollout plan`: production, staging\n    production: experience.visibility: {VISIBILITY_REFUSAL}\n    staging: experience.visibility: {VISIBILITY_REFUSAL}\n\nResult: 2 of 2 environments would be refused by `rollout plan`: production, staging. See Project values.\n"
    );
    // Offline: no request is made, and the exit code is the one a failed check gives.
    let result = project.doctor(
        &["--env", "production", "--offline"],
        FakeTransport::new(),
        &no_credentials,
    );
    assert_eq!(result.code, 1, "{}", result.err);
    assert!(result.err.is_empty(), "{}", result.err);
    assert!(result.requests.is_empty());
    assert_eq!(values_block(&result.out), expected);
    // Online, with the credentials that pass: the same words, the same code.
    let result = project.doctor(&["--env", "production"], success(true), &both_credentials);
    assert_eq!(result.code, 1, "{}", result.err);
    assert_eq!(values_block(&result.out), expected);
}

#[test]
fn an_environment_that_is_not_chosen_is_judged_and_its_overrides_are_named() {
    // Production is chosen and sound; only staging's overrides hold the line.
    let project = two_environments(
        "      experience:\n        visibility: public\n",
        "experience:\n  voiceChat: false\n",
    );
    let result = project.doctor(
        &["--env", "production", "--offline"],
        FakeTransport::new(),
        &no_credentials,
    );
    assert_eq!(result.code, 1, "{}", result.err);
    assert_eq!(
        values_block(&result.out),
        format!(
            "\nProject values\n  failed - 1 of 2 environments would be refused by `rollout plan`: staging\n    staging: experience.visibility (under environments.staging.overrides): {VISIBILITY_REFUSAL}\n\nResult: 1 of 2 environments would be refused by `rollout plan`: staging. See Project values.\n"
        )
    );
}

#[test]
fn every_refused_environment_is_listed_with_its_own_reason() {
    // Production is refused for the shared line; staging for its own override of it, which it names.
    let project = two_environments(
        "      experience:\n        visibility: private\n",
        "experience:\n  visibility: public\n",
    );
    let result = project.doctor(
        &["--env", "production", "--offline", "--json"],
        FakeTransport::new(),
        &no_credentials,
    );
    assert_eq!(result.code, 1, "{}", result.err);
    let value = result.json();
    let refused = value["projectValues"]["refused"].as_array().unwrap();
    assert_eq!(refused.len(), 2);
    assert_eq!(refused[0]["environment"], "production");
    assert_eq!(
        refused[0]["message"],
        format!("experience.visibility: {VISIBILITY_REFUSAL}")
    );
    assert_eq!(refused[1]["environment"], "staging");
    assert_eq!(
        refused[1]["message"],
        format!(
            "experience.visibility (under environments.staging.overrides): {VISIBILITY_REFUSAL}"
        )
    );
}

#[test]
fn a_project_with_one_environment_is_counted_in_the_singular() {
    let one = |sections: &str| {
        Project::with_yml(&format!(
            "environments:\n  production:\n    universe: 100\n    branches: [doctor-test-branch]\nstate: local\n{sections}"
        ))
    };
    let result = one("experience:\n  voiceChat: false\n").doctor(
        &["--env", "production", "--offline"],
        FakeTransport::new(),
        &no_credentials,
    );
    assert_eq!(result.code, 0, "{}", result.err);
    assert_eq!(
        values_block(&result.out),
        "\nProject values\n  ok - 1 environment passes the checks `rollout plan` makes of the project's values\n\nResult: ok\n"
    );
    let result = one("experience:\n  visibility: public\n").doctor(
        &["--env", "production", "--offline"],
        FakeTransport::new(),
        &no_credentials,
    );
    assert_eq!(result.code, 1, "{}", result.err);
    assert_eq!(
        values_block(&result.out),
        format!(
            "\nProject values\n  failed - 1 of 1 environment would be refused by `rollout plan`: production\n    production: experience.visibility: {VISIBILITY_REFUSAL}\n\nResult: 1 of 1 environment would be refused by `rollout plan`: production. See Project values.\n"
        )
    );
}

#[test]
fn a_sound_project_passes_the_values_check_and_the_other_checks_are_as_they_were() {
    let project = Project::with_sections("experience:\n  voiceChat: false\n");
    let result = project.doctor(
        &["--env", "production", "--offline"],
        FakeTransport::new(),
        &no_credentials,
    );
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(result.err.is_empty());
    assert_eq!(
        values_block(&result.out),
        "\nProject values\n  ok - 2 environments pass the checks `rollout plan` makes of the project's values\n\nResult: ok\n"
    );
    // Everything above the new section is what doctor printed before it.
    let before_values = &result.out[..result.out.find("\nProject values\n").unwrap()];
    assert!(
        before_values.starts_with("rollout doctor: production (universe 100)\n\nCredentials\n")
    );
    assert!(before_values.ends_with("  all active\n"));
}

#[test]
fn an_emptied_section_is_a_warning_of_doctor_and_changes_no_exit_code() {
    let project = two_environments("      experience:\n", "experience:\n  voiceChat: false\n");
    let result = project.doctor(
        &["--env", "production", "--offline"],
        FakeTransport::new(),
        &no_credentials,
    );
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(result.err.is_empty());
    assert_eq!(
        values_block(&result.out),
        "\nProject values\n  ok - 2 environments pass the checks `rollout plan` makes of the project's values\n  warning: environments.staging.overrides.experience is null or has nothing under it. That takes the whole `experience` section out of staging, as if the project had none. If that is not meant, remove the line.\n\nResult: ok\n"
    );
}

#[test]
fn an_overrides_key_with_nothing_under_it_is_no_warning_and_no_refusal() {
    let project = two_environments("", "experience:\n  voiceChat: false\n");
    project.write(
        "rollout.yml",
        "environments:\n  production:\n    universe: 100\n    branches: [doctor-test-branch]\n  staging:\n    universe: 200\n    overrides:\nstate: local\nexperience:\n  voiceChat: false\n",
    );
    let result = project.doctor(
        &["--env", "production", "--offline"],
        FakeTransport::new(),
        &no_credentials,
    );
    assert_eq!(result.code, 0, "{}", result.err);
    assert_eq!(
        values_block(&result.out),
        "\nProject values\n  ok - 2 environments pass the checks `rollout plan` makes of the project's values\n\nResult: ok\n"
    );
}

#[test]
fn json_carries_the_values_check_and_the_warnings() {
    // A refused project.
    let project = Project::with_sections("experience:\n  visibility: public\n");
    let result = project.doctor(
        &["--env", "production", "--offline", "--json"],
        FakeTransport::new(),
        &no_credentials,
    );
    assert_eq!(result.code, 1, "{}", result.err);
    let value = result.json();
    assert_eq!(value["healthy"], false);
    assert_eq!(
        value["projectValues"],
        json!({
            "status": "failed",
            "message": "2 of 2 environments would be refused by `rollout plan`: production, staging",
            "refused": [
                {"environment": "production", "message": format!("experience.visibility: {VISIBILITY_REFUSAL}")},
                {"environment": "staging", "message": format!("experience.visibility: {VISIBILITY_REFUSAL}")},
            ],
        })
    );
    assert_eq!(value["warnings"], json!([]));

    // An emptied section.
    let project = two_environments("      experience:\n", "experience:\n  voiceChat: false\n");
    let result = project.doctor(
        &["--env", "production", "--offline", "--json"],
        FakeTransport::new(),
        &no_credentials,
    );
    assert_eq!(result.code, 0, "{}", result.err);
    let value = result.json();
    assert_eq!(value["healthy"], true);
    assert_eq!(
        value["projectValues"],
        json!({
            "status": "ok",
            "message": "2 environments pass the checks `rollout plan` makes of the project's values",
            "refused": [],
        })
    );
    assert_eq!(
        value["warnings"],
        json!([
            "environments.staging.overrides.experience is null or has nothing under it. That takes the whole `experience` section out of staging, as if the project had none. If that is not meant, remove the line."
        ])
    );
}

#[test]
fn a_line_in_a_fragment_is_refused_by_doctor_with_the_fragment_named() {
    // The values doctor judges are the ones `plan` judges: a fragment's are among them, and the
    // words name its file as `plan`'s do.
    let project = Project::with_sections("experience:\n  $include: game.experience.yml\n");
    project.write(
        "game.experience.yml",
        "visibility: public\nvoiceChat: false\n",
    );
    let result = project.doctor(
        &["--env", "production", "--offline"],
        FakeTransport::new(),
        &no_credentials,
    );
    assert_eq!(result.code, 1, "{}", result.err);
    assert!(result.err.is_empty(), "{}", result.err);
    assert_eq!(
        values_block(&result.out),
        format!(
            "\nProject values\n  failed - 2 of 2 environments would be refused by `rollout plan`: production, staging\n    production: experience.visibility (from game.experience.yml): {VISIBILITY_REFUSAL}\n    staging: experience.visibility (from game.experience.yml): {VISIBILITY_REFUSAL}\n\nResult: 2 of 2 environments would be refused by `rollout plan`: production, staging. See Project values.\n"
        )
    );
}

#[test]
fn without_a_project_there_is_no_values_check_and_nothing_new_is_printed() {
    let project = Project::new();
    let result = project.doctor(&["--offline"], FakeTransport::new(), &no_credentials);
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(!result.out.contains("Project values"), "{}", result.out);
    assert!(result.out.ends_with("\nResult: ok\n"), "{}", result.out);
    let result = project.doctor(
        &["--offline", "--json"],
        FakeTransport::new(),
        &no_credentials,
    );
    let value = result.json();
    assert!(value.get("projectValues").is_none());
    assert!(value.get("warnings").is_none());
    assert_eq!(value.as_object().unwrap().len(), 11);
}
