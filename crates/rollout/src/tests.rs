#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use clap::Parser;
use rbx_web::http::testing::{FakeClock, FakeTransport};
use rbx_web::http::{Body, HttpRequest};
use rbx_web::spec::Spec;
use serde_json::{Value, json};

use super::*;
use rbx_web_cli::api::parse_param;

const KEY: &str = "sk-test-key-123456";
const COOKIE: &str = "_|WARNING:-DO-NOT-SHARE|_cookievalue987";

const UNIVERSE: &str = "GET apis/cloud/v2/universes/{universeId}";
const KEY_PATCH: &str = "PATCH apis/ads-management/v1/campaigns/{id}";
const COOKIE_ONLY: &str = "GET accountinformation/v1/users/{userId}/promotion-channels";
const PUBLIC: &str = "GET badges/v1/badges/metadata";

/// The library's record of the snapshot, whose document `the_pin_is_the_checksum_of_the_document`
/// checks it against there.
const PIN_FILE: &str = rbx_web::PIN;

struct Outcome {
    code: i32,
    out: Vec<u8>,
    err: String,
    transport: FakeTransport,
}

impl Outcome {
    fn out(&self) -> String {
        String::from_utf8_lossy(&self.out).into_owned()
    }
    fn requests(&self) -> Vec<HttpRequest> {
        self.transport.requests()
    }
}

fn lookup(name: &str) -> Option<String> {
    match name {
        "ROLLOUT_API_KEY" => Some(KEY.to_owned()),
        "ROBLOSECURITY" => Some(COOKIE.to_owned()),
        _ => None,
    }
}

fn no_credentials(_: &str) -> Option<String> {
    None
}

fn exec(args: &[&str], transport: FakeTransport) -> Outcome {
    exec_with(args, transport, &lookup)
}

fn exec_with(
    args: &[&str],
    transport: FakeTransport,
    env: &dyn Fn(&str) -> Option<String>,
) -> Outcome {
    exec_with_patches(args, transport, env, None)
}

fn exec_with_patches(
    args: &[&str],
    transport: FakeTransport,
    env: &dyn Fn(&str) -> Option<String>,
    patches: Option<&std::path::Path>,
) -> Outcome {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let mut out = Vec::new();
    let mut err = Vec::new();
    let argv = std::iter::once("rollout")
        .chain(args.iter().copied())
        .map(str::to_owned);
    let code = runtime.block_on(run_with_patches(
        argv,
        env,
        transport.clone(),
        FakeClock::new(),
        &mut out,
        &mut err,
        patches,
    ));
    Outcome {
        code,
        out,
        err: String::from_utf8_lossy(&err).into_owned(),
        transport,
    }
}

fn run_plain(args: &[&str]) -> Outcome {
    exec(args, FakeTransport::new())
}

fn header<'a>(request: &'a HttpRequest, name: &str) -> Option<&'a str> {
    request
        .headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}

fn scratch(name: &str) -> std::path::PathBuf {
    let dir =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/w-spec/test-scratch");
    std::fs::create_dir_all(&dir).unwrap();
    dir.join(name)
}

// ------------------------------------------------------ parameters

#[test]
fn param_values_are_typed() {
    let value = |text: &str| parse_param(text).unwrap().1;
    assert_eq!(value("a=123"), json!(123));
    assert_eq!(value("a=1.5"), json!(1.5));
    assert_eq!(value("a=true"), json!(true));
    assert_eq!(value("a=null"), Value::Null);
    assert_eq!(value("a=[1,2]"), json!([1, 2]));
    assert_eq!(value("a={\"x\":1}"), json!({"x": 1}));
    assert_eq!(value("a=\"123\""), json!("123"));
    assert_eq!(value("a=a b"), json!("a b"));
    assert_eq!(value("a=x=y"), json!("x=y"));
    assert_eq!(value("a="), json!(""));
    assert_eq!(parse_param("universeId=123").unwrap().0, "universeId");
}

