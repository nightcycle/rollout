#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use rollout_http::testing::FakeClock;
use rollout_http::{HttpRequest, HttpResponse, Method, Transport, TransportError};
use rollout_state::{FileStore, State, StateStore};
use serde_json::{Value, json};

use super::rfc3339_utc;
use crate::run_with_patches;

const KEY: &str = "sk-test-key-123456";
const COOKIE: &str = "_|WARNING:-DO-NOT-SHARE|_cookievalue987";
const PNG: &[u8] = b"not really a png";
const CDN: &str = "https://c0.rbxcdn.com/pass-icon";

// ---------------------------------------------------------- the transport

struct Route {
    needle: String,
    status: u16,
    body: Vec<u8>,
}

#[derive(Default)]
struct RouterState {
    routes: Vec<Route>,
    requests: Vec<HttpRequest>,
    first_request: Option<Box<dyn FnOnce() + Send>>,
}

/// Answers each request from the first route whose needle is in the URL, and
/// with a 404 when none is. It records every request. Nothing leaves the process.
#[derive(Clone, Default)]
struct Router(Arc<Mutex<RouterState>>);

impl Router {
    fn route(&self, needle: &str, status: u16, body: impl Into<Vec<u8>>) -> &Self {
        self.0.lock().unwrap().routes.push(Route {
            needle: needle.to_owned(),
            status,
            body: body.into(),
        });
        self
    }

    fn json(&self, needle: &str, value: Value) -> &Self {
        self.route(needle, 200, serde_json::to_vec(&value).unwrap())
    }

    fn on_first_request(&self, action: impl FnOnce() + Send + 'static) {
        self.0.lock().unwrap().first_request = Some(Box::new(action));
    }

    fn requests(&self) -> Vec<HttpRequest> {
        self.0.lock().unwrap().requests.clone()
    }

    fn urls(&self) -> Vec<String> {
        self.requests().into_iter().map(|r| r.url).collect()
    }
}

impl Transport for Router {
    async fn send(&self, request: &HttpRequest) -> Result<HttpResponse, TransportError> {
        let mut state = self.0.lock().unwrap();
        state.requests.push(request.clone());
        if let Some(action) = state.first_request.take() {
            action();
        }
        let (status, body) = state
            .routes
            .iter()
            .find(|route| request.url.contains(&route.needle))
            .map_or((404, b"{}".to_vec()), |route| {
                (route.status, route.body.clone())
            });
        Ok(HttpResponse {
            status,
            headers: vec![("content-type".to_owned(), "application/json".to_owned())],
            body,
        })
    }
}

/// For each built-in kind this file does not script itself: a piece of its list URL, and an
/// empty list in the shape its definition reads.
fn empty_lists() -> Vec<(String, Value)> {
    let scripted = ["place", "pass", "product", "badge"];
    let mut out = Vec::new();
    for definition in rollout_resources::builtin().unwrap() {
        let Some(list) = &definition.list else {
            continue;
        };
        if scripted.contains(&definition.kind.as_str()) {
            continue;
        }
        // `GET apis/cloud/v2/universes/{universeId}/secrets` is requested as
        // `.../cloud/v2/universes/100/secrets`. Drop the method and the service, then take the
        // fixed text after the last parameter, or the longest fixed piece when the path ends in
        // a parameter.
        let path = list.op.split_once(' ').map_or("", |(_, path)| path);
        let path = path.split_once('/').map_or("", |(_, rest)| rest);
        let mut pieces: Vec<String> = Vec::new();
        let mut current = String::new();
        let mut in_parameter = false;
        for character in path.chars() {
            match character {
                '{' => {
                    if current.len() > 1 {
                        pieces.push(std::mem::take(&mut current));
                    } else {
                        current.clear();
                    }
                    in_parameter = true;
                }
                '}' => in_parameter = false,
                other if !in_parameter => current.push(other),
                _ => {}
            }
        }
        let needle = if current.len() > 1 {
            current
        } else {
            pieces
                .into_iter()
                .max_by_key(String::len)
                .unwrap_or_default()
        };
        assert!(
            !needle.is_empty(),
            "no list URL piece for {}",
            definition.kind
        );
        let mut body = json!([]);
        let segments: Vec<&str> = list.items.split('/').skip(1).collect();
        for segment in segments.into_iter().rev() {
            body = json!({ segment: body });
        }
        out.push((needle, body));
    }
    out
}

