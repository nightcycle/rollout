#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use rollout_engine::FoundBy;
use rollout_http::testing::FakeClock;
use rollout_http::{HttpRequest, HttpResponse, Method, Transport, TransportError};
use rollout_state::{FileStore, State, StateStore};
use serde_json::{Value, json};

use super::{ChosenFragment, SectionInclude, Wrote, held_back, held_to_values, rfc3339_utc};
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
    /// Actions to run when a request whose URL contains the needle arrives, each once.
    on_url: Vec<(String, Box<dyn FnOnce() + Send>)>,
    /// A GET that carries the API key and whose URL contains one of these is answered 403, the
    /// way Roblox answers a key without the scope.
    refuse_key: Vec<String>,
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

    /// As `json`, but ahead of every route already there, which are tried in order.
    fn json_first(&self, needle: &str, value: Value) -> &Self {
        self.0.lock().unwrap().routes.insert(
            0,
            Route {
                needle: needle.to_owned(),
                status: 200,
                body: serde_json::to_vec(&value).unwrap(),
            },
        );
        self
    }

    /// A key without the scope for the URLs that contain these pieces.
    fn refuse_key(&self, needles: &[&str]) -> &Self {
        self.0
            .lock()
            .unwrap()
            .refuse_key
            .extend(needles.iter().map(|n| (*n).to_owned()));
        self
    }

    fn on_first_request(&self, action: impl FnOnce() + Send + 'static) {
        self.0.lock().unwrap().first_request = Some(Box::new(action));
    }

    /// Run `action` once, when the first request whose URL contains `needle` arrives.
    fn on_request_to(&self, needle: &str, action: impl FnOnce() + Send + 'static) {
        self.0
            .lock()
            .unwrap()
            .on_url
            .push((needle.to_owned(), Box::new(action)));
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
        if let Some(at) = state
            .on_url
            .iter()
            .position(|(needle, _)| request.url.contains(needle.as_str()))
        {
            let (_, action) = state.on_url.remove(at);
            action();
        }
        let has_header = |name: &str| {
            request
                .headers
                .iter()
                .any(|(k, _)| k.eq_ignore_ascii_case(name))
        };
        if request.method == Method::Get
            && has_header("x-api-key")
            && state.refuse_key.iter().any(|n| request.url.contains(n))
        {
            return Ok(HttpResponse {
                status: 403,
                headers: vec![("content-type".to_owned(), "application/json".to_owned())],
                body: br#"{"errors":[{"code":0,"message":"Insufficient scope"}]}"#.to_vec(),
            });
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
        // An empty list in the shape the definition reads. A selection step (`[name=value]`)
        // picks an element of an array, so everything from there on is an empty array: no
        // element matches, which is "no items".
        let mut body = json!([]);
        let segments: Vec<&str> = list
            .items
            .split('/')
            .skip(1)
            .take_while(|segment| !segment.starts_with('['))
            .collect();
        for segment in segments.into_iter().rev() {
            body = json!({ segment: body });
        }
        out.push((needle, body));
    }
    out
}

/// One game pass of a scenario.
struct PassSpec {
    id: u64,
    name: String,
    price: u64,
    /// The icon's asset ID; `None` for a pass with no icon. The bytes are `icon_bytes`.
    icon: Option<u64>,
}

/// What an icon asset downloads as. Asset 123 is `PNG`; 125 is the same bytes under another ID.
fn icon_bytes(icon: u64) -> Vec<u8> {
    match icon {
        123 | 125 => PNG.to_vec(),
        other => format!("icon number {other}").into_bytes(),
    }
}

/// An experience with one pass that has an icon, for `universe`. The places,
/// products and badges lists are empty.
fn scenario(universe: &str, pass_name: &str) -> Router {
    scenario_with(
        universe,
        false,
        &[PassSpec {
            id: 555,
            name: pass_name.to_owned(),
            price: 499,
            icon: Some(123),
        }],
    )
}

/// An experience for `universe` with these passes and this voiceChat setting. Its visibility is private.
fn scenario_with(universe: &str, voice_chat: bool, passes: &[PassSpec]) -> Router {
    scenario_live(universe, "PRIVATE", voice_chat, passes)
}