#[test]
fn param_without_equals_is_an_error() {
    assert!(parse_param("novalue").is_err());
    assert!(parse_param("=5").is_err());
    let result = run_plain(&["api", "call", UNIVERSE, "-p", "novalue"]);
    assert_eq!(result.code, 64);
}

// ------------------------------------------------------------ list

fn lines(text: &str) -> Vec<&str> {
    text.lines().collect()
}

/// How many operations the pinned document holds, which is how many `rollout api list` prints:
/// the built-in overlays change what an operation accepts and never how many there are. The
/// tests below count from the document and not from a figure, so they hold for whichever
/// snapshot is pinned.
fn document_operations() -> usize {
    let total = Spec::embedded().unwrap().len();
    assert!(total > 0);
    total
}

#[test]
fn list_prints_every_operation() {
    let total = document_operations();
    let result = run_plain(&["api", "list"]);
    assert_eq!(result.code, 0);
    assert_eq!(lines(&result.out()).len(), total);
    assert_eq!(result.err.trim(), format!("{total} operations"));
    let first = lines(&result.out())[0].to_owned();
    assert!(first.starts_with("key "), "{first}");
}

#[test]
fn list_auth_filters_add_up() {
    let count = |auth: &str| {
        let result = run_plain(&["api", "list", "--auth", auth]);
        assert_eq!(result.code, 0);
        let n = lines(&result.out()).len();
        assert!(
            lines(&result.out()).iter().all(|l| l.starts_with(auth)),
            "{auth}"
        );
        n
    };
    let (key, cookie, public) = (count("key"), count("cookie"), count("public"));
    assert!(key > 0 && cookie > 0 && public > 0);
    // Every operation has exactly one best auth, so the three lists partition the whole one.
    assert_eq!(key + cookie + public, document_operations());
    // Each list holds what the rule says, counted from the spec the command loads and not from a
    // figure: `key` if any transport accepts an API key, else `public` if any transport is
    // public, else `cookie`.
    let loaded = rollout_web::load_spec(None).unwrap().spec;
    let accepts_key = |op: &rbx_web::spec::Operation| op.transports.iter().any(|t| t.auth.api_key);
    let is_public =
        |op: &rbx_web::spec::Operation| op.transports.iter().any(|t| t.auth.is_public());
    assert_eq!(
        key,
        loaded.operations().filter(|op| accepts_key(op)).count()
    );
    assert_eq!(
        public,
        loaded
            .operations()
            .filter(|op| !accepts_key(op) && is_public(op))
            .count()
    );
}

#[test]
fn list_filter_matches_text() {
    let result = run_plain(&["api", "list", "--filter", "BADGES"]);
    assert_eq!(result.code, 0);
    let found = lines(&result.out()).len();
    assert!(found > 0 && found < document_operations());
    assert!(result.err.starts_with(&format!("{found} operations")));
    assert!(
        lines(&result.out())
            .iter()
            .any(|l| l.contains("badges/v1/badges/{badgeId}"))
    );
    let none = run_plain(&["api", "list", "--filter", "zzzz-no-such-thing"]);
    assert_eq!(none.out().len(), 0);
    assert_eq!(none.err.trim(), "0 operations");
}

#[test]
fn list_json_is_an_array_of_all_operations() {
    let result = run_plain(&["api", "list", "--json"]);
    let items: Vec<Value> = serde_json::from_str(&result.out()).unwrap();
    assert_eq!(items.len(), document_operations());
    for key in [
        "id",
        "auth",
        "stability",
        "summary",
        "alias",
        "tags",
        "deprecated",
    ] {
        assert!(items[0].get(key).is_some(), "missing {key}");
    }
}

// -------------------------------------------------------- describe

#[test]
fn describe_shows_alias_parameter_and_auth() {
    let result = run_plain(&["api", "describe", UNIVERSE]);
    assert_eq!(result.code, 0);
    let text = result.out();
    assert!(text.contains("Cloud_GetUniverse"));
    assert!(text.contains("universeId (path, required)"));
    assert!(text.contains("api key"));
    assert!(text.contains("https://apis.roblox.com/cloud/v2/universes/{universeId}"));
    assert!(text.contains("rate limit:"));
}