/// An experience with one pass that has an icon, for `universe`. The places,
/// products and badges lists are empty.
fn scenario(universe: &str, pass_name: &str) -> Router {
    let router = Router::default();
    router
        .json(
            "asset-delivery-api/v1/assetId/123",
            json!({"location": CDN}),
        )
        .route("c0.rbxcdn.com/pass-icon", 200, PNG)
        .json(
            &format!("game-passes/v1/universes/{universe}/game-passes/creator"),
            json!({"gamePasses": [{"gamePassId": 555}]}),
        )
        .json(
            "game-passes/555/creator",
            json!({
                "gamePassId": 555,
                "name": pass_name,
                "description": "",
                "isForSale": true,
                "priceInformation": {"defaultPriceInRobux": 499},
                "isManagedPricingEnabled": null,
                "isTrialEnabled": null,
                "iconAssetId": 123
            }),
        )
        .json(&format!("universes/{universe}/places"), json!({"data": []}))
        .json("developer-products/", json!({"developerProducts": []}))
        .json(&format!("universes/{universe}/badges"), json!({"data": []}));
    // Every other built-in kind lists as empty, so a kind registered later needs no change here.
    // These come before the experience's own routes, which are prefixes of some of them.
    for (needle, body) in empty_lists() {
        router.json(&needle, body);
    }
    router
        // The source language, and no icon uploaded for it.
        .json(
            &format!("source-language/games/{universe}"),
            json!({"languageCode": "en", "name": "English", "nativeName": "English"}),
        )
        .json(&format!("game-icon/games/{universe}"), json!({"data": []}));
    router
        .json(
            &format!("cloud/v2/universes/{universe}"),
            json!({
                "path": format!("universes/{universe}"),
                "displayName": "My Game",
                "visibility": "PRIVATE",
                "desktopEnabled": true,
                "mobileEnabled": true,
                "tabletEnabled": false,
                "consoleEnabled": false,
                "vrEnabled": false,
                "voiceChatEnabled": false
            }),
        )
        // The cookie-only settings, as a project with a cookie sees them while nothing is set. They
        // sit under the public settings' URL, so they come first.
        .json(
            &format!("universes/{universe}/configuration"),
            json!({
                "genre": null,
                "universeAvatarType": null,
                "universeAnimationType": null,
                "universeCollisionType": null,
                "universeJointPositioningType": null,
                "isFriendsOnly": null,
                "isForSale": null,
                "price": null,
                "allowPrivateServers": null,
                "isStudioAccessToApisAllowed": null,
                "isMeshTextureApiAccessAllowed": null,
                "isRewardedOnDemandAdsAllowed": null,
                "promotionalText": null,
                "isArchived": null
            }),
        )
        .json(
            &format!("universes/{universe}/teamcreate"),
            json!({"isEnabled": null}),
        )
        // Every other read of the experience, such as its public settings.
        .json(&format!("universes/{universe}"), json!({"isActive": true}));
    router
}

// ---------------------------------------------------------- the harness

struct Outcome {
    code: i32,
    out: String,
    err: String,
}

/// A fresh project directory under the target directory, removed on drop.
struct Dir(PathBuf);

fn base() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/w-cli/test-scratch")
}