/// The same, with the visibility Roblox reports (`PUBLIC` or `PRIVATE`).
fn scenario_live(
    universe: &str,
    visibility: &str,
    voice_chat: bool,
    passes: &[PassSpec],
) -> Router {
    let router = Router::default();
    let listed: Vec<Value> = passes
        .iter()
        .map(|pass| json!({"gamePassId": pass.id}))
        .collect();
    router.json(
        &format!("game-passes/v1/universes/{universe}/game-passes/creator"),
        json!({"gamePasses": listed}),
    );
    for pass in passes {
        router.json(
            &format!("game-passes/{}/creator", pass.id),
            json!({
                "gamePassId": pass.id,
                "name": pass.name,
                "description": "",
                "isForSale": true,
                "priceInformation": {"defaultPriceInRobux": pass.price},
                "isManagedPricingEnabled": null,
                "isTrialEnabled": null,
                "iconAssetId": pass.icon
            }),
        );
        if let Some(icon) = pass.icon {
            let cdn = if icon == 123 {
                CDN.to_owned()
            } else {
                format!("https://c0.rbxcdn.com/icon-{icon}")
            };
            router
                .json(
                    &format!("asset-delivery-api/v1/assetId/{icon}"),
                    json!({"location": cdn}),
                )
                .route(cdn.trim_start_matches("https://"), 200, icon_bytes(icon));
        }
    }
    router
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
                "visibility": visibility,
                "desktopEnabled": true,
                "mobileEnabled": true,
                "tabletEnabled": false,
                "consoleEnabled": false,
                "vrEnabled": false,
                "voiceChatEnabled": voice_chat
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

    /// A folder whose project file names production, and says `state: local`. Most of these tests
    /// read the state an import saves, and a project that says nothing now keeps it in a data
    /// store; they keep it in the folder, as the file says. The import into an empty folder, which
    /// makes the file, is a data store test: see `datastore_tests.rs`.
    fn local() -> Self {
        Self::with_yml("environments:\n  production:\n    universe: 100\nstate: local\n")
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
        self.run_with(command, args, router, &[])
    }

    /// As `run`, with these environment variables beside the credentials: what `${NAME}` in an
    /// `$include` reads.
    fn run_with(
        &self,
        command: &str,
        args: &[&str],
        router: &Router,
        variables: &[(&str, &str)],
    ) -> Outcome {
        let dir = self.0.to_str().unwrap();
        let mut argv = vec!["rollout", command, "--project", dir];
        argv.extend_from_slice(args);
        let mut out = Vec::new();
        let mut err = Vec::new();
        let with_variables = |name: &str| -> Option<String> {
            lookup(name).or_else(|| {
                variables
                    .iter()
                    .find(|(known, _)| *known == name)
                    .map(|(_, value)| (*value).to_owned())
            })
        };
        let code = runtime().block_on(run_with_patches(
            argv.into_iter().map(str::to_owned),
            &with_variables,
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

    /// As `import`, with the clock's wall time and the time the command is given both `now`, as the
    /// tests of a lock that has run out need.
    fn import_at(&self, args: &[&str], router: &Router, now: u64) -> Outcome {
        let dir = self.0.to_str().unwrap();
        let mut argv = vec!["rollout", "import", "--project", dir];
        argv.extend_from_slice(args);
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let clock = FakeClock::new();
        clock.set_wall(now);
        let code = runtime().block_on(crate::run_with_input_and_patches(
            argv.into_iter().map(str::to_owned),
            &lookup,
            router.clone(),
            clock,
            &mut std::io::empty(),
            &mut out,
            &mut err,
            None,
            &|| now,
        ));
        Outcome {
            code,
            out: String::from_utf8_lossy(&out).into_owned(),
            err: String::from_utf8_lossy(&err).into_owned(),
        }
    }

    /// The store of the production environment's state folder, which holds its lock.
    fn store(&self) -> FileStore {
        FileStore::new(self.state_dir("production"))
    }

    /// The lock on the production environment as it stands.
    fn lock(&self) -> Option<rollout_state::LockRecord> {
        runtime().block_on(self.store().read_lock()).unwrap()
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
            if definition.observed.as_ref().is_some_and(|o| o.on_request) {
                // A report read on request that the project did not ask for is not read, and is not said.
            } else if definition.observed.is_some() {
                // A report on the parent's items has nothing to read until state binds one.
                let parent = definition.parent.as_deref().unwrap();
                empty.push_str(&format!(
                    "{section}: none (no {parent} is bound in state to list them for; adopt one with rollout state bind)
"
                ));
            } else if definition.list.is_none() && definition.id_is_label() {
                empty.push_str(&format!(
                    "{section}: none named (Roblox cannot list these; name one in rollout.yml)
"
                ));
            } else if definition.list.is_none() {
                empty.push_str(&format!(
                    "{section}: none in state (Roblox cannot list these; adopt one with rollout state bind)\n"
                ));
            } else if let Some(scope) = definition.list.as_ref().and_then(|l| l.scope.as_ref()) {
                // A list made for each value the project names has nothing to read until it names one.
                let property = &scope.property;
                empty.push_str(&format!(
                    "{section}: none named (Roblox lists these a {property} at a time; name a {property} in rollout.yml)\n"
                ));
            } else {
                empty.push_str(&format!("{section}: none\n"));
            }
        }
    }
    format!(
        "\
rollout import: production (universe 100)

experience: 4 properties
places: none
passes: 1 (vip)
products: none
badges: none
{empty}
Files: 1 downloaded
  passes.vip.icon -> assets/passes/vip/icon.png

Wrote rollout.yml (8 values added) and state for production.
"
    )
}

/// A first import fills in the sections, saves the state and downloads the assets. It starts from a
/// file that names production and says `state: local`: an import into an empty folder keeps its
/// state in a data store (see `datastore_tests.rs`), and this reads the state from the folder.
#[test]
fn a_first_import_writes_sections_state_and_assets() {
    let dir = Dir::local();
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
    let dir = Dir::local();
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
    // First in line: the empty list of the homepage thumbnails is routed by `/thumbnails`, which is
    // also in the host `thumbnails.roblox.com`.
    router.json_first(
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
        assert_eq!(result.code, 64, "{bad}");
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
state: local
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
    let dir = Dir::local();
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
fn a_list_that_answers_with_the_first_page_again_is_reported_as_one_that_could_not_be_listed() {
    // Round 9, fix 4: the server ignores the cursor, so the list never reaches an empty page and
    // is not known to be whole. Import leaves that kind out, as it does a list it cannot read, and
    // says so; it does not call page one the whole list.
    let dir = Dir::local();
    let router = scenario("100", "VIP");
    router.0.lock().unwrap().routes.insert(
        0,
        Route {
            needle: "universes/100/game-passes/creator".to_owned(),
            status: 200,
            body: serde_json::to_vec(
                &json!({"gamePasses": [{"gamePassId": 555}], "nextPageToken": "SECRET-CURSOR-TEXT"}),
            )
            .unwrap(),
        },
    );
    let result = dir.import(&["--env", "production", "--universe", "100"], &router);
    ok(&result);
    assert!(result.out.contains("passes: skipped"), "{}", result.out);
    assert!(
        result.out.contains(
            "  passes: could not be listed: the page cursor came back with nothing new and the list never reached an empty page; it does not end"
        ),
        "{}",
        result.out
    );
    assert!(!result.out.contains("SECRET-CURSOR-TEXT"), "{}", result.out);
    let project = rollout_engine::Project::from_yaml_str(&dir.yml().unwrap()).unwrap();
    assert!(project.sections.get("passes").is_none());
    assert!(
        dir.state("production")
            .unwrap()
            .resource("passes.vip")
            .is_none()
    );
}

/// What import says when its save of state is refused as stale after the check under the lock
/// passed (a save that races past it): what was written is put back, and it says so. Round 13
/// (the eleventh review's finding 10): this used to say that `rollout.yml` was written, and to check
/// the labels it added before running import again.
const SAVED_SINCE_NOTHING_WRITTEN: &str = "another run saved the state for production after this import checked it, so state was not written. Nothing was written: rollout.yml and the downloaded files are as they were. Run rollout import again.";

/// A context for production in `dir`, as `import` builds it, with the version of the state it is
/// taken to have read replaced by `read_at`.
fn context_reading(
    dir: &Dir,
    router: &Router,
    read_at: Option<&str>,
) -> crate::context::Context<Router, FakeClock> {
    let project = crate::context::read_project(&dir.0).unwrap().unwrap();
    let environment = project.environment("production").unwrap().clone();
    let mut err = Vec::new();
    let mut context = runtime()
        .block_on(crate::context::build_context(
            &dir.0,
            &project,
            environment,
            &lookup,
            rollout_client::Credentials::from_lookup(lookup),
            router.clone(),
            FakeClock::new(),
            &mut err,
        ))
        .unwrap();
    context.state_version = read_at.map(str::to_owned);
    context
}

fn an_empty_result() -> rollout_engine::ImportResult {
    rollout_engine::ImportResult {
        sections: serde_json::Map::new(),
        bindings: Vec::new(),
        files: Vec::new(),
        skipped: Vec::new(),
        notes: Vec::new(),
        observed: Vec::new(),
        unbound: Vec::new(),
        warnings: Default::default(),
    }
}

/// What the write phase of an import is given, for a test that runs it by itself: the project as it
/// would be written, what import found, and what `rollout.yml` held when import read it.
fn writes_of<'a>(
    dir: &'a Dir,
    project: &'a rollout_engine::Project,
    result: &'a rollout_engine::ImportResult,
    write_yml: bool,
    yml_before: Option<&'a [u8]>,
) -> super::Writes<'a> {
    super::Writes {
        project,
        project_dir: &dir.0,
        result,
        write_yml,
        overwrite_files: false,
        yml_before,
    }
}

#[test]
fn a_state_conflict_is_reported_and_everything_written_is_put_back() {
    // A save that races past the check under the lock: the stored state moved after import read
    // it, and again after the check. Import had written `rollout.yml` by then, and puts it back, so
    // the message says nothing was written, which is true. (It used to say what was written, and
    // to check the labels it added before running import again.)
    for write_yml in [true, false] {
        // A comment, which writing the project back drops: it says whether the file was written.
        let before = "# dropped when the file is written again\nenvironments:\n  production:\n    universe: 100\nstate: local\n";
        let dir = Dir::with_yml(before);
        let router = scenario("100", "VIP");
        // The stored state is at serial 2. Import is taken to have read it at serial 1.
        let mut stored = State::new();
        stored.bind("experience", "100");
        stored.stamp("another run", "2026-12-01T09:00:00Z");
        stored.stamp("another run", "2026-12-01T09:30:00Z");
        runtime()
            .block_on(dir.store().write(&stored, None))
            .unwrap();
        let mut context = context_reading(&dir, &router, Some("0000000001"));
        let project = project_of(&dir);
        let result = an_empty_result();
        let yml_before = std::fs::read(dir.path("rollout.yml")).unwrap();
        let staging = rollout_engine::Staging::new(&dir.0, NOW, "conflict");
        let writes = writes_of(&dir, &project, &result, write_yml, Some(&yml_before));
        let written = runtime().block_on(super::write_under_the_lock(
            &mut context,
            &staging,
            &writes,
            "production",
        ));
        assert_eq!(
            written.unwrap_err(),
            SAVED_SINCE_NOTHING_WRITTEN,
            "write_yml: {write_yml}"
        );
        // The file is as it was, whether it was to be written or not.
        assert_eq!(dir.yml().unwrap(), before, "write_yml: {write_yml}");
        assert!(!dir.path("rollout.yml.tmp").exists());
        // The other run's state is intact.
        let state = dir.state("production").unwrap();
        assert_eq!(state.written_by, "another run");
        assert_eq!(state.serial, 2);
    }
}

#[test]
fn a_refused_save_takes_away_a_rollout_yml_that_import_made() {
    // The project had no `rollout.yml` when import read it, so what it wrote is taken away, not put
    // back to anything.
    let dir = Dir::local();
    let router = scenario("100", "VIP");
    let mut stored = State::new();
    stored.stamp("another run", "2026-12-01T09:00:00Z");
    stored.stamp("another run", "2026-12-01T09:30:00Z");
    runtime()
        .block_on(dir.store().write(&stored, None))
        .unwrap();
    let mut context = context_reading(&dir, &router, Some("0000000001"));
    let project = project_of(&dir);
    std::fs::remove_file(dir.path("rollout.yml")).unwrap();
    let result = an_empty_result();
    let staging = rollout_engine::Staging::new(&dir.0, NOW, "made");
    let writes = writes_of(&dir, &project, &result, true, None);
    let written = runtime().block_on(super::write_under_the_lock(
        &mut context,
        &staging,
        &writes,
        "production",
    ));
    assert_eq!(written.unwrap_err(), SAVED_SINCE_NOTHING_WRITTEN);
    assert!(!dir.path("rollout.yml").exists(), "{:?}", dir.yml());
    assert!(!dir.path("rollout.yml.tmp").exists());
}

#[test]
fn a_rollout_yml_that_appeared_while_import_ran_is_not_written_over() {
    // There was no file when import read the project. One is there when it comes to write it.
    let dir = Dir::local();
    let router = scenario("100", "VIP");
    let mut context = context_reading(&dir, &router, None);
    let project = project_of(&dir);
    let theirs = "# made meanwhile
environments:
  production:
    universe: 100
state: local
";
    std::fs::write(dir.path("rollout.yml"), theirs).unwrap();
    let result = an_empty_result();
    let staging = rollout_engine::Staging::new(&dir.0, NOW, "appeared");
    let writes = writes_of(&dir, &project, &result, true, None);
    let written = runtime().block_on(super::write_under_the_lock(
        &mut context,
        &staging,
        &writes,
        "production",
    ));
    assert_eq!(
        written.unwrap_err(),
        "rollout.yml changed while this import ran (another import, or an edit). Nothing was written; run rollout import again."
    );
    assert_eq!(dir.yml().unwrap(), theirs);
    assert!(dir.state("production").is_none());
}

/// A transport that answers the data store's entries: no state, and a save that fails as the test
/// says. Everything else is a 404, which no data store test of the write phase reaches.
fn a_data_store_whose_save_fails(status: u16) -> Router {
    let router = Router::default();
    // The create of the state entry is `entries?id=state`; a read of it is `entries/state`.
    router.route("entries?id=state", status, br#"{"message": "no"}"#.to_vec());
    router.route("entries/state", 404, br#"{"message": "missing"}"#.to_vec());
    router
}

const DATA_STORE: &str =
    "environments:\n  production:\n    universe: 100\nstate: datastore\nauth: key-only\n";

/// What import found for one pass, whose icon was downloaded into the staging folder.
fn a_pass_with_an_icon_staged(
    dir: &Dir,
    staging: &rollout_engine::Staging,
) -> (rollout_engine::Project, rollout_engine::ImportResult) {
    // Where import puts a download: the folder of its run, in the layout of the project.
    let staged = staging.dir().join("assets/passes/vip");
    std::fs::create_dir_all(&staged).unwrap();
    std::fs::write(staged.join("icon.png"), PNG).unwrap();
    let mut result = an_empty_result();
    result.sections =
        json!({"passes": {"vip": {"name": "VIP", "icon": "assets/passes/vip/icon.png"}}})
            .as_object()
            .unwrap()
            .clone();
    result.bindings = vec![rollout_engine::Binding {
        address: "passes.vip".to_owned(),
        id: "555".to_owned(),
    }];
    result.files = vec![rollout_engine::ImportedFile {
        address: "passes.vip".to_owned(),
        property: "icon".to_owned(),
        path: "assets/passes/vip/icon.png".to_owned(),
        sha256: "abc".to_owned(),
        remote_id: "123".to_owned(),
        lossy: false,
        bytes: PNG.len() as u64,
        staged: true,
    }];
    let mut project = project_of(dir);
    rollout_engine::merge_into_sections_for(
        &rollout_resources::builtin().unwrap(),
        &mut project.sections,
        &result.sections,
    );
    (project, result)
}

#[test]
fn a_save_whose_outcome_is_not_known_leaves_the_files_and_rollout_yml_and_says_what_to_check() {
    // The request to save the state failed after it was sent: Roblox answered 500, and the state
    // may or may not be saved. Putting the files and `rollout.yml` back could leave a state that
    // binds labels the project no longer has, so they stay, and the message says so, what to check
    // and what to do in each case.
    let dir = Dir::with_yml(DATA_STORE);
    let router = a_data_store_whose_save_fails(500);
    let mut context = context_reading(&dir, &router, None);
    let staging = rollout_engine::Staging::new(&dir.0, NOW, "unknown");
    let (project, result) = a_pass_with_an_icon_staged(&dir, &staging);
    let yml_before = std::fs::read(dir.path("rollout.yml")).unwrap();
    let writes = writes_of(&dir, &project, &result, true, Some(&yml_before));
    let message = runtime()
        .block_on(super::write_under_the_lock(
            &mut context,
            &staging,
            &writes,
            "production",
        ))
        .unwrap_err();
    // The files and the project file are where import put them.
    assert_eq!(
        std::fs::read(dir.path("assets/passes/vip/icon.png")).unwrap(),
        PNG
    );
    let yml = dir.yml().unwrap();
    assert!(yml.contains("icon: assets/passes/vip/icon.png"), "{yml}");
    assert!(message.starts_with("cannot write state: "), "{message}");
    assert!(message.contains("HTTP 500"), "{message}");
    assert!(
        message.contains("Whether state for production was saved is not known: the request may have reached Roblox before it failed."),
        "{message}"
    );
    assert!(
        message.contains("rollout.yml was written and the files import downloaded are in the project; they were left there, because putting them back could leave state binding labels that rollout.yml no longer has."),
        "{message}"
    );
    assert!(
        message.contains("Check rollout state show --env production: if it shows serial 1 or later, the save was made and nothing more is needed. If it says there is no state yet, it was not made: remove the file this import put in place (assets/passes/vip/icon.png), which import would skip, then run rollout import --env production again, which downloads and records it."),
        "{message}"
    );
    // Round 15: `--overwrite-files` writes over every file import downloads, a person's own edits
    // included. The advice names the files this import put in place instead.
    assert!(!message.contains("--overwrite-files"), "{message}");
    assert!(!message.contains("Nothing was written"), "{message}");
}

#[test]
fn a_refusal_from_the_data_store_is_not_an_unknown_outcome() {
    // Roblox answered 403: it did not save. Everything is put back, as for a conflict.
    let dir = Dir::with_yml(DATA_STORE);
    let router = a_data_store_whose_save_fails(403);
    let mut context = context_reading(&dir, &router, None);
    let staging = rollout_engine::Staging::new(&dir.0, NOW, "refused");
    let (project, result) = a_pass_with_an_icon_staged(&dir, &staging);
    let yml_before = std::fs::read(dir.path("rollout.yml")).unwrap();
    let writes = writes_of(&dir, &project, &result, true, Some(&yml_before));
    let message = runtime()
        .block_on(super::write_under_the_lock(
            &mut context,
            &staging,
            &writes,
            "production",
        ))
        .unwrap_err();
    assert!(message.starts_with("cannot write state: "), "{message}");
    assert!(
        message.ends_with(
            ". Nothing was written: rollout.yml and the downloaded files are as they were."
        ),
        "{message}"
    );
    assert!(!dir.path("assets").exists());
    assert_eq!(std::fs::read(dir.path("rollout.yml")).unwrap(), yml_before);
}

#[test]
fn a_file_that_cannot_be_put_back_is_named_with_its_path_and_the_copy_is_kept() {
    // The save is refused, and something has taken the place of the icon import moved in, so it
    // cannot be removed: the message names it, does not say nothing was written, and the staging
    // folder, which holds what was there before, stays.
    let dir = Dir::with_yml(DATA_STORE);
    std::fs::create_dir_all(dir.path("assets/passes/vip")).unwrap();
    std::fs::write(dir.path("assets/passes/vip/icon.png"), "mine").unwrap();
    let router = a_data_store_whose_save_fails(403);
    let mut context = context_reading(&dir, &router, None);
    let staging = rollout_engine::Staging::new(&dir.0, NOW, "left");
    let (project, result) = a_pass_with_an_icon_staged(&dir, &staging);
    let yml_before = std::fs::read(dir.path("rollout.yml")).unwrap();
    // The icon is moved over one that is there, and the save is refused. A request to the data
    // store that comes just before the save makes the icon something that cannot be put back.
    let icon = dir.path("assets/passes/vip/icon.png");
    router.on_request_to("entries?id=state", move || {
        std::fs::remove_file(&icon).unwrap();
        std::fs::create_dir_all(icon.join("inside")).unwrap();
    });
    let mut writes = writes_of(&dir, &project, &result, true, Some(&yml_before));
    writes.overwrite_files = true;
    let message = runtime()
        .block_on(super::write_under_the_lock(
            &mut context,
            &staging,
            &writes,
            "production",
        ))
        .unwrap_err();
    assert!(message.starts_with("cannot write state: "), "{message}");
    assert!(
        message.contains("These could not be put back, and are as import left them: assets/passes/vip/icon.png could not be put back"),
        "{message}"
    );
    assert!(message.contains(".backup"), "the copy is named: {message}");
    assert!(!message.contains("Nothing was written"), "{message}");
    // The copy is where the message says, and the folder is not removed with the value.
    let folder = staging.dir().to_path_buf();
    let copy = folder
        .join(".backup")
        .join("assets")
        .join("passes")
        .join("vip")
        .join("icon.png");
    assert_eq!(std::fs::read_to_string(&copy).unwrap(), "mine");
    drop(staging);
    assert_eq!(std::fs::read_to_string(&copy).unwrap(), "mine");
    // rollout.yml itself was put back.
    assert_eq!(std::fs::read(dir.path("rollout.yml")).unwrap(), yml_before);
}

// ---------------------------------------------------------- the lock

/// The time the tests of the lock say it is.
const NOW: u64 = 1_800_000_000;

#[test]
fn an_import_stops_before_reading_roblox_when_another_run_holds_the_lock() {
    let dir = Dir::local();
    let router = scenario("100", "VIP");
    runtime()
        .block_on(rollout_state::acquire_lock(
            &dir.store(),
            "other-run",
            NOW,
            600,
            Some("apply"),
        ))
        .unwrap();
    let before = dir.yml();
    let result = dir.import_at(&["--env", "production", "--universe", "100"], &router, NOW);
    assert_eq!(result.code, 1, "{}", result.out);
    assert_eq!(
        result.err.lines().last().unwrap(),
        format!(
            "error: another apply is running on production (owner other-run, until {}). Wait for it to finish and run again.",
            rfc3339_utc(NOW + 600)
        )
    );
    // Nothing was read from Roblox, and nothing was written: the file, the state and the lock are
    // as they were.
    assert!(router.requests().is_empty(), "{:?}", router.urls());
    assert!(result.out.is_empty(), "{}", result.out);
    assert_eq!(dir.yml(), before);
    assert!(dir.state("production").is_none());
    assert_eq!(dir.lock().unwrap().owner, "other-run");
}

#[test]
fn an_import_says_a_damaged_lock_record_is_damaged_and_reads_nothing() {
    let dir = Dir::local();
    let router = scenario("100", "VIP");
    std::fs::create_dir_all(dir.state_dir("production")).unwrap();
    std::fs::write(dir.state_dir("production").join("lock.json"), "").unwrap();
    let result = dir.import_at(&["--env", "production", "--universe", "100"], &router, NOW);
    assert_eq!(result.code, 1);
    assert_eq!(
        result.err.lines().last().unwrap(),
        "error: the lock record for production is damaged; run rollout state unlock --env production --force"
    );
    assert!(router.requests().is_empty());
    assert!(dir.state("production").is_none());
}

#[test]
fn an_import_takes_the_lock_for_its_save_and_releases_it() {
    // While the import is reading Roblox it holds no lock (another run's apply can still start, and
    // the import is then stopped where it takes the lock). It holds it for its two writes, and is
    // not holding it when it ends.
    let dir = Dir::local();
    let router = scenario("100", "VIP");
    let result = dir.import_at(&["--env", "production", "--universe", "100"], &router, NOW);
    ok(&result);
    assert!(dir.state("production").is_some());
    assert_eq!(dir.lock(), None);
    // A second import, which changes nothing in the project, goes the same way: it saves state
    // (the serial moves) under the lock, and releases it.
    let again = dir.import_at(&["--env", "production", "--universe", "100"], &router, NOW);
    ok(&again);
    assert!(
        again.out.contains("rollout.yml was left untouched"),
        "{}",
        again.out
    );
    assert_eq!(dir.state("production").unwrap().serial, 2);
    assert_eq!(dir.lock(), None);
    // `--no-files` is no different.
    let quiet = dir.import_at(
        &["--env", "production", "--universe", "100", "--no-files"],
        &router,
        NOW,
    );
    ok(&quiet);
    assert_eq!(dir.lock(), None);
}

#[test]
fn an_import_that_cannot_write_its_file_releases_the_lock() {
    let dir = Dir::local();
    let router = scenario("100", "VIP");
    // The file is written by way of `rollout.yml.tmp`: a folder in its place cannot be written to.
    std::fs::create_dir_all(dir.path("rollout.yml.tmp")).unwrap();
    let result = dir.import_at(&["--env", "production", "--universe", "100"], &router, NOW);
    assert_eq!(result.code, 1);
    assert!(
        result.err.contains("cannot write rollout.yml"),
        "{}",
        result.err
    );
    assert!(dir.state("production").is_none());
    assert_eq!(dir.lock(), None, "the lock was left held");
}

#[test]
fn a_lock_that_ran_out_less_than_a_minute_ago_stops_an_import_and_an_older_one_is_taken_over() {
    // The grace of round 9, fix 3, for this command: 30 seconds past the expiry the lock is held.
    let dir = Dir::local();
    let router = scenario("100", "VIP");
    runtime()
        .block_on(rollout_state::acquire_lock(
            &dir.store(),
            "slow-run",
            NOW - 630,
            600,
            None,
        ))
        .unwrap();
    let result = dir.import_at(&["--env", "production", "--universe", "100"], &router, NOW);
    assert_eq!(result.code, 1);
    assert_eq!(
        result.err.lines().last().unwrap(),
        format!(
            "error: another apply is running on production (owner slow-run, expired at {}; it can be taken over at {}). Wait for it to finish and run again.",
            rfc3339_utc(NOW - 30),
            rfc3339_utc(NOW + 30)
        )
    );
    assert!(router.requests().is_empty());
    // A minute and more past it, the lock is taken over, and released with the rest.
    let result = dir.import_at(
        &["--env", "production", "--universe", "100"],
        &router,
        NOW + 30,
    );
    ok(&result);
    assert!(dir.state("production").is_some());
    assert_eq!(dir.lock(), None);
}

#[test]
fn a_lock_that_changed_after_the_import_looked_at_it_is_not_taken_over() {
    // The lock had run out (past the grace) when import looked: it is taken over only as that same
    // record. Its holder was alive after all, and renewed it while import was reading Roblox.
    let dir = Dir::local();
    let router = scenario("100", "VIP");
    runtime()
        .block_on(rollout_state::acquire_lock(
            &dir.store(),
            "slow-run",
            NOW - 1000,
            600,
            None,
        ))
        .unwrap();
    let lock_file = dir.state_dir("production").join("lock.json");
    router.on_first_request(move || {
        let renewed = rollout_state::LockRecord {
            owner: "slow-run".to_owned(),
            acquired_at: NOW - 1000,
            expires_at: NOW - 200,
            note: None,
        };
        std::fs::write(lock_file, serde_json::to_string(&renewed).unwrap()).unwrap();
    });
    let before = dir.yml();
    let result = dir.import_at(&["--env", "production", "--universe", "100"], &router, NOW);
    assert_eq!(result.code, 1, "{}", result.out);
    assert_eq!(
        result.err.lines().last().unwrap(),
        format!(
            "error: the state lock changed after this import began (it was slow-run's, expired at {}). Nothing was written. Run rollout import again.",
            rfc3339_utc(NOW - 400)
        )
    );
    assert_eq!(dir.yml(), before);
    assert!(dir.state("production").is_none());
    assert_eq!(dir.lock().unwrap().expires_at, NOW - 200);
}

// ------------------------------------------- state that moved while import read Roblox

/// What an import says when the state it read has been saved by someone else by the time it holds
/// the lock (round 10, fix 1: the ninth review's finding 1).
const STATE_MOVED: &str = "error: state for production changed while this import was reading Roblox (someone else saved it). Nothing was written; run rollout import again.";

/// The ninth review's sequence. The project names a pass `premium`, which state does not bind yet.
/// Import reads the state (none), sees the lock free and reads Roblox; while it reads, another
/// job's apply creates the pass for `premium` (ID 555, "VIP Pass"), saves the binding and releases
/// the lock. Import then takes the lock.
struct Overlap {
    dir: Dir,
    router: Router,
    /// The project file before the first import.
    yml_before: String,
    /// What the other job's apply saved: the first import's outcome follows from it.
    other: State,
    first: Outcome,
}

fn an_import_overlapped_by_an_apply() -> Overlap {
    let dir = Dir::with_yml(
        "environments:\n  production:\n    universe: 100\nstate: local\npasses:\n  premium:\n    name: VIP Pass\n    price: 499\n",
    );
    let router = scenario("100", "VIP Pass");
    let mut other = State::new();
    other.bind("passes.premium", "555");
    other.stamp("the other job's apply", "2026-12-01T09:00:00Z");
    let state_dir = dir.state_dir("production");
    let saved = other.clone();
    router.on_first_request(move || {
        std::fs::create_dir_all(&state_dir).unwrap();
        std::fs::write(state_dir.join("state.json"), saved.to_json_string()).unwrap();
    });
    let yml_before = dir.yml().unwrap();
    let first = dir.import_at(&["--env", "production"], &router, NOW);
    Overlap {
        dir,
        router,
        yml_before,
        other,
        first,
    }
}

#[test]
fn an_import_that_finds_the_state_moved_under_the_lock_stops_and_says_so() {
    let overlap = an_import_overlapped_by_an_apply();
    assert_eq!(overlap.first.code, 1, "{}", overlap.first.out);
    assert_eq!(overlap.first.err.lines().last().unwrap(), STATE_MOVED);
    // It stopped before it printed a report.
    assert!(overlap.first.out.is_empty(), "{}", overlap.first.out);
    // The lock it took is let go.
    assert_eq!(overlap.dir.lock(), None, "the lock was left held");
}

#[test]
fn an_import_that_finds_the_state_moved_under_the_lock_writes_neither_the_file_nor_the_state() {
    let overlap = an_import_overlapped_by_an_apply();
    // The project file is as it was, byte for byte: no label was added for pass 555.
    assert_eq!(overlap.dir.yml().unwrap(), overlap.yml_before);
    assert!(!overlap.dir.path("rollout.yml.tmp").exists());
    // The state is what the other job saved: not written over, and not written beside.
    let state = overlap.dir.state("production").unwrap();
    assert_eq!(state, overlap.other);
    assert_eq!(state.serial, 1);
}

#[test]
fn an_import_that_stopped_for_moved_state_can_be_run_again_and_adds_no_second_label() {
    // The error says to run import again. The second import reads the state the other job saved,
    // binds `premium` to the pass it created, and adds no label of its own for it.
    let overlap = an_import_overlapped_by_an_apply();
    let second = overlap
        .dir
        .import_at(&["--env", "production"], &overlap.router, NOW);
    ok(&second);
    let project = project_of(&overlap.dir);
    let passes: Vec<&String> = project.sections["passes"]
        .as_object()
        .unwrap()
        .keys()
        .collect();
    assert_eq!(passes, ["premium"], "{}", overlap.dir.yml().unwrap());
    let state = overlap.dir.state("production").unwrap();
    assert_eq!(state.resource("passes.premium").unwrap().id, "555");
    assert!(state.resource("passes.vipPass").is_none());
    assert_eq!(overlap.dir.lock(), None);
    // The plan after it creates nothing: there is one pass on Roblox and one label for it.
    let plan = plan_text(&overlap.dir, "production", &overlap.router);
    assert!(!plan.contains("(create)"), "{plan}");
    assert!(plan.contains(NOTHING), "{plan}");
}

#[test]
fn an_import_whose_state_has_not_moved_still_writes_the_file_and_the_state() {
    // The check is a read. With the state where import found it, import writes what it always did.
    let dir = Dir::local();
    let mut earlier = State::new();
    earlier.bind("experience", "100");
    earlier.stamp("an earlier apply", "2026-12-01T08:00:00Z");
    earlier.stamp("an earlier apply", "2026-12-01T08:30:00Z");
    runtime()
        .block_on(dir.store().write(&earlier, None))
        .unwrap();
    let router = scenario("100", "VIP");
    let result = dir.import_at(&["--env", "production"], &router, NOW);
    ok(&result);
    assert!(
        result
            .err
            .lines()
            .all(|line| !line.contains("changed while")),
        "{}",
        result.err
    );
    let project = project_of(&dir);
    assert!(
        project.sections["passes"].get("vip").is_some(),
        "{}",
        dir.yml().unwrap()
    );
    let state = dir.state("production").unwrap();
    assert_eq!(state.serial, 3);
    assert_eq!(state.resource("passes.vip").unwrap().id, "555");
    assert_eq!(state.resource("experience").unwrap().id, "100");
    assert_eq!(dir.lock(), None);
}

#[test]
fn an_import_that_cannot_read_the_state_to_check_it_writes_nothing() {
    // The state is unreadable when import looks at it under the lock.
    let dir = Dir::local();
    let router = scenario("100", "VIP");
    let state_dir = dir.state_dir("production");
    router.on_first_request(move || {
        std::fs::create_dir_all(&state_dir).unwrap();
        std::fs::write(state_dir.join("state.json"), "this is not a state file").unwrap();
    });
    let before = dir.yml();
    let result = dir.import_at(&["--env", "production"], &router, NOW);
    assert_eq!(result.code, 1, "{}", result.out);
    let message = result.err.lines().last().unwrap();
    assert!(
        message.starts_with("error: could not read the state to check it before writing: "),
        "{message}"
    );
    assert!(message.ends_with(" Nothing was written."), "{message}");
    assert_eq!(dir.yml(), before);
    assert_eq!(dir.lock(), None, "the lock was left held");
}

// ------------- files import downloaded are not left behind (round 11, fix 3: the tenth review)

/// The names of the staging folders in the project's `.rollout/`, where import downloads to.
fn staging_folders(dir: &Dir) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(dir.path(".rollout")) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with("import-"))
        .collect();
    names.sort();
    names
}

/// A folder where a killed import would have left what it downloaded: `.rollout/import-<time>-...`
/// with the icon of the pass `vip` in it, as the project would have it.
fn leave_a_staging_folder(dir: &Dir, started: u64) -> PathBuf {
    let folder = dir.path(&format!(
        ".rollout/import-{started}-rollout-4242-{started}-0f0f"
    ));
    std::fs::create_dir_all(folder.join("assets/passes/vip")).unwrap();
    std::fs::write(
        folder.join("assets/passes/vip/icon.png"),
        "left by a killed run",
    )
    .unwrap();
    // The marker import writes when it makes the folder: only such a folder is removed as stale.
    std::fs::write(
        folder.join(".rollout-staging"),
        "rollout import made this folder",
    )
    .unwrap();
    folder
}

/// A first import of a pass with an icon, overlapped by another job's save of the state (serial 1
/// to 2) while import reads Roblox: the tenth review's repro. It stops, saying nothing was written.
fn an_import_with_a_download_overlapped_by_a_save() -> (Dir, Router, Outcome, String) {
    let dir = Dir::local();
    let mut earlier = State::new();
    earlier.bind("experience", "100");
    earlier.stamp("an earlier run", "2026-12-01T08:00:00Z");
    runtime()
        .block_on(dir.store().write(&earlier, None))
        .unwrap();
    let mut later = earlier.clone();
    later.stamp("the other job's apply", "2026-12-01T09:00:00Z");
    let router = scenario("100", "VIP");
    let state_dir = dir.state_dir("production");
    router.on_first_request(move || {
        std::fs::write(state_dir.join("state.json"), later.to_json_string()).unwrap();
    });
    let yml_before = dir.yml().unwrap();
    let first = dir.import_at(&["--env", "production"], &router, NOW);
    (dir, router, first, yml_before)
}

#[test]
fn an_import_stopped_for_moved_state_leaves_no_downloaded_file_on_disk() {
    let (dir, router, first, yml_before) = an_import_with_a_download_overlapped_by_a_save();
    assert_eq!(first.code, 1, "{}", first.out);
    assert_eq!(first.err.lines().last().unwrap(), STATE_MOVED);
    assert!(first.err.contains("Nothing was written"));
    // It did download the icon while it read Roblox, and then put it nowhere: "Nothing was written"
    // is true.
    assert!(
        router.urls().iter().any(|url| url.contains("rbxcdn.com")),
        "the scenario did not reach the download: {:?}",
        router.urls()
    );
    assert!(
        !dir.path("assets").exists(),
        "a downloaded file is on disk: {:?}",
        std::fs::read_dir(dir.path("assets")).map(|e| e.count())
    );
    assert_eq!(dir.yml().unwrap(), yml_before);
    assert!(
        staging_folders(&dir).is_empty(),
        "{:?}",
        staging_folders(&dir)
    );
    assert_eq!(dir.lock(), None);
}

#[test]
fn the_import_run_again_after_a_stop_writes_the_icon_its_property_and_its_binding() {
    // The error says to run import again. The files of the first run are not in its way: the second
    // writes the icon, the property that names it and the binding that records it.
    let (dir, router, _first, _) = an_import_with_a_download_overlapped_by_a_save();
    let second = dir.import_at(&["--env", "production"], &router, NOW);
    assert_eq!(second.code, 0, "{}\n{}", second.out, second.err);
    assert!(
        !second.out.contains("a file already exists"),
        "{}",
        second.out
    );
    assert_eq!(
        std::fs::read(dir.path("assets/passes/vip/icon.png")).unwrap(),
        PNG
    );
    assert!(
        dir.yml()
            .unwrap()
            .contains("icon: assets/passes/vip/icon.png"),
        "{}",
        dir.yml().unwrap()
    );
    let state = dir.state("production").unwrap();
    let icon = &state.resource("passes.vip").unwrap().files["icon"];
    assert_eq!(icon.remote_id, "123");
    assert!(
        staging_folders(&dir).is_empty(),
        "{:?}",
        staging_folders(&dir)
    );
}

#[test]
fn an_import_that_cannot_read_the_state_to_check_it_leaves_no_downloaded_file_either() {
    let dir = Dir::local();
    let router = scenario("100", "VIP");
    let state_dir = dir.state_dir("production");
    router.on_first_request(move || {
        std::fs::create_dir_all(&state_dir).unwrap();
        std::fs::write(state_dir.join("state.json"), "this is not a state file").unwrap();
    });
    let result = dir.import_at(&["--env", "production"], &router, NOW);
    assert_eq!(result.code, 1, "{}", result.out);
    assert!(
        result.err.contains("Nothing was written."),
        "{}",
        result.err
    );
    assert!(!dir.path("assets").exists());
    assert!(
        staging_folders(&dir).is_empty(),
        "{:?}",
        staging_folders(&dir)
    );
}

#[test]
fn an_ordinary_import_puts_each_file_in_place_and_leaves_no_staging_folder() {
    let dir = Dir::local();
    let router = scenario("100", "VIP");
    let result = dir.import_at(&["--env", "production", "--universe", "100"], &router, NOW);
    assert_eq!(result.code, 0, "{}\n{}", result.out, result.err);
    assert!(result.out.contains("Files: 1 downloaded"), "{}", result.out);
    assert!(
        result
            .out
            .contains("passes.vip.icon -> assets/passes/vip/icon.png"),
        "{}",
        result.out
    );
    assert_eq!(
        std::fs::read(dir.path("assets/passes/vip/icon.png")).unwrap(),
        PNG
    );
    assert!(
        staging_folders(&dir).is_empty(),
        "{:?}",
        staging_folders(&dir)
    );
}

#[test]
fn an_import_does_not_replace_a_file_that_appeared_while_it_ran_without_overwrite_files() {
    // The check that skips a file already at the path is made when the file is moved into place as
    // well as when it is read: a file that came after that is not written over, and nothing at all
    // is written.
    let dir = Dir::local();
    let router = scenario("100", "VIP");
    let appeared = dir.path("assets/passes/vip/icon.png");
    // The file comes when the icon is downloaded: after the check that would have skipped it.
    router.on_request_to("rbxcdn.com", move || {
        std::fs::create_dir_all(appeared.parent().unwrap()).unwrap();
        std::fs::write(&appeared, "put there by someone else").unwrap();
    });
    let result = dir.import_at(&["--env", "production", "--universe", "100"], &router, NOW);
    assert_eq!(result.code, 1, "{}", result.out);
    assert!(
        result
            .err
            .contains("a file appeared at assets/passes/vip/icon.png after import began"),
        "{}",
        result.err
    );
    assert!(result.err.contains("Nothing was written"), "{}", result.err);
    // The file is theirs, as it was, and no state or project file was written.
    assert_eq!(
        std::fs::read_to_string(dir.path("assets/passes/vip/icon.png")).unwrap(),
        "put there by someone else"
    );
    assert!(dir.yml().unwrap().starts_with("environments:"));
    assert!(
        !dir.yml().unwrap().contains("passes:"),
        "{}",
        dir.yml().unwrap()
    );
    assert!(dir.state("production").is_none());
    assert!(
        staging_folders(&dir).is_empty(),
        "{:?}",
        staging_folders(&dir)
    );
    assert_eq!(dir.lock(), None);
}

#[test]
fn a_staging_folder_a_killed_import_left_more_than_a_day_ago_is_removed_by_the_next_import() {
    // A run that was killed after it downloaded leaves its folder. An import is over in minutes, so
    // a folder that old is nobody's, and the next import clears it. It does not break the import.
    let dir = Dir::local();
    let left = leave_a_staging_folder(&dir, NOW - 2 * 24 * 60 * 60);
    let router = scenario("100", "VIP");
    let result = dir.import_at(&["--env", "production", "--universe", "100"], &router, NOW);
    assert_eq!(result.code, 0, "{}\n{}", result.out, result.err);
    assert!(!left.exists(), "the old staging folder is still there");
    // The icon is the one Roblox gave, not what the killed run left in its folder.
    assert_eq!(
        std::fs::read(dir.path("assets/passes/vip/icon.png")).unwrap(),
        PNG
    );
    assert!(
        staging_folders(&dir).is_empty(),
        "{:?}",
        staging_folders(&dir)
    );
}

#[test]
fn a_recent_staging_folder_is_left_alone_because_another_import_may_be_using_it() {
    // A folder that began a minute ago may belong to an import that is running now. It is not
    // touched, and this import is not troubled by it: each run has a folder of its own.
    let dir = Dir::local();
    let left = leave_a_staging_folder(&dir, NOW - 60);
    let router = scenario("100", "VIP");
    let result = dir.import_at(&["--env", "production", "--universe", "100"], &router, NOW);
    assert_eq!(result.code, 0, "{}\n{}", result.out, result.err);
    assert_eq!(
        std::fs::read_to_string(left.join("assets/passes/vip/icon.png")).unwrap(),
        "left by a killed run"
    );
    assert_eq!(
        std::fs::read(dir.path("assets/passes/vip/icon.png")).unwrap(),
        PNG
    );
    // Only the other run's folder is there.
    assert_eq!(
        staging_folders(&dir).len(),
        1,
        "{:?}",
        staging_folders(&dir)
    );
}

#[test]
fn a_folder_in_rollout_that_is_not_a_staging_folder_is_never_touched() {
    let dir = Dir::local();
    std::fs::create_dir_all(dir.path(".rollout/import-notes")).unwrap();
    std::fs::write(dir.path(".rollout/import-notes/keep.txt"), "mine").unwrap();
    std::fs::create_dir_all(dir.path(".rollout/rollback")).unwrap();
    let router = scenario("100", "VIP");
    let result = dir.import_at(&["--env", "production", "--universe", "100"], &router, NOW);
    assert_eq!(result.code, 0, "{}\n{}", result.out, result.err);
    assert_eq!(
        std::fs::read_to_string(dir.path(".rollout/import-notes/keep.txt")).unwrap(),
        "mine"
    );
    assert!(dir.path(".rollout/rollback").exists());
}

// ---- an import that stops after it has moved its files puts the project back (round 13, fix 3)

/// A project file with a comment, which writing it again drops: whether it was written, and put
/// back, shows in its bytes.
const COMMENTED: &str = "# kept\nenvironments:\n  production:\n    universe: 100\nstate: local\n";

/// Make the first save of the production state fail with a refusal: the file for its history is a
/// folder, so the state folder cannot put a file there. A folder answers an error when it did not
/// save, which `import` takes for a save that was refused.
fn make_the_first_save_fail(dir: &Dir) -> PathBuf {
    let obstacle = dir.state_dir("production").join("history/0000000001.json");
    std::fs::create_dir_all(&obstacle).unwrap();
    obstacle
}

#[test]
fn a_failed_write_of_rollout_yml_leaves_no_downloaded_file_and_the_next_import_writes_it_all() {
    // The eleventh review's finding 10. The files are moved into the project before `rollout.yml` is
    // written, and when that write failed they stayed: the message did not mention them, and the
    // import run after it skipped them as files that exist, so the icon, its property in the project
    // and its binding in state were all dropped.
    let dir = Dir::with_yml(COMMENTED);
    let router = scenario("100", "VIP");
    // The file is written by way of `rollout.yml.tmp`: a folder in its place cannot be written to.
    std::fs::create_dir_all(dir.path("rollout.yml.tmp")).unwrap();
    let first = dir.import_at(&["--env", "production"], &router, NOW);
    assert_eq!(first.code, 1, "{}\n{}", first.out, first.err);
    let said = first.err.lines().last().unwrap();
    assert!(
        said.starts_with("error: cannot write rollout.yml: "),
        "{said}"
    );
    assert!(said.ends_with(". Nothing was written."), "{said}");
    // Nothing is left: no icon, no folder for it, no file written, no state, no lock.
    assert!(!dir.path("assets").exists(), "an icon was left behind");
    assert_eq!(dir.yml().unwrap(), COMMENTED);
    assert!(dir.state("production").is_none());
    assert!(
        staging_folders(&dir).is_empty(),
        "{:?}",
        staging_folders(&dir)
    );
    assert_eq!(dir.lock(), None, "the lock was left held");
    // The import it advises writes the icon, the property that names it and its binding.
    std::fs::remove_dir_all(dir.path("rollout.yml.tmp")).unwrap();
    let second = dir.import_at(&["--env", "production"], &router, NOW);
    assert_eq!(second.code, 0, "{}\n{}", second.out, second.err);
    assert!(
        !second.out.contains("a file already exists"),
        "{}",
        second.out
    );
    assert_eq!(
        std::fs::read(dir.path("assets/passes/vip/icon.png")).unwrap(),
        PNG
    );
    assert!(
        dir.yml()
            .unwrap()
            .contains("icon: assets/passes/vip/icon.png"),
        "{}",
        dir.yml().unwrap()
    );
    let state = dir.state("production").unwrap();
    assert_eq!(
        state.resource("passes.vip").unwrap().files["icon"].remote_id,
        "123"
    );
}

#[test]
fn a_refused_save_puts_rollout_yml_and_the_files_back_and_says_nothing_was_written() {
    // The save of state is refused after `rollout.yml` was written and the files were moved in. A
    // refusal is the store saying it did not save, so the project is put back, byte for byte, and
    // "Nothing was written" is true.
    let dir = Dir::with_yml(COMMENTED);
    let router = scenario("100", "VIP");
    let obstacle = make_the_first_save_fail(&dir);
    let first = dir.import_at(&["--env", "production"], &router, NOW);
    assert_eq!(first.code, 1, "{}\n{}", first.out, first.err);
    let said = first.err.lines().last().unwrap();
    assert!(said.starts_with("error: cannot write state: "), "{said}");
    assert!(
        said.ends_with(
            ". Nothing was written: rollout.yml and the downloaded files are as they were."
        ),
        "{said}"
    );
    assert_eq!(dir.yml().unwrap(), COMMENTED);
    assert!(!dir.path("assets").exists(), "an icon was left behind");
    assert!(!dir.path("rollout.yml.tmp").exists());
    assert!(
        staging_folders(&dir).is_empty(),
        "{:?}",
        staging_folders(&dir)
    );
    assert_eq!(dir.lock(), None, "the lock was left held");
    // With the obstacle gone, the import it advises writes it all.
    std::fs::remove_dir_all(obstacle).unwrap();
    let second = dir.import_at(&["--env", "production"], &router, NOW);
    assert_eq!(second.code, 0, "{}\n{}", second.out, second.err);
    assert!(
        !second.out.contains("a file already exists"),
        "{}",
        second.out
    );
    assert_eq!(
        std::fs::read(dir.path("assets/passes/vip/icon.png")).unwrap(),
        PNG
    );
    assert!(
        dir.yml()
            .unwrap()
            .contains("icon: assets/passes/vip/icon.png")
    );
    assert!(
        dir.state("production")
            .unwrap()
            .resource("passes.vip")
            .is_some()
    );
}

#[test]
fn with_overwrite_files_a_refused_save_puts_the_file_it_replaced_back() {
    // The eleventh review's minor point: `--overwrite-files` moves a downloaded file over one that is
    // there, and a stop afterwards did not put the old one back.
    let dir = Dir::with_yml(COMMENTED);
    std::fs::create_dir_all(dir.path("assets/passes/vip")).unwrap();
    std::fs::write(dir.path("assets/passes/vip/icon.png"), "mine, not Roblox's").unwrap();
    make_the_first_save_fail(&dir);
    let router = scenario("100", "VIP");
    let first = dir.import_at(&["--env", "production", "--overwrite-files"], &router, NOW);
    assert_eq!(first.code, 1, "{}\n{}", first.out, first.err);
    assert!(
        first.err.contains(
            "Nothing was written: rollout.yml and the downloaded files are as they were."
        ),
        "{}",
        first.err
    );
    assert_eq!(
        std::fs::read_to_string(dir.path("assets/passes/vip/icon.png")).unwrap(),
        "mine, not Roblox's"
    );
    assert_eq!(dir.yml().unwrap(), COMMENTED);
    assert!(
        staging_folders(&dir).is_empty(),
        "{:?}",
        staging_folders(&dir)
    );
}

#[test]
fn rollout_yml_that_changed_while_the_import_ran_is_not_written_over_and_the_files_go_back() {
    // The eleventh review's minor point: two imports of two environments in one working copy. The
    // second writes `rollout.yml` from what it read at the start, and the first one's labels were
    // lost. The file is compared with what import read before it is written.
    let dir = Dir::with_yml(COMMENTED);
    let router = scenario("100", "VIP");
    let theirs = format!("{COMMENTED}passes:\n  other:\n    name: Added meanwhile\n");
    let path = dir.path("rollout.yml");
    let text = theirs.clone();
    router.on_first_request(move || std::fs::write(path, text).unwrap());
    let result = dir.import_at(&["--env", "production"], &router, NOW);
    assert_eq!(result.code, 1, "{}\n{}", result.out, result.err);
    assert_eq!(
        result.err.lines().last().unwrap(),
        "error: rollout.yml changed while this import ran (another import, or an edit). Nothing was written; run rollout import again."
    );
    // Their file is as they left it, and the icon import had moved in is gone, with no state.
    assert_eq!(dir.yml().unwrap(), theirs);
    assert!(!dir.path("assets").exists(), "an icon was left behind");
    assert!(dir.state("production").is_none());
    assert!(
        staging_folders(&dir).is_empty(),
        "{:?}",
        staging_folders(&dir)
    );
    assert_eq!(dir.lock(), None, "the lock was left held");
    // Run again, it reads their file and adds to it.
    let again = dir.import_at(&["--env", "production"], &router, NOW);
    assert_eq!(again.code, 0, "{}\n{}", again.out, again.err);
    let project = project_of(&dir);
    assert!(project.sections["passes"].get("other").is_some());
    assert!(project.sections["passes"].get("vip").is_some());
}

#[test]
fn a_file_that_import_does_not_write_is_not_checked_against_what_it_read() {
    // Nothing to add to the project: `rollout.yml` is not written, so a change to it is not in the
    // way, and the import goes on to save state.
    let dir = Dir::with_yml(COMMENTED);
    let router = scenario("100", "VIP");
    ok(&dir.import_at(&["--env", "production"], &router, NOW));
    let after_first = dir.yml().unwrap();
    let path = dir.path("rollout.yml");
    let text = format!("{after_first}# a note\n");
    let again_text = text.clone();
    router.on_first_request(move || std::fs::write(path, again_text).unwrap());
    let again = dir.import_at(&["--env", "production", "--overwrite-files"], &router, NOW);
    assert_eq!(again.code, 0, "{}\n{}", again.out, again.err);
    assert!(
        again.out.contains("rollout.yml was left untouched"),
        "{}",
        again.out
    );
    assert_eq!(dir.yml().unwrap(), text);
}

#[test]
fn a_folder_named_like_a_staging_folder_that_is_not_one_is_never_removed() {
    // The eleventh review's minor point: `.rollout/import-2024-notes` is `import-` and a number, which
    // the rule for a killed import's folder took for one a day old. Only a folder that has the
    // marker rollout writes when it makes one is removed.
    let dir = Dir::local();
    std::fs::create_dir_all(dir.path(".rollout/import-2024-notes")).unwrap();
    std::fs::write(dir.path(".rollout/import-2024-notes/keep.txt"), "mine").unwrap();
    let left = leave_a_staging_folder(&dir, NOW - 2 * 24 * 60 * 60);
    let lookalike = dir.path(&format!(
        ".rollout/import-{}-notes-of-mine",
        NOW - 2 * 24 * 60 * 60
    ));
    std::fs::create_dir_all(&lookalike).unwrap();
    std::fs::write(lookalike.join("keep.txt"), "mine too").unwrap();
    let router = scenario("100", "VIP");
    let result = dir.import_at(&["--env", "production", "--universe", "100"], &router, NOW);
    assert_eq!(result.code, 0, "{}\n{}", result.out, result.err);
    assert_eq!(
        std::fs::read_to_string(dir.path(".rollout/import-2024-notes/keep.txt")).unwrap(),
        "mine"
    );
    assert_eq!(
        std::fs::read_to_string(lookalike.join("keep.txt")).unwrap(),
        "mine too"
    );
    // The killed run's own folder, which has the marker, is removed.
    assert!(!left.exists(), "the killed import's folder is still there");
}

// ----------- a create an earlier run started is not settled by import (round 13, fix 2)

/// A project that renamed the pass `vip` to `vipPass`, and a state in which a create of `passes.vip`
/// was started and never recorded. Roblox has the pass: 555, "VIP".
fn a_renamed_label_with_a_started_create() -> Dir {
    let dir = Dir::with_yml(
        "environments:\n  production:\n    universe: 100\nstate: local\npasses:\n  vipPass:\n    name: VIP\n",
    );
    let mut state = State::new();
    state.add_pending("passes.vip", "2026-12-01T10:00:00Z");
    state.stamp("an earlier run", "2026-12-01T10:00:00Z");
    runtime().block_on(dir.store().write(&state, None)).unwrap();
    dir
}

#[test]
fn an_import_does_not_settle_a_started_create_and_the_next_plan_still_creates_nothing() {
    // The eleventh review's finding 9. Import labelled the pass `vip`, bound the address (which
    // ended the entry) and added `vip` beside `vipPass`: the hold was gone, and the next plan
    // created `vipPass`, a second pass.
    let dir = a_renamed_label_with_a_started_create();
    let router = scenario("100", "VIP");
    let result = dir.import_at(&["--env", "production", "--no-files"], &router, NOW);
    assert_eq!(result.code, 0, "{}\n{}", result.out, result.err);
    // It says so, in the line of the skips that every other thing import left alone gets. Since
    // round 15 the line is for the section (it names the entry and the items left out), not for
    // the one address the item would have taken.
    assert!(
        result.out.contains(
            "Skipped: 1\n  passes: no new item imported while passes.vip, a create an earlier run started, is unsettled: the item it made may be among the items left out: 555 (\"VIP\"). Settle it as rollout plan says, then import again.\n"
        ),
        "{}",
        result.out
    );
    // The entry is still there, and nothing is bound under `vip`.
    let state = dir.state("production").unwrap();
    assert!(state.is_pending("passes.vip"), "{:?}", state.pending);
    assert!(state.resource("passes.vip").is_none());
    // The project has no label `vip`: its passes are what they were.
    let project = project_of(&dir);
    let passes: Vec<&String> = project.sections["passes"]
        .as_object()
        .unwrap()
        .keys()
        .collect();
    assert_eq!(passes, ["vipPass"], "{}", dir.yml().unwrap());
    // The plan that follows holds the create of `vipPass` and counts the entry: nothing is created.
    let plan = dir.run(
        "plan",
        &["--env", "production", "--detailed-exitcode"],
        &router,
    );
    assert_eq!(plan.code, 2, "{}\n{}", plan.out, plan.err);
    assert!(!plan.out.contains("+ passes.vipPass"), "{}", plan.out);
    assert!(
        plan.out.contains(
            "not created while passes.vip, a create an earlier run started, is unsettled"
        ),
        "{}",
        plan.out
    );
    assert!(
        plan.out.contains("passes.vip: a create was started"),
        "{}",
        plan.out
    );
}

#[test]
fn an_import_that_leaves_an_address_alone_leaves_its_files_alone_too() {
    // Nothing of the item is imported: its icon is not downloaded, so no file is put in the project
    // for a label that is not in it.
    let dir = a_renamed_label_with_a_started_create();
    let router = scenario("100", "VIP");
    let result = dir.import_at(&["--env", "production"], &router, NOW);
    assert_eq!(result.code, 0, "{}\n{}", result.out, result.err);
    assert!(!dir.path("assets").exists(), "{}", result.out);
    assert!(
        router.urls().iter().all(|url| !url.contains("rbxcdn.com")),
        "{:?}",
        router.urls()
    );
    assert!(dir.state("production").unwrap().is_pending("passes.vip"));
    assert!(
        staging_folders(&dir).is_empty(),
        "{:?}",
        staging_folders(&dir)
    );
}

#[test]
fn once_the_entry_is_settled_the_next_import_binds_the_label() {
    // The plan says how to settle it. The person finds pass 555 and the project names it `vipPass`:
    // they bind it under that label and clear the old one. Import then finds the pass bound under
    // `vipPass` and keeps that label.
    let dir = a_renamed_label_with_a_started_create();
    let router = scenario("100", "VIP");
    runtime().block_on(async {
        let options = rollout_state::RollbackOptions {
            lock_owner: "person",
            now: NOW,
            lock_seconds: 600,
            written_by: "person",
            written_at: "2026-12-02T00:00:00Z",
        };
        rollout_state::bind_binding(&dir.store(), "passes.vipPass", "555", &options)
            .await
            .unwrap();
        rollout_state::unbind_binding(&dir.store(), "passes.vip", &options)
            .await
            .unwrap();
    });
    let result = dir.import_at(&["--env", "production", "--no-files"], &router, NOW);
    assert_eq!(result.code, 0, "{}\n{}", result.out, result.err);
    assert!(
        !result.out.contains("is unsettled"),
        "nothing is left alone: {}",
        result.out
    );
    let project = project_of(&dir);
    let passes: Vec<&String> = project.sections["passes"]
        .as_object()
        .unwrap()
        .keys()
        .collect();
    assert_eq!(passes, ["vipPass"], "{}", dir.yml().unwrap());
    let state = dir.state("production").unwrap();
    assert_eq!(state.resource("passes.vipPass").unwrap().id, "555");
    assert!(state.pending.is_empty());
}

// The twelfth review's `c2` (round 15, fix 2). The entry's label is still in the project.

/// A project whose pass is `vipPass`, and a state in which a create of `passes.vipPass` was started
/// and never recorded. Roblox has the pass: 555, "VIP". Import would label it `vip`.
fn a_label_still_in_the_project_with_a_started_create() -> Dir {
    let dir = Dir::with_yml(
        "environments:\n  production:\n    universe: 100\nstate: local\npasses:\n  vipPass:\n    name: VIP\n",
    );
    let mut state = State::new();
    state.add_pending("passes.vipPass", "2026-12-01T10:00:00Z");
    state.stamp("an earlier run", "2026-12-01T10:00:00Z");
    runtime().block_on(dir.store().write(&state, None)).unwrap();
    dir
}

const HELD: &str = "  passes: no new item imported while passes.vipPass, a create an earlier run started, is unsettled: the item it made may be among the items left out: 555 (\"VIP\"). Settle it as rollout plan says, then import again.\n";

#[test]
fn c2_import_does_not_bind_a_started_creates_pass_under_a_label_of_its_own() {
    // Round 13 left the address alone, but the pass would be labelled `vip`, which is not the
    // address: import bound `passes.vip` to 555, added `vip` to rollout.yml, and said nothing. Two
    // labels stood for one pass once the person settled `vipPass` as the plan says.
    let dir = a_label_still_in_the_project_with_a_started_create();
    let router = scenario("100", "VIP");
    let before = dir.yml().unwrap();
    let result = dir.import_at(&["--env", "production", "--no-files"], &router, NOW);
    assert_eq!(result.code, 0, "{}\n{}", result.out, result.err);
    // It says so once, in the skips, for the section.
    assert!(
        result.out.contains(&format!("Skipped: 1\n{HELD}")),
        "{}",
        result.out
    );
    assert_eq!(result.out.matches("no new item imported").count(), 1);
    assert!(!result.err.contains("vip"), "{}", result.err);
    // Nothing is bound, the entry is still there, and rollout.yml is what it was.
    let state = dir.state("production").unwrap();
    assert!(state.resource("passes.vip").is_none());
    assert!(state.resource("passes.vipPass").is_none());
    assert!(state.is_pending("passes.vipPass"), "{:?}", state.pending);
    assert!(
        state
            .resources
            .keys()
            .all(|address| !address.starts_with("passes.")),
        "{:?}",
        state.resources
    );
    let project = project_of(&dir);
    let passes: Vec<&String> = project.sections["passes"]
        .as_object()
        .unwrap()
        .keys()
        .collect();
    assert_eq!(passes, ["vipPass"], "{}", dir.yml().unwrap());
    assert!(
        !dir.yml().unwrap().contains("vip:"),
        "{}",
        dir.yml().unwrap()
    );
    // The experience was imported: only the section with the entry waits. rollout.yml gains
    // what the experience gave it, and the pass's own lines are untouched.
    assert!(
        dir.yml().unwrap().contains("vipPass:\n    name: VIP"),
        "{}",
        dir.yml().unwrap()
    );
    assert_ne!(before, "", "the project had a file");
    // The plan that follows holds the create of `vipPass` and counts the entry: nothing is created.
    let plan = dir.run(
        "plan",
        &["--env", "production", "--detailed-exitcode"],
        &router,
    );
    assert_eq!(plan.code, 2, "{}\n{}", plan.out, plan.err);
    assert!(!plan.out.contains("+ passes."), "{}", plan.out);
    assert!(
        plan.out.contains(
            "a previous run started creating passes.vipPass and did not record the outcome. If it exists on Roblox, adopt it with rollout state bind passes.vipPass <id>"
        ),
        "{}",
        plan.out
    );
}

#[test]
fn c2_once_the_entry_is_settled_the_next_import_binds_as_before() {
    // The person follows the plan: Roblox has the pass, 555, and the project names it `vipPass`.
    // Binding it clears the entry; the next import keeps that label and imports nothing under another.
    let dir = a_label_still_in_the_project_with_a_started_create();
    let router = scenario("100", "VIP");
    runtime().block_on(async {
        let options = rollout_state::RollbackOptions {
            lock_owner: "person",
            now: NOW,
            lock_seconds: 600,
            written_by: "person",
            written_at: "2026-12-02T00:00:00Z",
        };
        rollout_state::bind_binding(&dir.store(), "passes.vipPass", "555", &options)
            .await
            .unwrap();
    });
    let result = dir.import_at(&["--env", "production", "--no-files"], &router, NOW);
    assert_eq!(result.code, 0, "{}\n{}", result.out, result.err);
    assert!(
        !result.out.contains("no new item imported"),
        "{}",
        result.out
    );
    assert!(!result.out.contains("is unsettled"), "{}", result.out);
    let state = dir.state("production").unwrap();
    assert_eq!(state.resource("passes.vipPass").unwrap().id, "555");
    assert!(state.resource("passes.vip").is_none());
    assert!(state.pending.is_empty());
    let project = project_of(&dir);
    let passes: Vec<&String> = project.sections["passes"]
        .as_object()
        .unwrap()
        .keys()
        .collect();
    assert_eq!(passes, ["vipPass"], "{}", dir.yml().unwrap());
}

#[test]
fn c2_a_new_pass_beside_a_settled_entry_is_imported_under_a_label_of_its_own() {
    // With nothing waiting, a pass that is not bound is new, and is bound as it always was.
    let dir = Dir::local();
    let router = scenario("100", "VIP");
    let result = dir.import_at(&["--env", "production", "--no-files"], &router, NOW);
    assert_eq!(result.code, 0, "{}\n{}", result.out, result.err);
    assert_eq!(
        dir.state("production")
            .unwrap()
            .resource("passes.vip")
            .unwrap()
            .id,
        "555"
    );
    assert!(
        !result.out.contains("no new item imported"),
        "{}",
        result.out
    );
}

// ---------------------------------------------------------- existing projects

#[test]
fn existing_values_win_and_missing_ones_are_added() {
    let dir = Dir::with_yml(&format!(
        "{BASE}experience:\n  voiceChat: true\npasses:\n  vip:\n    price: 599\n"
    ));
    // The universe comes from the file.
    let result = dir.import(&["--env", "production"], &scenario("100", "VIP"));
    ok(&result);
    let project = rollout_engine::Project::from_yaml_str(&dir.yml().unwrap()).unwrap();
    assert_eq!(project.environments[0].branches, vec!["main"]);
    let sections = Value::Object(project.sections);
    assert_eq!(sections["experience"]["voiceChat"], json!(true));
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
        result.out.contains("Wrote rollout.yml (6 values added)"),
        "{}",
        result.out
    );
}

#[test]
fn a_repository_the_project_names_is_read_and_written_into_the_project_and_state() {
    let dir = Dir::with_yml(&format!(
        "{BASE}configs:
  Main: {{}}
"
    ));
    let router = scenario("100", "VIP");
    router.json_first(
        "repositories/Main",
        json!({
            "entries": {"a": 1},
            "conditionalRules": {"rules": [], "rulesOrder": []},
            "metadata": {"configVersion": 3},
        }),
    );
    let result = dir.import(&["--env", "production"], &router);
    ok(&result);
    let project = rollout_engine::Project::from_yaml_str(&dir.yml().unwrap()).unwrap();
    let sections = Value::Object(project.sections);
    assert_eq!(sections["configs"]["Main"]["entries"], json!({"a": 1}));
    assert_eq!(
        dir.state("production")
            .unwrap()
            .resource("configs.Main")
            .unwrap()
            .id,
        "Main"
    );
}

#[test]
fn the_entries_of_a_table_the_project_names_are_written_into_the_project_and_state() {
    // A first import of a table names it through a stand-in entry, which import leaves as it is.
    let table = "3f2c0a52-5b0f-4d6a-9c1e-7a5b8e2d4f10";
    let dir = Dir::with_yml(&format!(
        "{BASE}localizationEntries:\n  seed:\n    table: \"{table}\"\n"
    ));
    let router = scenario("100", "VIP");
    router.json_first(
        &format!("tables/{table}/entries"),
        json!({
            "previousPageCursor": null,
            "nextPageCursor": null,
            "data": [
                {
                    "identifier": {"key": "Play", "context": "Menu", "source": "Play", "entryFormat": "Legacy"},
                    "metadata": {"example": "", "gameLocations": [], "entryFormat": "Legacy"},
                    "translations": [{"locale": "es", "translationText": "Jugar", "translator": {"id": 1, "agentType": "User"}, "updatedTime": "2026-12-01T00:00:00Z", "feedbackCount": 0}],
                    "createdTime": "2026-12-01T00:00:00Z"
                },
                {
                    "identifier": {"key": "menu/quit", "context": "", "source": "Quit", "entryFormat": "Legacy"},
                    "metadata": {"example": "", "gameLocations": [], "entryFormat": "Legacy"},
                    "translations": [],
                    "createdTime": "2026-12-01T00:00:00Z"
                }
            ]
        }),
    );
    let result = dir.import(&["--env", "production"], &router);
    ok(&result);
    assert!(
        result
            .out
            .contains("localizationEntries: 2 (play, menuQuit)"),
        "{}",
        result.out
    );
    let project = rollout_engine::Project::from_yaml_str(&dir.yml().unwrap()).unwrap();
    let sections = Value::Object(project.sections);
    let entries = &sections["localizationEntries"];
    assert_eq!(entries["seed"], json!({"table": table}));
    assert_eq!(
        entries["play"],
        json!({
            "table": table,
            "key": "Play",
            "context": "Menu",
            "source": "Play",
            "translations": {"es": "Jugar"}
        })
    );
    assert_eq!(
        entries["menuQuit"],
        json!({"table": table, "key": "menu/quit", "source": "Quit"})
    );
    let state = dir.state("production").unwrap();
    assert_eq!(
        state.resource("localizationEntries.play").unwrap().id,
        format!("{table}/Play/Menu/Play")
    );
    assert_eq!(
        state.resource("localizationEntries.menuQuit").unwrap().id,
        format!("{table}/menu%2Fquit//Quit")
    );
    assert!(state.resource("localizationEntries.seed").is_none());
    // The one list call that was made is the table the project names, with the experience in the query.
    let reads: Vec<String> = router
        .urls()
        .into_iter()
        .filter(|url| url.contains("/entries"))
        .collect();
    assert_eq!(reads.len(), 1, "{reads:?}");
    assert!(
        reads[0].contains(table) && reads[0].contains("gameId=100"),
        "{reads:?}"
    );
}

#[test]
fn a_new_environment_is_added_and_the_rest_is_untouched() {
    let existing = format!("{BASE}experience:\n  voiceChat: true\n");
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
    // The project already describes production, so staging's differences go into its overrides
    // and the shared sections are left as they were.
    let overrides = Value::Object(project.environments[1].overrides.clone().unwrap());
    let sections = Value::Object(project.sections);
    assert_eq!(sections["experience"]["voiceChat"], json!(true));
    assert!(sections.get("passes").is_none());
    assert_eq!(overrides["experience"]["voiceChat"], json!(false));
    assert_eq!(overrides["passes"]["vip"]["price"], json!(499));
    assert!(dir.state("staging").is_some());
    assert!(dir.state("production").is_none());
}

#[test]
fn an_environment_added_with_nothing_else_to_add_still_writes_the_file() {
    let dir = Dir::local();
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
        result.out.contains(
            "rollout.yml already describes again; nothing added.
Wrote state for again.
"
        ),
        "{}",
        result.out
    );
}