#[test]
fn describe_by_alias_and_lowercase_id() {
    for name in [
        "Cloud_GetUniverse",
        "get apis/cloud/v2/universes/{universeid}",
    ] {
        let result = run_plain(&["api", "describe", name]);
        assert_eq!(result.code, 0, "{name}: {}", result.err);
        assert!(result.out().starts_with(&format!("id:         {UNIVERSE}")));
    }
}

#[test]
fn describe_twin_shows_two_transports() {
    let spec = Spec::embedded().unwrap();
    let twin = spec
        .operations()
        .find(|op| op.transports.len() >= 2)
        .unwrap();
    let result = run_plain(&["api", "describe", &twin.id]);
    assert_eq!(result.code, 0);
    assert!(result.out().contains("transport 1:"));
    assert!(result.out().contains("transport 2:"));
    let json_result = run_plain(&["api", "describe", &twin.id, "--json"]);
    let value: Value = serde_json::from_str(&json_result.out()).unwrap();
    assert_eq!(
        value["transports"].as_array().unwrap().len(),
        twin.transports.len()
    );
}

#[test]
fn describe_unknown_operation_suggests() {
    let result = run_plain(&["api", "describe", "frobnicate/badges"]);
    assert_eq!(result.code, 1);
    assert!(result.err.contains("error: unknown operation"));
    let suggestions: Vec<&str> = result.err.lines().filter(|l| l.starts_with("  ")).collect();
    assert!(!suggestions.is_empty() && suggestions.len() <= 5);
    assert_eq!(result.out().len(), 0);
}

// ------------------------------------------------------------ call

#[test]
fn call_pretty_prints_json() {
    let transport = FakeTransport::new();
    transport.push_json(200, json!({"id": 5, "name": "x"}));
    let result = exec(&["api", "call", UNIVERSE, "-p", "universeId=5"], transport);
    assert_eq!(result.code, 0, "{}", result.err);
    assert_eq!(result.out(), "{\n  \"id\": 5,\n  \"name\": \"x\"\n}\n");
    let requests = result.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(
        requests[0].url,
        "https://apis.roblox.com/cloud/v2/universes/5"
    );
    assert_eq!(header(&requests[0], "x-api-key"), Some(KEY));
}

#[test]
fn call_prints_warnings_after_output() {
    let transport = FakeTransport::new();
    transport.push_json(200, json!({}));
    let result = exec(
        &[
            "api",
            "call",
            UNIVERSE,
            "-p",
            "universeId=5",
            "-p",
            "bogus=1",
        ],
        transport,
    );
    assert_eq!(result.code, 0);
    assert!(result.err.contains("warning: "), "{}", result.err);
    assert!(result.err.contains("bogus"));
}

#[test]
fn call_http_error_exits_1() {
    let transport = FakeTransport::new();
    transport.push_json(404, json!({"message": "Universe not found"}));
    let result = exec(&["api", "call", UNIVERSE, "-p", "universeId=5"], transport);
    assert_eq!(result.code, 1);
    assert!(result.err.starts_with("error: "), "{}", result.err);
    assert!(result.err.contains("404"));
    assert!(result.err.contains("Universe not found"));
    assert_eq!(result.out().len(), 0);
}

#[test]
fn call_missing_path_parameter_exits_1() {
    let result = run_plain(&["api", "call", UNIVERSE]);
    assert_eq!(result.code, 1);
    assert!(result.err.contains("universeId"), "{}", result.err);
    assert!(result.requests().is_empty());
}

#[test]
fn call_unknown_operation_exits_1() {
    let result = run_plain(&["api", "call", "no such operation"]);
    assert_eq!(result.code, 1);
    assert!(result.err.contains("unknown operation"));
}

