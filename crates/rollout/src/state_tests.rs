#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};

use clap::Parser;
use rbx_web::http::HttpRequest;
use rbx_web::http::testing::{FakeClock, FakeTransport};
use rollout_state::{FileBinding, FileStore, LockRecord, State, StateStore};
use serde_json::{Value, json};

use super::{Cli, Command, run_with_patches, state};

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

/// 2026-12-01T10:00:00Z in Unix seconds.
const DEC_2026: u64 = 1_796_119_200;
/// 2100-01-01T00:00:00Z in Unix seconds.
const FAR_FUTURE: u64 = 4_102_444_800;

struct Outcome {
    code: i32,
    out: String,
    err: String,
    transport: FakeTransport,
}

impl Outcome {
    /// What was written to stderr, without the line that says where state is kept.
    fn problems(&self) -> String {
        self.err
            .lines()
            .filter(|line| !line.starts_with("state: "))
            .map(|line| format!("{line}\n"))
            .collect()
    }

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
                "state-{}-{stamp}-{}",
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

    fn store(&self, environment: &str) -> FileStore {
        FileStore::new(self.state_dir(environment))
    }

    fn write_three_revisions(&self, environment: &str) -> Vec<String> {
        let store = self.store(environment);
        let rt = runtime();
        let mut state = State::new();
        state.serial = 4;

        state.bind("passes.vip", "111");
        state.stamp("rollout 0.1.0", "2026-11-29T09:15:00Z");
        let v5 = rt.block_on(store.write(&state, None)).unwrap();

        state.bind("passes.vip", "222");
        state.stamp("rollout 0.1.0", "2026-11-30T18:22:10Z");
        let v6 = rt.block_on(store.write(&state, Some(&v5))).unwrap();

        state.bind("passes.vip", "333");
        state.stamp("rollout 0.1.0", "2026-12-01T10:00:00Z");
        let v7 = rt.block_on(store.write(&state, Some(&v6))).unwrap();

        vec![v5, v6, v7]
    }

    fn state(&self, subcommand: &str, args: &[&str]) -> Outcome {
        let dir = self.0.to_str().unwrap();
        let mut argv = vec!["rollout", "state", subcommand, "--project", dir];
        argv.extend_from_slice(args);
        run_cli(&argv)
    }

    fn state_at(&self, subcommand: &str, args: &[&str], now: u64) -> Outcome {
        let dir = self.0.to_str().unwrap();
        let mut argv = vec!["rollout", "state", subcommand, "--project", dir];
        argv.extend_from_slice(args);
        let cli = Cli::try_parse_from(argv).unwrap();
        let Some(Command::State(state_args)) = cli.command else {
            panic!("expected state subcommand");
        };
        let mut out = Vec::new();
        let mut err = Vec::new();
        let code = runtime().block_on(state::run_at(
            state_args,
            now,
            &no_credentials,
            FakeTransport::new(),
            FakeClock::new(),
            &mut out,
            &mut err,
        ));
        Outcome {
            code,
            out: String::from_utf8_lossy(&out).into_owned(),
            err: String::from_utf8_lossy(&err).into_owned(),
            transport: FakeTransport::new(),
        }
    }