// ---------------------------------------------------------- running twice

#[test]
fn a_second_import_changes_nothing_and_does_not_download_again() {
    let dir = Dir::local();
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
    let dir = Dir::local();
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
    let dir = Dir::local();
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
    let dir = Dir::local();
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

/// The scenario, with Roblox listing an icon for English (none of its own) and one for Spanish.
fn scenario_with_spanish_icon() -> Router {
    let router = scenario("100", "VIP");
    router
        .json_first(
            "asset-delivery-api/v1/assetId/555",
            json!({"location": "https://c0.rbxcdn.com/icon-es"}),
        )
        .json_first(
            "game-icon/games/100",
            json!({"data": [
                {"languageCode": "en", "imageId": null, "imageUrl": null},
                {"languageCode": "es", "imageId": "555", "imageUrl": "https://t0.rbxcdn.com/icon-es"}
            ]}),
        );
    router.route("c0.rbxcdn.com/icon-es", 200, b"ES-PNG".to_vec());
    router
}

#[test]
fn import_reports_the_icons_of_the_other_languages_and_a_plan_after_it_is_clean() {
    let dir = Dir::local();
    let router = scenario_with_spanish_icon();
    let result = dir.import(&["--env", "production", "--universe", "100"], &router);
    ok(&result);
    assert!(
        result.out.contains(
            "icons: 1 (es)
"
        ),
        "{}",
        result.out
    );
    assert!(
        result
            .out
            .contains("  icons.es.image -> assets/icons/es/image.png"),
        "{}",
        result.out
    );
    let project = project_of(&dir);
    assert_eq!(
        project.sections.get("icons"),
        Some(&json!({"es": {"image": "assets/icons/es/image.png"}}))
    );
    assert_eq!(
        std::fs::read(dir.path("assets/icons/es/image.png")).unwrap(),
        b"ES-PNG"
    );
    let state = dir.state("production").unwrap();
    assert_eq!(state.resource("icons.es").unwrap().id, "es");
    let binding = &state.resource("icons.es").unwrap().files["image"];
    assert_eq!(binding.remote_id, "555");
    assert!(!binding.lossy);
    // Nothing is bound or written for the source language.
    assert!(state.resource("icons.en").is_none());
    assert!(project.sections["icons"].get("en").is_none());

    let planned = dir.run(
        "plan",
        &["--env", "production", "--detailed-exitcode"],
        &scenario_with_spanish_icon(),
    );
    assert_eq!(
        planned.code, 0,
        "stdout: {}
stderr: {}",
        planned.out, planned.err
    );
    assert_eq!(
        planned.out,
        "rollout plan: production (universe 100)

Plan: no changes.
"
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
    assert_eq!(missing.code, 64);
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
            notes: Vec::new(),
            observed: Vec::new(),
            unbound: Vec::new(),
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

#[test]
fn the_report_lists_what_import_left_out_and_the_queued_values_it_wrote() {
    // Round 12, fixes 5 and 7: a value a project cannot set is left out, and the report says so for
    // each; a value Roblox has queued is written instead of the one it has now, and the report
    // says that too, as a note, since the property is brought in.
    use rollout_engine::{Binding, Environment, ImportNote, ImportResult, SkippedImport};

    let definitions: Vec<_> = rollout_resources::builtin()
        .unwrap()
        .into_iter()
        .filter(|definition| definition.kind == "adCampaign")
        .collect();
    let environment = Environment {
        name: "production".to_owned(),
        universe: "5".to_owned(),
        branches: Vec::new(),
        overrides: None,
    };
    let result = ImportResult {
        sections: serde_json::Map::new(),
        bindings: vec![
            Binding {
                address: "adCampaigns.summerSale".to_owned(),
                id: "555".to_owned(),
            },
            Binding {
                address: "adCampaigns.oldSale".to_owned(),
                id: "556".to_owned(),
            },
        ],
        files: Vec::new(),
        skipped: vec![
            SkippedImport {
                address: "adCampaigns.summerSale".to_owned(),
                property: Some("objective".to_owned()),
                reason: "awareness is set by Roblox and cannot be written; left out of rollout.yml"
                    .to_owned(),
            },
            SkippedImport {
                address: "adCampaigns.oldSale".to_owned(),
                property: Some("status".to_owned()),
                reason: "cancelled is set by Roblox and cannot be written; left out of rollout.yml"
                    .to_owned(),
            },
        ],
        notes: vec![ImportNote {
            address: "adCampaigns.summerSale".to_owned(),
            property: "budget.amountMicros".to_owned(),
            text: "Roblox has \"5000000\" now and \"3000000\" queued (from 2026-12-03T05:00:00Z); rollout.yml gets the queued value".to_owned(),
        }],
        observed: Vec::new(),
        unbound: Vec::new(),
        warnings: Default::default(),
    };
    let mut out = Vec::new();
    super::print_report(
        &super::Report {
            environment: &environment,
            definitions: &definitions,
            result: &result,
            added: 0,
            yml_written: false,
        },
        &mut out,
    );
    let text = String::from_utf8(out).unwrap();
    assert!(
        text.contains(
            "Skipped: 2\n  adCampaigns.summerSale.objective: awareness is set by Roblox and cannot be written; left out of rollout.yml\n  adCampaigns.oldSale.status: cancelled is set by Roblox and cannot be written; left out of rollout.yml\n\nNotes: 1\n  adCampaigns.summerSale.budget.amountMicros: Roblox has \"5000000\" now and \"3000000\" queued (from 2026-12-03T05:00:00Z); rollout.yml gets the queued value\n\n"
        ),
        "{text}"
    );
    // A run that has nothing to note prints no heading for it.
    let mut plain = result.clone();
    plain.notes.clear();
    let mut out = Vec::new();
    super::print_report(
        &super::Report {
            environment: &environment,
            definitions: &definitions,
            result: &plain,
            added: 0,
            yml_written: false,
        },
        &mut out,
    );
    let text = String::from_utf8(out).unwrap();
    assert!(!text.contains("Notes"), "{text}");
}

// ------------------------------------------- a second environment (additional import)

fn pass(id: u64, name: &str, price: u64, icon: Option<u64>) -> PassSpec {
    PassSpec {
        id,
        name: name.to_owned(),
        price,
        icon,
    }
}

/// Production: the passes `vip` (icon 123) and `gold`, voiceChat false.
fn production_router() -> Router {
    scenario_with(
        "100",
        false,
        &[
            pass(555, "VIP", 499, Some(123)),
            pass(556, "Gold", 999, None),
        ],
    )
}

/// A directory where production has been imported.
fn with_production() -> Dir {
    let dir = Dir::local();
    ok(&dir.import(
        &["--env", "production", "--universe", "100"],
        &production_router(),
    ));
    dir
}

fn plan_text(dir: &Dir, environment: &str, router: &Router) -> String {
    let result = dir.run("plan", &["--env", environment], router);
    assert_eq!(
        result.code, 0,
        "stdout: {}\nstderr: {}",
        result.out, result.err
    );
    result.out
}

fn project_of(dir: &Dir) -> rollout_engine::Project {
    rollout_engine::Project::from_yaml_str(&dir.yml().unwrap()).unwrap()
}

fn overrides_of(dir: &Dir, environment: &str) -> Value {
    let project = project_of(dir);
    let environment = project.environment(environment).unwrap();
    Value::Object(environment.overrides.clone().unwrap_or_default())
}

/// The text of the file from its first section on, which is where the shared sections start.
fn shared_text(dir: &Dir) -> String {
    let text = dir.yml().unwrap();
    let start = text.find("\nexperience:").unwrap();
    text[start..].to_owned()
}

const NOTHING: &str = "Plan: no changes.\n";

#[test]
fn a_second_environment_writes_its_differences_into_its_own_overrides() {
    let dir = with_production();
    let before_yml = dir.yml().unwrap();
    let before_shared = shared_text(&dir);
    let production_before = plan_text(&dir, "production", &production_router());
    assert!(production_before.contains(NOTHING), "{production_before}");

    // Staging: voice chat on, a different price on `vip` (same icon), a pass production
    // lacks, and none of production's `gold`.
    let staging = || {
        scenario_with(
            "200",
            true,
            &[
                pass(655, "VIP", 599, Some(123)),
                pass(657, "Beta", 299, None),
            ],
        )
    };
    let router = staging();
    let result = dir.import(&["--env", "staging", "--universe", "200"], &router);
    ok(&result);

    // The shared sections are the same text; only the environments block grew.
    assert_eq!(shared_text(&dir), before_shared);
    assert_ne!(dir.yml().unwrap(), before_yml);
    let project = project_of(&dir);
    let production = project.environment("production").unwrap();
    assert!(production.overrides.is_none());

    let overrides = overrides_of(&dir, "staging");
    assert_eq!(overrides["experience"], json!({"voiceChat": true}));
    assert_eq!(overrides["passes"]["vip"], json!({"price": 599}));
    assert_eq!(overrides["passes"]["beta"]["name"], json!("Beta"));
    assert_eq!(overrides["passes"]["beta"]["price"], json!(299));
    assert_eq!(overrides["passes"].as_object().unwrap().len(), 2);
    assert_eq!(overrides.as_object().unwrap().len(), 2);

    // vip's icon is the file production already has: no second copy, and it is not a download.
    assert!(!dir.path("assets/staging").exists(), "{}", result.out);
    assert!(
        result.out.contains("identical to the file already"),
        "{}",
        result.out
    );
    assert!(result.out.contains("Files: 0 downloaded"), "{}", result.out);
    assert!(
        result.out.contains("added under environments.staging.overrides; the shared sections were not changed) and state for staging."),
        "{}",
        result.out
    );
    // The state binds the file at the path the project already names.
    let state = dir.state("staging").unwrap();
    assert!(
        state
            .resource("passes.vip")
            .unwrap()
            .files
            .contains_key("icon")
    );
    assert_eq!(state.resource("passes.vip").unwrap().id, "655");
    assert!(dir.state("production").is_some());

    // Staging has none of `gold`: the plan offers to create it, and nothing else.
    let plan = plan_text(&dir, "staging", &staging());
    assert!(plan.contains("passes.gold"), "{plan}");
    assert!(!plan.contains("passes.vip"), "{plan}");
    assert!(!plan.contains("passes.beta"), "{plan}");
    assert!(!plan.contains("experience"), "{plan}");
    assert!(!plan.contains("No changes"), "{plan}");

    // Production's plan is what it was.
    let production_after = plan_text(&dir, "production", &production_router());
    assert_eq!(production_after, production_before);
}

#[test]
fn a_second_environment_that_matches_adds_nothing() {
    let dir = with_production();
    let before_shared = shared_text(&dir);
    let router = scenario_with(
        "200",
        false,
        &[
            pass(655, "VIP", 499, Some(123)),
            pass(656, "Gold", 999, None),
        ],
    );
    let result = dir.import(&["--env", "staging", "--universe", "200"], &router);
    ok(&result);
    assert!(
        result.out.contains(
            "rollout.yml already describes staging; nothing added.\nWrote state for staging.\n"
        ),
        "{}",
        result.out
    );
    assert_eq!(shared_text(&dir), before_shared);
    assert_eq!(overrides_of(&dir, "staging"), json!({}));
    let again = || {
        scenario_with(
            "200",
            false,
            &[
                pass(655, "VIP", 499, Some(123)),
                pass(656, "Gold", 999, None),
            ],
        )
    };
    assert!(plan_text(&dir, "staging", &again()).contains(NOTHING));
    assert!(plan_text(&dir, "production", &production_router()).contains(NOTHING));
}

#[test]
fn a_value_that_differs_only_in_form_is_not_an_override() {
    // The same price written as `499.0` in the project, and a description with its keys in
    // another order are the same value.
    let dir = with_production();
    let text = dir.yml().unwrap().replace("price: 499", "price: 499.0");
    assert!(text.contains("price: 499.0"));
    std::fs::write(dir.path("rollout.yml"), text).unwrap();
    let router = scenario_with(
        "200",
        false,
        &[
            pass(655, "VIP", 499, Some(123)),
            pass(656, "Gold", 999, None),
        ],
    );
    let result = dir.import(&["--env", "staging", "--universe", "200"], &router);
    ok(&result);
    assert!(result.out.contains("nothing added."), "{}", result.out);
    assert_eq!(overrides_of(&dir, "staging"), json!({}));
}

#[test]
fn importing_again_after_the_overrides_exist_adds_nothing() {
    let dir = with_production();
    let staging = || {
        scenario_with(
            "200",
            true,
            &[
                pass(655, "VIP", 599, Some(123)),
                pass(657, "Beta", 299, None),
            ],
        )
    };
    ok(&dir.import(&["--env", "staging", "--universe", "200"], &staging()));
    let first = dir.yml().unwrap();
    let result = dir.import(&["--env", "staging"], &staging());
    ok(&result);
    assert!(
        result
            .out
            .contains("rollout.yml already describes staging; nothing added."),
        "{}",
        result.out
    );
    assert_eq!(dir.yml().unwrap(), first);
}

#[test]
fn an_override_that_no_longer_matches_live_is_replaced() {
    let dir = with_production();
    let staging = |price| {
        scenario_with(
            "200",
            false,
            &[
                pass(655, "VIP", price, Some(123)),
                pass(656, "Gold", 999, None),
            ],
        )
    };
    ok(&dir.import(&["--env", "staging", "--universe", "200"], &staging(599)));
    assert_eq!(
        overrides_of(&dir, "staging")["passes"]["vip"]["price"],
        json!(599)
    );
    // Roblox now says 649: the override is replaced, and counted as one value.
    let result = dir.import(&["--env", "staging"], &staging(649));
    ok(&result);
    assert!(
        result
            .out
            .contains("Wrote rollout.yml (1 value added under environments.staging.overrides;"),
        "{}",
        result.out
    );
    assert_eq!(
        overrides_of(&dir, "staging")["passes"]["vip"]["price"],
        json!(649)
    );
    assert!(plan_text(&dir, "staging", &staging(649)).contains(NOTHING));
}

#[test]
fn a_different_file_goes_under_the_environments_own_folder() {
    let dir = with_production();
    let staging = || {
        scenario_with(
            "200",
            false,
            &[
                pass(655, "VIP", 499, Some(124)),
                pass(656, "Gold", 999, None),
            ],
        )
    };
    let result = dir.import(&["--env", "staging", "--universe", "200"], &staging());
    ok(&result);
    assert!(
        result.out.contains(
            "Files: 1 downloaded\n  passes.vip.icon -> assets/staging/passes/vip/icon.png\n"
        ),
        "{}",
        result.out
    );
    assert_eq!(
        overrides_of(&dir, "staging")["passes"]["vip"],
        json!({"icon": "assets/staging/passes/vip/icon.png"})
    );
    assert_eq!(
        std::fs::read(dir.path("assets/staging/passes/vip/icon.png")).unwrap(),
        icon_bytes(124)
    );
    // Production's file is where it was.
    assert_eq!(
        std::fs::read(dir.path("assets/passes/vip/icon.png")).unwrap(),
        PNG
    );
    assert!(
        dir.yml()
            .unwrap()
            .contains("icon: assets/passes/vip/icon.png")
    );
    // The state binds the new file.
    assert!(
        dir.state("staging")
            .unwrap()
            .resource("passes.vip")
            .unwrap()
            .files
            .contains_key("icon")
    );
    assert!(plan_text(&dir, "staging", &staging()).contains(NOTHING));
}

#[test]
fn an_identical_file_under_another_id_is_not_kept_twice() {
    let dir = with_production();
    let router = scenario_with(
        "200",
        false,
        &[
            pass(655, "VIP", 499, Some(125)),
            pass(656, "Gold", 999, None),
        ],
    );
    let result = dir.import(&["--env", "staging", "--universe", "200"], &router);
    ok(&result);
    assert!(!dir.path("assets/staging").exists());
    assert_eq!(overrides_of(&dir, "staging"), json!({}));
    let state = dir.state("staging").unwrap();
    let binding = &state.resource("passes.vip").unwrap().files["icon"];
    assert_eq!(binding.remote_id, "125");
}

#[test]
fn a_file_already_at_the_new_path_is_not_replaced_without_overwrite_files() {
    let dir = with_production();
    std::fs::create_dir_all(dir.path("assets/staging/passes/vip")).unwrap();
    std::fs::write(dir.path("assets/staging/passes/vip/icon.png"), "mine").unwrap();
    let staging = || {
        scenario_with(
            "200",
            false,
            &[
                pass(655, "VIP", 499, Some(124)),
                pass(656, "Gold", 999, None),
            ],
        )
    };
    let router = staging();
    let result = dir.import(&["--env", "staging", "--universe", "200"], &router);
    ok(&result);
    assert!(
        result.out.contains(
            "passes.vip.icon: a file already exists at assets/staging/passes/vip/icon.png"
        ),
        "{}",
        result.out
    );
    assert_eq!(
        std::fs::read(dir.path("assets/staging/passes/vip/icon.png")).unwrap(),
        b"mine"
    );
    // State has no record of the file for this environment, so Roblox's copy is downloaded to compare, and
    // differs from the file there: nothing is recorded, and the skip says so.
    assert!(router.urls().iter().any(|url| url.contains("rbxcdn.com")));
    assert!(result.out.contains("differ"), "{}", result.out);
    assert_eq!(overrides_of(&dir, "staging"), json!({}));

    let result = dir.import(&["--env", "staging", "--overwrite-files"], &staging());
    ok(&result);
    assert_eq!(
        std::fs::read(dir.path("assets/staging/passes/vip/icon.png")).unwrap(),
        icon_bytes(124)
    );
    assert_eq!(
        overrides_of(&dir, "staging")["passes"]["vip"]["icon"],
        json!("assets/staging/passes/vip/icon.png")
    );
}

// ------------------------------------------------ translators and plugins

/// The router for `scenario`, with these people on the list of translators.
fn with_translators(rows: Value) -> Router {
    let router = scenario("100", "VIP");
    router.json_first(
        "game-localization-roles/games/100/roles/translator/assignees",
        json!({"data": rows}),
    );
    router
}

fn list_requests(router: &Router) -> usize {
    router
        .urls()
        .iter()
        .filter(|u| u.contains("roles/translator/assignees"))
        .count()
}

#[test]
fn a_user_a_group_and_a_group_role_with_one_id_are_three_labels_and_a_plan_finds_no_change() {
    let dir = Dir::local();
    let router = with_translators(json!([
        {"id": 156, "type": "user", "name": "alice"},
        {"id": 156, "type": "group", "name": "The Group"},
        {"id": 77, "type": "groupRole", "name": "Moderators"}
    ]));
    let result = dir.import(&["--env", "production", "--universe", "100"], &router);
    ok(&result);
    assert!(
        result.out.contains("translators: 1 (156)\n"),
        "{}",
        result.out
    );
    assert!(
        result.out.contains("translatorGroups: 1 (156)\n"),
        "{}",
        result.out
    );
    assert!(
        result.out.contains("translatorGroupRoles: 1 (77)\n"),
        "{}",
        result.out
    );
    // Each of the three kinds asks for the list once.
    assert_eq!(list_requests(&router), 3);

    // The written file reads back to the same labels, however the numbers were written.
    let yml = dir.yml().unwrap();
    let project = rollout_engine::Project::from_yaml_str(&yml).unwrap();
    for (section, label) in [
        ("translators", "156"),
        ("translatorGroups", "156"),
        ("translatorGroupRoles", "77"),
    ] {
        assert_eq!(
            project.sections.get(section),
            Some(&json!({ label: {} })),
            "{section}\n{yml}"
        );
    }
    let state = dir.state("production").unwrap();
    assert_eq!(state.resource("translators.156").unwrap().id, "156");
    assert_eq!(state.resource("translatorGroups.156").unwrap().id, "156");
    assert_eq!(state.resource("translatorGroupRoles.77").unwrap().id, "77");

    let second = with_translators(json!([
        {"id": 156, "type": "user", "name": "alice"},
        {"id": 156, "type": "group", "name": "The Group"},
        {"id": 77, "type": "groupRole", "name": "Moderators"}
    ]));
    let planned = dir.run(
        "plan",
        &["--env", "production", "--detailed-exitcode"],
        &second,
    );
    assert_eq!(
        planned.code, 0,
        "stdout: {}\nstderr: {}",
        planned.out, planned.err
    );
    assert_eq!(
        planned.out,
        "rollout plan: production (universe 100)\n\nPlan: no changes.\n"
    );
    assert_eq!(list_requests(&second), 3);
}

#[test]
fn a_plugin_in_state_is_read_and_its_settings_are_written_into_the_project() {
    let dir = Dir::local();
    let mut state = State::new();
    state.bind("plugins.editor", "4242");
    runtime()
        .block_on(FileStore::new(dir.state_dir("production")).write(&state, None))
        .unwrap();
    let router = scenario("100", "VIP");
    router.json_first(
        "/v1/plugins",
        json!({"data": [
            {"id": 1, "name": "Other", "description": "x", "commentsEnabled": false,
             "versionId": 1, "created": "2026-01-01T00:00:00Z", "updated": "2026-01-01T00:00:00Z"},
            {"id": 4242, "name": "Editor", "description": "Edits", "commentsEnabled": true,
             "versionId": 9, "created": "2026-01-01T00:00:00Z", "updated": "2026-02-01T00:00:00Z"}
        ]}),
    );
    let result = dir.import(&["--env", "production", "--universe", "100"], &router);
    ok(&result);
    // The kind's line is the one for a kind Roblox cannot list, with the items in state named.
    assert!(
        result.out.contains("plugins: 1 (editor)\n"),
        "{}",
        result.out
    );
    let project = rollout_engine::Project::from_yaml_str(&dir.yml().unwrap()).unwrap();
    assert_eq!(
        project.sections.get("plugins"),
        Some(&json!({"editor": {
            "name": "Editor",
            "description": "Edits",
            "commentsEnabled": true
        }}))
    );
    let state = dir.state("production").unwrap();
    assert_eq!(state.resource("plugins.editor").unwrap().id, "4242");
    let reads: Vec<String> = router
        .urls()
        .into_iter()
        .filter(|u| u.contains("/v1/plugins"))
        .collect();
    assert_eq!(reads.len(), 1, "{reads:?}");
    assert!(
        reads[0].ends_with("/v1/plugins?pluginIds=4242"),
        "{reads:?}"
    );
}

// ---------------------------------------------------------- a key without the localization scope

const LOCALIZATION_URLS: [&str; 3] = [
    "source-language/games/100",
    "name-description/games/100",
    "game-thumbnails/games/100/images",
];

/// The scenario with a source language, a Spanish language, its translation and a thumbnail, and
/// a key that Roblox refuses for the three reads above.
fn localization_scenario() -> Router {
    let router = scenario("100", "VIP");
    // Each goes ahead of the empty list the scenario has for it, and the longer URLs go last, so
    // they are tried first.
    router
        .json_first(
            "supported-languages/games/100",
            json!({"data": [
                {"languageCode": "en", "languageCodeType": "Language", "name": "English"},
                {"languageCode": "es", "languageCodeType": "Language", "name": "Spanish"}]}),
        )
        .json_first(
            "supported-languages/games/100/automatic-translation-status",
            json!({"data": [{"languageCode": "es", "isAutomaticTranslationEnabled": false,
                             "isImageTranslationEnabled": false}]}),
        )
        .json_first(
            "supported-languages/games/100/universe-display-info-automatic-translation-settings",
            json!({"data": [{"languageCode": "es",
                             "isUniverseDisplayInfoAutomaticTranslationEnabled": false}]}),
        )
        .json_first(
            "name-description/games/100",
            json!({"data": [
                {"languageCode": "en", "name": "Game", "description": "A game"},
                {"languageCode": "es", "name": "Juego", "description": "Un juego"}]}),
        )
        .json_first(
            "game-thumbnails/games/100/images",
            json!({"data": [{"languageCode": "en", "mediaAssets": [
                {"mediaAssetId": 55, "mediaAssetAltText": "Lobby",
                 "imageUrl": "https://tr.rbxcdn.com/x"}]}]}),
        );
    router.refuse_key(&LOCALIZATION_URLS);
    router
}

fn carried(router: &Router, needle: &str) -> Vec<(bool, bool)> {
    router
        .requests()
        .iter()
        .filter(|r| r.url.contains(needle))
        .map(|r| {
            let has = |name: &str| r.headers.iter().any(|(k, _)| k.eq_ignore_ascii_case(name));
            (has("x-api-key"), has("cookie"))
        })
        .collect()
}

#[test]
fn localization_import_uses_the_cookie_without_trying_the_unavailable_key_scope() {
    let dir = Dir::local();
    let router = localization_scenario();
    let result = dir.import(
        &["--env", "production", "--universe", "100", "--no-files"],
        &router,
    );
    ok(&result);
    let project = project_of(&dir);
    assert_eq!(
        project.sections.get("languages"),
        Some(&json!({"es": {
            "automaticTranslation": false,
            "imageTranslation": false,
            "nameTranslation": false
        }}))
    );
    assert_eq!(
        project.sections.get("translations"),
        Some(&json!({"es": {"name": "Juego", "description": "Un juego"}}))
    );
    assert!(
        project
            .sections
            .get("thumbnails")
            .is_some_and(Value::is_object),
        "{:?}",
        project.sections.keys().collect::<Vec<_>>()
    );
    let state = dir.state("production").unwrap();
    assert!(state.resource("languages.es").is_some());
    assert!(state.resource("translations.es").is_some());
    // The scope patch chooses the cookie immediately for every affected read.
    for needle in LOCALIZATION_URLS {
        let carried = carried(&router, needle);
        assert!(!carried.is_empty(), "{needle}");
        assert!(
            carried.iter().all(|auth| *auth == (false, true)),
            "{needle}: {carried:?}"
        );
    }
    for request in router.requests() {
        let has = |name: &str| {
            request
                .headers
                .iter()
                .any(|(k, _)| k.eq_ignore_ascii_case(name))
        };
        assert!(
            !(has("x-api-key") && has("cookie")),
            "{} carried both",
            request.url
        );
    }
    assert!(
        !result.err.contains("the API key was refused"),
        "{}",
        result.err
    );
}

#[test]
fn with_key_only_localization_import_skips_cookie_reads_without_sending_them() {
    let dir = Dir::with_yml(&format!(
        "auth: key-only
{BASE}"
    ));
    let router = localization_scenario();
    let result = dir.import(&["--env", "production", "--no-files"], &router);
    ok(&result);
    let project = project_of(&dir);
    assert!(project.sections.get("translations").is_none());
    assert!(project.sections.get("thumbnails").is_none());
    assert!(
        result
            .out
            .contains("this operation only accepts a cookie, and the project is set to key-only"),
        "{}",
        result.out
    );
    for needle in LOCALIZATION_URLS {
        assert!(carried(&router, needle).is_empty(), "{needle}");
    }
    assert!(
        !result.err.contains("the API key was refused"),
        "{}",
        result.err
    );
    assert!(router.requests().iter().all(|r| {
        r.headers
            .iter()
            .all(|(k, _)| !k.eq_ignore_ascii_case("cookie"))
    }));
}

// ------------------------------------------------------------ project fragments (`$include`)

/// Production imported into a folder, and then its project written by hand again with the pass
/// `vip` in a fragment: the fragment is `shop/shop.passes.yml`, holds `vip` as import wrote it
/// (with its icon path written from the fragment's folder), and `rollout.yml` says
/// `$include: shop/shop.passes.yml` in its place. `leave_out` names properties the fragment does
/// not hold, which import then has something to add to it.
fn with_the_pass_in_a_fragment(leave_out: &[&str]) -> Dir {
    let dir = with_production();
    let mut project = project_of(&dir);
    let mut vip = project.sections["passes"]["vip"].clone();
    // The icon was written for the project folder; from `shop/` it is one folder up.
    if let Some(icon) = vip["icon"].as_str().map(|icon| format!("../{icon}")) {
        vip["icon"] = json!(icon);
    }
    for name in leave_out {
        vip.as_object_mut().unwrap().shift_remove(*name);
    }
    let gold = project.sections["passes"]["gold"].clone();
    dir.write_file(
        "shop/shop.passes.yml",
        &serde_yaml_ng::to_string(&json!({ "vip": vip })).unwrap(),
    );
    project.sections.insert(
        "passes".to_owned(),
        json!({"$include": "shop/shop.passes.yml", "gold": gold}),
    );
    dir.write_file("rollout.yml", &project.to_yaml_string().unwrap());
    dir
}

impl Dir {
    fn write_file(&self, name: &str, text: &str) {
        let path = self.path(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn read_bytes(&self, name: &str) -> Vec<u8> {
        std::fs::read(self.path(name)).unwrap()
    }
}

#[test]
fn import_writes_an_include_back_as_it_was_and_leaves_a_resource_of_a_fragment_as_it_is() {
    // The fragment holds `vip` without its price, which import would add to a resource written in
    // `rollout.yml`.
    let dir = with_the_pass_in_a_fragment(&["price", "description"]);
    let yml_before = dir.yml().unwrap();
    let fragment_before = dir.read_bytes("shop/shop.passes.yml");
    assert!(
        yml_before.contains("$include: shop/shop.passes.yml"),
        "{yml_before}"
    );
    let result = dir.import(&["--env", "production"], &production_router());
    ok(&result);
    // Nothing was added to rollout.yml, so it is left as it is, byte for byte: every `$include` as
    // it was written. And the fragment is untouched.
    assert_eq!(dir.yml().unwrap(), yml_before);
    assert_eq!(dir.read_bytes("shop/shop.passes.yml"), fragment_before);
    assert!(
        result
            .out
            .contains("rollout.yml was left untouched: nothing to add."),
        "{}",
        result.out
    );
    assert!(
        result.out.contains(
            "Notes: 1\n  passes.vip comes from shop/shop.passes.yml; import left it as it is\n"
        ),
        "{}",
        result.out
    );
    // The state was written all the same, with the binding the label already had.
    assert_eq!(
        dir.state("production")
            .unwrap()
            .resource("passes.vip")
            .unwrap()
            .id,
        "555"
    );
}

#[test]
fn import_adds_a_new_label_beside_the_include_and_the_project_still_plans_clean() {
    let dir = with_the_pass_in_a_fragment(&["price"]);
    let fragment_before = dir.read_bytes("shop/shop.passes.yml");
    let router = || {
        scenario_with(
            "100",
            false,
            &[
                pass(555, "VIP", 499, Some(123)),
                pass(556, "Gold", 999, None),
                pass(557, "Fresh", 50, None),
            ],
        )
    };
    let result = dir.import(&["--env", "production"], &router());
    ok(&result);
    // The new pass is in rollout.yml, beside the include, which is as it was written.
    let written = dir.yml().unwrap();
    assert!(
        written.contains("$include: shop/shop.passes.yml"),
        "{written}"
    );
    let project = project_of(&dir);
    let passes = &project.sections["passes"];
    assert_eq!(passes["$include"], json!("shop/shop.passes.yml"));
    assert_eq!(passes["fresh"]["name"], json!("Fresh"));
    assert_eq!(passes["fresh"]["price"], json!(50));
    // `vip` is not copied into rollout.yml, where it would be defined twice, and not touched in
    // the fragment.
    assert!(passes.get("vip").is_none(), "{passes}");
    assert_eq!(dir.read_bytes("shop/shop.passes.yml"), fragment_before);
    assert!(
        result
            .out
            .contains("  passes.vip comes from shop/shop.passes.yml; import left it as it is\n"),
        "{}",
        result.out
    );
    // What the report counts is what went into rollout.yml: the new pass's four values.
    assert!(
        result.out.contains("Wrote rollout.yml (")
            && !result.out.contains("passes.fresh comes from"),
        "{}",
        result.out
    );
    // And the project it wrote resolves, and plans with nothing to change but the price the
    // fragment leaves out, which nothing manages.
    let plan = plan_text(&dir, "production", &router());
    assert!(plan.contains(NOTHING), "{plan}");
}

#[test]
fn import_leaves_a_label_and_the_experience_that_come_from_files_as_they_are() {
    let dir = with_production();
    let mut project = project_of(&dir);
    let gold = project.sections["passes"]["gold"].clone();
    project.sections.insert(
        "passes".to_owned(),
        json!({"vip": {"$include": "vip.pass.yml"}, "gold": gold}),
    );
    project.sections.insert(
        "experience".to_owned(),
        json!({"$include": "game.experience.yml"}),
    );
    dir.write_file("rollout.yml", &project.to_yaml_string().unwrap());
    dir.write_file("vip.pass.yml", "name: VIP\n");
    dir.write_file("game.experience.yml", "voiceChat: false\n");
    let yml_before = dir.yml().unwrap();
    let result = dir.import(&["--env", "production"], &production_router());
    ok(&result);
    assert_eq!(dir.yml().unwrap(), yml_before);
    assert_eq!(dir.read_bytes("vip.pass.yml"), b"name: VIP\n");
    assert_eq!(dir.read_bytes("game.experience.yml"), b"voiceChat: false\n");
    // Said once for each, in the order of their addresses.
    assert!(
        result.out.contains(
            "Notes: 2\n  experience comes from game.experience.yml; import left it as it is\n  passes.vip comes from vip.pass.yml; import left it as it is\n"
        ),
        "{}",
        result.out
    );
}

#[test]
fn import_says_nothing_of_a_fragment_that_holds_everything_roblox_has() {
    // A fragment with every property import reads is left as it is with nothing said: import had
    // nothing to add to it.
    let dir = with_the_pass_in_a_fragment(&[]);
    let result = dir.import(&["--env", "production"], &production_router());
    ok(&result);
    assert!(!result.out.contains("comes from"), "{}", result.out);
    assert!(!result.out.contains("Notes"), "{}", result.out);
}

#[test]
fn a_second_environments_differences_go_into_rollout_ymls_overrides_for_a_resource_of_a_fragment() {
    let dir = with_the_pass_in_a_fragment(&[]);
    let fragment_before = dir.read_bytes("shop/shop.passes.yml");
    let staging = || {
        scenario_with(
            "200",
            true,
            &[
                pass(655, "VIP", 599, Some(123)),
                pass(656, "Gold", 999, None),
            ],
        )
    };
    let result = dir.import(&["--env", "staging", "--universe", "200"], &staging());
    ok(&result);
    // The include is as written and the fragment is untouched; the difference is an override of the
    // address, in rollout.yml, as it is for a resource written there.
    assert_eq!(dir.read_bytes("shop/shop.passes.yml"), fragment_before);
    let project = project_of(&dir);
    assert_eq!(
        project.sections["passes"]["$include"],
        json!("shop/shop.passes.yml")
    );
    let overrides = overrides_of(&dir, "staging");
    assert_eq!(overrides["passes"]["vip"], json!({"price": 599}));
    assert_eq!(overrides["experience"], json!({"voiceChat": true}));
    assert!(
        project
            .environment("production")
            .unwrap()
            .overrides
            .is_none()
    );
    // The icon is the file production already names, from the fragment's folder: no second copy.
    assert!(!dir.path("assets/staging").exists(), "{}", result.out);
    assert!(
        result.out.contains("identical to the file already"),
        "{}",
        result.out
    );
    // And no note of a fragment left as it is: its differences were written, as overrides.
    assert!(!result.out.contains("comes from"), "{}", result.out);
    // Staging's plan reads the fragment and the override, and finds nothing to change; so does
    // production's, as before.
    let plan = plan_text(&dir, "staging", &staging());
    assert!(plan.contains(NOTHING), "{plan}");
    let plan = plan_text(&dir, "production", &production_router());
    assert!(plan.contains(NOTHING), "{plan}");
}

#[test]
fn a_project_with_no_include_is_imported_as_before_whatever_files_lie_around_it() {
    // Files named like fragments are nothing to a project that includes none, even when they could
    // not be read as one: nothing is looked for, and nothing is said.
    let text = format!("{BASE}experience:\n  voiceChat: true\npasses:\n  vip:\n    price: 599\n");
    let plain = Dir::with_yml(&text);
    let expected = plain.import(&["--env", "production"], &scenario("100", "VIP"));
    ok(&expected);
    let crowded = Dir::with_yml(&text);
    crowded.write_file("shop.passes.yml", "vip: [not even yaml\n");
    crowded.write_file("badges/a/first.badge.yml", "- a list\n");
    let result = crowded.import(&["--env", "production"], &scenario("100", "VIP"));
    ok(&result);
    assert_eq!(result.out, expected.out);
    assert_eq!(crowded.yml(), plain.yml());
    assert!(!result.out.contains("comes from"), "{}", result.out);
    assert!(!result.out.contains("Notes"), "{}", result.out);
}

#[test]
fn an_include_that_does_not_resolve_stops_an_import_before_it_reads_roblox() {
    let dir = Dir::local();
    let mut project = project_of(&dir);
    project.sections.insert(
        "passes".to_owned(),
        json!({"$include": "shops/${SHOP}/*.passes.yml"}),
    );
    dir.write_file("rollout.yml", &project.to_yaml_string().unwrap());
    let before = dir.yml().unwrap();
    let router = scenario("100", "VIP");
    let result = dir.import(&["--env", "production"], &router);
    assert_eq!(result.code, 1);
    assert!(
        result
            .err
            .contains("the environment variable `SHOP` is not set"),
        "{}",
        result.err
    );
    assert!(router.requests().is_empty());
    assert_eq!(dir.yml().unwrap(), before);
    assert!(dir.state("production").is_none());
}

// ------------------------- import run with other variables than the plan's (round 20)

/// The include that finds `gold`'s fragment under `SEASON=winter`, and nothing without it.
const SEASONAL: &str = "seasonal/${SEASON:-none}/*.pass.yml";

/// What CI runs with: the variable that makes `SEASONAL` find the fragment.
const WINTER: [(&str, &str); 1] = [("SEASON", "winter")];

/// `gold` taken out of `rollout.yml` of a project that has been imported, into
/// `seasonal/winter/gold.pass.yml`, and `passes` given an `optional` include of `SEASONAL`: the
/// project of the seventeenth reading's third finding. CI plans and applies it with
/// `SEASON=winter`.
fn move_gold_to_a_seasonal_fragment(dir: &Dir) {
    let mut project = project_of(dir);
    let vip = project.sections["passes"]["vip"].clone();
    let gold = project.sections["passes"]["gold"].clone();
    dir.write_file(
        "seasonal/winter/gold.pass.yml",
        &serde_yaml_ng::to_string(&gold).unwrap(),
    );
    project.sections.insert(
        "passes".to_owned(),
        json!({"vip": vip, "$include": [{"path": SEASONAL, "optional": true}]}),
    );
    dir.write_file("rollout.yml", &project.to_yaml_string().unwrap());
}

fn with_gold_in_a_seasonal_fragment() -> Dir {
    let dir = with_production();
    move_gold_to_a_seasonal_fragment(&dir);
    dir
}

#[test]
fn import_prints_each_note_the_reading_of_the_project_made_as_a_plan_does() {
    // Both passes stay in rollout.yml and the include finds nothing, so import adds nothing and the
    // note is all there is to say.
    let dir = with_production();
    let mut project = project_of(&dir);
    let mut passes = project.sections["passes"].clone();
    passes.as_object_mut().unwrap().insert(
        "$include".to_owned(),
        json!([{"path": SEASONAL, "optional": true}]),
    );
    project.sections.insert("passes".to_owned(), passes);
    dir.write_file("rollout.yml", &project.to_yaml_string().unwrap());
    let note = "note: seasonal/none/*.pass.yml (optional) matched no files\n";
    assert!(
        plan_text(&dir, "production", &production_router()).contains(note),
        "the plan says it"
    );
    let result = dir.import(&["--env", "production"], &production_router());
    ok(&result);
    // As the plan puts it: under the heading, then a blank line.
    assert!(
        result.out.starts_with(&format!(
            "rollout import: production (universe 100)\n\n{note}\n"
        )),
        "{}",
        result.out
    );
    // Nothing was added, so there is no label to warn of.
    assert!(!result.err.contains("optional include"), "{}", result.err);
}

#[test]
fn import_without_the_variable_warns_of_each_label_a_fragment_may_hold_and_still_writes_it() {
    let dir = with_gold_in_a_seasonal_fragment();
    // With the variable CI uses, the include finds gold's fragment and the plan is clean.
    let plan = dir.run_with(
        "plan",
        &["--env", "production"],
        &production_router(),
        &WINTER,
    );
    assert_eq!(plan.code, 0, "{}", plan.err);
    assert!(plan.out.contains(NOTHING), "{}", plan.out);

    // A person's import, without it.
    let result = dir.import(&["--env", "production"], &production_router());
    ok(&result);
    assert!(
        result
            .out
            .contains("note: seasonal/none/*.pass.yml (optional) matched no files\n"),
        "{}",
        result.out
    );
    // The warning names the label, the include as written and as searched, and says what may
    // happen under other values of the variable it names, and what to do.
    let warning = format!(
        "warning: passes.gold was added to rollout.yml, and `passes` has an include whose path names a variable: {SEASONAL} (as seasonal/none/*.pass.yml). Under other values of `SEASON`, passes.gold may be a fragment's"
    );
    assert!(result.err.contains(&warning), "{}", result.err);
    assert!(
        result
            .err
            .contains("Run rollout import with the values the plan uses."),
        "{}",
        result.err
    );
    // Import did not refuse, and did not leave the label out: a label that is left out while its
    // item is bound would be planned as a removal. It is in rollout.yml.
    let written = project_of(&dir);
    assert_eq!(written.sections["passes"]["gold"]["name"], json!("Gold"));
    // And that is what the warning is about: a plan that finds the fragment now stops.
    let after = dir.run_with(
        "plan",
        &["--env", "production"],
        &production_router(),
        &WINTER,
    );
    assert_eq!(after.code, 1, "{}", after.out);
    assert!(
        after.err.contains(
            "passes.gold: this label is defined in seasonal/winter/gold.pass.yml and in rollout.yml"
        ),
        "{}",
        after.err
    );
}

#[test]
fn import_with_the_variables_the_plan_uses_finds_the_fragment_and_warns_of_nothing() {
    let dir = with_gold_in_a_seasonal_fragment();
    let before = dir.yml().unwrap();
    let result = dir.run_with(
        "import",
        &["--env", "production"],
        &production_router(),
        &WINTER,
    );
    ok(&result);
    assert!(!result.out.contains("note:"), "{}", result.out);
    assert!(!result.err.contains("optional include"), "{}", result.err);
    // `gold` is the fragment's, which holds all that Roblox has: nothing to add.
    assert_eq!(dir.yml().unwrap(), before);
    let plan = dir.run_with(
        "plan",
        &["--env", "production"],
        &production_router(),
        &WINTER,
    );
    assert!(plan.out.contains(NOTHING), "{}", plan.out);
}

#[test]
fn a_label_import_adds_beside_an_include_that_found_files_is_warned_of_when_its_path_names_a_variable()
 {
    let dir = with_gold_in_a_seasonal_fragment();
    let router = scenario_with(
        "100",
        false,
        &[
            pass(555, "VIP", 499, Some(123)),
            pass(556, "Gold", 999, None),
            pass(557, "Fresh", 50, None),
        ],
    );
    let result = dir.run_with("import", &["--env", "production"], &router, &WINTER);
    ok(&result);
    // `fresh` is new and goes into rollout.yml. The include found a file, so there is no note; but
    // its path names `SEASON`, and under another season it may find a fragment of `fresh`.
    assert_eq!(
        project_of(&dir).sections["passes"]["fresh"]["name"],
        json!("Fresh")
    );
    assert!(!result.out.contains("note:"), "{}", result.out);
    let warning = format!(
        "warning: passes.fresh was added to rollout.yml, and `passes` has an include whose path names a variable: {SEASONAL} (as seasonal/winter/*.pass.yml). Under other values of `SEASON`, passes.fresh may be a fragment's"
    );
    assert!(result.err.contains(&warning), "{}", result.err);
}

#[test]
fn a_label_import_adds_beside_an_include_that_names_no_variable_and_found_files_is_not_warned_of() {
    let dir = with_production();
    let mut project = project_of(&dir);
    let vip = project.sections["passes"]["vip"].clone();
    let gold = project.sections["passes"]["gold"].clone();
    dir.write_file(
        "shop/gold.pass.yml",
        &serde_yaml_ng::to_string(&gold).unwrap(),
    );
    project.sections.insert(
        "passes".to_owned(),
        json!({"vip": vip, "$include": "shop/*.pass.yml"}),
    );
    dir.write_file("rollout.yml", &project.to_yaml_string().unwrap());
    let router = scenario_with(
        "100",
        false,
        &[
            pass(555, "VIP", 499, Some(123)),
            pass(556, "Gold", 999, None),
            pass(557, "Fresh", 50, None),
        ],
    );
    let result = dir.import(&["--env", "production"], &router);
    ok(&result);
    // The include names no variable and found its files: what it finds does not change with the
    // person who runs import, so a label it did not find is not one it holds.
    assert_eq!(
        project_of(&dir).sections["passes"]["fresh"]["name"],
        json!("Fresh")
    );
    // (The warnings of Roblox's answer being short of fields are not this: they name no label.)
    assert!(
        !result.err.contains("was added to rollout.yml"),
        "{}",
        result.err
    );
    assert!(!result.err.contains("include"), "{}", result.err);
    assert!(!result.out.contains("note:"), "{}", result.out);
}

#[test]
fn an_include_that_is_not_optional_is_warned_of_too_when_its_path_names_a_variable() {
    // The reading's first scenario, with an include that is not marked `optional`: it must find
    // files, so it finds `beach` under `SEASON=summer`, and winter's folder is not read.
    let dir = with_production();
    let mut project = project_of(&dir);
    let vip = project.sections["passes"]["vip"].clone();
    let gold = project.sections["passes"]["gold"].clone();
    dir.write_file(
        "seasonal/winter/gold.pass.yml",
        &serde_yaml_ng::to_string(&gold).unwrap(),
    );
    dir.write_file(
        "seasonal/summer/beach.pass.yml",
        "name: Beach\nprice: 300\n",
    );
    project.sections.insert(
        "passes".to_owned(),
        json!({"vip": vip, "$include": "seasonal/${SEASON}/*.pass.yml"}),
    );
    dir.write_file("rollout.yml", &project.to_yaml_string().unwrap());
    let result = dir.run_with(
        "import",
        &["--env", "production"],
        &production_router(),
        &[("SEASON", "summer")],
    );
    ok(&result);
    assert!(
        result.err.contains(
            "warning: passes.gold was added to rollout.yml, and `passes` has an include whose path names a variable: seasonal/${SEASON}/*.pass.yml (as seasonal/summer/*.pass.yml). Under other values of `SEASON`, passes.gold may be a fragment's"
        ),
        "{}",
        result.err
    );
}

#[test]
fn an_additional_import_without_the_variable_warns_of_each_label_it_writes_whole_into_the_overrides()
 {
    let dir = with_production();
    let staging = || {
        scenario_with(
            "200",
            false,
            &[
                pass(655, "VIP", 499, Some(123)),
                pass(656, "Gold", 999, None),
            ],
        )
    };
    ok(&dir.import(&["--env", "staging", "--universe", "200"], &staging()));
    move_gold_to_a_seasonal_fragment(&dir);
    let plan = dir.run_with("plan", &["--env", "staging"], &staging(), &WINTER);
    assert!(plan.out.contains(NOTHING), "{}\n{}", plan.out, plan.err);

    // Staging imported again, without the variable.
    let result = dir.run_with("import", &["--env", "staging"], &staging(), &[]);
    ok(&result);
    assert!(
        result
            .out
            .contains("note: seasonal/none/*.pass.yml (optional) matched no files\n"),
        "{}",
        result.out
    );
    let warning = format!(
        "warning: passes.gold was written whole into environments.staging.overrides, and `passes` has an include whose path names a variable: {SEASONAL} (as seasonal/none/*.pass.yml). Under other values of `SEASON`, passes.gold may be a fragment's"
    );
    assert!(result.err.contains(&warning), "{}", result.err);
    assert!(
        result
            .err
            .contains("Run rollout import with the values the plan uses."),
        "{}",
        result.err
    );
    // It was written, not left out, as the warning says.
    assert_eq!(
        overrides_of(&dir, "staging")["passes"]["gold"]["name"],
        json!("Gold")
    );
}

// ------------- import run with another value of the variable, not none (the eighteenth reading)

/// `gold` taken out into winter's fragment, and next season's pass written beside it, in
/// `seasonal/summer/beach.pass.yml`: with `SEASON=summer` the include finds `beach` and not `gold`.
fn with_a_pass_for_each_season() -> Dir {
    let dir = with_production();
    move_gold_to_a_seasonal_fragment(&dir);
    dir.write_file(
        "seasonal/summer/beach.pass.yml",
        "name: Beach\nprice: 300\n",
    );
    dir
}

#[test]
fn import_warns_of_a_label_an_include_may_hold_under_other_values_though_the_include_found_files() {
    let dir = with_a_pass_for_each_season();
    // CI plans and applies with `SEASON=winter`, which finds `gold`'s fragment.
    let plan = dir.run_with(
        "plan",
        &["--env", "production"],
        &production_router(),
        &WINTER,
    );
    assert_eq!(plan.code, 0, "{}", plan.err);
    assert!(plan.out.contains(NOTHING), "{}", plan.out);

    // A person imports with the season they work on. The include finds `beach`, so it is not an
    // include that found nothing, and `gold` (bound in state, from winter's fragment) is not in the
    // project they read.
    let result = dir.run_with(
        "import",
        &["--env", "production"],
        &production_router(),
        &[("SEASON", "summer")],
    );
    ok(&result);
    assert!(!result.out.contains("note:"), "{}", result.out);
    let warning = format!(
        "warning: passes.gold was added to rollout.yml, and `passes` has an include whose path names a variable: {SEASONAL} (as seasonal/summer/*.pass.yml). Under other values of `SEASON`, passes.gold may be a fragment's, and a plan run with those values would then stop, since a label is defined in one file. Run rollout import with the values the plan uses."
    );
    assert!(result.err.contains(&warning), "{}", result.err);
    // Import did not refuse and did not leave the label out: it is in rollout.yml.
    assert_eq!(
        project_of(&dir).sections["passes"]["gold"]["name"],
        json!("Gold")
    );
    // And that is what the warning is about: CI's plan now stops.
    let after = dir.run_with(
        "plan",
        &["--env", "production"],
        &production_router(),
        &WINTER,
    );
    assert_eq!(after.code, 1, "{}", after.out);
    assert!(
        after.err.contains(
            "passes.gold: this label is defined in seasonal/winter/gold.pass.yml and in rollout.yml"
        ),
        "{}",
        after.err
    );
}

#[test]
fn an_additional_import_with_another_value_warns_of_a_label_it_writes_whole_into_the_overrides() {
    let dir = with_production();
    let staging = || {
        scenario_with(
            "200",
            false,
            &[
                pass(655, "VIP", 499, Some(123)),
                pass(656, "Gold", 999, None),
            ],
        )
    };
    ok(&dir.import(&["--env", "staging", "--universe", "200"], &staging()));
    move_gold_to_a_seasonal_fragment(&dir);
    dir.write_file(
        "seasonal/summer/beach.pass.yml",
        "name: Beach\nprice: 300\n",
    );
    let plan = dir.run_with("plan", &["--env", "staging"], &staging(), &WINTER);
    assert!(plan.out.contains(NOTHING), "{}\n{}", plan.out, plan.err);

    // Staging imported again with the other season: `gold` goes whole into its overrides, where it
    // lies over winter's fragment by its address.
    let result = dir.run_with(
        "import",
        &["--env", "staging"],
        &staging(),
        &[("SEASON", "summer")],
    );
    ok(&result);
    let warning = format!(
        "warning: passes.gold was written whole into environments.staging.overrides, and `passes` has an include whose path names a variable: {SEASONAL} (as seasonal/summer/*.pass.yml). Under other values of `SEASON`, passes.gold may be a fragment's, and this override would then lie over the fragment's resource by its address, so that edits to the fragment would no longer reach staging. Run rollout import with the values the plan uses."
    );
    assert!(result.err.contains(&warning), "{}", result.err);
    // It was written, not left out.
    assert_eq!(
        overrides_of(&dir, "staging")["passes"]["gold"]["name"],
        json!("Gold")
    );
}

// ---- an additional import under another value of a variable that chose a fragment (round 22)

/// What staging has on Roblox: `vip` and `gold`, as production does, under other IDs.
fn staging_router() -> Router {
    scenario_with(
        "200",
        false,
        &[
            pass(655, "VIP", 499, Some(123)),
            pass(656, "Gold", 999, None),
        ],
    )
}

/// The path of `gold`'s file, chosen by the tier the variable names.
const BY_TIER: &str = "shop/${TIER}/gold.pass.yml";

/// Production and staging imported, and then `gold` taken out of `rollout.yml` into two fragments,
/// one for each tier: `shop/gold/gold.pass.yml` holds what Roblox has for it (999), and
/// `shop/silver/gold.pass.yml` a cheaper tier (799). `gold` is a label whose resource is the file
/// that `TIER` names. CI deploys staging with `TIER=gold`, where the plan finds nothing to change.
fn gold_chosen_by_the_tier() -> Dir {
    let dir = with_production();
    ok(&dir.import(
        &["--env", "staging", "--universe", "200"],
        &staging_router(),
    ));
    let mut project = project_of(&dir);
    let gold = project.sections["passes"]["gold"].clone();
    dir.write_file(
        "shop/gold/gold.pass.yml",
        &serde_yaml_ng::to_string(&gold).unwrap(),
    );
    let mut silver = gold.clone();
    silver["price"] = json!(799);
    dir.write_file(
        "shop/silver/gold.pass.yml",
        &serde_yaml_ng::to_string(&silver).unwrap(),
    );
    project.sections["passes"]
        .as_object_mut()
        .unwrap()
        .insert("gold".to_owned(), json!({"$include": BY_TIER}));
    dir.write_file("rollout.yml", &project.to_yaml_string().unwrap());
    let plan = dir.run_with(
        "plan",
        &["--env", "staging"],
        &staging_router(),
        &[("TIER", "gold")],
    );
    assert!(plan.out.contains(NOTHING), "{}\n{}", plan.out, plan.err);
    dir
}

#[test]
fn an_additional_import_under_another_value_warns_of_an_override_it_writes_for_a_fragment_a_variable_chose()
 {
    // The nineteenth reading's third finding: staging imported again by a person whose `TIER` is
    // `silver`, where CI's is `gold`. Import compares staging's Roblox pass (999) with the silver
    // fragment (799), writes the difference into staging's overrides and said nothing, since the
    // warning of round 21 is for a label it adds. From then on an edit of the gold fragment's price
    // no longer reaches staging.
    let dir = gold_chosen_by_the_tier();
    let result = dir.run_with(
        "import",
        &["--env", "staging"],
        &staging_router(),
        &[("TIER", "silver")],
    );
    ok(&result);
    // Import does not refuse, and does not skip the override.
    assert_eq!(
        overrides_of(&dir, "staging")["passes"]["gold"],
        json!({"price": 999})
    );
    let warning = "warning: passes.gold comes from shop/silver/gold.pass.yml, which an include whose path names a variable found: shop/${TIER}/gold.pass.yml (as shop/silver/gold.pass.yml). Import wrote the values of `price` into environments.staging.overrides. That would hold staging to these values: edits to the fragment would no longer reach staging for `price`. Under other values of `TIER` the path may find other files, and a plan run with them would read those. Run rollout import with the values the plan uses.\n";
    assert!(result.err.contains(warning), "{}", result.err);
    // It is a word about the override, not about a label that import added.
    assert!(!result.err.contains("was written whole"), "{}", result.err);
    // Said once: the override now holds what Roblox has, so importing again writes nothing more.
    let again = dir.run_with(
        "import",
        &["--env", "staging"],
        &staging_router(),
        &[("TIER", "silver")],
    );
    ok(&again);
    assert!(!again.err.contains("which an include"), "{}", again.err);

    // And that is what it says: the gold tier's price is raised, and CI's plan for staging does not
    // see it, where production's does.
    let mut raised: Value = serde_yaml_ng::from_str(
        &String::from_utf8(dir.read_bytes("shop/gold/gold.pass.yml")).unwrap(),
    )
    .unwrap();
    raised["price"] = json!(1099);
    dir.write_file(
        "shop/gold/gold.pass.yml",
        &serde_yaml_ng::to_string(&raised).unwrap(),
    );
    let ci = [("TIER", "gold")];
    let plan = dir.run_with("plan", &["--env", "staging"], &staging_router(), &ci);
    assert!(plan.out.contains(NOTHING), "{}", plan.out);
    let plan = dir.run_with("plan", &["--env", "production"], &production_router(), &ci);
    assert!(plan.out.contains("passes.gold"), "{}", plan.out);
}

#[test]
fn the_override_import_writes_under_the_variables_the_plan_uses_draws_no_warning() {
    // `TIER=gold` is CI's value: the gold fragment is what Roblox has for staging, so import writes
    // nothing for it and has nothing to warn of.
    let dir = gold_chosen_by_the_tier();
    let before = dir.yml().unwrap();
    let result = dir.run_with(
        "import",
        &["--env", "staging"],
        &staging_router(),
        &[("TIER", "gold")],
    );
    ok(&result);
    assert_eq!(dir.yml().unwrap(), before);
    assert!(!result.err.contains("which an include"), "{}", result.err);
    assert!(!result.err.contains("TIER"), "{}", result.err);
}

/// Production and staging imported, and then `gold` in a folder for each season, which the include
/// of the section finds by the season that `SEASON` names. Both folders define `gold`, so it is no
/// label that import adds: the folder that was found holds it. Winter's is what Roblox has for
/// staging, and summer's is cheaper.
fn gold_in_a_folder_for_each_season() -> Dir {
    let dir = with_production();
    ok(&dir.import(
        &["--env", "staging", "--universe", "200"],
        &staging_router(),
    ));
    let mut project = project_of(&dir);
    let vip = project.sections["passes"]["vip"].clone();
    let gold = project.sections["passes"]["gold"].clone();
    dir.write_file(
        "seasonal/winter/gold.pass.yml",
        &serde_yaml_ng::to_string(&gold).unwrap(),
    );
    let mut summer = gold.clone();
    summer["price"] = json!(799);
    dir.write_file(
        "seasonal/summer/gold.pass.yml",
        &serde_yaml_ng::to_string(&summer).unwrap(),
    );
    project.sections.insert(
        "passes".to_owned(),
        json!({"vip": vip, "$include": "seasonal/${SEASON}/*.pass.yml"}),
    );
    dir.write_file("rollout.yml", &project.to_yaml_string().unwrap());
    let plan = dir.run_with("plan", &["--env", "staging"], &staging_router(), &WINTER);
    assert!(plan.out.contains(NOTHING), "{}\n{}", plan.out, plan.err);
    dir
}

#[test]
fn an_override_written_for_a_label_both_values_folders_define_is_warned_of_too() {
    // The same under a section: the label is in winter's folder and in summer's, so it is not new
    // to the project that import reads with `SEASON=summer`, and the warning for a label that is
    // added does not say a word of it.
    let dir = gold_in_a_folder_for_each_season();
    let result = dir.run_with(
        "import",
        &["--env", "staging"],
        &staging_router(),
        &[("SEASON", "summer")],
    );
    ok(&result);
    assert_eq!(
        overrides_of(&dir, "staging")["passes"]["gold"],
        json!({"price": 999})
    );
    let warning = "warning: passes.gold comes from seasonal/summer/gold.pass.yml, which an include whose path names a variable found: seasonal/${SEASON}/*.pass.yml (as seasonal/summer/*.pass.yml). Import wrote the values of `price` into environments.staging.overrides. That would hold staging to these values: edits to the fragment would no longer reach staging for `price`. Under other values of `SEASON` the path may find other files, and a plan run with them would read those. Run rollout import with the values the plan uses.\n";
    assert!(result.err.contains(warning), "{}", result.err);
    assert!(!result.err.contains("was written whole"), "{}", result.err);
    // One word for the resource, and none for `vip`, which holds what Roblox has.
    assert_eq!(result.err.matches("which an include").count(), 1);
}

#[test]
fn an_override_for_a_resource_whose_file_a_path_with_no_variable_found_is_not_warned_of() {
    // What such a path finds does not change with who runs import: the override is the
    // environment's own. Under a label, and under a section with a pattern.
    for (under_a_label, include) in [
        (true, json!({"gold": {"$include": "shop/gold.pass.yml"}})),
        (false, json!({"$include": "shop/*.pass.yml"})),
    ] {
        let dir = with_production();
        ok(&dir.import(
            &["--env", "staging", "--universe", "200"],
            &staging_router(),
        ));
        let mut project = project_of(&dir);
        let mut section = include;
        section["vip"] = project.sections["passes"]["vip"].clone();
        let mut cheaper = project.sections["passes"]["gold"].clone();
        cheaper["price"] = json!(799);
        dir.write_file(
            "shop/gold.pass.yml",
            &serde_yaml_ng::to_string(&cheaper).unwrap(),
        );
        project.sections.insert("passes".to_owned(), section);
        dir.write_file("rollout.yml", &project.to_yaml_string().unwrap());
        let result = dir.run_with("import", &["--env", "staging"], &staging_router(), &[]);
        ok(&result);
        assert_eq!(
            overrides_of(&dir, "staging")["passes"]["gold"],
            json!({"price": 999}),
            "under a label {under_a_label}: {}",
            result.err
        );
        assert!(
            !result.err.contains("which an include"),
            "under a label {under_a_label}: {}",
            result.err
        );
        assert!(
            !result.err.contains("path names"),
            "under a label {under_a_label}: {}",
            result.err
        );
    }
}

#[test]
fn each_resource_a_variable_chose_is_warned_of_once_with_every_property_import_wrote() {
    // Two resources of the folder that `SEASON` names differ from staging's: `gold` in its name and
    // its price, `vip` in its price. One warning for each, in the order of their addresses, and each
    // names the properties that were written for it.
    let dir = with_production();
    ok(&dir.import(
        &["--env", "staging", "--universe", "200"],
        &staging_router(),
    ));
    let mut project = project_of(&dir);
    // Whole resources as import wrote them, with changes: the icon is written for the project
    // folder, and from `seasonal/summer/` it is two folders up.
    let mut vip = project.sections["passes"]["vip"].clone();
    vip["price"] = json!(599);
    if let Some(icon) = vip["icon"].as_str().map(|icon| format!("../../{icon}")) {
        vip["icon"] = json!(icon);
    }
    let mut gold = project.sections["passes"]["gold"].clone();
    gold["name"] = json!("Summer Gold");
    gold["price"] = json!(799);
    dir.write_file(
        "seasonal/summer/gold.pass.yml",
        &serde_yaml_ng::to_string(&gold).unwrap(),
    );
    dir.write_file(
        "seasonal/summer/vip.pass.yml",
        &serde_yaml_ng::to_string(&vip).unwrap(),
    );
    project.sections.insert(
        "passes".to_owned(),
        json!({"$include": "seasonal/${SEASON}/*.pass.yml"}),
    );
    dir.write_file("rollout.yml", &project.to_yaml_string().unwrap());
    let result = dir.run_with(
        "import",
        &["--env", "staging"],
        &staging_router(),
        &[("SEASON", "summer")],
    );
    ok(&result);
    let overrides = overrides_of(&dir, "staging");
    assert_eq!(overrides["passes"]["gold"]["price"], json!(999));
    assert_eq!(overrides["passes"]["gold"]["name"], json!("Gold"));
    assert_eq!(overrides["passes"]["vip"]["price"], json!(499));
    let gold = result
        .err
        .find("warning: passes.gold comes from seasonal/summer/gold.pass.yml,")
        .unwrap_or_else(|| panic!("{}", result.err));
    let vip = result
        .err
        .find("warning: passes.vip comes from seasonal/summer/vip.pass.yml,")
        .unwrap_or_else(|| panic!("{}", result.err));
    assert!(gold < vip, "{}", result.err);
    assert!(
        result.err[gold..].contains(
            "Import wrote the values of `name` and `price` into environments.staging.overrides."
        ),
        "{}",
        result.err
    );
    assert!(
        result.err[vip..]
            .contains("Import wrote the values of `price` into environments.staging.overrides."),
        "{}",
        result.err
    );
    assert_eq!(result.err.matches("which an include").count(), 2);
}

#[test]
fn an_override_for_the_experience_whose_file_a_variable_chose_is_warned_of_too() {
    // `experience` is a resource with one file, which `TIER` names here.
    let dir = with_production();
    ok(&dir.import(
        &["--env", "staging", "--universe", "200"],
        &staging_router(),
    ));
    let mut project = project_of(&dir);
    let experience = project.sections["experience"].clone();
    assert_eq!(experience["voiceChat"], json!(false));
    dir.write_file(
        "game/gold.experience.yml",
        &serde_yaml_ng::to_string(&experience).unwrap(),
    );
    let mut open = experience.clone();
    open["voiceChat"] = json!(true);
    dir.write_file(
        "game/silver.experience.yml",
        &serde_yaml_ng::to_string(&open).unwrap(),
    );
    project.sections.insert(
        "experience".to_owned(),
        json!({"$include": "game/${TIER}.experience.yml"}),
    );
    dir.write_file("rollout.yml", &project.to_yaml_string().unwrap());
    let result = dir.run_with(
        "import",
        &["--env", "staging"],
        &staging_router(),
        &[("TIER", "silver")],
    );
    ok(&result);
    assert_eq!(
        overrides_of(&dir, "staging")["experience"]["voiceChat"],
        json!(false)
    );
    assert!(
        result.err.contains(
            "warning: experience comes from game/silver.experience.yml, which an include whose path names a variable found: game/${TIER}.experience.yml (as game/silver.experience.yml). Import wrote the values of "
        ),
        "{}",
        result.err
    );
    assert!(result.err.contains("`voiceChat`"), "{}", result.err);
    assert!(
        result
            .err
            .contains("Under other values of `TIER` the path may find other files"),
        "{}",
        result.err
    );
}

// What `held_back` says, without a project: the pairs of a label and the includes of its section.

/// An `optional` include that found no file in this run, naming these variables.
fn empty(section: &str, written: &str, searched: &str, variables: &[&str]) -> SectionInclude {
    SectionInclude {
        section: section.to_owned(),
        written: written.to_owned(),
        searched: searched.to_owned(),
        variables: variables.iter().map(|name| (*name).to_owned()).collect(),
        optional: true,
        found: false,
    }
}

/// An include that found files in this run, `optional` or not, naming these variables.
fn found(
    section: &str,
    written: &str,
    searched: &str,
    (variables, optional): (&[&str], bool),
) -> SectionInclude {
    SectionInclude {
        optional,
        found: true,
        ..empty(section, written, searched, variables)
    }
}

fn labels_added(addresses: &[&str]) -> Vec<String> {
    addresses
        .iter()
        .map(|address| (*address).to_owned())
        .collect()
}

#[test]
fn a_warning_is_for_a_label_of_a_section_that_has_an_include_that_may_hold_it() {
    let includes = [empty(
        "passes",
        SEASONAL,
        "seasonal/none/*.pass.yml",
        &["SEASON"],
    )];
    // A label of `badges` is not one a pass include may hold; nor is anything with no `.`.
    let said = held_back(
        &labels_added(&["badges.first", "passes.gold", "passes.silver"]),
        &includes,
        Wrote::RolloutYml,
    );
    assert_eq!(said.len(), 2, "{said:?}");
    assert!(
        said[0].starts_with("passes.gold was added to rollout.yml, "),
        "{}",
        said[0]
    );
    assert!(
        said[1].starts_with("passes.silver was added to rollout.yml, "),
        "{}",
        said[1]
    );
    assert!(
        held_back(
            &labels_added(&["badges.first"]),
            &includes,
            Wrote::RolloutYml
        )
        .is_empty()
    );
    assert!(held_back(&labels_added(&["passes.gold"]), &[], Wrote::RolloutYml).is_empty());
    assert!(held_back(&[], &includes, Wrote::RolloutYml).is_empty());
    // A label that holds a dot is still a label of its section.
    let said = held_back(&labels_added(&["passes.a.b"]), &includes, Wrote::RolloutYml);
    assert!(
        said[0].starts_with("passes.a.b was added to rollout.yml, "),
        "{}",
        said[0]
    );
}

#[test]
fn a_label_is_warned_of_once_whatever_the_number_of_includes_of_its_section_that_may_hold_it() {
    // One that names a variable and found nothing, and one that names none and found nothing: one
    // warning, which names both as written and, when its variables changed it, as searched.
    let includes = [
        empty("passes", SEASONAL, "seasonal/none/*.pass.yml", &["SEASON"]),
        empty("passes", "extra.passes.yml", "extra.passes.yml", &[]),
    ];
    let said = held_back(
        &labels_added(&["passes.gold"]),
        &includes,
        Wrote::RolloutYml,
    );
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(
        said[0].contains(&format!(
            "`passes` has includes that may find more files than this run did: {SEASONAL} (as seasonal/none/*.pass.yml); extra.passes.yml."
        )),
        "{}",
        said[0]
    );
    // Each cause is said: the variable's other values, and the other include's files.
    assert!(
        said[0].contains(
            "Under other values of `SEASON`, passes.gold may be a fragment's, and a plan run with those values would then stop, since a label is defined in one file."
        ),
        "{}",
        said[0]
    );
    assert!(
        said[0].contains(
            "A plan run where extra.passes.yml finds files may find passes.gold in a fragment too."
        ),
        "{}",
        said[0]
    );
    assert!(
        said[0].ends_with(" Run rollout import with the values the plan uses."),
        "{}",
        said[0]
    );
}

#[test]
fn an_include_whose_path_names_a_variable_may_hold_the_label_whether_or_not_it_found_files() {
    let said_for = |include: SectionInclude| {
        held_back(
            &labels_added(&["passes.gold"]),
            &[include],
            Wrote::RolloutYml,
        )
    };
    // Found files, optional or not: the variable may name other files under other values.
    for optional in [true, false] {
        let said = said_for(found(
            "passes",
            SEASONAL,
            "seasonal/summer/*.pass.yml",
            (&["SEASON"], optional),
        ));
        assert_eq!(said.len(), 1, "optional {optional}: {said:?}");
        assert_eq!(
            said[0],
            format!(
                "passes.gold was added to rollout.yml, and `passes` has an include whose path names a variable: {SEASONAL} (as seasonal/summer/*.pass.yml). Under other values of `SEASON`, passes.gold may be a fragment's, and a plan run with those values would then stop, since a label is defined in one file. Run rollout import with the values the plan uses."
            )
        );
    }
    // Found nothing: the same, since it is the variable that is in question.
    let said = said_for(empty(
        "passes",
        SEASONAL,
        "seasonal/none/*.pass.yml",
        &["SEASON"],
    ));
    assert!(
        said[0].contains("has an include whose path names a variable: "),
        "{}",
        said[0]
    );
    // An include that names no variable and found files has nothing more to find: no warning,
    // whether it is optional or not.
    for optional in [true, false] {
        assert!(
            said_for(found(
                "passes",
                "shop.passes.yml",
                "shop.passes.yml",
                (&[], optional)
            ))
            .is_empty()
        );
    }
    // And one that names none and is not optional found files, or the project did not resolve.
}

#[test]
fn every_variable_the_includes_of_a_section_name_is_said_once() {
    let includes = [
        found(
            "passes",
            "maps/${MAP}/${SEASON}/*.pass.yml",
            "maps/forest/summer/*.pass.yml",
            (&["MAP", "SEASON"], false),
        ),
        found(
            "passes",
            "extras/${SEASON}/${KIND}.passes.yml",
            "extras/summer/shop.passes.yml",
            (&["SEASON", "KIND"], true),
        ),
    ];
    let said = held_back(
        &labels_added(&["passes.gold"]),
        &includes,
        Wrote::RolloutYml,
    );
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(
        said[0].contains("`passes` has includes whose paths name variables: maps/${MAP}/${SEASON}/*.pass.yml (as maps/forest/summer/*.pass.yml); extras/${SEASON}/${KIND}.passes.yml (as extras/summer/shop.passes.yml)."),
        "{}",
        said[0]
    );
    assert!(
        said[0].contains(
            "Under other values of `MAP`, `SEASON` and `KIND`, passes.gold may be a fragment's,"
        ),
        "{}",
        said[0]
    );
    assert!(
        said[0].ends_with("Run rollout import with the values the plan uses."),
        "{}",
        said[0]
    );
}

#[test]
fn what_a_warning_says_depends_on_where_the_label_went_and_on_whether_variables_are_in_the_path() {
    let with_variables = [found(
        "passes",
        SEASONAL,
        "seasonal/summer/*.pass.yml",
        (&["SEASON"], true),
    )];
    let said = held_back(
        &labels_added(&["passes.gold"]),
        &with_variables,
        Wrote::Overrides("staging"),
    );
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(
        said[0].starts_with(
            "passes.gold was written whole into environments.staging.overrides, and `passes` has an include whose path names a variable: "
        ),
        "{}",
        said[0]
    );
    assert!(
        said[0].contains("Under other values of `SEASON`, passes.gold may be a fragment's, and this override would then lie over the fragment's resource by its address, so that edits to the fragment would no longer reach staging."),
        "{}",
        said[0]
    );
    assert!(
        said[0].ends_with("Run rollout import with the values the plan uses."),
        "{}",
        said[0]
    );
    // A path with no variable in it is not asked for under other values, but a plan where its
    // folder holds files finds them as well, and nothing is said of values to run import with.
    let without = [empty(
        "passes",
        "extras/*.pass.yml",
        "extras/*.pass.yml",
        &[],
    )];
    let said = held_back(&labels_added(&["passes.gold"]), &without, Wrote::RolloutYml);
    assert_eq!(
        said[0],
        "passes.gold was added to rollout.yml, and `passes` has an optional include that found no file in this run: extras/*.pass.yml. A plan run where that include finds files may find passes.gold in a fragment, and would then stop, since a label is defined in one file."
    );
    let said = held_back(
        &labels_added(&["passes.gold"]),
        &without,
        Wrote::Overrides("staging"),
    );
    assert!(
        said[0].contains("A plan run where that include finds files may find passes.gold in a fragment, and this override would then lie over the fragment's resource by its address"),
        "{}",
        said[0]
    );
    assert!(!said[0].contains("values"), "{}", said[0]);
}

// What `held_to_values` says, without a project: the resources a variable chose and the values written.

/// A resource that came from a fragment found by an include (as written, as searched, and the
/// variables it names), with the locations of the values import wrote inside it.
fn chosen(
    (address, fragment): (&str, &str),
    (written, searched, variables): (&str, &str, &[&str]),
    locations: &[&str],
) -> ChosenFragment {
    ChosenFragment {
        address: address.to_owned(),
        fragment: fragment.to_owned(),
        found_by: FoundBy {
            written: written.to_owned(),
            searched: searched.to_owned(),
            variables: variables.iter().map(|name| (*name).to_owned()).collect(),
        },
        locations: locations
            .iter()
            .map(|location| (*location).to_owned())
            .collect(),
    }
}

#[test]
fn a_warning_for_an_override_names_the_resource_the_include_the_variables_and_the_values() {
    let said = held_to_values(
        &[chosen(
            ("passes.gold", "shop/silver/gold.pass.yml"),
            (
                "shop/${TIER}/gold.pass.yml",
                "shop/silver/gold.pass.yml",
                &["TIER"],
            ),
            &["passes.gold.price"],
        )],
        "staging",
    );
    assert_eq!(
        said,
        [
            "passes.gold comes from shop/silver/gold.pass.yml, which an include whose path names a variable found: shop/${TIER}/gold.pass.yml (as shop/silver/gold.pass.yml). Import wrote the values of `price` into environments.staging.overrides. That would hold staging to these values: edits to the fragment would no longer reach staging for `price`. Under other values of `TIER` the path may find other files, and a plan run with them would read those. Run rollout import with the values the plan uses."
        ]
    );
}

#[test]
fn a_warning_for_an_override_says_variables_when_the_path_names_several_and_lists_each_value() {
    let said = held_to_values(
        &[chosen(
            ("passes.gold", "maps/forest/summer/gold.pass.yml"),
            (
                "maps/${MAP}/${SEASON}/*.pass.yml",
                "maps/forest/summer/*.pass.yml",
                &["MAP", "SEASON"],
            ),
            &[
                "passes.gold.name",
                "passes.gold.price",
                "passes.gold.socialLinks.discord",
            ],
        )],
        "production",
    );
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(
        said[0].contains(
            "which an include whose path names variables found: maps/${MAP}/${SEASON}/*.pass.yml (as maps/forest/summer/*.pass.yml)."
        ),
        "{}",
        said[0]
    );
    assert!(
        said[0].contains(
            "Import wrote the values of `name`, `price` and `socialLinks.discord` into environments.production.overrides. That would hold production to these values: edits to the fragment would no longer reach production for `name`, `price` and `socialLinks.discord`."
        ),
        "{}",
        said[0]
    );
    assert!(
        said[0].contains("Under other values of `MAP` and `SEASON` the path may find other files,"),
        "{}",
        said[0]
    );
    assert!(
        said[0].ends_with(" Run rollout import with the values the plan uses."),
        "{}",
        said[0]
    );
}

#[test]
fn a_warning_for_an_override_comes_once_for_each_resource_in_the_order_given_and_never_for_none() {
    let resources = [
        chosen(
            ("experience", "game/silver.experience.yml"),
            (
                "game/${TIER}.experience.yml",
                "game/silver.experience.yml",
                &["TIER"],
            ),
            &["experience.voiceChat"],
        ),
        chosen(
            ("passes.gold", "seasonal/summer/gold.pass.yml"),
            (
                "seasonal/${SEASON}/*.pass.yml",
                "seasonal/summer/*.pass.yml",
                &["SEASON"],
            ),
            &["passes.gold.price"],
        ),
    ];
    let said = held_to_values(&resources, "staging");
    assert_eq!(said.len(), 2, "{said:?}");
    assert!(
        said[0].starts_with("experience comes from game/silver.experience.yml, "),
        "{}",
        said[0]
    );
    assert!(
        said[1].starts_with("passes.gold comes from seasonal/summer/gold.pass.yml, "),
        "{}",
        said[1]
    );
    assert!(held_to_values(&[], "staging").is_empty());
    // A whole resource that was written is named as it is: its address is its own value.
    let said = held_to_values(
        &[chosen(
            ("passes.gold", "shop/silver/gold.pass.yml"),
            (
                "shop/${TIER}/gold.pass.yml",
                "shop/silver/gold.pass.yml",
                &["TIER"],
            ),
            &["passes.gold"],
        )],
        "staging",
    );
    assert!(
        said[0].contains(
            "Import wrote the values of `passes.gold` into environments.staging.overrides."
        ),
        "{}",
        said[0]
    );
}

// ---------------------------------------------------------- saves that are sent again (round 15)

#[path = "import_retry_tests.rs"]
mod retried_saves;

// ---------------------------------------------------------- an asset's history (a kind that is only observed)

#[test]
fn import_binds_an_assets_versions_in_state_and_writes_none_of_them_to_the_project() {
    let dir = Dir::local();
    let mut seeded = State::new();
    seeded.bind("assets.logo", "123");
    runtime()
        .block_on(FileStore::new(dir.state_dir("production")).write(&seeded, None))
        .unwrap();
    let router = scenario("100", "VIP");
    router
        .json_first(
            "assets/v1/assets/123/versions",
            json!({"assetVersions": [
                {"path": "assets/123/versions/1", "createTime": "2026-12-01T10:01:00Z", "published": true},
                {"path": "assets/123/versions/2", "createTime": "2026-12-01T10:02:00Z", "published": false}
            ]}),
        )
        .json_first(
            "assets/v1/assets/123?",
            json!({"assetType": "Image", "displayName": "Logo", "description": "", "state": "Active"}),
        );
    let result = dir.import(
        &["--env", "production", "--universe", "100", "--no-files"],
        &router,
    );
    ok(&result);
    // Nothing of the versions is in rollout.yml.
    assert!(!dir.yml().unwrap_or_default().contains("assetVersions"));
    // Every version is in state, under a label from its path.
    let state = dir.state("production").unwrap();
    assert_eq!(
        state
            .resource("assetVersions.assets123Versions1")
            .map(|b| b.id.as_str()),
        Some("assets/123/versions/1")
    );
    assert_eq!(
        state
            .resource("assetVersions.assets123Versions2")
            .map(|b| b.id.as_str()),
        Some("assets/123/versions/2")
    );
    // The report says so, newest first.
    assert!(
        result
            .out
            .contains("assetVersions: 2 bound, none written to rollout.yml"),
        "{}",
        result.out
    );
    assert!(
        result
            .out
            .contains("Observed (rollout reads these and never writes them;"),
        "{}",
        result.out
    );
    let first = result.out.find("assets123Versions2 (").unwrap();
    let second = result.out.find("assets123Versions1 (").unwrap();
    assert!(first < second, "{}", result.out);
}

#[test]
fn import_with_no_asset_bound_says_what_to_do_for_versions() {
    let dir = Dir::local();
    let router = scenario("100", "VIP");
    let result = dir.import(
        &["--env", "production", "--universe", "100", "--no-files"],
        &router,
    );
    ok(&result);
    assert!(
        result.out.contains(
            "assetVersions: none (no asset is bound in state to list them for; adopt one with rollout state bind)"
        ),
        "{}",
        result.out
    );
    assert!(!router.urls().iter().any(|u| u.contains("/versions")));
}

#[test]
fn import_lets_go_of_a_version_state_holds_and_roblox_no_longer_lists_and_says_so() {
    let dir = Dir::local();
    let mut seeded = State::new();
    seeded.bind("assets.logo", "123");
    seeded.bind("assetVersions.assets123Versions9", "assets/123/versions/9");
    seeded.bind("assetVersions.assets777Versions1", "assets/777/versions/1");
    runtime()
        .block_on(FileStore::new(dir.state_dir("production")).write(&seeded, None))
        .unwrap();
    let router = scenario("100", "VIP");
    router
        .json_first(
            "assets/v1/assets/123/versions",
            json!({"assetVersions": [
                {"path": "assets/123/versions/1", "createTime": "2026-12-01T10:01:00Z", "published": true}
            ]}),
        )
        .json_first(
            "assets/v1/assets/123?",
            json!({"assetType": "Image", "displayName": "Logo", "description": "", "state": "Active"}),
        );
    let result = dir.import(
        &["--env", "production", "--universe", "100", "--no-files"],
        &router,
    );
    ok(&result);
    let state = dir.state("production").unwrap();
    assert!(state.resource("assetVersions.assets123Versions1").is_some());
    // Version 9 is not listed any more, and asset 777 is not bound: what state held of them is let go.
    assert!(state.resource("assetVersions.assets123Versions9").is_none());
    assert!(state.resource("assetVersions.assets777Versions1").is_none());
    assert!(
        result.out.contains(
            "assetVersions: 1 bound, none written to rollout.yml, 2 no longer shown, unbound"
        ),
        "{}",
        result.out
    );
}

// ---------------------------------------------------------- a config's history (a kind that is only observed)

/// What the router answers for the config itself and for the revisions of `InExperienceConfig`, the longer path
/// first: a route is tried by what the URL contains, and the config's URL begins the revisions'.
fn config_history_router(revisions: Value) -> Router {
    let router = scenario("100", "VIP");
    router
        .json_first(
            "repositories/InExperienceConfig",
            json!({"entries": {}, "conditionalRules": {"rules": [], "rulesOrder": []}, "metadata": {"configVersion": 3}}),
        )
        .json_first("repositories/InExperienceConfig/revisions", revisions);
    router
}

#[test]
fn import_binds_a_configs_revisions_in_state_and_writes_none_of_them_to_the_project() {
    let dir = Dir::local();
    let mut seeded = State::new();
    seeded.bind("configs.InExperienceConfig", "InExperienceConfig");
    runtime()
        .block_on(FileStore::new(dir.state_dir("production")).write(&seeded, None))
        .unwrap();
    let router = config_history_router(json!({"revisions": [
        {"revisionId": "rev-1", "version": 1, "time": "2026-12-01T10:01:00Z", "autoRestoreToVersion": -1},
        {"revisionId": "rev-2", "version": 2, "time": "2026-12-01T10:02:00Z", "autoRestoreToVersion": -1}
    ]}));
    let result = dir.import(
        &["--env", "production", "--universe", "100", "--no-files"],
        &router,
    );
    ok(&result);
    // Nothing of the revisions is in rollout.yml.
    assert!(!dir.yml().unwrap_or_default().contains("configRevisions"));
    // Each is in state, under a label from its repository and version, with the repository and the revision ID for its ID.
    let state = dir.state("production").unwrap();
    assert_eq!(
        state
            .resource("configRevisions.inExperienceConfig1")
            .map(|b| b.id.as_str()),
        Some("InExperienceConfig/rev-1")
    );
    assert_eq!(
        state
            .resource("configRevisions.inExperienceConfig2")
            .map(|b| b.id.as_str()),
        Some("InExperienceConfig/rev-2")
    );
    assert!(
        result
            .out
            .contains("configRevisions: 2 bound, none written to rollout.yml"),
        "{}",
        result.out
    );
    let first = result.out.find("inExperienceConfig2 (").unwrap();
    let second = result.out.find("inExperienceConfig1 (").unwrap();
    assert!(first < second, "{}", result.out);
    // Only reads: nothing was sent that changes anything.
    assert!(
        router.urls().iter().all(|u| !u.contains("restore")),
        "{:?}",
        router.urls()
    );
}

#[test]
fn import_with_no_config_bound_says_what_to_do_for_revisions() {
    let dir = Dir::local();
    let router = scenario("100", "VIP");
    let result = dir.import(
        &["--env", "production", "--universe", "100", "--no-files"],
        &router,
    );
    ok(&result);
    assert!(
        result.out.contains(
            "configRevisions: none (no config is bound in state to list them for; adopt one with rollout state bind)"
        ),
        "{}",
        result.out
    );
    assert!(!router.urls().iter().any(|u| u.contains("/revisions")));
}

#[test]
fn import_keeps_only_the_five_newest_revisions_and_lets_go_of_the_rest() {
    let dir = Dir::local();
    let mut seeded = State::new();
    seeded.bind("configs.InExperienceConfig", "InExperienceConfig");
    seeded.bind("configRevisions.old", "InExperienceConfig/rev-0");
    seeded.bind("configRevisions.other", "LeaderboardsConfig/rev-1");
    runtime()
        .block_on(FileStore::new(dir.state_dir("production")).write(&seeded, None))
        .unwrap();
    let rows: Vec<Value> = (1..=7u32)
        .map(|n| {
            json!({"revisionId": format!("rev-{n}"), "version": n,
                "time": format!("2026-12-01T10:0{n}:00Z"), "autoRestoreToVersion": -1})
        })
        .collect();
    let router = config_history_router(json!({ "revisions": rows }));
    let result = dir.import(
        &["--env", "production", "--universe", "100", "--no-files"],
        &router,
    );
    ok(&result);
    let state = dir.state("production").unwrap();
    let kept: Vec<&String> = state
        .resources
        .keys()
        .filter(|a| a.starts_with("configRevisions."))
        .collect();
    assert_eq!(kept.len(), 5, "{kept:?}");
    assert!(
        state
            .resource("configRevisions.inExperienceConfig7")
            .is_some()
    );
    assert!(
        state
            .resource("configRevisions.inExperienceConfig2")
            .is_none()
    );
    // A revision Roblox does not list, and one of a config state does not bind, are let go.
    assert!(state.resource("configRevisions.old").is_none());
    assert!(state.resource("configRevisions.other").is_none());
}

// ------------------------------------------------------------ a `json` value in a file (`$json`)

/// What Roblox has for the config `Main`.
fn main_config_router(entries: Value) -> Router {
    let router = scenario("100", "VIP");
    router.json_first(
        "repositories/Main",
        json!({
            "entries": entries,
            "conditionalRules": {"rules": [], "rulesOrder": []},
            "metadata": {"configVersion": 3},
        }),
    );
    router
}

/// A project whose config `Main` has its entries in `configs/main.json`, and its rules written in
/// `rollout.yml`.
fn with_the_entries_in_a_file(entries: &str) -> Dir {
    let dir = Dir::with_yml(&format!(
        "{BASE}configs:\n  Main:\n    entries: {{ $json: configs/main.json }}\n    conditionalRules:\n      rules: []\n      rulesOrder: []\n"
    ));
    dir.write_file("configs/main.json", entries);
    dir
}

#[test]
fn import_leaves_a_json_map_as_written_and_the_file_as_it_is_even_when_roblox_differs() {
    let dir = with_the_entries_in_a_file("{\"a\": 2}\n");
    let file_before = dir.read_bytes("configs/main.json");
    let result = dir.import(
        &["--env", "production", "--no-files"],
        &main_config_router(json!({"a": 1, "b": {"value": 9}})),
    );
    ok(&result);
    // The map is as it was written, and the value Roblox has is nowhere in rollout.yml.
    let project = project_of(&dir);
    assert_eq!(
        project.sections["configs"]["Main"]["entries"],
        json!({"$json": "configs/main.json"})
    );
    let written = dir.yml().unwrap();
    assert!(written.contains("$json: configs/main.json"), "{written}");
    assert!(!written.contains("value: 9"), "{written}");
    assert_eq!(dir.read_bytes("configs/main.json"), file_before);
    // The state was written all the same.
    assert_eq!(
        dir.state("production")
            .unwrap()
            .resource("configs.Main")
            .unwrap()
            .id,
        "Main"
    );
}

#[test]
fn import_leaves_a_json_map_and_its_file_as_they_are_when_roblox_agrees() {
    let dir = with_the_entries_in_a_file("{\"a\": 1}\n");
    let file_before = dir.read_bytes("configs/main.json");
    let result = dir.import(
        &["--env", "production", "--no-files"],
        &main_config_router(json!({"a": 1})),
    );
    ok(&result);
    let project = project_of(&dir);
    assert_eq!(
        project.sections["configs"]["Main"]["entries"],
        json!({"$json": "configs/main.json"})
    );
    assert_eq!(dir.read_bytes("configs/main.json"), file_before);
}

#[test]
fn a_second_environments_difference_in_a_json_value_goes_into_its_overrides_inline_as_a_fragments_does()
 {
    let dir = with_the_entries_in_a_file("{\"a\": 1}\n");
    ok(&dir.import(
        &["--env", "production", "--no-files"],
        &main_config_router(json!({"a": 1})),
    ));
    let file_before = dir.read_bytes("configs/main.json");
    let result = dir.import(
        &["--env", "staging", "--universe", "200", "--no-files"],
        &main_config_router(json!({"a": 3})),
    );
    ok(&result);
    // The shared section still names the file, and the file is as it was.
    let project = project_of(&dir);
    assert_eq!(
        project.sections["configs"]["Main"]["entries"],
        json!({"$json": "configs/main.json"})
    );
    assert_eq!(dir.read_bytes("configs/main.json"), file_before);
    // What differs is an override, written as a value, as it is for a resource of a fragment.
    assert_eq!(
        overrides_of(&dir, "staging")["configs"]["Main"]["entries"],
        json!({"a": 3})
    );
    assert!(
        project
            .environment("production")
            .unwrap()
            .overrides
            .is_none()
    );
}

#[test]
fn an_override_that_names_a_json_file_is_written_back_as_it_was_and_not_written_over() {
    let dir = with_the_entries_in_a_file("{\"a\": 1}\n");
    ok(&dir.import(
        &["--env", "production", "--no-files"],
        &main_config_router(json!({"a": 1})),
    ));
    // Staging names its own file in its overrides.
    let mut project = project_of(&dir);
    project.environments.push(rollout_engine::Environment {
        name: "staging".to_owned(),
        universe: "200".to_owned(),
        branches: Vec::new(),
        overrides: json!({"configs": {"Main": {"entries": {"$json": "configs/staging.json"}}}})
            .as_object()
            .cloned(),
    });
    dir.write_file("rollout.yml", &project.to_yaml_string().unwrap());
    dir.write_file("configs/staging.json", "{\"a\": 5}\n");
    let staging_before = dir.read_bytes("configs/staging.json");
    let main_before = dir.read_bytes("configs/main.json");
    let result = dir.import(
        &["--env", "staging", "--no-files"],
        &main_config_router(json!({"a": 7, "c": 1})),
    );
    ok(&result);
    assert_eq!(
        overrides_of(&dir, "staging")["configs"]["Main"]["entries"],
        json!({"$json": "configs/staging.json"})
    );
    assert_eq!(dir.read_bytes("configs/staging.json"), staging_before);
    assert_eq!(dir.read_bytes("configs/main.json"), main_before);
}

#[test]
fn a_json_value_that_the_project_does_not_write_as_a_file_is_imported_inline_as_before() {
    let dir = Dir::with_yml(&format!("{BASE}configs:\n  Main: {{}}\n"));
    let result = dir.import(
        &["--env", "production", "--no-files"],
        &main_config_router(json!({"a": 1})),
    );
    ok(&result);
    let written = dir.yml().unwrap();
    assert!(!written.contains("$json"), "{written}");
    assert_eq!(
        project_of(&dir).sections["configs"]["Main"]["entries"],
        json!({"a": 1})
    );
}

#[test]
fn a_plan_reads_the_json_file_and_finds_nothing_to_change_when_roblox_has_its_value() {
    let dir = with_the_entries_in_a_file("{\"a\": 1}\n");
    ok(&dir.import(
        &["--env", "production", "--no-files"],
        &main_config_router(json!({"a": 1})),
    ));
    let plan = plan_text(&dir, "production", &main_config_router(json!({"a": 1})));
    assert!(plan.contains(NOTHING), "{plan}");

    // And when it differs the plan shows the change, from the file's value.
    let differing = dir.run(
        "plan",
        &["--env", "production"],
        &main_config_router(json!({"a": 2})),
    );
    assert_eq!(differing.code, 0, "{}{}", differing.out, differing.err);
    assert!(!differing.out.contains(NOTHING), "{}", differing.out);
    assert!(differing.out.contains("configs.Main"), "{}", differing.out);
}

#[test]
fn a_missing_json_file_stops_a_plan_and_an_import_before_anything_is_read() {
    let dir = with_the_entries_in_a_file("{\"a\": 1}\n");
    std::fs::remove_file(dir.path("configs/main.json")).unwrap();
    for command in ["plan", "import"] {
        let router = main_config_router(json!({"a": 1}));
        let result = dir.run(command, &["--env", "production"], &router);
        assert_eq!(result.code, 1, "{command}: {}{}", result.out, result.err);
        assert!(
            result
                .err
                .contains("configs.Main.entries.$json: configs/main.json: no such file"),
            "{command}: {}",
            result.err
        );
        assert!(router.requests().is_empty(), "{command}");
    }
}

// ---------------------------------------------------------- round 64, F1: bind, import, plan

/// Routes for the asset 555, a decal, ahead of the rest.
fn a_decal_555(router: &Router) {
    router
        .json_first(
            "assets/v1/assets/555/versions",
            json!({"assetVersions": [], "nextPageToken": ""}),
        )
        .json_first(
            "asset-delivery-api/v1/assetId/555/version/3",
            json!({"location": "https://c0.rbxcdn.com/r64-asset-555"}),
        )
        .route(
            "c0.rbxcdn.com/r64-asset-555",
            200,
            b"\x89PNG decal bytes".to_vec(),
        )
        .json_first(
            "assets/v1/assets/555",
            json!({
                "assetId": "555", "displayName": "Logo", "description": "", "assetType": "Decal",
                "state": "Active", "revisionId": "3", "isPublished": true,
                "creationContext": {"creator": {"userId": "1"}},
                "moderationResult": {"moderationState": "Approved"},
                "revisionCreateTime": "2026-12-01T00:00:00Z"
            }),
        );
}

/// The documented way to adopt an asset (`rollout state bind`, then `rollout import`) leaves a project whose next plan has
/// no change and exits 0: import names the download `file.bin`, and a file the plan does not send is not judged by its
/// extension.
#[test]
fn an_asset_that_was_bound_then_imported_plans_no_change_through_the_cli() {
    let dir = Dir::local();
    let router = scenario("100", "VIP");
    a_decal_555(&router);
    let mut out = Vec::new();
    let mut err = Vec::new();
    let project = dir.0.to_str().unwrap();
    let code = runtime().block_on(run_with_patches(
        [
            "rollout",
            "state",
            "bind",
            "assets.logo",
            "555",
            "--env",
            "production",
            "--project",
            project,
        ]
        .into_iter()
        .map(str::to_owned),
        &lookup,
        router.clone(),
        FakeClock::new(),
        &mut out,
        &mut err,
        None,
    ));
    assert_eq!(code, 0, "{}", String::from_utf8_lossy(&err));
    let import = dir.import(&["--env", "production"], &router);
    ok(&import);
    let yml = dir.yml().unwrap();
    assert!(yml.contains("assets/assets/logo/file.bin"), "{yml}");
    assert!(dir.path("assets/assets/logo/file.bin").exists());
    let plan = dir.run("plan", &["--env", "production"], &router);
    assert_eq!(plan.code, 0, "{}{}", plan.out, plan.err);
    assert!(plan.out.contains("no changes"), "{}", plan.out);
}

/// The experience's visibility is read-only: import reads it, and writes it into neither the
/// project file nor the overrides, whichever way Roblox reports it.
#[test]
fn a_first_import_writes_no_visibility_whether_the_experience_is_public_or_private() {
    for live in ["PUBLIC", "PRIVATE"] {
        let dir = Dir::local();
        let pass = PassSpec {
            id: 555,
            name: "VIP".to_owned(),
            price: 499,
            icon: Some(123),
        };
        let router = scenario_live("100", live, false, &[pass]);
        let result = dir.import(&["--env", "production", "--universe", "100"], &router);
        ok(&result);
        let yml = dir.yml().unwrap();
        assert!(!yml.contains("visibility"), "{live}: {yml}");
        let project = rollout_engine::Project::from_yaml_str(&yml).unwrap();
        assert!(project.sections["experience"].get("visibility").is_none());
        assert_eq!(project.sections["experience"]["voiceChat"], json!(false));
    }
}

/// A second environment whose visibility is not the first's gets no override for it. Nothing else
/// differs here, so the import adds nothing, and the plan of each environment has no changes.
#[test]
fn a_second_environment_that_differs_only_in_visibility_gets_no_override() {
    // Production is private (`with_production`); staging is public.
    let dir = with_production();
    let staging = || {
        scenario_live(
            "200",
            "PUBLIC",
            false,
            &[
                pass(655, "VIP", 499, Some(123)),
                pass(656, "Gold", 999, None),
            ],
        )
    };
    let result = dir.import(&["--env", "staging", "--universe", "200"], &staging());
    ok(&result);
    assert!(
        result.out.contains(
            "rollout.yml already describes staging; nothing added.\nWrote state for staging.\n"
        ),
        "{}",
        result.out
    );
    let yml = dir.yml().unwrap();
    assert!(!yml.contains("visibility"), "{yml}");
    let project = project_of(&dir);
    assert!(project.environment("staging").unwrap().overrides.is_none());
    assert!(plan_text(&dir, "staging", &staging()).contains(NOTHING));
    assert!(plan_text(&dir, "production", &production_router()).contains(NOTHING));
}

/// A project file that an earlier version of import wrote holds `visibility`. Import reads values
/// and judges none of the project's, so it runs over such a file: it leaves the line where it is
/// and writes no other, and the plan that follows is what refuses the line and says to remove it.
#[test]
fn an_import_over_a_project_that_holds_visibility_leaves_the_line_for_the_plan_to_refuse() {
    let dir = with_production();
    let yml = dir.yml().unwrap();
    let held = yml.replacen(
        "\nexperience:\n",
        "\nexperience:\n  visibility: private\n",
        1,
    );
    assert_ne!(held, yml);
    dir.write_file("rollout.yml", &held);

    let result = dir.import(&["--env", "production"], &production_router());
    ok(&result);
    let after = dir.yml().unwrap();
    assert_eq!(after.matches("visibility").count(), 1, "{after}");
    assert_eq!(
        project_of(&dir).sections["experience"]["visibility"],
        json!("private")
    );

    let plan = dir.run("plan", &["--env", "production"], &production_router());
    assert_eq!(plan.code, 1, "{}", plan.out);
    assert!(
        plan.err.contains("error: experience.visibility: rollout cannot write this property: it is read-only (Roblox only reports it, or is known to refuse a write to it); remove it from the project. Roblox accepts a write of visibility and does not apply it"),
        "{}",
        plan.err
    );
}

/// An environment whose overrides leave `experience:` with nothing under it has no experience in
/// its project. Import warns about it as plan does, and then describes that environment's
/// experience as it would any section the environment lacks: in its overrides, so the key is no
/// longer empty and the next plan has nothing to warn about.
#[test]
fn an_import_warns_of_an_emptied_section_and_writes_the_environments_own_values_over_it() {
    const WARNING: &str = "warning: environments.staging.overrides.experience is null or has nothing under it. That takes the whole `experience` section out of staging, as if the project had none. If that is not meant, remove the line.\n";
    let dir = with_production();
    let yml = dir.yml().unwrap();
    let emptied = yml.replacen(
        "environments:\n",
        "environments:\n  staging:\n    universe: 200\n    overrides:\n      experience:\n",
        1,
    );
    assert_ne!(emptied, yml);
    dir.write_file("rollout.yml", &emptied);
    assert_eq!(overrides_of(&dir, "staging"), json!({"experience": null}));
    let staging = || {
        scenario_with(
            "200",
            false,
            &[
                pass(655, "VIP", 499, Some(123)),
                pass(656, "Gold", 999, None),
            ],
        )
    };

    let result = dir.import(&["--env", "staging"], &staging());
    ok(&result);
    assert_eq!(result.err.matches(WARNING).count(), 1, "{}", result.err);
    let overrides = overrides_of(&dir, "staging");
    assert_eq!(overrides["experience"]["voiceChat"], json!(false));
    assert!(overrides["experience"].get("visibility").is_none());

    let plan = dir.run("plan", &["--env", "staging"], &staging());
    assert_eq!(plan.code, 0, "{}{}", plan.out, plan.err);
    assert!(!plan.err.contains("warning: "), "{}", plan.err);
    assert!(plan.out.contains(NOTHING), "{}", plan.out);
}

/// An `overrides:` with nothing under it is no overrides, and it is what the upgrade to 0.11.0 can
/// leave. Import writes the environment's own values under the key that is there.
#[test]
fn an_import_into_an_overrides_key_with_nothing_under_it_writes_the_environments_own_values() {
    let dir = with_production();
    let yml = dir.yml().unwrap();
    let bare = yml.replacen(
        "environments:
",
        "environments:
  staging:
    universe: 200
    overrides:
",
        1,
    );
    assert_ne!(bare, yml);
    dir.write_file("rollout.yml", &bare);
    assert!(
        project_of(&dir)
            .environment("staging")
            .unwrap()
            .overrides
            .is_none()
    );
    // Staging's VIP pass costs 599 where production's costs 499.
    let staging = || {
        scenario_with(
            "200",
            false,
            &[
                pass(655, "VIP", 599, Some(123)),
                pass(656, "Gold", 999, None),
            ],
        )
    };

    let result = dir.import(&["--env", "staging"], &staging());
    ok(&result);
    // Nothing is taken away, so nothing is said of the overrides (the reads have warnings of their own).
    assert!(!result.err.contains("nothing under it"), "{}", result.err);
    // The file still loads, and the overrides hold what staging has of its own.
    assert_eq!(
        overrides_of(&dir, "staging"),
        json!({"passes": {"vip": {"price": 599}}})
    );
    assert_eq!(
        dir.yml()
            .unwrap()
            .matches(
                "    overrides:
"
            )
            .count(),
        1
    );

    let plan = dir.run("plan", &["--env", "staging"], &staging());
    assert_eq!(plan.code, 0, "{}{}", plan.out, plan.err);
    assert!(plan.out.contains(NOTHING), "{}", plan.out);
    assert!(plan_text(&dir, "production", &production_router()).contains(NOTHING));
}

/// The import of a second environment goes another way through the command than the first: its
/// errors name the overrides too, and it writes nothing.
#[test]
fn an_import_of_a_second_environment_names_its_overrides_in_an_error_about_a_value_they_set() {
    let dir = with_production();
    let yml = dir.yml().unwrap();
    let bad = yml.replacen(
        "environments:
",
        "environments:
  staging:
    universe: 200
    overrides:
      observe: 5
",
        1,
    );
    assert_ne!(bad, yml);
    dir.write_file("rollout.yml", &bad);
    let staging = scenario_with("200", false, &[pass(655, "VIP", 499, Some(123))]);
    let result = dir.import(&["--env", "staging"], &staging);
    assert_eq!(result.code, 1, "{}", result.out);
    assert_eq!(
        result.err,
        format!(
            "state: local ({})
error: observe (under environments.staging.overrides): expected a list of section names, such as `[videoThumbnails]`
",
            dir.state_dir("staging").display()
        )
    );
    assert_eq!(dir.yml().unwrap(), bad);
}

#[test]
fn import_names_the_overrides_in_an_error_about_a_value_they_set_as_plan_does() {
    let dir = Dir::with_yml(
        "environments:\n  production:\n    universe: 100\n    overrides:\n      observe: 5\nstate: local\n",
    );
    let result = dir.import(
        &["--env", "production", "--universe", "100"],
        &production_router(),
    );
    assert_eq!(result.code, 1, "{}", result.out);
    assert_eq!(
        result.err,
        format!(
            "state: local ({})
error: observe (under environments.production.overrides): expected a list of section names, such as `[videoThumbnails]`
",
            dir.state_dir("production").display()
        )
    );
}