#[test]
fn call_anonymous_sends_no_credential() {
    let transport = FakeTransport::new();
    transport.push_json(200, json!({}));
    let result = exec(&["api", "call", PUBLIC, "--anonymous"], transport);
    assert_eq!(result.code, 0, "{}", result.err);
    let requests = result.requests();
    assert!(header(&requests[0], "x-api-key").is_none());
    assert!(header(&requests[0], "cookie").is_none());
}

#[test]
fn call_key_only_refuses_cookie_operation() {
    let result = exec_with(
        &["api", "call", COOKIE_ONLY, "-p", "userId=1", "--key-only"],
        FakeTransport::new(),
        &|name| (name == "ROBLOSECURITY").then(|| COOKIE.to_owned()),
    );
    assert_eq!(result.code, 1);
    assert!(result.err.contains("key-only"), "{}", result.err);
    assert!(result.requests().is_empty());
}

#[test]
fn call_inline_body_is_sent_as_json() {
    let transport = FakeTransport::new();
    transport.push_json(200, json!({}));
    let result = exec(
        &[
            "api",
            "call",
            KEY_PATCH,
            "-p",
            "id=7",
            "--body",
            "{\"name\":\"n\"}",
        ],
        transport,
    );
    assert_eq!(result.code, 0, "{}", result.err);
    assert_eq!(
        result.requests()[0].body,
        Some(Body::Json(json!({"name": "n"})))
    );
}

#[test]
fn call_body_file_json_and_binary() {
    let json_path = scratch("body.json");
    std::fs::write(&json_path, "{\"a\": [1]}").unwrap();
    let transport = FakeTransport::new();
    transport.push_json(200, json!({}));
    let result = exec(
        &[
            "api",
            "call",
            KEY_PATCH,
            "-p",
            "id=7",
            "--body-file",
            json_path.to_str().unwrap(),
        ],
        transport,
    );
    assert_eq!(result.code, 0, "{}", result.err);
    assert_eq!(
        result.requests()[0].body,
        Some(Body::Json(json!({"a": [1]})))
    );

    let bin_path = scratch("body.bin");
    std::fs::write(&bin_path, [0u8, 159, 146, 150]).unwrap();
    for (extra, expected) in [
        (vec![], "application/octet-stream"),
        (vec!["--content-type", "image/png"], "image/png"),
    ] {
        let transport = FakeTransport::new();
        transport.push_json(200, json!({}));
        let mut args = vec![
            "api",
            "call",
            KEY_PATCH,
            "-p",
            "id=7",
            "--body-file",
            bin_path.to_str().unwrap(),
        ];
        args.extend(extra);
        let result = exec(&args, transport);
        assert_eq!(result.code, 0, "{}", result.err);
        assert_eq!(
            result.requests()[0].body,
            Some(Body::Bytes {
                content_type: expected.to_owned(),
                data: vec![0, 159, 146, 150],
            })
        );
    }
}

#[test]
fn call_missing_body_file_exits_1() {
    let path = scratch("does-not-exist.json");
    let _ = std::fs::remove_file(&path);
    let result = run_plain(&[
        "api",
        "call",
        KEY_PATCH,
        "-p",
        "id=7",
        "--body-file",
        path.to_str().unwrap(),
    ]);
    assert_eq!(result.code, 1);
    assert!(result.err.contains("cannot read body file"));
}

#[test]
fn call_output_writes_the_file() {
    let path = scratch("response.json");
    let _ = std::fs::remove_file(&path);
    let transport = FakeTransport::new();
    transport.push_json(200, json!({"ok": true}));
    let result = exec(
        &[
            "api",
            "call",
            UNIVERSE,
            "-p",
            "universeId=5",
            "--output",
            path.to_str().unwrap(),
        ],
        transport,
    );
    assert_eq!(result.code, 0, "{}", result.err);
    assert_eq!(result.out().len(), 0);
    let written: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(written, json!({"ok": true}));
}