    fn plan(&self, args: &[&str]) -> Outcome {
        let dir = self.0.to_str().unwrap();
        let mut argv = vec!["rollout", "plan", "--project", dir];
        argv.extend_from_slice(args);
        run_cli(&argv)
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

fn no_credentials(_: &str) -> Option<String> {
    None
}

fn run_cli(argv: &[&str]) -> Outcome {
    let transport = FakeTransport::new();
    let mut out = Vec::new();
    let mut err = Vec::new();
    let code = runtime().block_on(run_with_patches(
        argv.iter().copied().map(str::to_owned),
        &no_credentials,
        transport.clone(),
        FakeClock::new(),
        &mut out,
        &mut err,
        None,
    ));
    Outcome {
        code,
        out: String::from_utf8_lossy(&out).into_owned(),
        err: String::from_utf8_lossy(&err).into_owned(),
        transport,
    }
}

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

fn sample_state() -> State {
    let mut state = State::new();
    state.serial = 6;
    state.bind("places.start", "508693446");
    state.bind_file(
        "places.start",
        "file",
        FileBinding::new("9f2c11deadbeef0123456789abcdef", "57", true),
    );
    state.bind("passes.vip", "123456");
    state.bind_file(
        "passes.vip",
        "icon",
        FileBinding::new("41ab8c00112233445566778899aabb", "987654", false),
    );
    state.bind("experience", "2345678901");
    state.stamp("rollout 0.1.0", "2026-12-01T10:00:00Z");
    state
}

// -------------------------------------------------------------- show

#[test]
fn show_with_no_state_prints_message_and_exits_zero() {
    let project = Project::with_yml(BASE);
    let result = project.state("show", &["--env", "production"]);
    assert_eq!(result.code, 0, "{}", result.err);
    assert_eq!(result.out, "no state for production yet\n");
    assert!(result.requests().is_empty());
    assert!(!project.0.join(".rollout").exists());

    let json_result = project.state("show", &["--env", "production", "--json"]);
    assert_eq!(json_result.code, 0, "{}", json_result.err);
    assert_eq!(json_result.out, "null\n");
    assert!(json_result.requests().is_empty());
    assert!(!project.0.join(".rollout").exists());
}

#[test]
fn show_prints_exact_text_for_resources_and_file_bindings() {
    let project = Project::with_yml(BASE);
    let stored = sample_state();
    let store = project.store("production");
    runtime().block_on(store.write(&stored, None)).unwrap();
    let before = directory_listing(&project.state_dir("production"));

    let result = project.state("show", &["--env", "production"]);
    assert_eq!(result.code, 0, "{}", result.err);
    assert_eq!(
        result.out,
        "\
state for production: serial 7, written 2026-12-01T10:00:00Z by rollout 0.1.0

experience  ->  2345678901
passes.vip  ->  123456
    icon: 41ab8c\u{2026}  ->  987654
places.start  ->  508693446
    file: 9f2c11\u{2026}  ->  57  (thumbnail copy)
"
    );
    assert!(result.requests().is_empty());
    assert_eq!(directory_listing(&project.state_dir("production")), before);
}

#[test]
fn show_json_parses_and_equals_stored_state() {
    let project = Project::with_yml(BASE);
    let stored = sample_state();
    let store = project.store("production");
    runtime().block_on(store.write(&stored, None)).unwrap();
    let before = directory_listing(&project.state_dir("production"));

    let result = project.state("show", &["--env", "production", "--json"]);
    assert_eq!(result.code, 0, "{}", result.err);
    assert_eq!(result.out, stored.to_json_string());
    let (parsed, warnings) = State::from_json_str(&result.out).unwrap();
    assert!(warnings.is_empty());
    assert_eq!(parsed, stored);
    assert!(result.requests().is_empty());
    assert_eq!(directory_listing(&project.state_dir("production")), before);
}

#[test]
fn show_revision_reads_past_version_and_rejects_unknown_version() {
    let project = Project::with_yml(BASE);
    let versions = project.write_three_revisions("production");
    let before = directory_listing(&project.state_dir("production"));

    let past = project.state("show", &["--env", "production", "--revision", &versions[0]]);
    assert_eq!(past.code, 0, "{}", past.err);
    assert_eq!(
        past.out,
        "\
state for production: serial 5, written 2026-11-29T09:15:00Z by rollout 0.1.0

passes.vip  ->  111
"
    );
    assert!(past.requests().is_empty());

    let past_json = project.state(
        "show",
        &["--env", "production", "--revision", &versions[1], "--json"],
    );
    assert_eq!(past_json.code, 0, "{}", past_json.err);
    let (parsed, warnings) = State::from_json_str(&past_json.out).unwrap();
    assert!(warnings.is_empty());
    assert_eq!(parsed.serial, 6);
    assert_eq!(parsed.resource("passes.vip").unwrap().id, "222");
    assert!(past_json.requests().is_empty());

    let unknown = project.state("show", &["--env", "production", "--revision", "0000000099"]);
    assert_eq!(unknown.code, 1);
    assert!(unknown.out.is_empty());
    assert!(
        unknown
            .err
            .lines()
            .any(|line| line.starts_with("error: ") && line.contains("0000000099")),
        "{}",
        unknown.err
    );
    assert!(unknown.requests().is_empty());
    assert_eq!(directory_listing(&project.state_dir("production")), before);
}

// ----------------------------------------------------------- history

#[test]
fn history_with_no_history_prints_message_and_exits_zero() {
    let project = Project::with_yml(BASE);
    let result = project.state("history", &["--env", "production"]);
    assert_eq!(result.code, 0, "{}", result.err);
    assert_eq!(result.out, "no history for production\n");
    assert!(result.requests().is_empty());
    assert!(!project.0.join(".rollout").exists());

    let json_result = project.state("history", &["--env", "production", "--json"]);
    assert_eq!(json_result.code, 0, "{}", json_result.err);
    let value: Value = serde_json::from_str(&json_result.out).unwrap();
    assert_eq!(value, json!([]));
    assert!(json_result.requests().is_empty());
    assert!(!project.0.join(".rollout").exists());
}

#[test]
fn history_lists_three_versions_newest_first_with_exact_lines() {
    let project = Project::with_yml(BASE);
    project.write_three_revisions("production");
    let before = directory_listing(&project.state_dir("production"));

    let result = project.state("history", &["--env", "production"]);
    assert_eq!(result.code, 0, "{}", result.err);
    assert_eq!(
        result.out,
        "\
0000000007  serial 7  2026-12-01T10:00:00Z  rollout 0.1.0
0000000006  serial 6  2026-11-30T18:22:10Z  rollout 0.1.0
0000000005  serial 5  2026-11-29T09:15:00Z  rollout 0.1.0
"
    );
    // The note about revisions Roblox drops is for a store that lists them without contents.
    assert!(!result.out.contains("Roblox keeps fewer revisions"));
    assert!(result.requests().is_empty());
    assert_eq!(directory_listing(&project.state_dir("production")), before);
}

#[test]
fn history_json_prints_array_with_expected_fields() {
    let project = Project::with_yml(BASE);
    project.write_three_revisions("production");
    let before = directory_listing(&project.state_dir("production"));

    let result = project.state("history", &["--env", "production", "--json"]);
    assert_eq!(result.code, 0, "{}", result.err);
    let value: Value = serde_json::from_str(&result.out).unwrap();
    assert_eq!(
        value,
        json!([
            {
                "version": "0000000007",
                "serial": 7,
                "writtenAt": "2026-12-01T10:00:00Z",
                "writtenBy": "rollout 0.1.0"
            },
            {
                "version": "0000000006",
                "serial": 6,
                "writtenAt": "2026-11-30T18:22:10Z",
                "writtenBy": "rollout 0.1.0"
            },
            {
                "version": "0000000005",
                "serial": 5,
                "writtenAt": "2026-11-29T09:15:00Z",
                "writtenBy": "rollout 0.1.0"
            }
        ])
    );
    assert!(result.requests().is_empty());
    assert_eq!(directory_listing(&project.state_dir("production")), before);
}

// ------------------------------------------------------------ unlock

#[test]
fn unlock_with_no_lock_prints_message_and_exits_zero() {
    let project = Project::with_yml(BASE);
    let result = project.state("unlock", &["--env", "production"]);
    assert_eq!(result.code, 0, "{}", result.err);
    assert_eq!(result.out, "no lock on production\n");
    assert!(result.requests().is_empty());
}

#[test]
fn unlock_removes_expired_lock() {
    let project = Project::with_yml(BASE);
    let store = project.store("production");
    let rt = runtime();

    // Boundary check: a lock counts as expired once the grace (60 seconds) has passed since its
    // expiry, so now == expires_at + 60 is expired.
    let at_boundary = LockRecord {
        owner: "alice@dev".to_owned(),
        acquired_at: DEC_2026 - 300,
        expires_at: DEC_2026,
        note: None,
    };
    assert!(rt.block_on(store.create_lock(&at_boundary)).unwrap());
    let result = project.state_at("unlock", &["--env", "production"], DEC_2026 + 60);
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(
        result.out.contains("removed expired lock on production"),
        "{}",
        result.out
    );
    assert!(result.out.contains("alice@dev"), "{}", result.out);
    assert!(
        result.out.contains("2026-12-01T10:00:00Z"),
        "{}",
        result.out
    );
    assert_eq!(rt.block_on(store.read_lock()).unwrap(), None);

    // Also verify through the full CLI entry point with a long-expired lock.
    let old = LockRecord {
        owner: "old-run".to_owned(),
        acquired_at: 0,
        expires_at: 86_400,
        note: Some("apply".to_owned()),
    };
    assert!(rt.block_on(store.create_lock(&old)).unwrap());
    let cli_result = project.state("unlock", &["--env", "production"]);
    assert_eq!(cli_result.code, 0, "{}", cli_result.err);
    assert!(
        cli_result.out.contains("1970-01-02T00:00:00Z"),
        "{}",
        cli_result.out
    );
    assert!(cli_result.requests().is_empty());
    assert_eq!(rt.block_on(store.read_lock()).unwrap(), None);
}

#[test]
fn unlock_refuses_live_lock_without_force_and_leaves_it() {
    let project = Project::with_yml(BASE);
    let store = project.store("production");
    let rt = runtime();

    let lock = LockRecord {
        owner: "ci-runner".to_owned(),
        acquired_at: DEC_2026 - 300,
        expires_at: DEC_2026,
        note: None,
    };
    assert!(rt.block_on(store.create_lock(&lock)).unwrap());

    let result = project.state_at("unlock", &["--env", "production"], DEC_2026 - 1);
    assert_eq!(result.code, 1);
    assert!(result.out.is_empty());
    assert!(
        result
            .err
            .lines()
            .any(|line| line.starts_with("error: ") && line.contains("ci-runner")),
        "{}",
        result.err
    );
    assert!(
        result.err.contains("2026-12-01T10:00:00Z"),
        "{}",
        result.err
    );
    assert!(result.err.contains("--force"), "{}", result.err);
    assert_eq!(rt.block_on(store.read_lock()).unwrap(), Some(lock));

    // Also verify through the full CLI entry point with a far-future lock.
    rt.block_on(store.delete_lock()).unwrap();
    let future_lock = LockRecord {
        owner: "live-ci".to_owned(),
        acquired_at: DEC_2026,
        expires_at: FAR_FUTURE,
        note: None,
    };
    assert!(rt.block_on(store.create_lock(&future_lock)).unwrap());
    let cli_result = project.state("unlock", &["--env", "production"]);
    assert_eq!(cli_result.code, 1);
    assert!(cli_result.out.is_empty());
    assert!(
        cli_result.err.contains("2100-01-01T00:00:00Z"),
        "{}",
        cli_result.err
    );
    assert!(cli_result.err.contains("--force"), "{}", cli_result.err);
    assert!(cli_result.requests().is_empty());
    assert_eq!(rt.block_on(store.read_lock()).unwrap(), Some(future_lock));
}

#[test]
fn unlock_force_removes_live_lock() {
    let project = Project::with_yml(BASE);
    let store = project.store("production");
    let rt = runtime();

    let lock = LockRecord {
        owner: "ci-runner".to_owned(),
        acquired_at: DEC_2026 - 300,
        expires_at: DEC_2026,
        note: None,
    };
    assert!(rt.block_on(store.create_lock(&lock)).unwrap());

    let result = project.state_at("unlock", &["--env", "production", "--force"], DEC_2026 - 60);
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(
        result.out.contains("removed lock on production"),
        "{}",
        result.out
    );
    assert!(result.out.contains("ci-runner"), "{}", result.out);
    assert!(
        result.out.contains("2026-12-01T10:00:00Z"),
        "{}",
        result.out
    );
    assert_eq!(rt.block_on(store.read_lock()).unwrap(), None);

    // Also verify through the full CLI entry point with a far-future lock.
    let future_lock = LockRecord {
        owner: "live-ci".to_owned(),
        acquired_at: DEC_2026,
        expires_at: FAR_FUTURE,
        note: None,
    };
    assert!(rt.block_on(store.create_lock(&future_lock)).unwrap());
    let cli_result = project.state("unlock", &["--env", "production", "--force"]);
    assert_eq!(cli_result.code, 0, "{}", cli_result.err);
    assert!(
        cli_result.out.contains("2100-01-01T00:00:00Z"),
        "{}",
        cli_result.out
    );
    assert!(cli_result.requests().is_empty());
    assert_eq!(rt.block_on(store.read_lock()).unwrap(), None);
}

// ------------------------------------------------------ errors & cli

#[test]
fn missing_project_file_matches_plan_error() {
    let project = Project::new();
    let expected = project.plan(&["--env", "production"]);
    assert_eq!(expected.code, 1);

    for subcommand in ["show", "history", "unlock"] {
        let result = project.state(subcommand, &["--env", "production"]);
        assert_eq!(result.code, 1, "{subcommand}");
        assert!(result.out.is_empty(), "{subcommand}");
        assert_eq!(result.err, expected.err, "{subcommand}");
        assert!(result.requests().is_empty(), "{subcommand}");
    }
}

#[test]
fn unknown_environment_matches_plan_error() {
    let project = Project::with_yml(BASE);
    let expected = project.plan(&["--env", "nope"]);
    assert_eq!(expected.code, 1);

    for subcommand in ["show", "history", "unlock"] {
        let result = project.state(subcommand, &["--env", "nope"]);
        assert_eq!(result.code, 1, "{subcommand}");
        assert!(result.out.is_empty(), "{subcommand}");
        assert_eq!(result.err, expected.err, "{subcommand}");
        assert!(result.requests().is_empty(), "{subcommand}");
    }
}

#[test]
fn env_flag_is_required() {
    let project = Project::with_yml(BASE);
    for subcommand in ["show", "history", "unlock"] {
        let result = project.state(subcommand, &[]);
        assert_eq!(result.code, 64, "{subcommand}: {}", result.err);
        assert!(result.out.is_empty(), "{subcommand}");
        assert!(result.err.contains("--env"), "{subcommand}: {}", result.err);
        assert!(result.requests().is_empty(), "{subcommand}");
    }
}

#[test]
fn state_commands_make_no_requests_and_ignore_broken_overlays() {
    let project = Project::with_yml(BASE);
    project.write("patches/broken.yml", "[");
    let store = project.store("production");
    let rt = runtime();
    rt.block_on(store.write(&sample_state(), None)).unwrap();
    let expired = LockRecord {
        owner: "stale".to_owned(),
        acquired_at: 0,
        expires_at: 1,
        note: None,
    };
    assert!(rt.block_on(store.create_lock(&expired)).unwrap());

    for subcommand in ["show", "history", "unlock"] {
        let result = project.state(subcommand, &["--env", "production"]);
        assert_eq!(result.code, 0, "{subcommand}: {}", result.err);
        assert!(result.requests().is_empty(), "{subcommand}");
    }
}

#[test]
fn corrupt_state_prints_store_error_display_text() {
    let project = Project::with_yml(BASE);
    project.write(".rollout/state/production/state.json", "{not json");

    let result = project.state("show", &["--env", "production"]);
    assert_eq!(result.code, 1);
    assert!(result.out.is_empty());
    assert!(
        result
            .err
            .lines()
            .any(|line| line.starts_with("error: corrupt state storage:")),
        "{}",
        result.err
    );
    assert!(result.requests().is_empty());
}

#[test]
fn state_with_malformed_pending_creates_is_not_read_by_any_command() {
    let project = Project::with_yml(&format!(
        "{BASE}passes:
  vip:
    name: VIP
"
    ));
    let text = "{\"format\": 1, \"serial\": 3, \"resources\": {}, \"pendingCreates\": [\"bad\"]}
";
    project.write(".rollout/state/production/state.json", text);
    let dir = project.0.to_str().unwrap().to_owned();
    let commands: Vec<Vec<&str>> = vec![
        vec!["state", "show", "--env", "production"],
        vec!["state", "bind", "passes.vip", "11", "--env", "production"],
        vec!["state", "unbind", "passes.vip", "--env", "production"],
        vec!["state", "mv", "passes.a", "passes.b", "--env", "production"],
        vec!["state", "rollback", "1", "--yes", "--env", "production"],
        vec!["plan", "--env", "production"],
        vec!["apply", "--yes", "--env", "production"],
    ];
    for command in commands {
        let mut argv = vec!["rollout"];
        argv.extend_from_slice(&command);
        argv.extend(["--project", &dir]);
        let result = run_cli(&argv);
        assert_ne!(result.code, 0, "{command:?}: {}", result.out);
        assert!(
            result.err.contains("pendingCreates"),
            "{command:?}: {}",
            result.err
        );
        assert!(
            result.err.contains("repaired"),
            "{command:?}: {}",
            result.err
        );
        assert!(result.requests().is_empty(), "{command:?}");
    }
    // Nothing was written over it.
    assert_eq!(
        std::fs::read_to_string(project.state_dir("production").join("state.json")).unwrap(),
        text
    );
    assert!(!project.state_dir("production").join("history").exists());
}

#[test]
fn state_unbind_and_bind_name_an_address_with_an_empty_label_that_state_holds() {
    let project = Project::with_yml(BASE);
    let mut state = State::new();
    state.add_pending("passes.", "2026-12-01T10:00:00Z");
    state.add_pending("badges.", "2026-12-01T10:00:00Z");
    state.stamp("rollout 0.1.0", "2026-12-01T10:00:00Z");
    runtime()
        .block_on(project.store("production").write(&state, None))
        .unwrap();
    let shown = project.state("show", &["--env", "production"]);
    assert!(shown.out.contains("passes."), "{}", shown.out);
    let unbound = project.state("unbind", &["passes.", "--env", "production"]);
    assert_eq!(unbound.code, 0, "{}", unbound.err);
    let bound = project.state("bind", &["badges.", "11", "--env", "production"]);
    assert_eq!(bound.code, 0, "{}", bound.err);
    let stored = runtime()
        .block_on(project.store("production").read())
        .unwrap()
        .unwrap()
        .value;
    assert!(stored.pending.is_empty());
    assert_eq!(stored.resource("badges.").unwrap().id, "11");
    assert!(project.plan(&["--env", "production"]).requests().is_empty());
}

// ---------------------------------------------------------- rollback

#[test]
fn rollback_with_yes_prints_exact_diff_restores_first_version_and_appends_history() {
    let project = Project::with_yml(BASE);
    let store = project.store("production");
    let rt = runtime();

    let mut s1 = State::new();
    s1.bind("experience", "100");
    s1.bind("passes.old", "555");
    s1.bind("places.start", "5");
    s1.bind("passes.vip", "123");
    assert!(s1.bind_file(
        "passes.vip",
        "icon",
        FileBinding::new("aaaa11", "901", false)
    ));
    s1.stamp("rollout 0.1.0", "2026-11-29T09:15:00Z");
    let v1 = rt.block_on(store.write(&s1, None)).unwrap();

    let mut s2 = s1.clone();
    s2.bind("places.start", "6");
    s2.bind("passes.new", "777");
    s2.stamp("rollout 0.1.0", "2026-11-30T18:22:10Z");
    let v2 = rt.block_on(store.write(&s2, Some(&v1))).unwrap();

    let mut s3 = s2.clone();
    s3.unbind("passes.old");
    assert!(s3.bind_file(
        "passes.vip",
        "icon",
        FileBinding::new("bbbb22", "902", true)
    ));
    s3.stamp("rollout 0.1.0", "2026-12-01T10:00:00Z");
    let _v3 = rt.block_on(store.write(&s3, Some(&v2))).unwrap();

    let result = project.state_at(
        "rollback",
        &[&v1, "--env", "production", "--yes"],
        DEC_2026 + 3_600,
    );
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(result.problems().is_empty(), "{}", result.err);
    let kept = project
        .0
        .join(".rollout")
        .join("rollback")
        .join("production-serial-3.json");
    assert_eq!(
        result.out,
        format!(
            "Roll back state for production to revision 0000000001 (serial 1, written 2026-11-29T09:15:00Z by rollout 0.1.0):

  - passes.new  ->  777
  + passes.old  ->  555
  ~ passes.vip  files differ
  ~ places.start  ->  5 (now 6)

This changes only rollout's record of which Roblox IDs its labels stand for. Nothing on Roblox is changed.
The state this replaces is kept in {}.
Rolled back. State for production is now version 0000000004 (serial 4).
",
            kept.display()
        )
    );
    // The file holds the state that was replaced, as `state show --json` prints it.
    assert_eq!(std::fs::read_to_string(&kept).unwrap(), s3.to_json_string());

    let current = rt.block_on(store.read()).unwrap().unwrap();
    assert_eq!(current.version, "0000000004");
    assert_eq!(current.value.serial, 4);
    assert_eq!(current.value.written_at, "2026-12-01T11:00:00Z");
    assert_eq!(
        current.value.written_by,
        format!("rollout {}", env!("CARGO_PKG_VERSION"))
    );
    assert_eq!(current.value.resources, s1.resources);
    assert_eq!(rt.block_on(store.read_lock()).unwrap(), None);

    let history = project.state("history", &["--env", "production"]);
    assert_eq!(history.code, 0, "{}", history.err);
    assert!(history.requests().is_empty());
    let expected_writer = format!("rollout {}", env!("CARGO_PKG_VERSION"));
    assert_eq!(
        history.out,
        format!(
            "\
0000000004  serial 4  2026-12-01T11:00:00Z  {expected_writer}
0000000003  serial 3  2026-12-01T10:00:00Z  rollout 0.1.0
0000000002  serial 2  2026-11-30T18:22:10Z  rollout 0.1.0
0000000001  serial 1  2026-11-29T09:15:00Z  rollout 0.1.0
"
        )
    );
}

#[test]
fn rollback_without_yes_prints_differences_and_leaves_state_unchanged() {
    let project = Project::with_yml(BASE);
    let versions = project.write_three_revisions("production");
    let before = directory_listing(&project.state_dir("production"));

    let result = project.state("rollback", &[&versions[0], "--env", "production"]);
    assert_eq!(result.code, 1);
    assert!(result.problems().is_empty(), "{}", result.err);
    assert_eq!(
        result.out,
        "\
Roll back state for production to revision 0000000005 (serial 5, written 2026-11-29T09:15:00Z by rollout 0.1.0):

  ~ passes.vip  ->  111 (now 333)

This changes only rollout's record of which Roblox IDs its labels stand for. Nothing on Roblox is changed.
Run again with --yes to roll back.
"
    );
    assert!(result.requests().is_empty());
    assert_eq!(directory_listing(&project.state_dir("production")), before);
}

#[test]
fn rollback_through_cli_makes_no_requests_and_writes_new_revision() {
    let project = Project::with_yml(BASE);
    let versions = project.write_three_revisions("production");

    let result = project.state("rollback", &[&versions[0], "--env", "production", "--yes"]);
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(result.problems().is_empty(), "{}", result.err);
    assert!(
        result
            .out
            .ends_with("Rolled back. State for production is now version 0000000008 (serial 8).\n"),
        "{}",
        result.out
    );
    assert!(result.requests().is_empty());

    let store = project.store("production");
    let current = runtime().block_on(store.read()).unwrap().unwrap();
    assert_eq!(current.version, "0000000008");
    assert_eq!(current.value.serial, 8);
    assert_eq!(current.value.resource("passes.vip").unwrap().id, "111");
    assert_eq!(runtime().block_on(store.read_lock()).unwrap(), None);
}

#[test]
fn rollback_unknown_revision_prints_error_and_writes_nothing() {
    let project = Project::with_yml(BASE);
    project.write_three_revisions("production");
    let before = directory_listing(&project.state_dir("production"));

    let result = project.state("rollback", &["0000000099", "--env", "production", "--yes"]);
    assert_eq!(result.code, 1);
    assert!(result.out.is_empty(), "{}", result.out);
    assert_eq!(
        result.problems(),
        "error: there is no revision 0000000099 for production\n"
    );
    assert!(result.requests().is_empty());
    assert_eq!(directory_listing(&project.state_dir("production")), before);
}

#[test]
fn rollback_matching_current_state_exits_zero_without_writing() {
    let project = Project::with_yml(BASE);
    let versions = project.write_three_revisions("production");
    let before = directory_listing(&project.state_dir("production"));

    for flags in [
        vec![versions[2].as_str(), "--env", "production", "--yes"],
        vec![versions[2].as_str(), "--env", "production"],
    ] {
        let result = project.state("rollback", &flags);
        assert_eq!(result.code, 0, "{}", result.err);
        assert!(result.problems().is_empty(), "{}", result.err);
        assert_eq!(
            result.out,
            "Revision 0000000007 already matches the current state. Nothing to do.\n"
        );
        assert!(result.requests().is_empty());
        assert_eq!(directory_listing(&project.state_dir("production")), before);
    }

    // After rolling back to v5, rolling back to v5 again matches even though serial differs.
    let first = project.state("rollback", &[&versions[0], "--env", "production", "--yes"]);
    assert_eq!(first.code, 0, "{}", first.err);
    let after_first = directory_listing(&project.state_dir("production"));

    let second = project.state("rollback", &[&versions[0], "--env", "production", "--yes"]);
    assert_eq!(second.code, 0, "{}", second.err);
    assert!(second.problems().is_empty(), "{}", second.err);
    assert_eq!(
        second.out,
        "Revision 0000000005 already matches the current state. Nothing to do.\n"
    );
    assert!(second.requests().is_empty());
    assert_eq!(
        directory_listing(&project.state_dir("production")),
        after_first
    );
}

#[test]
fn rollback_with_live_lock_prints_lock_message_and_leaves_lock_and_state() {
    let project = Project::with_yml(BASE);
    let versions = project.write_three_revisions("production");
    let store = project.store("production");
    let rt = runtime();

    let lock = LockRecord {
        owner: "ci-runner".to_owned(),
        acquired_at: DEC_2026 - 300,
        expires_at: DEC_2026 + 600,
        note: Some("apply".to_owned()),
    };
    assert!(rt.block_on(store.create_lock(&lock)).unwrap());
    let before = directory_listing(&project.state_dir("production"));

    let result = project.state_at(
        "rollback",
        &[&versions[0], "--env", "production", "--yes"],
        DEC_2026,
    );
    assert_eq!(result.code, 1);
    assert_eq!(
        result.problems(),
        "error: another apply holds the lock on production (owner ci-runner, expires 2026-12-01T10:10:00Z). If that run is dead, run rollout state unlock --env production --force.\n"
    );
    assert_eq!(rt.block_on(store.read_lock()).unwrap(), Some(lock));
    assert_eq!(directory_listing(&project.state_dir("production")), before);

    // Also verify through the full CLI entry point with a far-future lock.
    rt.block_on(store.delete_lock()).unwrap();
    let future_lock = LockRecord {
        owner: "live-ci".to_owned(),
        acquired_at: DEC_2026,
        expires_at: FAR_FUTURE,
        note: None,
    };
    assert!(rt.block_on(store.create_lock(&future_lock)).unwrap());
    let before_cli = directory_listing(&project.state_dir("production"));

    let cli_result = project.state("rollback", &[&versions[0], "--env", "production", "--yes"]);
    assert_eq!(cli_result.code, 1);
    assert_eq!(
        cli_result.problems(),
        "error: another apply holds the lock on production (owner live-ci, expires 2100-01-01T00:00:00Z). If that run is dead, run rollout state unlock --env production --force.\n"
    );
    assert!(cli_result.requests().is_empty());
    assert_eq!(rt.block_on(store.read_lock()).unwrap(), Some(future_lock));
    assert_eq!(
        directory_listing(&project.state_dir("production")),
        before_cli
    );
}

#[test]
fn rollback_requires_env_and_revision() {
    let project = Project::with_yml(BASE);

    let missing_env = project.state("rollback", &["0000000005"]);
    assert_eq!(missing_env.code, 64, "{}", missing_env.err);
    assert!(missing_env.out.is_empty());
    assert!(missing_env.err.contains("--env"), "{}", missing_env.err);
    assert!(missing_env.requests().is_empty());

    let missing_revision = project.state("rollback", &["--env", "production"]);
    assert_eq!(missing_revision.code, 64, "{}", missing_revision.err);
    assert!(missing_revision.out.is_empty());
    assert!(
        missing_revision.err.contains("REVISION"),
        "{}",
        missing_revision.err
    );
    assert!(missing_revision.requests().is_empty());
}

#[test]
fn rollback_corrupt_state_prints_store_error() {
    let project = Project::with_yml(BASE);
    project.write(".rollout/state/production/state.json", "{not json");

    let result = project.state("rollback", &["0000000001", "--env", "production", "--yes"]);
    assert_eq!(result.code, 1);
    assert!(result.out.is_empty());
    assert!(
        result
            .err
            .lines()
            .any(|line| line.starts_with("error: corrupt state storage:")),
        "{}",
        result.err
    );
    assert!(result.requests().is_empty());
}

// -------------------------------------------------------------- mv

fn project_with_sample_state() -> Project {
    let project = Project::with_yml(BASE);
    runtime()
        .block_on(project.store("production").write(&sample_state(), None))
        .unwrap();
    project
}

#[test]
fn mv_moves_the_binding_with_its_id_and_files_and_says_to_rename_it_in_the_project_file() {
    let project = project_with_sample_state();
    let result = project.state_at(
        "mv",
        &["passes.vip", "passes.founder", "--env", "production"],
        DEC_2026,
    );
    assert_eq!(result.code, 0, "{}", result.err);
    assert_eq!(
        result.out,
        "Moved passes.vip to passes.founder in state for production. Rename it in rollout.yml too, or the next plan will offer to create passes.vip again.\n"
    );
    assert!(result.requests().is_empty());

    let store = project.store("production");
    let current = runtime().block_on(store.read()).unwrap().unwrap().value;
    assert!(current.resource("passes.vip").is_none());
    let founder = current.resource("passes.founder").unwrap();
    assert_eq!(founder.id, "123456");
    assert_eq!(
        founder.files.get("icon"),
        Some(&FileBinding::new(
            "41ab8c00112233445566778899aabb",
            "987654",
            false
        ))
    );
    assert_eq!(current.resource("experience").unwrap().id, "2345678901");
    assert_eq!(current.resource("places.start").unwrap().id, "508693446");
    assert_eq!(current.serial, 8);
    assert_eq!(current.written_at, "2026-12-01T10:00:00Z");
    assert_eq!(runtime().block_on(store.history()).unwrap().len(), 2);
    assert_eq!(runtime().block_on(store.read_lock()).unwrap(), None);
}

fn assert_mv_refused(project: &Project, args: &[&str], expected_error: &str) {
    let before = directory_listing(&project.state_dir("production"));
    let result = project.state_at("mv", args, DEC_2026);
    assert_eq!(result.code, 1, "{args:?}: {}", result.err);
    assert!(result.out.is_empty(), "{}", result.out);
    assert_eq!(result.problems(), expected_error, "{args:?}");
    assert!(result.requests().is_empty());
    assert_eq!(
        directory_listing(&project.state_dir("production")),
        before,
        "{args:?} changed the state"
    );
}

#[test]
fn mv_refuses_an_address_that_is_not_bound_or_that_is_already_bound() {
    let project = project_with_sample_state();
    assert_mv_refused(
        &project,
        &["passes.nope", "passes.founder", "--env", "production"],
        "error: `passes.nope` is not bound in state, so there is nothing to move\n",
    );
    let mut state = sample_state();
    state.bind("passes.founder", "999");
    state.stamp("rollout 0.1.0", "2026-12-01T11:00:00Z");
    let store = project.store("production");
    let version = runtime().block_on(store.read()).unwrap().unwrap().version;
    runtime()
        .block_on(store.write(&state, Some(&version)))
        .unwrap();
    assert_mv_refused(
        &project,
        &["passes.vip", "passes.founder", "--env", "production"],
        "error: `passes.founder` is already bound in state; it would be overwritten\n",
    );
}

#[test]
fn mv_with_no_state_yet_says_the_address_is_not_bound() {
    let project = Project::with_yml(BASE);
    let result = project.state_at(
        "mv",
        &["passes.vip", "passes.founder", "--env", "production"],
        DEC_2026,
    );
    assert_eq!(result.code, 1);
    assert_eq!(
        result.problems(),
        "error: `passes.vip` is not bound in state, so there is nothing to move\n"
    );
    assert!(!project.state_dir("production").join("state.json").exists());
}

#[test]
fn mv_refuses_other_sections_and_singletons() {
    let project = project_with_sample_state();
    assert_mv_refused(
        &project,
        &["passes.vip", "places.vip", "--env", "production"],
        "error: `passes.vip` and `places.vip` are in different sections; a binding can only move within its section\n",
    );
    assert_mv_refused(
        &project,
        &["experience", "passes.founder", "--env", "production"],
        "error: `experience` cannot be moved: only labelled resources, such as passes.vip, can be given a new label\n",
    );
    assert_mv_refused(
        &project,
        &["passes.vip", "experience", "--env", "production"],
        "error: `experience` cannot be moved: only labelled resources, such as passes.vip, can be given a new label\n",
    );
}

#[test]
fn mv_with_a_live_lock_names_the_holder_and_leaves_everything() {
    let project = project_with_sample_state();
    let store = project.store("production");
    let lock = LockRecord {
        owner: "ci-runner".to_owned(),
        acquired_at: DEC_2026 - 300,
        expires_at: DEC_2026 + 600,
        note: Some("apply".to_owned()),
    };
    assert!(runtime().block_on(store.create_lock(&lock)).unwrap());
    let before = directory_listing(&project.state_dir("production"));
    let result = project.state_at(
        "mv",
        &["passes.vip", "passes.founder", "--env", "production"],
        DEC_2026,
    );
    assert_eq!(result.code, 1);
    assert_eq!(
        result.problems(),
        "error: another apply holds the lock on production (owner ci-runner, expires 2026-12-01T10:10:00Z). If that run is dead, run rollout state unlock --env production --force.\n"
    );
    assert_eq!(runtime().block_on(store.read_lock()).unwrap(), Some(lock));
    assert_eq!(directory_listing(&project.state_dir("production")), before);
}

#[test]
fn mv_needs_both_addresses_and_an_environment_and_validates_the_environment() {
    let project = project_with_sample_state();
    let no_env = project.state("mv", &["passes.vip", "passes.founder"]);
    assert_eq!(no_env.code, 64, "{}", no_env.err);
    assert!(no_env.err.contains("--env"), "{}", no_env.err);
    let one_address = project.state("mv", &["passes.vip", "--env", "production"]);
    assert_eq!(one_address.code, 64, "{}", one_address.err);
    assert!(one_address.err.contains("<TO>") || one_address.err.contains("TO"));
    let unknown = project.state("mv", &["passes.vip", "passes.founder", "--env", "qa"]);
    assert_eq!(unknown.code, 1);
    assert!(
        unknown.err.contains("unknown environment `qa`"),
        "{}",
        unknown.err
    );
}

// -------------------------------------------------------------- bind and unbind

fn assert_refused(project: &Project, subcommand: &str, args: &[&str], expected_error: &str) {
    let before = directory_listing(&project.state_dir("production"));
    let result = project.state_at(subcommand, args, DEC_2026);
    assert_eq!(result.code, 1, "{args:?}: {}", result.err);
    assert!(result.out.is_empty(), "{}", result.out);
    assert_eq!(result.problems(), expected_error, "{args:?}");
    assert!(result.requests().is_empty());
    assert_eq!(
        directory_listing(&project.state_dir("production")),
        before,
        "{args:?} changed the state"
    );
}

#[test]
fn bind_records_the_id_and_says_what_to_do_next() {
    let project = project_with_sample_state();
    let result = project.state_at(
        "bind",
        &["assets.logo", "123456", "--env", "production"],
        DEC_2026,
    );
    assert_eq!(result.code, 0, "{}", result.err);
    assert_eq!(
        result.out,
        "Bound assets.logo to 123456 in state for production. Add it to rollout.yml, then run rollout plan to see how it differs.\n"
    );
    assert!(result.requests().is_empty());

    let store = project.store("production");
    let current = runtime().block_on(store.read()).unwrap().unwrap().value;
    assert_eq!(current.resource("assets.logo").unwrap().id, "123456");
    assert!(current.resource("assets.logo").unwrap().files.is_empty());
    // Everything else is as it was.
    assert_eq!(
        current.resource("passes.vip"),
        sample_state().resource("passes.vip")
    );
    assert_eq!(current.serial, 8);
    assert_eq!(runtime().block_on(store.history()).unwrap().len(), 2);
    assert_eq!(runtime().block_on(store.read_lock()).unwrap(), None);
}

#[test]
fn bind_with_no_state_yet_starts_one() {
    let project = Project::with_yml(BASE);
    let result = project.state_at(
        "bind",
        &["assets.logo", "42", "--env", "production"],
        DEC_2026,
    );
    assert_eq!(result.code, 0, "{}", result.err);
    let current = runtime()
        .block_on(project.store("production").read())
        .unwrap()
        .unwrap()
        .value;
    assert_eq!(current.resource("assets.logo").unwrap().id, "42");
    assert!(result.requests().is_empty());
}

#[test]
fn bind_refuses_a_bound_address_a_singleton_and_an_empty_id() {
    let project = project_with_sample_state();
    assert_refused(
        &project,
        "bind",
        &["passes.vip", "999", "--env", "production"],
        "error: `passes.vip` is already bound to 123456; run `rollout state unbind passes.vip` first if it should stand for something else, or pass --force to replace the binding. Either way 123456 stays on Roblox, unmanaged: rollout stops managing it, and nothing removes it.\n",
    );
    assert_refused(
        &project,
        "bind",
        &["experience", "999", "--env", "production"],
        "error: `experience` cannot be bound or unbound by hand: only labelled resources, such as assets.logo, can\n",
    );
    assert_refused(
        &project,
        "bind",
        &["assets.logo", "", "--env", "production"],
        "error: the ID to bind must not be empty\n",
    );
}

#[test]
fn bind_and_unbind_with_a_live_lock_name_the_holder_and_leave_everything() {
    let project = project_with_sample_state();
    let store = project.store("production");
    let lock = LockRecord {
        owner: "ci-runner".to_owned(),
        acquired_at: DEC_2026 - 300,
        expires_at: DEC_2026 + 600,
        note: Some("apply".to_owned()),
    };
    assert!(runtime().block_on(store.create_lock(&lock)).unwrap());
    let before = directory_listing(&project.state_dir("production"));
    for (subcommand, args) in [
        ("bind", vec!["assets.logo", "1", "--env", "production"]),
        ("unbind", vec!["passes.vip", "--env", "production"]),
    ] {
        let result = project.state_at(subcommand, &args, DEC_2026);
        assert_eq!(result.code, 1, "{subcommand}");
        assert_eq!(
            result.problems(),
            "error: another apply holds the lock on production (owner ci-runner, expires 2026-12-01T10:10:00Z). If that run is dead, run rollout state unlock --env production --force.\n"
        );
        assert!(result.requests().is_empty());
    }
    assert_eq!(runtime().block_on(store.read_lock()).unwrap(), Some(lock));
    assert_eq!(directory_listing(&project.state_dir("production")), before);
}

#[test]
fn unbind_forgets_the_binding_and_says_nothing_on_roblox_changed() {
    let project = project_with_sample_state();
    let result = project.state_at("unbind", &["passes.vip", "--env", "production"], DEC_2026);
    assert_eq!(result.code, 0, "{}", result.err);
    assert_eq!(
        result.out,
        "Forgot passes.vip (was 123456) in state for production. Nothing on Roblox was changed.\n"
    );
    assert!(result.requests().is_empty());

    let store = project.store("production");
    let current = runtime().block_on(store.read()).unwrap().unwrap().value;
    assert!(current.resource("passes.vip").is_none());
    assert_eq!(current.resource("experience").unwrap().id, "2345678901");
    assert_eq!(current.resource("places.start").unwrap().id, "508693446");
    assert_eq!(current.serial, 8);
    assert_eq!(runtime().block_on(store.history()).unwrap().len(), 2);
    assert_eq!(runtime().block_on(store.read_lock()).unwrap(), None);
}

#[test]
fn unbind_refuses_an_unbound_address_a_singleton_and_no_state_at_all() {
    let project = project_with_sample_state();
    assert_refused(
        &project,
        "unbind",
        &["passes.nope", "--env", "production"],
        "error: `passes.nope` is not bound in state, so there is nothing to forget\n",
    );
    assert_refused(
        &project,
        "unbind",
        &["experience", "--env", "production"],
        "error: `experience` cannot be bound or unbound by hand: only labelled resources, such as assets.logo, can\n",
    );
    let empty = Project::with_yml(BASE);
    let result = empty.state_at("unbind", &["passes.vip", "--env", "production"], DEC_2026);
    assert_eq!(result.code, 1);
    assert_eq!(
        result.problems(),
        "error: `passes.vip` is not bound in state, so there is nothing to forget\n"
    );
    assert!(!empty.state_dir("production").join("state.json").exists());
}

#[test]
fn bind_and_unbind_need_their_arguments_and_a_known_environment() {
    let project = project_with_sample_state();
    let no_env = project.state("bind", &["assets.logo", "1"]);
    assert_eq!(no_env.code, 64, "{}", no_env.err);
    assert!(no_env.err.contains("--env"), "{}", no_env.err);
    let no_id = project.state("bind", &["assets.logo", "--env", "production"]);
    assert_eq!(no_id.code, 64, "{}", no_id.err);
    let no_address = project.state("unbind", &["--env", "production"]);
    assert_eq!(no_address.code, 64, "{}", no_address.err);
    for (subcommand, args) in [
        ("bind", vec!["assets.logo", "1", "--env", "qa"]),
        ("unbind", vec!["passes.vip", "--env", "qa"]),
    ] {
        let unknown = project.state(subcommand, &args);
        assert_eq!(unknown.code, 1, "{subcommand}");
        assert!(
            unknown.err.contains("unknown environment `qa`"),
            "{}",
            unknown.err
        );
        assert!(unknown.requests().is_empty());
    }
}

// -------------------------------------------------------------- items named by the project

#[test]
fn bind_of_an_item_named_by_the_project_takes_only_its_label_as_the_id() {
    let project = project_with_sample_state();
    assert_refused(
        &project,
        "bind",
        &["configs.Main", "something-else", "--env", "production"],
        "error: configs.Main is named by the project: its ID is its label. Bind it as rollout state bind configs.Main Main.\n",
    );
    assert_refused(
        &project,
        "bind",
        &["languages.es", "spanish", "--env", "production"],
        "error: languages.es is named by the project: its ID is its label. Bind it as rollout state bind languages.es es.\n",
    );
    // With the label as the ID it works.
    let result = project.state_at(
        "bind",
        &["configs.Main", "Main", "--env", "production"],
        DEC_2026,
    );
    assert_eq!(result.code, 0, "{}", result.err);
    let current = runtime()
        .block_on(project.store("production").read())
        .unwrap()
        .unwrap()
        .value;
    assert_eq!(current.resource("configs.Main").unwrap().id, "Main");
    // A kind that is not named by the project takes any ID, as before.
    let result = project.state_at(
        "bind",
        &["assets.logo", "123456", "--env", "production"],
        DEC_2026,
    );
    assert_eq!(result.code, 0, "{}", result.err);
}

#[test]
fn mv_refuses_an_item_named_by_the_project_and_still_moves_a_pass() {
    let project = project_with_sample_state();
    let bound = project.state_at(
        "bind",
        &["configs.Main", "Main", "--env", "production"],
        DEC_2026,
    );
    assert_eq!(bound.code, 0, "{}", bound.err);
    assert_mv_refused(
        &project,
        &["configs.Main", "configs.Other", "--env", "production"],
        "error: configs.Main is named by the project: its label is its name on Roblox, and moving the binding would not rename it.\n",
    );
    let result = project.state_at(
        "mv",
        &["passes.vip", "passes.founder", "--env", "production"],
        DEC_2026,
    );
    assert_eq!(result.code, 0, "{}", result.err);
}

// -------------------------------------------------------------- pending creates

fn project_with_a_pending_create() -> Project {
    let project = Project::with_yml(BASE);
    let mut state = sample_state();
    state.add_pending("passes.new", "2026-12-01T11:00:00Z");
    runtime()
        .block_on(project.store("production").write(&state, None))
        .unwrap();
    project
}

#[test]
fn show_lists_the_creates_that_were_started_and_not_recorded() {
    let project = project_with_a_pending_create();
    let result = project.state("show", &["--env", "production"]);
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(
        result.out.contains(
            "pending creates (started, and the outcome was not recorded; a plan does not create these again):\npasses.new  since 2026-12-01T11:00:00Z\n"
        ),
        "{}",
        result.out
    );
    assert!(result.out.contains("rollout state unbind <address>"));
    let json = project.state("show", &["--env", "production", "--json"]);
    assert!(json.out.contains("pendingCreates"), "{}", json.out);
    assert!(json.out.contains("passes.new"), "{}", json.out);
}

#[test]
fn show_says_what_to_do_for_an_address_that_is_bound_and_pending() {
    // A replacement that was started: the address is bound to the item it would replace, so
    // `bind <address> <id>` is refused, and the text names `--force` and the old ID (round 13, the
    // eleventh review's minor point). It used to say only that `unbind` forgets the binding too.
    let project = project_with_a_started_replacement();
    let result = project.state("show", &["--env", "production"]);
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(
        result
            .out
            .contains("passes.vip  since 2026-12-01T11:00:00Z\n"),
        "{}",
        result.out
    );
    assert!(
        result.out.contains(
            "If one is not bound above and exists on Roblox, adopt it with rollout state bind <address> <id>; if it does not exist, clear it with rollout state unbind <address>.\n"
        ),
        "{}",
        result.out
    );
    assert!(
        result.out.contains(
            "An address that is also bound above is a replacement that was started: the new item may exist, and the address is bound to the item it would replace. Adopt the new item with rollout state bind <address> <id> --force (the item it is bound to then stays on Roblox, unmanaged), or, if there is none, clear the entry and keep the binding with rollout state bind <address> <the ID it is bound to>; rollout state unbind would forget that binding too."
        ),
        "{}",
        result.out
    );
}

#[test]
fn bind_adopts_a_pending_address_and_removes_the_entry() {
    let project = project_with_a_pending_create();
    let result = project.state_at(
        "bind",
        &["passes.new", "777", "--env", "production"],
        DEC_2026,
    );
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(
        result
            .out
            .starts_with("Bound passes.new to 777 in state for production.")
    );
    assert!(result.out.contains("is cleared"), "{}", result.out);
    let current = runtime()
        .block_on(project.store("production").read())
        .unwrap()
        .unwrap()
        .value;
    assert_eq!(current.resource("passes.new").unwrap().id, "777");
    assert!(current.pending.is_empty());
    assert!(result.requests().is_empty());
}

#[test]
fn unbind_clears_a_pending_address_that_is_not_bound() {
    let project = project_with_a_pending_create();
    let result = project.state_at("unbind", &["passes.new", "--env", "production"], DEC_2026);
    assert_eq!(result.code, 0, "{}", result.err);
    assert_eq!(
        result.out,
        "Cleared the create of passes.new that a run started and did not record, in state for production. Nothing on Roblox was changed. The next plan offers to create it again if rollout.yml still names it.\n"
    );
    let current = runtime()
        .block_on(project.store("production").read())
        .unwrap()
        .unwrap()
        .value;
    assert!(current.pending.is_empty());
    assert!(current.resource("passes.new").is_none());
    assert_eq!(current.resource("passes.vip").unwrap().id, "123456");
    assert!(result.requests().is_empty());
    // An address that is neither bound nor pending is still refused.
    let again = project.state_at("unbind", &["passes.new", "--env", "production"], DEC_2026);
    assert_eq!(again.code, 1);
    assert_eq!(
        again.problems(),
        "error: `passes.new` is not bound in state, so there is nothing to forget\n"
    );
}

// ------------------ binding over a binding (round 11, fix 2: the tenth review's finding)

/// What `state bind` says when the address is bound to 123456 and the ID is another.
const REFUSED_OVER_123456: &str = "error: `passes.vip` is already bound to 123456; run `rollout state unbind passes.vip` first if it should stand for something else, or pass --force to replace the binding. Either way 123456 stays on Roblox, unmanaged: rollout stops managing it, and nothing removes it.\n";

/// The sample state, in which `passes.vip` is bound to 123456, and a replacement of it was started
/// and never recorded: the new item may exist, and the old one is still bound.
fn project_with_a_started_replacement() -> Project {
    let project = Project::with_yml(BASE);
    let mut state = sample_state();
    state.add_pending("passes.vip", "2026-12-01T11:00:00Z");
    runtime()
        .block_on(project.store("production").write(&state, None))
        .unwrap();
    project
}

#[test]
fn bind_over_an_address_with_a_started_replacement_is_refused_without_force() {
    // Adopting the new item with `bind` used to replace the binding to the old one without a word,
    // and nothing named the old item again.
    let project = project_with_a_started_replacement();
    assert_refused(
        &project,
        "bind",
        &["passes.vip", "777", "--env", "production"],
        REFUSED_OVER_123456,
    );
}

#[test]
fn bind_with_force_replaces_the_binding_and_says_which_id_it_replaced() {
    let project = project_with_a_started_replacement();
    let result = project.state_at(
        "bind",
        &["passes.vip", "777", "--force", "--env", "production"],
        DEC_2026,
    );
    assert_eq!(result.code, 0, "{}", result.err);
    assert_eq!(
        result.out,
        "Bound passes.vip to 777 in state for production. Add it to rollout.yml, then run rollout plan to see how it differs.\nReplaced the binding to 123456: that item is still on Roblox, and rollout no longer manages it.\nThe create of passes.vip that a run started and did not record is cleared.\n"
    );
    let current = runtime()
        .block_on(project.store("production").read())
        .unwrap()
        .unwrap()
        .value;
    let vip = current.resource("passes.vip").unwrap();
    assert_eq!(vip.id, "777");
    assert!(vip.files.is_empty(), "the old item's files are not 777's");
    assert!(current.pending.is_empty());
    assert!(result.requests().is_empty());
}

#[test]
fn bind_over_a_binding_that_is_not_pending_needs_force_too() {
    let project = project_with_sample_state();
    assert_refused(
        &project,
        "bind",
        &["passes.vip", "999", "--env", "production"],
        REFUSED_OVER_123456,
    );
    let result = project.state_at(
        "bind",
        &["passes.vip", "999", "--force", "--env", "production"],
        DEC_2026,
    );
    assert_eq!(result.code, 0, "{}", result.err);
    assert_eq!(
        result.out,
        "Bound passes.vip to 999 in state for production. Add it to rollout.yml, then run rollout plan to see how it differs.\nReplaced the binding to 123456: that item is still on Roblox, and rollout no longer manages it.\n"
    );
}

#[test]
fn bind_to_the_id_the_address_has_settles_a_started_replacement_without_force() {
    // The person says the old item is the one the address stands for: nothing is replaced, so
    // nothing is refused, and the entry for the replacement that was started is cleared.
    let project = project_with_a_started_replacement();
    let result = project.state_at(
        "bind",
        &["passes.vip", "123456", "--env", "production"],
        DEC_2026,
    );
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(!result.out.contains("Replaced"), "{}", result.out);
    assert!(result.out.contains("is cleared"), "{}", result.out);
    let current = runtime()
        .block_on(project.store("production").read())
        .unwrap()
        .unwrap()
        .value;
    assert_eq!(
        current.resource("passes.vip"),
        sample_state().resource("passes.vip"),
        "the binding, with its file, is as it was"
    );
    assert!(current.pending.is_empty());
}

#[test]
fn force_on_an_address_that_is_not_bound_is_harmless() {
    let project = project_with_sample_state();
    let result = project.state_at(
        "bind",
        &["assets.logo", "5", "--force", "--env", "production"],
        DEC_2026,
    );
    assert_eq!(result.code, 0, "{}", result.err);
    assert_eq!(
        result.out,
        "Bound assets.logo to 5 in state for production. Add it to rollout.yml, then run rollout plan to see how it differs.\n"
    );
}

// -------------------------------------------------------------- lock owners

#[test]
fn a_lock_held_under_the_name_an_older_command_would_have_had_is_not_taken() {
    // The same mistake as in apply: `rollout-<pid>-<second>` is a name another machine's run can
    // have, and a matching owner used to replace a live lock.
    let project = project_with_sample_state();
    let store = project.store("production");
    let other = format!("rollout-{}-{DEC_2026}", std::process::id());
    let lock = LockRecord {
        owner: other,
        acquired_at: DEC_2026,
        expires_at: DEC_2026 + 600,
        note: Some("apply".to_owned()),
    };
    assert!(runtime().block_on(store.create_lock(&lock)).unwrap());
    let before = directory_listing(&project.state_dir("production"));
    for (subcommand, args) in [
        ("bind", vec!["assets.logo", "1", "--env", "production"]),
        ("unbind", vec!["passes.vip", "--env", "production"]),
        (
            "mv",
            vec!["passes.vip", "passes.founder", "--env", "production"],
        ),
    ] {
        let result = project.state_at(subcommand, &args, DEC_2026);
        assert_eq!(result.code, 1, "{subcommand}: {}", result.err);
        assert!(
            result.problems().contains("holds the lock on production"),
            "{subcommand}: {}",
            result.err
        );
    }
    assert_eq!(runtime().block_on(store.read_lock()).unwrap(), Some(lock));
    assert_eq!(directory_listing(&project.state_dir("production")), before);
}

#[test]
fn no_command_makes_its_lock_owner_by_hand() {
    // Every command that takes the lock gets its owner from `rollout_state::new_lock_owner`.
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "rs") {
            continue;
        }
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if name.ends_with("tests.rs") {
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(
            !text.contains("format!(\"rollout-{}"),
            "{name} makes a lock owner by hand"
        );
    }
}

#[test]
fn mv_refuses_an_address_with_a_pending_create_and_says_how_to_settle_it() {
    let project = Project::with_yml(BASE);
    let mut state = sample_state();
    state.add_pending("passes.vip", "2026-12-01T11:00:00Z");
    runtime()
        .block_on(project.store("production").write(&state, None))
        .unwrap();
    assert_mv_refused(
        &project,
        &["passes.vip", "passes.founder", "--env", "production"],
        &format!("error: {}\n", MV_PENDING_VIP),
    );
}

/// What `state mv` says of `passes.vip` when it has a create whose outcome is not recorded. The
/// address may be bound (a replacement that was started), and then `bind` needs `--force`
/// (round 13, the eleventh review's minor point).
const MV_PENDING_VIP: &str = "`passes.vip` has a create whose outcome is not recorded, so it cannot be moved or moved onto. Settle it first. If passes.vip is not bound: `rollout state bind passes.vip <id>` if the item exists on Roblox, or `rollout state unbind passes.vip` if it does not. If passes.vip is bound to an item (a replacement was started: rollout state show says so): `rollout state bind passes.vip <id> --force` if the new item exists on Roblox (the item it is bound to then stays there, unmanaged), or `rollout state bind passes.vip <the ID it is bound to>` if it does not, which keeps the binding and clears the entry.";

#[test]
fn mv_refuses_a_started_replacement_and_its_advice_works_for_a_bound_address() {
    // The address is bound to 123456 and a replacement of it was started. The message's second case
    // is the one for it: `bind <id>` alone is refused, `--force` replaces the binding, and the old
    // ID again clears the entry and keeps the binding.
    let project = project_with_a_started_replacement();
    assert_mv_refused(
        &project,
        &["passes.vip", "passes.founder", "--env", "production"],
        &format!("error: {MV_PENDING_VIP}\n"),
    );
    assert_refused(
        &project,
        "bind",
        &["passes.vip", "777", "--env", "production"],
        REFUSED_OVER_123456,
    );
    let kept = project.state_at(
        "bind",
        &["passes.vip", "123456", "--env", "production"],
        DEC_2026,
    );
    assert_eq!(kept.code, 0, "{}", kept.err);
    assert!(kept.out.contains("is cleared"), "{}", kept.out);
}

// ------------------------------------------------------------ a damaged lock record

#[test]
fn unlock_says_a_damaged_lock_record_is_damaged_and_force_removes_it() {
    for (name, content) in [
        ("empty", ""),
        ("half", "{\"owner\": \"ci\", \"acquiredAt\": 12"),
    ] {
        let project = Project::with_yml(BASE);
        project.write(".rollout/state/production/lock.json", content);
        let said = "the lock record for production is damaged; run rollout state unlock --env production --force";
        let refused = project.state("unlock", &["--env", "production"]);
        assert_eq!(refused.code, 1, "{name}: {}", refused.out);
        assert!(
            refused.err.contains(&format!("error: {said}\n")),
            "{name}: {}",
            refused.err
        );
        assert!(project.state_dir("production").join("lock.json").exists());
        let forced = project.state("unlock", &["--env", "production", "--force"]);
        assert_eq!(forced.code, 0, "{name}: {}", forced.err);
        assert_eq!(
            forced.out, "removed the damaged lock record on production\n",
            "{name}"
        );
        assert!(!project.state_dir("production").join("lock.json").exists());
        // Free again: another run can take it.
        let rt = runtime();
        let store = project.store("production");
        rt.block_on(rollout_state::acquire_lock(&store, "next", 1000, 600, None))
            .unwrap();
    }
}

#[test]
fn the_commands_that_take_the_lock_name_the_damage_and_the_way_out() {
    let project = Project::with_yml(BASE);
    project.write(".rollout/state/production/lock.json", "");
    let said = "error: the lock record for production is damaged; run rollout state unlock --env production --force\n";
    let bind = project.state("bind", &["passes.vip", "111", "--env", "production"]);
    assert_eq!(bind.code, 1, "{}", bind.err);
    assert!(bind.err.contains(said), "{}", bind.err);
}

// ------------------------------------------------------------ the replaced state is kept

#[test]
fn rollback_saves_the_state_it_replaces_before_it_changes_anything_and_push_from_restores_it() {
    let project = Project::with_yml(BASE);
    let store = project.store("production");
    let rt = runtime();
    let mut s1 = State::new();
    s1.bind("passes.old", "555");
    s1.stamp("rollout 0.1.0", "2026-11-29T09:15:00Z");
    let v1 = rt.block_on(store.write(&s1, None)).unwrap();
    let mut s2 = s1.clone();
    s2.bind("passes.new", "777");
    s2.stamp("rollout 0.1.0", "2026-11-30T09:15:00Z");
    rt.block_on(store.write(&s2, Some(&v1))).unwrap();

    // Without --yes nothing is changed and nothing is kept.
    let dry = project.state("rollback", &[&v1, "--env", "production"]);
    assert_eq!(dry.code, 1);
    assert!(!project.0.join(".rollout").join("rollback").exists());

    let done = project.state_at("rollback", &[&v1, "--env", "production", "--yes"], DEC_2026);
    assert_eq!(done.code, 0, "{}", done.err);
    let kept = project
        .0
        .join(".rollout")
        .join("rollback")
        .join("production-serial-2.json");
    assert!(
        done.out.contains(&format!(
            "The state this replaces is kept in {}.",
            kept.display()
        )),
        "{}",
        done.out
    );
    // The file is the state that was replaced, and a state file.
    let replaced = std::fs::read_to_string(&kept).unwrap();
    let (parsed, _) = State::from_json_str(&replaced).unwrap();
    assert!(parsed.resource("passes.new").is_some());
    assert!(
        rt.block_on(store.read())
            .unwrap()
            .unwrap()
            .value
            .resource("passes.new")
            .is_none()
    );

    // push --from shows the difference, asks, and then writes it as the new current state.
    let file = kept.to_str().unwrap();
    let asked = project.state("push", &["--from", file, "--env", "production"]);
    assert_eq!(asked.code, 1, "{}", asked.err);
    assert!(
        asked.out.contains("  + passes.new  ->  777"),
        "{}",
        asked.out
    );
    assert!(
        asked.out.contains("Run again with --yes to restore."),
        "{}",
        asked.out
    );
    assert!(
        rt.block_on(store.read())
            .unwrap()
            .unwrap()
            .value
            .resource("passes.new")
            .is_none()
    );
    let restored = project.state_at(
        "push",
        &["--from", file, "--env", "production", "--yes"],
        DEC_2026 + 60,
    );
    assert_eq!(restored.code, 0, "{}", restored.err);
    assert!(
        restored
            .out
            .contains("Restored. State for production is now version"),
        "{}",
        restored.out
    );
    let now = rt.block_on(store.read()).unwrap().unwrap();
    assert!(now.value.resource("passes.new").is_some());
    assert!(now.value.serial > 3, "serial raised: {}", now.value.serial);
    assert_eq!(rt.block_on(store.read_lock()).unwrap(), None);
}

#[test]
fn push_from_a_file_that_is_not_a_state_is_refused_and_changes_nothing() {
    let project = Project::with_yml(BASE);
    project.write("notes.json", "{\"hello\": \"world\"}");
    project.write("broken.json", "not json at all");
    let store = project.store("production");
    let rt = runtime();
    let mut s1 = State::new();
    s1.bind("passes.old", "555");
    let v1 = rt.block_on(store.write(&s1, None)).unwrap();
    for name in ["notes.json", "broken.json", "missing.json"] {
        let file = project.0.join(name);
        let result = project.state(
            "push",
            &[
                "--from",
                file.to_str().unwrap(),
                "--env",
                "production",
                "--yes",
            ],
        );
        assert_eq!(result.code, 1, "{name}: {}{}", result.out, result.err);
        assert!(
            result.err.contains("not a rollout state file")
                || result.err.contains("could not read"),
            "{name}: {}",
            result.err
        );
    }
    assert_eq!(rt.block_on(store.read()).unwrap().unwrap().version, v1);
}

#[test]
fn from_and_yes_belong_to_push() {
    let project = Project::with_yml(BASE);
    let pull = project.state("pull", &["--from", "x.json", "--env", "production"]);
    assert_eq!(pull.code, 1);
    assert!(pull.err.contains("are for push"), "{}", pull.err);
    let lone = project.state("push", &["--yes", "--env", "production"]);
    assert_eq!(lone.code, 1);
    assert!(lone.err.contains("push --from"), "{}", lone.err);
}

// ---------------------------------------------------------------------------------------------
// Round 9, fix 3: a lock past its expiry is held until a grace of sixty seconds has passed.
// ---------------------------------------------------------------------------------------------

/// A lock that ran out at `DEC_2026` (2026-12-01T10:00:00Z) in the production folder.
fn lock_that_ran_out(project: &Project) -> LockRecord {
    let lock = LockRecord {
        owner: "ci-runner".to_owned(),
        acquired_at: DEC_2026 - 600,
        expires_at: DEC_2026,
        note: None,
    };
    assert!(
        runtime()
            .block_on(project.store("production").create_lock(&lock))
            .unwrap()
    );
    lock
}

const WITHIN_THE_GRACE: &str =
    "expired at 2026-12-01T10:00:00Z; it can be taken over at 2026-12-01T10:01:00Z";

#[test]
fn unlock_leaves_a_lock_within_the_grace_and_says_when_it_can_be_taken_over() {
    let project = Project::with_yml(BASE);
    let lock = lock_that_ran_out(&project);
    let store = project.store("production");
    for past in [0, 1, 30, 59] {
        let result = project.state_at("unlock", &["--env", "production"], DEC_2026 + past);
        assert_eq!(result.code, 1, "{past}: {}", result.err);
        assert!(result.out.is_empty(), "{past}: {}", result.out);
        assert!(result.err.contains("ci-runner"), "{past}: {}", result.err);
        assert!(
            result.err.contains(WITHIN_THE_GRACE),
            "{past}: {}",
            result.err
        );
        assert!(result.err.contains("--force"), "{past}: {}", result.err);
        assert_eq!(
            runtime().block_on(store.read_lock()).unwrap(),
            Some(lock.clone()),
            "{past}"
        );
    }
    // Sixty seconds past the expiry it goes through, as an expired lock always has.
    let result = project.state_at("unlock", &["--env", "production"], DEC_2026 + 60);
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(
        result.out.contains("removed expired lock on production"),
        "{}",
        result.out
    );
    assert_eq!(runtime().block_on(store.read_lock()).unwrap(), None);
}

#[test]
fn unlock_with_force_ignores_the_grace() {
    let project = Project::with_yml(BASE);
    lock_that_ran_out(&project);
    let result = project.state_at("unlock", &["--env", "production", "--force"], DEC_2026 + 30);
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(
        result.out.contains("removed lock on production") && result.out.contains("ci-runner"),
        "{}",
        result.out
    );
    assert_eq!(
        runtime()
            .block_on(project.store("production").read_lock())
            .unwrap(),
        None
    );
}

#[test]
fn a_command_that_takes_the_lock_says_when_a_lock_within_the_grace_can_be_taken_over() {
    let project = Project::with_yml(BASE);
    let lock = lock_that_ran_out(&project);
    let result = project.state_at(
        "bind",
        &["passes.vip", "123", "--env", "production"],
        DEC_2026 + 30,
    );
    assert_eq!(result.code, 1);
    assert_eq!(
        result.problems(),
        format!(
            "error: another apply holds the lock on production (owner ci-runner, {WITHIN_THE_GRACE}). If that run is dead, run rollout state unlock --env production --force.\n"
        )
    );
    assert_eq!(
        runtime()
            .block_on(project.store("production").read_lock())
            .unwrap(),
        Some(lock)
    );
    // After the grace the lock is taken over, and the binding is made.
    let result = project.state_at(
        "bind",
        &["passes.vip", "123", "--env", "production"],
        DEC_2026 + 60,
    );
    assert_eq!(result.code, 0, "{}", result.err);
}

// ------------------ two addresses for one item (round 15, fix 2: the twelfth review's finding 3)

/// What `state bind` says when the section already has the ID under another address.
const REFUSED_FOR_123456_UNDER_VIP: &str = "error: `passes.vip` is bound to 123456 already, so binding `passes.founder` to it too would make two labels stand for one item, and taking either out of rollout.yml would remove the item the other still wants. To move the binding to `passes.founder`, run `rollout state mv passes.vip passes.founder`; to have both stand for it all the same, pass --force.\n";

#[test]
fn bind_refuses_an_id_that_another_address_of_the_section_is_bound_to_and_changes_nothing() {
    // `passes.vip` is bound to 123456. A second label for the same pass was the way for a person who
    // followed the plan's advice to make taking out one of them remove the item the other wanted.
    let project = project_with_sample_state();
    assert_refused(
        &project,
        "bind",
        &["passes.founder", "123456", "--env", "production"],
        REFUSED_FOR_123456_UNDER_VIP,
    );
    let current = runtime()
        .block_on(project.store("production").read())
        .unwrap()
        .unwrap()
        .value;
    assert!(current.resource("passes.founder").is_none());
    assert_eq!(
        current.resource("passes.vip"),
        sample_state().resource("passes.vip")
    );
}

#[test]
fn bind_with_force_binds_it_and_says_both_addresses_now_stand_for_one_item() {
    let project = project_with_sample_state();
    let result = project.state_at(
        "bind",
        &["passes.founder", "123456", "--force", "--env", "production"],
        DEC_2026,
    );
    assert_eq!(result.code, 0, "{}", result.err);
    assert_eq!(
        result.out,
        "Bound passes.founder to 123456 in state for production. Add it to rollout.yml, then run rollout plan to see how it differs.\npasses.vip is bound to 123456 too: both addresses now stand for one item, so taking either out of rollout.yml removes the item the other still wants.\n"
    );
    let current = runtime()
        .block_on(project.store("production").read())
        .unwrap()
        .unwrap()
        .value;
    assert_eq!(current.resource("passes.founder").unwrap().id, "123456");
    assert_eq!(
        current.resource("passes.vip"),
        sample_state().resource("passes.vip"),
        "the other address is as it was"
    );
    assert!(result.requests().is_empty());
}

#[test]
fn the_refusal_for_an_address_with_a_started_create_says_to_clear_its_record() {
    // The create of `passes.founder` was started and never recorded; the pass is bound under
    // `passes.vip`. Binding the entry's address to it too would be two labels for one pass.
    let project = Project::with_yml(BASE);
    let mut state = sample_state();
    state.add_pending("passes.founder", "2026-12-01T11:00:00Z");
    runtime()
        .block_on(project.store("production").write(&state, None))
        .unwrap();
    assert_refused(
        &project,
        "bind",
        &["passes.founder", "123456", "--env", "production"],
        "error: `passes.vip` is bound to 123456 already, so binding `passes.founder` to it too would make two labels stand for one item, and taking either out of rollout.yml would remove the item the other still wants. The create of `passes.founder` that is waiting may be that item: it has a label already, so clear the record with `rollout state unbind passes.founder`. To have both stand for it all the same, pass --force.\n",
    );
    // The advice works: the record is cleared and the pass is as it was.
    let cleared = project.state_at(
        "unbind",
        &["passes.founder", "--env", "production"],
        DEC_2026,
    );
    assert_eq!(cleared.code, 0, "{}", cleared.err);
    let current = runtime()
        .block_on(project.store("production").read())
        .unwrap()
        .unwrap()
        .value;
    assert!(current.pending.is_empty());
    assert_eq!(current.resource("passes.vip").unwrap().id, "123456");
}

/// What `state bind` says of the create that waits, when the label is in `rollout.yml` still.
const REFUSED_FOR_A_WAITING_LABEL_IN_THE_PROJECT: &str = "error: `passes.vip` is bound to 123456 already, so binding `passes.founder` to it too would make two labels stand for one item, and taking either out of rollout.yml would remove the item the other still wants. The create of `passes.founder` that is waiting may be that item: it has a label already, so its record is what to clear, with `rollout state unbind passes.founder`. But `passes.founder` is still in rollout.yml, so take it out of the file first: with its record cleared and the label still there, the next apply creates it again, and Roblox either answers with this same item, which apply refuses to bind a second time, or makes another, which most kinds cannot delete and a campaign spends again. To give the item the label `passes.founder` instead of `passes.vip`, take `passes.founder` out of rollout.yml, clear the record, run `rollout state mv passes.vip passes.founder`, and rename the label in rollout.yml. To have both stand for it all the same, pass --force.\n";

#[test]
fn the_refusal_for_a_waiting_label_that_is_still_in_the_project_says_to_take_it_out_first() {
    // Round 16, the thirteenth review's finding 2. The record of `passes.founder` is what to clear,
    // and the advice used to stop there. With `founder` still in rollout.yml, the next apply created
    // it again: Roblox gave back the same item (within a day, by the key of the create) and apply
    // bound it under both labels, or, later, made a second one.
    let project = Project::with_yml(&format!(
        "{BASE}passes:\n  vip:\n    name: VIP\n  founder:\n    name: Founder\n"
    ));
    let mut state = sample_state();
    state.add_pending("passes.founder", "2026-12-01T11:00:00Z");
    runtime()
        .block_on(project.store("production").write(&state, None))
        .unwrap();
    assert_refused(
        &project,
        "bind",
        &["passes.founder", "123456", "--env", "production"],
        REFUSED_FOR_A_WAITING_LABEL_IN_THE_PROJECT,
    );
    // The entry is still there: nothing was cleared by the refusal.
    let current = runtime()
        .block_on(project.store("production").read())
        .unwrap()
        .unwrap()
        .value;
    assert!(current.is_pending("passes.founder"));
}

#[test]
fn a_label_that_a_fragment_holds_is_a_label_of_the_project_for_a_bind() {
    // Fragments: `founder` is in a file that rollout.yml includes, not in rollout.yml. It is in the
    // project all the same, and the refusal says to take it out of the file first, as it does for
    // a label written in rollout.yml.
    let project = Project::with_yml(&format!(
        "{BASE}passes:\n  vip:\n    name: VIP\n  $include: shop/founder.pass.yml\n"
    ));
    project.write("shop/founder.pass.yml", "name: Founder\n");
    let mut state = sample_state();
    state.add_pending("passes.founder", "2026-12-01T11:00:00Z");
    runtime()
        .block_on(project.store("production").write(&state, None))
        .unwrap();
    assert_refused(
        &project,
        "bind",
        &["passes.founder", "123456", "--env", "production"],
        REFUSED_FOR_A_WAITING_LABEL_IN_THE_PROJECT,
    );
    // And a label that no file has is not in the project, so the other refusal is the one given.
    let without = Project::with_yml(&format!(
        "{BASE}passes:\n  vip:\n    name: VIP\n  $include: shop/other.pass.yml\n"
    ));
    without.write("shop/other.pass.yml", "name: Other\n");
    runtime()
        .block_on(without.store("production").write(&state, None))
        .unwrap();
    let result = without.state_at(
        "bind",
        &["passes.founder", "123456", "--env", "production"],
        DEC_2026,
    );
    assert_eq!(result.code, 1, "{}", result.err);
    assert!(
        !result.problems().contains("is still in rollout.yml"),
        "{}",
        result.problems()
    );
}

#[test]
fn the_label_is_in_the_project_for_the_environment_that_names_it_and_not_for_another() {
    // The environment's own overrides count, as they do for every other command: `founder` is in
    // production's project and not in staging's.
    let project = Project::with_yml(
        "environments:\n  production:\n    universe: 100\n    branches: [no-such-branch-xyz]\n    overrides:\n      passes:\n        founder:\n          name: Founder\n  staging:\n    universe: 200\n    branches: [no-such-branch-abc]\nstate: local\npasses:\n  vip:\n    name: VIP\n",
    );
    for (environment, in_project) in [("production", true), ("staging", false)] {
        let mut state = sample_state();
        state.add_pending("passes.founder", "2026-12-01T11:00:00Z");
        runtime()
            .block_on(project.store(environment).write(&state, None))
            .unwrap();
        let result = project.state_at(
            "bind",
            &["passes.founder", "123456", "--env", environment],
            DEC_2026,
        );
        assert_eq!(result.code, 1, "{environment}: {}", result.err);
        assert_eq!(
            result.problems().contains("is still in rollout.yml"),
            in_project,
            "{environment}: {}",
            result.problems()
        );
    }
}

#[test]
fn bind_of_an_id_that_only_another_section_has_is_not_refused() {
    // `passes.vip` is 123456, and so would `assets.logo` be: they are two different kinds of item.
    let project = project_with_sample_state();
    let result = project.state_at(
        "bind",
        &["assets.logo", "123456", "--env", "production"],
        DEC_2026,
    );
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(!result.out.contains("too"), "{}", result.out);
}

#[test]
fn moving_a_binding_with_mv_is_the_way_to_give_an_item_another_label() {
    // What the refusal advises: the binding moves, with its files, and nothing stands for the item
    // twice.
    let project = project_with_sample_state();
    let result = project.state_at(
        "mv",
        &["passes.vip", "passes.founder", "--env", "production"],
        DEC_2026,
    );
    assert_eq!(result.code, 0, "{}", result.err);
    let current = runtime()
        .block_on(project.store("production").read())
        .unwrap()
        .unwrap()
        .value;
    assert!(current.resource("passes.vip").is_none());
    assert_eq!(current.resource("passes.founder").unwrap().id, "123456");
}

// -------------------------------------------------------------- an ID made of pieces

const ENTRY_TABLE: &str = "3f2c0a52-5b0f-4d6a-9c1e-7a5b8e2d4f10";

#[test]
fn bind_of_an_entry_takes_only_an_id_with_the_pieces_of_the_kinds_id() {
    let project = project_with_sample_state();
    // A `/` in a part left unescaped: five pieces where a localization entry's ID has four, which would
    // name another entry when a call takes the pieces apart.
    assert_refused(
        &project,
        "bind",
        &[
            "localizationEntries.menuPlay",
            &format!("{ENTRY_TABLE}/menu/play//Play"),
            "--env",
            "production",
        ],
        &format!(
            "error: the ID `{ENTRY_TABLE}/menu/play//Play` has 5 pieces, and the ID of a localizationEntry has 4: a `/` inside a part is written `%2F`, and an ID with another number of pieces would name another item.\n"
        ),
    );
    assert_refused(
        &project,
        "bind",
        &[
            "localizationEntries.menuPlay",
            "no-slash",
            "--env",
            "production",
        ],
        "error: the ID `no-slash` has 1 piece, and the ID of a localizationEntry has 4: a `/` inside a part is written `%2F`, and an ID with another number of pieces would name another item.\n",
    );
    // With the slash written as `%2F`, and the table in capitals, it works, and state holds the table in
    // the one form the plan lists it by.
    let upper = ENTRY_TABLE.to_ascii_uppercase();
    let result = project.state_at(
        "bind",
        &[
            "localizationEntries.menuPlay",
            &format!("{upper}/menu%2Fplay//Play"),
            "--env",
            "production",
        ],
        DEC_2026,
    );
    assert_eq!(result.code, 0, "{}", result.err);
    let current = runtime()
        .block_on(project.store("production").read())
        .unwrap()
        .unwrap()
        .value;
    assert_eq!(
        current.resource("localizationEntries.menuPlay").unwrap().id,
        format!("{ENTRY_TABLE}/menu%2Fplay//Play")
    );
}

// -------------------------------------------------------------- round 30: what a settled create carries

fn project_with_a_started_thumbnail_replacement() -> Project {
    let project = Project::with_yml(BASE);
    let mut state = sample_state();
    state.bind("homepageThumbnails.hero", "t-old");
    state.add_pending_for(
        "homepageThumbnails.hero",
        "2026-12-01T11:00:00Z",
        [("image".to_owned(), "sha-new".to_owned())]
            .into_iter()
            .collect(),
        Some("t-old".to_owned()),
    );
    runtime()
        .block_on(project.store("production").write(&state, None))
        .unwrap();
    project
}

#[test]
fn show_says_what_binding_the_new_item_of_a_started_upload_carries() {
    let project = project_with_a_started_thumbnail_replacement();
    let result = project.state("show", &["--env", "production"]);
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(
        result.out.contains(
            "homepageThumbnails.hero  since 2026-12-01T11:00:00Z\n    sent image: binding the new item records the file as its own, so a plan does not upload it again\n    replaces t-old: binding the new item with --force records t-old for removal once the new item is approved\n"
        ),
        "{}",
        result.out
    );
}

#[test]
fn bind_force_of_a_started_upload_says_what_it_recorded() {
    let project = project_with_a_started_thumbnail_replacement();
    let result = project.state_at(
        "bind",
        &[
            "homepageThumbnails.hero",
            "t-new",
            "--force",
            "--env",
            "production",
        ],
        DEC_2026,
    );
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(
        result
            .out
            .contains("The file the create sent (image) is recorded as t-new's, so the next plan does not upload it again.\n"),
        "{}",
        result.out
    );
    assert!(
        result.out.contains(
            "t-old, the item that was replaced, is recorded as homepageThumbnails.hero~old=t-new: the next plan removes it once t-new is approved. To keep it on Roblox instead, run rollout state unbind homepageThumbnails.hero~old=t-new.\n"
        ),
        "{}",
        result.out
    );
    assert!(
        !result.out.contains("rollout no longer manages it"),
        "{}",
        result.out
    );
    let current = runtime()
        .block_on(project.store("production").read())
        .unwrap()
        .unwrap()
        .value;
    assert_eq!(
        current
            .resource("homepageThumbnails.hero~old=t-new")
            .map(|b| b.id.as_str()),
        Some("t-old")
    );
}

// -------------------------------------------------------------- round 31: adopting with the project's file

const WITH_HERO: &str = "\
environments:
  production:
    universe: 100
    branches: [no-such-branch-xyz]
state: local
homepageThumbnails:
  hero:
    image: art/hero.png
  noImage: {}
";

fn project_with_a_thumbnail_label() -> Project {
    let project = Project::with_yml(WITH_HERO);
    project.write("art/hero.png", "HERO-PNG");
    project
}

fn file_hash(project: &Project, name: &str) -> String {
    rollout_engine::file_sha256(&project.0.join(name)).unwrap()
}

fn saved(project: &Project) -> State {
    runtime()
        .block_on(project.store("production").read())
        .unwrap()
        .unwrap()
        .value
}

#[test]
fn bind_with_file_is_current_records_the_projects_file_as_the_items_and_says_so() {
    let project = project_with_a_thumbnail_label();
    let result = project.state_at(
        "bind",
        &[
            "homepageThumbnails.hero",
            "t-1",
            "--file-is-current",
            "--env",
            "production",
        ],
        DEC_2026,
    );
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(
        result
            .out
            .contains("Bound homepageThumbnails.hero to t-1 in state for production."),
        "{}",
        result.out
    );
    assert!(
        result.out.contains("Recorded the file the project names now (image: art/hero.png) as t-1's own, so the next plan has no change for it and uploads nothing."),
        "{}",
        result.out
    );
    assert!(result.requests().is_empty());
    let hero = saved(&project)
        .resource("homepageThumbnails.hero")
        .cloned()
        .unwrap();
    assert_eq!(hero.id, "t-1");
    assert_eq!(
        hero.files["image"].sha256,
        file_hash(&project, "art/hero.png")
    );
    assert_eq!(
        hero.files["image"].remote_id,
        rollout_state::UNREAD_FILE_IDENTITY
    );
}

#[test]
fn bind_with_file_is_current_replaces_the_file_record_of_a_label_bound_to_the_same_id() {
    let project = project_with_a_thumbnail_label();
    let mut state = State::new();
    state.bind("homepageThumbnails.hero", "t-1");
    state.bind_file(
        "homepageThumbnails.hero",
        "image",
        FileBinding::new("sha-of-the-download", "9001", false),
    );
    runtime()
        .block_on(project.store("production").write(&state, None))
        .unwrap();
    let result = project.state_at(
        "bind",
        &[
            "homepageThumbnails.hero",
            "t-1",
            "--file-is-current",
            "--env",
            "production",
        ],
        DEC_2026,
    );
    assert_eq!(result.code, 0, "{}", result.err);
    let hero = saved(&project)
        .resource("homepageThumbnails.hero")
        .cloned()
        .unwrap();
    assert_eq!(
        hero.files["image"].sha256,
        file_hash(&project, "art/hero.png")
    );
    assert_eq!(
        hero.files["image"].remote_id,
        rollout_state::UNREAD_FILE_IDENTITY
    );
    // Without the flag the same bind is still refused.
    let again = project.state_at(
        "bind",
        &["homepageThumbnails.hero", "t-1", "--env", "production"],
        DEC_2026,
    );
    assert_eq!(again.code, 1, "{}", again.out);
}

#[test]
fn bind_with_file_is_current_is_refused_where_there_is_no_file_to_record_and_saves_nothing() {
    let project = project_with_a_thumbnail_label();
    let before = directory_listing(&project.state_dir("production"));
    // A kind with no file property.
    let none = project.state_at(
        "bind",
        &[
            "homepagePersonalizations.main",
            "c-1",
            "--file-is-current",
            "--env",
            "production",
        ],
        DEC_2026,
    );
    assert_eq!(none.code, 1, "{}", none.out);
    assert!(
        none.err.contains("--file-is-current is for a label whose kind has a file property, and the kind of homepagePersonalizations (homepagePersonalization) has none"),
        "{}",
        none.err
    );
    // A label the project does not have.
    let absent = project.state_at(
        "bind",
        &[
            "homepageThumbnails.other",
            "t-2",
            "--file-is-current",
            "--env",
            "production",
        ],
        DEC_2026,
    );
    assert_eq!(absent.code, 1, "{}", absent.out);
    assert!(
        absent
            .err
            .contains("homepageThumbnails.other is not in rollout.yml for production"),
        "{}",
        absent.err
    );
    // A label with no file set.
    let bare = project.state_at(
        "bind",
        &[
            "homepageThumbnails.noImage",
            "t-3",
            "--file-is-current",
            "--env",
            "production",
        ],
        DEC_2026,
    );
    assert_eq!(bare.code, 1, "{}", bare.out);
    assert!(bare.err.contains("names no file (image)"), "{}", bare.err);
    // A file that is not there.
    std::fs::remove_file(project.0.join("art/hero.png")).unwrap();
    let missing = project.state_at(
        "bind",
        &[
            "homepageThumbnails.hero",
            "t-1",
            "--file-is-current",
            "--env",
            "production",
        ],
        DEC_2026,
    );
    assert_eq!(missing.code, 1, "{}", missing.out);
    assert!(
        missing.err.contains("cannot read art/hero.png"),
        "{}",
        missing.err
    );
    assert_eq!(directory_listing(&project.state_dir("production")), before);
    assert!(none.requests().is_empty() && absent.requests().is_empty());
}

#[test]
fn binding_a_label_back_to_the_old_thumbnail_says_what_was_put_back_and_what_became_of_the_new_one()
{
    let project = project_with_a_thumbnail_label();
    let mut state = State::new();
    state.bind("homepageThumbnails.hero", "t-new");
    state.bind_file(
        "homepageThumbnails.hero",
        "image",
        FileBinding::new("sha-new", "9002", false),
    );
    state.bind("homepageThumbnails.hero~old=t-new", "t-old");
    state.bind_file(
        "homepageThumbnails.hero~old=t-new",
        "image",
        FileBinding::new("sha-old", "9000", false),
    );
    runtime()
        .block_on(project.store("production").write(&state, None))
        .unwrap();
    let result = project.state_at(
        "bind",
        &[
            "homepageThumbnails.hero",
            "t-old",
            "--force",
            "--env",
            "production",
        ],
        DEC_2026,
    );
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(
        result.out.contains("The file record t-old had for it (image) is put back on homepageThumbnails.hero, and the record of the replacement is settled.\n"),
        "{}",
        result.out
    );
    assert!(
        result.out.contains("t-new, the item that replaced it, is recorded as homepageThumbnails.hero~dropped=t-new: the next plan removes it, as it removes any item the project does not have. To keep it on Roblox instead, run rollout state unbind homepageThumbnails.hero~dropped=t-new.\n"),
        "{}",
        result.out
    );
    assert!(
        !result.out.contains("rollout no longer manages it"),
        "{}",
        result.out
    );
    assert!(!result.out.contains("stand for one item"), "{}", result.out);
    let current = saved(&project);
    assert_eq!(
        current.resource("homepageThumbnails.hero").unwrap().files["image"].sha256,
        "sha-old"
    );
    assert!(
        current
            .resource("homepageThumbnails.hero~old=t-new")
            .is_none()
    );
    assert_eq!(
        current
            .resource("homepageThumbnails.hero~dropped=t-new")
            .map(|b| b.id.as_str()),
        Some("t-new")
    );
}

// -------------------------------------------------------------- round 32: records and what binds back

const ENTRY: &str = "localizationEntries.menuPlay";

fn entry_ids() -> (String, String) {
    (
        format!("{ENTRY_TABLE}/menu%2Fplay//Hi"),
        format!("{ENTRY_TABLE}/menu%2Fplay//Play"),
    )
}

fn project_with_a_replaced_entry() -> Project {
    let project = Project::with_yml(BASE);
    let (new, old) = entry_ids();
    let mut state = State::new();
    state.bind(ENTRY, &new);
    state.bind(&format!("{ENTRY}~old={new}"), &old);
    runtime()
        .block_on(project.store("production").write(&state, None))
        .unwrap();
    project
}

#[test]
fn binding_an_entry_back_to_its_old_entry_leaves_the_record_for_the_advice_to_forget() {
    let project = project_with_a_replaced_entry();
    let (new, old) = entry_ids();
    let record = format!("{ENTRY}~old={new}");
    let result = project.state_at(
        "bind",
        &[ENTRY, &old, "--force", "--env", "production"],
        DEC_2026,
    );
    assert_eq!(result.code, 0, "{}", result.err);
    let current = saved(&project);
    assert_eq!(
        current.resource(ENTRY).map(|b| b.id.clone()),
        Some(old.clone())
    );
    // No record of the entry the label was bound to: the localization plan's advice is to forget the
    // record it names, which is still there to be forgotten.
    assert!(
        current
            .resources
            .keys()
            .all(|address| !address.contains("~dropped")),
        "{:?}",
        current.resources.keys().collect::<Vec<_>>()
    );
    assert_eq!(current.resource(&record).map(|b| b.id.clone()), Some(old));
    assert!(!result.out.contains("~dropped"), "{}", result.out);
    // The record stands for the entry the label does: the message says it is a record.
    assert!(result.out.contains(&record), "{}", result.out);
    assert!(
        !result.out.contains("taking either out of rollout.yml"),
        "{}",
        result.out
    );
    let forgotten = project.state_at("unbind", &[&record, "--env", "production"], DEC_2026);
    assert_eq!(forgotten.code, 0, "{}", forgotten.err);
    assert!(saved(&project).resource(&record).is_none());
}

const DROPPED_RECORD: &str = "homepageThumbnails.hero~dropped=t-new";

#[test]
fn binding_a_label_to_the_id_a_dropped_record_holds_says_the_record_is_forgotten() {
    let project = project_with_a_thumbnail_label();
    let mut state = State::new();
    state.bind("homepageThumbnails.hero", "t-old");
    state.bind(DROPPED_RECORD, "t-new");
    runtime()
        .block_on(project.store("production").write(&state, None))
        .unwrap();
    let result = project.state_at(
        "bind",
        &[
            "homepageThumbnails.hero",
            "t-new",
            "--force",
            "--env",
            "production",
        ],
        DEC_2026,
    );
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(
        result.out.contains(&format!(
            "{DROPPED_RECORD} is forgotten: homepageThumbnails.hero is bound to t-new, so nothing removes it.\n"
        )),
        "{}",
        result.out
    );
    assert!(!result.out.contains("stand for one item"), "{}", result.out);
    assert!(saved(&project).resource(DROPPED_RECORD).is_none());
}

#[test]
fn binding_a_label_to_the_id_another_record_holds_says_it_is_a_record() {
    let project = project_with_a_thumbnail_label();
    let mut state = State::new();
    state.bind("homepageThumbnails.hero", "t-new");
    state.bind("homepageThumbnails.hero~old=t-new", "t-old");
    runtime()
        .block_on(project.store("production").write(&state, None))
        .unwrap();
    // The label that was bound to the old item is bound to another one, which the record holds too.
    let result = project.state_at(
        "bind",
        &["homepageThumbnails.other", "t-old", "--env", "production"],
        DEC_2026,
    );
    assert_eq!(result.code, 1, "{}", result.out);
    assert!(
        result.err.contains("homepageThumbnails.hero~old=t-new") && result.err.contains("a record"),
        "{}",
        result.err
    );
    assert!(
        !result.err.contains("taking either out of rollout.yml"),
        "{}",
        result.err
    );
}