impl Dir {
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = base().join(format!(
            "import-{}-{stamp}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn with_yml(text: &str) -> Self {
        let dir = Self::new();
        std::fs::write(dir.0.join("rollout.yml"), text).unwrap();
        dir
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    fn yml(&self) -> Option<String> {
        std::fs::read_to_string(self.path("rollout.yml")).ok()
    }

    fn state_dir(&self, environment: &str) -> PathBuf {
        self.0.join(".rollout").join("state").join(environment)
    }

    fn state(&self, environment: &str) -> Option<State> {
        let store = FileStore::new(self.state_dir(environment));
        runtime().block_on(store.read()).unwrap().map(|v| v.value)
    }

    /// Runs a command through the binary's entry point, checks every request
    /// was a GET, and that no credential was printed.
    fn run(&self, command: &str, args: &[&str], router: &Router) -> Outcome {
        let dir = self.0.to_str().unwrap();
        let mut argv = vec!["rollout", command, "--project", dir];
        argv.extend_from_slice(args);
        let mut out = Vec::new();
        let mut err = Vec::new();
        let code = runtime().block_on(run_with_patches(
            argv.into_iter().map(str::to_owned),
            &lookup,
            router.clone(),
            FakeClock::new(),
            &mut out,
            &mut err,
            None,
        ));
        let outcome = Outcome {
            code,
            out: String::from_utf8_lossy(&out).into_owned(),
            err: String::from_utf8_lossy(&err).into_owned(),
        };
        for secret in [KEY, COOKIE] {
            assert!(!outcome.out.contains(secret), "credential on stdout");
            assert!(!outcome.err.contains(secret), "credential on stderr");
        }
        for request in router.requests() {
            assert_eq!(request.method, Method::Get, "{}", request.url);
        }
        outcome
    }

    fn import(&self, args: &[&str], router: &Router) -> Outcome {
        self.run("import", args, router)
    }
}

impl Drop for Dir {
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

fn lookup(name: &str) -> Option<String> {
    match name {
        "ROLLOUT_API_KEY" => Some(KEY.to_owned()),
        "ROBLOSECURITY" => Some(COOKIE.to_owned()),
        _ => None,
    }
}

fn ok(outcome: &Outcome) {
    assert_eq!(outcome.code, 0, "stderr: {}", outcome.err);
}

// ---------------------------------------------------------- the timestamp

#[test]
fn timestamps_match_known_values() {
    assert_eq!(rfc3339_utc(0), "1970-01-01T00:00:00Z");
    assert_eq!(rfc3339_utc(951_825_600), "2000-02-29T12:00:00Z");
    assert_eq!(rfc3339_utc(1_709_251_199), "2024-02-29T23:59:59Z");
    assert_eq!(rfc3339_utc(1_704_067_199), "2023-12-31T23:59:59Z");
    assert_eq!(rfc3339_utc(1_796_119_200), "2026-12-01T10:00:00Z");
    assert_eq!(rfc3339_utc(4_107_542_400), "2100-03-01T00:00:00Z");
    assert_eq!(rfc3339_utc(2_147_483_648), "2038-01-19T03:14:08Z");
}

// ---------------------------------------------------------- a new project

/// The report for the `scenario`. Sections the scenario does not fill (every
/// built-in kind beyond the four lists above) are listed as empty, in built-in order.
fn new_report() -> String {
    let filled = ["places", "passes", "products", "badges"];
    let mut empty = String::new();
    for definition in rollout_resources::builtin().unwrap() {
        if let Some(section) = &definition.section
            && !filled.contains(&section.as_str())
        {
            if definition.list.is_none() {
                empty.push_str(&format!(
                    "{section}: none in state (Roblox cannot list these; adopt one with rollout state bind)\n"
                ));
            } else {
                empty.push_str(&format!("{section}: none\n"));
            }
        }
    }
    format!(
        "\
rollout import: production (universe 100)

experience: 5 properties
places: none
passes: 1 (vip)
products: none
badges: none
{empty}
Files: 1 downloaded
  passes.vip.icon -> assets/passes/vip/icon.png

Wrote rollout.yml (9 values added) and state for production.
"
    )
}

#[test]
fn new_project_is_created_with_sections_state_and_assets() {
    let dir = Dir::new();
    let router = scenario("100", "VIP");
    let result = dir.import(&["--env", "production", "--universe", "100"], &router);
    ok(&result);
    assert_eq!(result.out, new_report());

    let yml = dir.yml().unwrap();
    let project = rollout_engine::Project::from_yaml_str(&yml).unwrap();
    assert_eq!(project.environments.len(), 1);
    assert_eq!(project.environments[0].name, "production");
    assert_eq!(project.environments[0].universe, "100");
    assert!(project.environments[0].branches.is_empty());
    assert_eq!(
        Value::Object(project.sections),
        json!({
            "experience": {
                "visibility": "private",
                "active": true,
                "devices": ["desktop", "mobile"],
                "voiceChat": false,
                "sourceLanguage": "en"
            },
            "passes": {"vip": {
                "name": "VIP",
                "forSale": true,
                "price": 499,
                "icon": "assets/passes/vip/icon.png"
            }}
        })
    );
    assert_eq!(
        std::fs::read(dir.path("assets/passes/vip/icon.png")).unwrap(),
        PNG
    );
    assert!(!dir.path("rollout.yml.tmp").exists());

    let state = dir.state("production").unwrap();
    assert_eq!(state.resource("experience").unwrap().id, "100");
    let pass = state.resource("passes.vip").unwrap();
    assert_eq!(pass.id, "555");
    let icon = pass.files.get("icon").unwrap();
    assert_eq!(icon.remote_id, "123");
    assert!(!icon.lossy);
    assert_eq!(state.serial, 1);
    assert_eq!(
        state.written_by,
        format!("rollout {}", env!("CARGO_PKG_VERSION"))
    );
    assert!(state.written_at.ends_with('Z') && state.written_at.len() == 20);
}

#[test]
fn a_thumbnail_copy_is_marked() {
    let dir = Dir::new();
    let router = scenario("100", "VIP");
    // The original is not available; the thumbnail is.
    router.0.lock().unwrap().routes.insert(
        0,
        Route {
            needle: "asset-delivery-api".to_owned(),
            status: 403,
            body: b"{}".to_vec(),
        },
    );
    router.json(
        "thumbnails.roblox.com/v1/game-passes",
        json!({"data": [{"imageUrl": CDN}]}),
    );
    let result = dir.import(&["--env", "production", "--universe", "100"], &router);
    ok(&result);
    assert!(
        result
            .out
            .contains("  passes.vip.icon -> assets/passes/vip/icon.png (thumbnail copy)\n"),
        "{}",
        result.out
    );
    let state = dir.state("production").unwrap();
    assert!(state.resource("passes.vip").unwrap().files["icon"].lossy);
}

// ---------------------------------------------------------- errors

#[test]
fn no_project_and_no_universe_is_an_error() {
    let dir = Dir::new();
    let router = scenario("100", "VIP");
    let result = dir.import(&["--env", "production"], &router);
    assert_eq!(result.code, 1);
    assert!(
        result.err.contains("error: no rollout.yml in") && result.err.contains("--universe"),
        "{}",
        result.err
    );
    assert!(result.out.is_empty());
    assert!(router.requests().is_empty());
    assert!(dir.yml().is_none());
}

#[test]
fn universe_must_be_digits() {
    for bad in ["12a", "", "+5", "1.5"] {
        let dir = Dir::new();
        let router = scenario("100", "VIP");
        let result = dir.import(&["--env", "production", "--universe", bad], &router);
        assert_eq!(result.code, 1, "{bad}");
        assert!(
            result
                .err
                .contains("error: --universe must be a string of digits"),
            "{}",
            result.err
        );
        assert!(router.requests().is_empty());
        assert!(dir.yml().is_none());
    }
}

const BASE: &str = "\
environments:
  production:
    universe: 100
    branches: [main]
";

#[test]
fn universe_that_contradicts_the_file_is_an_error() {
    let dir = Dir::with_yml(BASE);
    let router = scenario("100", "VIP");
    let result = dir.import(&["--env", "production", "--universe", "999"], &router);
    assert_eq!(result.code, 1);
    assert!(
        result
            .err
            .contains("error: --universe 999 does not match universe 100"),
        "{}",
        result.err
    );
    assert!(router.requests().is_empty());
    assert_eq!(dir.yml().unwrap(), BASE);
    assert!(dir.state("production").is_none());
}

#[test]
fn a_universe_that_agrees_with_the_file_is_accepted() {
    let dir = Dir::with_yml(BASE);
    let result = dir.import(
        &["--env", "production", "--universe", "100"],
        &scenario("100", "VIP"),
    );
    ok(&result);
}

#[test]
fn environment_missing_from_the_file_needs_a_universe() {
    let dir = Dir::with_yml(BASE);
    let router = scenario("100", "VIP");
    let result = dir.import(&["--env", "staging"], &router);
    assert_eq!(result.code, 1);
    assert!(
        result
            .err
            .contains("error: environment `staging` is not in rollout.yml"),
        "{}",
        result.err
    );
    assert!(router.requests().is_empty());
    assert_eq!(dir.yml().unwrap(), BASE);
}

#[test]
fn a_failed_list_call_skips_that_kind_and_imports_the_rest() {
    let dir = Dir::new();
    let router = scenario("100", "VIP");
    router.0.lock().unwrap().routes.insert(
        0,
        Route {
            needle: "universes/100/badges".to_owned(),
            status: 403,
            body: br#"{"message":"no"}"#.to_vec(),
        },
    );
    let result = dir.import(&["--env", "production", "--universe", "100"], &router);
    ok(&result);
    assert!(result.out.contains("passes: 1 (vip)"), "{}", result.out);
    // The summary says skipped, not none: the kind was never looked at.
    assert!(
        result.out.contains(
            "
badges: skipped
"
        ),
        "{}",
        result.out
    );
    assert!(!result.out.contains("badges: none"), "{}", result.out);
    assert!(
        result.out.contains(
            "Skipped: 1
  badges: could not be listed: "
        ) && result.out.contains("403"),
        "{}",
        result.out
    );
    // The other kinds are written, and the credentials never reach the output.
    let project = rollout_engine::Project::from_yaml_str(&dir.yml().unwrap()).unwrap();
    assert_eq!(project.sections["passes"]["vip"]["name"], json!("VIP"));
    assert!(project.sections.get("badges").is_none());
    let state = dir.state("production").unwrap();
    assert_eq!(state.resource("experience").unwrap().id, "100");
    assert_eq!(state.resource("passes.vip").unwrap().id, "555");
}

#[test]
fn a_state_conflict_is_reported_and_says_what_was_written() {
    let dir = Dir::new();
    let router = scenario("100", "VIP");
    // Another run writes state after this one has read it.
    let state_dir = dir.state_dir("production");
    router.on_first_request(move || {
        let mut other = State::new();
        other.bind("experience", "100");
        other.stamp("another run", "2026-12-01T09:00:00Z");
        std::fs::create_dir_all(&state_dir).unwrap();
        std::fs::write(state_dir.join("state.json"), other.to_json_string()).unwrap();
    });
    let result = dir.import(&["--env", "production", "--universe", "100"], &router);
    assert_eq!(result.code, 1);
    assert!(
        result.err.contains("another run changed the state")
            && result.err.contains("run `rollout import` again"),
        "{}",
        result.err
    );
    assert!(
        result.err.contains("rollout.yml was written") && result.err.contains("not written"),
        "{}",
        result.err
    );
    assert!(result.out.is_empty());
    assert!(dir.yml().is_some());
    // The other run's state is intact.
    assert_eq!(dir.state("production").unwrap().written_by, "another run");
}

// ---------------------------------------------------------- existing projects

#[test]
fn existing_values_win_and_missing_ones_are_added() {
    let dir = Dir::with_yml(&format!(
        "{BASE}experience:\n  visibility: public\npasses:\n  vip:\n    price: 599\n"
    ));
    // The universe comes from the file.
    let result = dir.import(&["--env", "production"], &scenario("100", "VIP"));
    ok(&result);
    let project = rollout_engine::Project::from_yaml_str(&dir.yml().unwrap()).unwrap();
    assert_eq!(project.environments[0].branches, vec!["main"]);
    let sections = Value::Object(project.sections);
    assert_eq!(sections["experience"]["visibility"], json!("public"));
    assert_eq!(sections["experience"]["active"], json!(true));
    assert_eq!(sections["passes"]["vip"]["price"], json!(599));
    assert_eq!(sections["passes"]["vip"]["name"], json!("VIP"));
    assert!(
        result
            .out
            .starts_with("rollout import: production (universe 100)\n"),
        "{}",
        result.out
    );
    assert!(
        result.out.contains("Wrote rollout.yml (7 values added)"),
        "{}",
        result.out
    );
}

#[test]
fn a_new_environment_is_added_and_the_rest_is_untouched() {
    let existing = format!("{BASE}experience:\n  visibility: public\n");
    let dir = Dir::with_yml(&existing);
    let router = scenario("200", "VIP");
    let result = dir.import(&["--env", "staging", "--universe", "200"], &router);
    ok(&result);
    assert!(
        result
            .out
            .starts_with("rollout import: staging (universe 200)\n"),
        "{}",
        result.out
    );
    assert!(
        router
            .urls()
            .iter()
            .all(|url| !url.contains("universes/100"))
    );
    let project = rollout_engine::Project::from_yaml_str(&dir.yml().unwrap()).unwrap();
    let names: Vec<_> = project
        .environments
        .iter()
        .map(|e| e.name.as_str())
        .collect();
    assert_eq!(names, vec!["production", "staging"]);
    assert_eq!(project.environments[0].universe, "100");
    assert_eq!(project.environments[0].branches, vec!["main"]);
    assert_eq!(project.environments[1].universe, "200");
    let sections = Value::Object(project.sections);
    assert_eq!(sections["experience"]["visibility"], json!("public"));
    assert_eq!(sections["passes"]["vip"]["price"], json!(499));
    assert!(dir.state("staging").is_some());
    assert!(dir.state("production").is_none());
}

#[test]
fn an_environment_added_with_nothing_else_to_add_still_writes_the_file() {
    let dir = Dir::new();
    let router = scenario("100", "VIP");
    ok(&dir.import(&["--env", "production", "--universe", "100"], &router));
    // Same experience under a second name: every value is already in the file.
    let result = dir.import(
        &["--env", "again", "--universe", "100"],
        &scenario("100", "VIP"),
    );
    ok(&result);
    let project = rollout_engine::Project::from_yaml_str(&dir.yml().unwrap()).unwrap();
    assert_eq!(project.environments.len(), 2);
    assert!(
        result
            .out
            .contains("Wrote rollout.yml (0 values added) and state for again."),
        "{}",
        result.out
    );
}

// ---------------------------------------------------------- running twice

#[test]
fn a_second_import_changes_nothing_and_does_not_download_again() {
    let dir = Dir::new();
    let args = ["--env", "production", "--universe", "100"];
    ok(&dir.import(&args, &scenario("100", "VIP")));
    let first_yml = dir.yml().unwrap();
    let first_state = dir.state("production").unwrap();

    // The pass has been renamed on Roblox since; its label must not move.
    let router = scenario("100", "Very Important Pass");
    let result = dir.import(&["--env", "production"], &router);
    ok(&result);
    assert_eq!(dir.yml().unwrap(), first_yml);
    assert!(result.out.contains("passes: 1 (vip)"), "{}", result.out);
    assert!(
        result.out.contains(
            "Wrote state for production. rollout.yml was left untouched: nothing to add."
        ),
        "{}",
        result.out
    );
    assert!(
        result.out.contains(
            "Skipped: 1\n  passes.vip.icon: a file already exists at assets/passes/vip/icon.png"
        ),
        "{}",
        result.out
    );
    assert!(!result.out.contains("Files:"));
    assert!(router.urls().iter().all(|url| !url.contains("rbxcdn.com")));
    assert!(
        router
            .urls()
            .iter()
            .all(|url| !url.contains("asset-delivery"))
    );

    let state = dir.state("production").unwrap();
    assert_eq!(state.serial, first_state.serial + 1);
    assert_eq!(state.resource("passes.vip").unwrap().id, "555");
    assert_eq!(
        state.resource("passes.vip").unwrap().files,
        first_state.resource("passes.vip").unwrap().files
    );
    assert!(state.resource("passes.veryImportantPass").is_none());
}

#[test]
fn overwrite_files_downloads_again() {
    let dir = Dir::new();
    ok(&dir.import(
        &["--env", "production", "--universe", "100"],
        &scenario("100", "VIP"),
    ));
    std::fs::write(dir.path("assets/passes/vip/icon.png"), "edited").unwrap();
    let router = scenario("100", "VIP");
    let result = dir.import(&["--env", "production", "--overwrite-files"], &router);
    ok(&result);
    assert!(result.out.contains("Files: 1 downloaded"), "{}", result.out);
    assert!(router.urls().iter().any(|url| url.contains("rbxcdn.com")));
    assert_eq!(
        std::fs::read(dir.path("assets/passes/vip/icon.png")).unwrap(),
        PNG
    );
}

// ---------------------------------------------------------- --no-files

#[test]
fn no_files_downloads_nothing_and_reports_the_files_as_skipped() {
    let dir = Dir::new();
    let router = scenario("100", "VIP");
    let result = dir.import(
        &["--env", "production", "--universe", "100", "--no-files"],
        &router,
    );
    ok(&result);
    assert!(router.urls().iter().all(|url| !url.contains("rbxcdn.com")));
    assert!(
        router
            .urls()
            .iter()
            .all(|url| !url.contains("asset-delivery"))
    );
    assert!(!dir.path("assets").exists());
    assert!(!result.out.contains("Files:"), "{}", result.out);
    assert!(
        result
            .out
            .contains("Skipped: 1\n  passes.vip.icon: downloads are off\n"),
        "{}",
        result.out
    );
    assert!(!dir.yml().unwrap().contains("icon"));
    assert!(
        dir.state("production")
            .unwrap()
            .resource("passes.vip")
            .unwrap()
            .files
            .is_empty()
    );
}

// ---------------------------------------------------------- import, then plan

#[test]
fn plan_after_import_reports_no_changes() {
    let dir = Dir::new();
    ok(&dir.import(
        &["--env", "production", "--universe", "100"],
        &scenario("100", "VIP"),
    ));
    let router = scenario("100", "VIP");
    let result = dir.run(
        "plan",
        &["--env", "production", "--detailed-exitcode"],
        &router,
    );
    assert_eq!(
        result.code, 0,
        "stdout: {}\nstderr: {}",
        result.out, result.err
    );
    assert_eq!(
        result.out,
        "rollout plan: production (universe 100)\n\nPlan: no changes.\n"
    );
}

#[test]
fn the_import_flags_are_part_of_the_help() {
    let dir = Dir::new();
    let router = Router::default();
    let result = dir.import(&["--help"], &router);
    assert_eq!(result.code, 0);
    for flag in ["--env", "--universe", "--no-files", "--overwrite-files"] {
        assert!(result.out.contains(flag), "{}", result.out);
    }
    // `--env` is required.
    let missing = dir.import(&[], &router);
    assert_eq!(missing.code, 2);
    assert!(router.requests().is_empty());
}

// ------------------------------------------------ a kind Roblox cannot list

#[test]
fn the_report_shows_the_items_read_from_state_for_a_kind_that_cannot_be_listed() {
    use rollout_engine::{Binding, Environment, ImportResult, SkippedImport};
    use rollout_resources::Definition;

    let definition = Definition::from_yaml_str(
        "kind: asset
section: assets
read:
  main: { op: 'GET apis/assets/v1/assets/{assetId}' }
properties: {}
",
    )
    .unwrap();
    let environment = Environment {
        name: "production".to_owned(),
        universe: "5".to_owned(),
        branches: Vec::new(),
        overrides: None,
    };
    let skip = SkippedImport {
        address: "assets".to_owned(),
        property: None,
        reason: "Roblox cannot list these; rollout knows only the ones in its state. Adopt one with rollout state bind.".to_owned(),
    };
    let report = |bindings: Vec<Binding>| {
        let result = ImportResult {
            sections: serde_json::Map::new(),
            bindings,
            files: Vec::new(),
            skipped: vec![skip.clone()],
            warnings: Default::default(),
        };
        let mut out = Vec::new();
        super::print_report(
            &super::Report {
                environment: &environment,
                definitions: std::slice::from_ref(&definition),
                result: &result,
                added: 0,
                yml_written: false,
            },
            &mut out,
        );
        String::from_utf8(out).unwrap()
    };
    // Nothing in state: the kind's own line says why there is nothing, and it is not a skip.
    let text = report(Vec::new());
    assert!(
        text.contains(
            "assets: none in state (Roblox cannot list these; adopt one with rollout state bind)"
        ),
        "{text}"
    );
    assert!(!text.contains("Skipped"), "{text}");
    // Items in state are listed, and the reason is still given.
    let text = report(vec![Binding {
        address: "assets.logo".to_owned(),
        id: "9".to_owned(),
    }]);
    assert!(
        text.contains(
            "assets: 1 (logo)
"
        ),
        "{text}"
    );
    // With items in state there is nothing more to say about listing, and still no skip.
    assert!(!text.contains("Skipped"), "{text}");
}