#[test]
fn call_binary_response_without_output_prints_a_note() {
    let transport = FakeTransport::new();
    transport.push_response(
        200,
        vec![("content-type".to_owned(), "image/png".to_owned())],
        vec![0u8, 159, 146, 150, 255],
    );
    let result = exec(&["api", "call", UNIVERSE, "-p", "universeId=5"], transport);
    assert_eq!(result.code, 0);
    assert!(result.out.is_empty());
    assert!(result.err.contains("5 bytes"), "{}", result.err);
    assert!(result.err.contains("--output"));
}

#[test]
fn call_text_response_is_written_raw() {
    let transport = FakeTransport::new();
    transport.push_response(
        200,
        vec![("content-type".to_owned(), "text/plain".to_owned())],
        "hello",
    );
    let result = exec(&["api", "call", UNIVERSE, "-p", "universeId=5"], transport);
    assert_eq!(result.out(), "hello");
}

// --------------------------------------------------------- dry run

#[test]
fn dry_run_redacts_and_sends_nothing() {
    let transport = FakeTransport::new();
    let result = exec(
        &[
            "api",
            "call",
            KEY_PATCH,
            "-p",
            "id=7",
            "--body",
            "{\"a\":1}",
            "--dry-run",
        ],
        transport,
    );
    assert_eq!(result.code, 0, "{}", result.err);
    let text = result.out();
    assert!(text.starts_with("PATCH https://apis.roblox.com/"), "{text}");
    assert!(text.contains("x-api-key: [redacted]"));
    assert!(text.contains("credential: API key"));
    assert!(text.contains("\"a\": 1"));
    assert!(result.requests().is_empty());
    for stream in [text.as_str(), result.err.as_str()] {
        assert!(!stream.contains(KEY));
        assert!(!stream.contains(COOKIE));
    }
}

#[test]
fn dry_run_redacts_the_cookie() {
    let result = exec(
        &["api", "call", COOKIE_ONLY, "-p", "userId=1", "--dry-run"],
        FakeTransport::new(),
    );
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(result.out().contains("cookie: [redacted]"));
    assert!(result.out().contains("credential: cookie"));
    assert!(!result.out().contains("cookievalue987"));
    assert!(result.requests().is_empty());
}

#[test]
fn dry_run_without_credentials_still_works_for_public_operations() {
    let result = exec_with(
        &["api", "call", PUBLIC, "--dry-run"],
        FakeTransport::new(),
        &no_credentials,
    );
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(result.out().contains("credential: none"));
}

// ------------------------------------------------------- version, clap

#[test]
fn version_names_the_package_and_spec() {
    let result = run_plain(&["--version"]);
    assert_eq!(result.code, 0);
    assert!(result.out().contains(env!("CARGO_PKG_VERSION")));
    // The commit is whatever the library's `pin.json` records, shortened to its first ten characters.
    let pin: Value = serde_json::from_str(PIN_FILE).unwrap();
    let short: String = pin["commit"].as_str().unwrap().chars().take(10).collect();
    assert!(short.len() >= 7 && short.bytes().all(|byte| byte.is_ascii_hexdigit()));
    assert!(result.out().contains(&short));
    assert!(
        result
            .out()
            .contains(&format!("spec: Roblox/creator-docs {short} (CC-BY-4.0"))
    );
}

#[test]
fn unreadable_pin_prints_unknown() {
    assert_eq!(spec_line("not json"), "unknown");
    assert_eq!(spec_line("{}"), "unknown");
}

#[test]
fn body_and_body_file_conflict() {
    let result = run_plain(&[
        "api",
        "call",
        KEY_PATCH,
        "--body",
        "{}",
        "--body-file",
        "x.json",
    ]);
    assert_eq!(result.code, 64);
    assert!(result.err.contains("cannot be used with"), "{}", result.err);
}

#[test]
fn an_unknown_flag_exits_64_for_every_command_and_help_exits_0() {
    // Exit 2 belongs to `plan --detailed-exitcode` alone, so a mistyped flag must not use it.
    assert_eq!(EXIT_USAGE, 64);
    let commands: [&[&str]; 11] = [
        &["plan"],
        &["apply"],
        &["import"],
        &["doctor"],
        &["check"],
        &["state"],
        &["outputs"],
        &["patch", "check"],
        &["init"],
        &["spec"],
        &["api", "list"],
    ];
    for command in commands {
        let mut args: Vec<&str> = Vec::new();
        args.extend_from_slice(command);
        args.push("--no-such-flag");
        let result = exec(&args, FakeTransport::new());
        assert_eq!(result.code, 64, "{command:?}: {}", result.err);
        assert!(result.requests().is_empty(), "{command:?}");
    }
    for command in [&["plan"][..], &["state"][..], &[][..]] {
        let mut args: Vec<&str> = Vec::new();
        args.extend_from_slice(command);
        args.push("--help");
        let result = exec(&args, FakeTransport::new());
        assert_eq!(result.code, 0, "{command:?}: {}", result.err);
    }
}

#[test]
fn invalid_inline_body_is_a_usage_error() {
    let result = run_plain(&["api", "call", KEY_PATCH, "--body", "{nope"]);
    assert_eq!(result.code, 64);
}

#[test]
fn api_without_subcommand_prints_help() {
    let result = run_plain(&["api"]);
    let shown = format!("{}{}", result.out(), result.err);
    assert!(shown.contains("list"), "{shown}");
    assert!(shown.contains("describe"));
    assert!(shown.contains("call"));
}

#[test]
fn cli_definition_is_valid() {
    use clap::CommandFactory;
    Cli::command().debug_assert();
    assert!(Cli::try_parse_from(["rollout", "api", "list"]).is_ok());
    assert!(Cli::try_parse_from(["rollout", "patch", "check"]).is_ok());
    assert!(Cli::try_parse_from(["rollout", "patch", "new"]).is_err());
}

// --------------------------------------------------------- overlays

const PATCHED_READS: &[&str] = &[
    "GET badges/v1/badges/{badgeId}",
    "GET badges/v1/universes/{universeId}/badges",
    "GET games/v2/games/{universeId}/media",
    "GET thumbnails/v1/games/icons",
    "GET thumbnails/v1/games/multiget/thumbnails",
    "GET thumbnails/v1/developer-products/icons",
    "GET badges/v1/badges/metadata",
    "GET badges/v1/universes/{universeId}/free-badges-quota",
];

struct PatchDirectory(std::path::PathBuf);

impl PatchDirectory {
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = scratch(&format!(
            "patches-{}-{stamp}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn write(&self, name: &str, text: &str) {
        std::fs::write(self.0.join(name), text).unwrap();
    }

    fn run(&self, args: &[&str]) -> Outcome {
        exec_with_patches(args, FakeTransport::new(), &no_credentials, Some(&self.0))
    }
}

impl Drop for PatchDirectory {
    fn drop(&mut self) {
        let base = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/w-spec/test-scratch");
        if self.0.starts_with(base) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

#[test]
fn list_public_contains_every_builtin_correction() {
    let result = run_plain(&["api", "list", "--auth", "public", "--json"]);
    assert_eq!(result.code, 0, "{}", result.err);
    let operations: Vec<Value> = serde_json::from_str(&result.out()).unwrap();
    for id in PATCHED_READS {
        assert!(
            operations.iter().any(|operation| operation["id"] == *id),
            "{id}"
        );
    }
    let before = Spec::embedded().unwrap();
    let previous_count = before
        .operations()
        .filter(|operation| {
            !operation
                .transports
                .iter()
                .any(|transport| transport.auth.api_key)
                && operation
                    .transports
                    .iter()
                    .any(|transport| transport.auth.is_public())
        })
        .count();
    // The document's own public operations, and the reads the built-in patches add to them. If
    // Roblox made one of those public itself, the patches would add one fewer and this fails.
    assert_eq!(operations.len(), previous_count + PATCHED_READS.len());
}

#[test]
fn describe_names_builtin_overlay_for_ids_and_alias_style_lookup() {
    for id in [PATCHED_READS[0].to_owned(), PATCHED_READS[0].to_lowercase()] {
        let result = run_plain(&["api", "describe", &id]);
        assert_eq!(result.code, 0, "{}", result.err);
        assert!(result.out().contains("patched by: public-reads (built-in)"));
        assert!(result.out().contains("auth:         public"));
        assert!(!result.out().contains("undocumented: yes"));
    }
    let result = run_plain(&["api", "describe", PATCHED_READS[0], "--json"]);
    let value: Value = serde_json::from_str(&result.out()).unwrap();
    assert_eq!(
        value["patched_by"],
        json!([{"name": "public-reads", "origin": "built-in"}])
    );
    assert_eq!(value["undocumented"], false);
    let unchanged = run_plain(&["api", "describe", UNIVERSE]);
    assert!(!unchanged.out().contains("patched by:"));
}

#[test]
fn patch_check_lists_builtin_origin_reason_and_active_status() {
    let result = run_plain(&["patch", "check"]);
    assert_eq!(result.code, 0, "{}", result.err);
    for name in [
        "analytics-alert-create-required",
        "asset-create-required",
        "event-create-required",
        "legacy-settings-text",
        "localization-reads-cookie",
        "localization-scope-not-offered",
    ] {
        assert!(
            result
                .out()
                .contains(&format!("{name} (built-in): active - "))
        );
    }
    assert_eq!(
        result.out().lines().count(),
        rollout_web::builtin().unwrap().len()
    );
    // Built-in overlays are listed in file-name order.
    let first = rollout_web::builtin().unwrap()[0].name.clone();
    assert!(
        result
            .out()
            .starts_with(&format!("{first} (built-in): active - "))
    );
    assert!(
        result
            .out()
            .contains("place-list-items (built-in): active - ")
    );
    assert!(result.out().contains(
        "
public-reads (built-in): active - "
    ));
    assert!(
        result
            .out()
            .contains("answered 200 to requests with no credentials")
    );
    assert!(!result.out().contains("stale"));
    assert!(result.requests().is_empty());
}

#[test]
fn localization_reads_use_cookie_even_when_a_key_is_available() {
    for id in [
        "GET gameinternationalization/v1/name-description/games/{gameId}",
        "GET gameinternationalization/v1/source-language/games/{gameId}",
    ] {
        for key_available in [false, true] {
            let transport = FakeTransport::new();
            transport.push_json(200, json!({}));
            let result =
                exec_with(
                    &["api", "call", id, "-p", "gameId=5"],
                    transport,
                    &|name| match name {
                        "ROLLOUT_API_KEY" if key_available => Some(KEY.to_owned()),
                        "ROBLOSECURITY" => Some(COOKIE.to_owned()),
                        _ => None,
                    },
                );
            assert_eq!(result.code, 0, "{id}: {}", result.err);
            let requests = result.requests();
            assert_eq!(requests.len(), 1);
            assert_eq!(header(&requests[0], "x-api-key"), None);
            let expected_cookie = format!(".ROBLOSECURITY={COOKIE}");
            assert_eq!(
                header(&requests[0], "cookie"),
                Some(expected_cookie.as_str())
            );
        }
    }
}

#[test]
fn patch_check_returns_one_for_stale_project_patch_and_zero_for_resources_only() {
    let directory = PatchDirectory::new();
    directory.write("resources.yaml", "rollout-patch: {reason: Correct the read binding}\nresources:\n  badge: {properties: {enabled: {read: 'main:/isEnabled'}}}");
    let active = directory.run(&["patch", "check"]);
    assert_eq!(active.code, 0, "{}", active.err);
    assert!(
        active
            .out()
            .contains("resources (project): active - Correct the read binding")
    );
    directory.write("stale.yml", "rollout-patch: {reason: Already public}\noperations:\n  'GET badges/v1/badges/{badgeId}': {security: []}");
    let stale = directory.run(&["patch", "check"]);
    assert_eq!(stale.code, 1, "{}", stale.err);
    assert!(
        stale
            .out()
            .contains("stale (project): stale - Already public")
    );
    assert!(stale.out().contains("public-reads (built-in): active"));
    assert!(stale.out().contains("resources (project): active"));
}

#[test]
fn describe_shows_project_provenance_and_undocumented_marker() {
    let directory = PatchDirectory::new();
    directory.write("custom.yml", "rollout-patch: {reason: Local correction}\noperations:\n  'GET badges/v1/badges/{badgeId}': {summary: Local summary}\nspec:\n  paths:\n    /v1/rollout-example:\n      get:\n        operationId: RolloutExample\n        servers: [{url: https://badges.roblox.com}]\n        security: []\n        x-rollout-source: undocumented");
    let result = directory.run(&["api", "describe", "RolloutExample"]);
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(result.out().contains("patched by: custom (project)"));
    assert!(result.out().contains("undocumented: yes"));
    let result = directory.run(&["api", "describe", PATCHED_READS[0]]);
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(
        result
            .out()
            .contains("patched by: public-reads (built-in), custom (project)")
    );
    assert!(result.out().contains("Local summary"));
    let result = directory.run(&["api", "describe", "RolloutExample", "--json"]);
    let value: Value = serde_json::from_str(&result.out()).unwrap();
    assert_eq!(value["undocumented"], true);
    assert_eq!(
        value["patched_by"],
        json!([{"name": "custom", "origin": "project"}])
    );
    let result = directory.run(&["api", "list", "--auth", "public"]);
    assert!(result.out().contains("GET badges/v1/rollout-example"));
}

#[test]
fn patched_public_call_dry_run_needs_no_credentials() {
    let result = exec_with(
        &[
            "api",
            "call",
            PATCHED_READS[0],
            "-p",
            "badgeId=1",
            "--dry-run",
        ],
        FakeTransport::new(),
        &no_credentials,
    );
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(result.out().contains("credential: none"));
    assert!(result.requests().is_empty());
}

#[test]
fn broken_project_overlay_fails_commands_before_output_or_requests_and_names_file() {
    let directory = PatchDirectory::new();
    for text in [
        "[",
        "rollout-patch: {reason: broken, unknown: true}\nspec: {}",
        "rollout-patch: {reason: broken}\noperations:\n  'GET badges/v1/missing-operation': {}",
    ] {
        directory.write("broken-overlay.yaml", text);
        for args in [
            vec!["api", "list"],
            vec!["api", "describe", PATCHED_READS[0]],
            vec!["api", "call", UNIVERSE, "--dry-run"],
            vec!["patch", "check"],
            vec!["--version"],
        ] {
            let result = directory.run(&args);
            assert_eq!(result.code, 1, "{args:?}: {}", result.err);
            assert!(result.err.contains("broken-overlay.yaml"), "{}", result.err);
            assert!(result.out.is_empty());
            assert!(result.requests().is_empty());
        }
    }
}

// ---- a warning that is about a resource and no field

#[test]
fn a_warning_that_names_no_field_prints_without_an_empty_property() {
    let mut warnings = rbx_web::lenient::Warnings::new();
    warnings.push(rbx_web::lenient::Warning {
        context: "experiments.expB".to_owned(),
        pointer: String::new(),
        expected: "the resource to be there to remove".to_owned(),
        found: "it was already gone (Roblox's read of it answered 404)".to_owned(),
    });
    warnings.push(rbx_web::lenient::Warning {
        context: "GET badges/v1/badges/{badgeId}".to_owned(),
        pointer: "/enabled".to_owned(),
        expected: "boolean".to_owned(),
        found: "missing".to_owned(),
    });
    let mut err: Vec<u8> = Vec::new();
    rbx_web_cli::api::print_warnings(&warnings, &mut err);
    let text = String::from_utf8(err).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(
        lines,
        [
            "warning: experiments.expB: expected the resource to be there to remove, found it was already gone (Roblox's read of it answered 404)",
            "warning: GET badges/v1/badges/{badgeId}: /enabled: expected boolean, found missing",
        ]
    );
}
