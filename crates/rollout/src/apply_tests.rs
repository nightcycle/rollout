#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::cell::{Cell, RefCell};
use std::io::{BufRead, Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use rbx_web::http::testing::{FakeClock, RoutedTransport};
use rbx_web::http::{Body, HttpRequest, Method};
use rollout_state::{FileStore, State, StateStore, acquire_lock};
use serde_json::{Value, json};

use super::run_with_input_and_patches;

const KEY: &str = "fake-apply-key-never-real";
const COOKIE: &str = "fake-apply-cookie-never-real";
pub(crate) const BASE: &str = "environments:\n  production:\n    universe: 100\n    branches: [no-such-branch-apply]\n  staging:\n    universe: 200\n    branches: [no-such-branch-outputs]\n";
const UNIVERSE: &str = "https://apis.roblox.com/cloud/v2/universes/100";
const PATCH: &str = "https://apis.roblox.com/cloud/v2/universes/100?updateMask=voiceChatEnabled";
const UPLOAD: &str =
    "https://apis.roblox.com/universes/v1/100/places/5/versions?versionType=Published";
const NOW: u64 = 1_800_000_000;
const QUESTION: &str =
    "Apply these changes to production (universe 100)? Type \"yes\" to continue: ";
const PLAN: &str = "rollout plan: production (universe 100)\n\n~ experience\n    voiceChat: false → true\n        caution: Roblox's document says updating this value will not affect active servers.\n\nPlan: 1 to update.\n";
const REPORT: &str = "experience: updated\n    wrote: voiceChat\nApply complete: 0 created, 0 replaced, 1 updated, 0 removed, 0 skipped, 0 failed.\n";
const CAUTION: &str = "Some changes may have been made before this error. Run rollout plan to see where things stand.\n";

pub(crate) struct Project(pub(crate) PathBuf);

impl Project {
    pub(crate) fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/w-spec/test-scratch")
            .join(format!(
                "commands-{}-{stamp}-{}",
                std::process::id(),
                NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    /// A project that keeps its state in its folder, unless `extra` says where it lives. Most tests
    /// here are about something else and need a state that needs no credentials; a file that says
    /// nothing now means a data store, which [`Project::undecided`] is for.
    pub(crate) fn with(extra: &str) -> Self {
        let project = Self::new();
        let state = if extra.contains("state:") {
            ""
        } else {
            "state: local\n"
        };
        project.write("rollout.yml", &format!("{BASE}{state}{extra}"));
        project
    }

    /// A project whose file says nothing about where its state lives, so the default applies.
    pub(crate) fn undecided(extra: &str) -> Self {
        let project = Self::new();
        project.write("rollout.yml", &format!("{BASE}{extra}"));
        project
    }

    pub(crate) fn write(&self, name: &str, text: &str) {
        let path = self.0.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    pub(crate) fn store(&self) -> FileStore {
        FileStore::new(self.0.join(".rollout/state/production"))
    }

    pub(crate) fn bind(&self, bindings: &[(&str, &str)]) {
        let mut state = State::new();
        for (address, id) in bindings {
            state.bind(address, id);
        }
        runtime()
            .block_on(self.store().write(&state, None))
            .unwrap();
    }

    fn apply(
        &self,
        flags: &[&str],
        answer: &str,
        transport: &RoutedTransport,
        expected: &[(Method, &str)],
    ) -> Result {
        self.apply_with_reader(
            flags,
            &mut Cursor::new(answer),
            transport,
            expected,
            Output::default(),
        )
    }

    fn apply_with_reader(
        &self,
        flags: &[&str],
        reader: &mut dyn BufRead,
        transport: &RoutedTransport,
        expected: &[(Method, &str)],
        mut out: Output,
    ) -> Result {
        let mut argv = vec!["rollout", "apply", "--project", self.0.to_str().unwrap()];
        argv.extend_from_slice(flags);
        let mut err = Vec::new();
        let clock = FakeClock::new();
        clock.set_wall(NOW);
        let code = runtime().block_on(run_with_input_and_patches(
            argv.into_iter().map(str::to_owned),
            &lookup,
            transport.clone(),
            clock,
            reader,
            &mut out,
            &mut err,
            None,
            &|| NOW,
        ));
        let result = Result {
            code,
            out: out.text(),
            err: String::from_utf8(err).unwrap(),
            requests: transport.requests(),
        };
        let actual: Vec<_> = result
            .requests
            .iter()
            .filter(|r| r.method != Method::Get)
            .map(|r| (r.method, r.url.as_str()))
            .collect();
        assert_eq!(actual, expected, "unexpected write requests");
        assert!(transport.unmatched().is_empty(), "unmatched fake request");
        for secret in [KEY, COOKIE] {
            assert!(!result.out.contains(secret), "credential on stdout");
            assert!(!result.err.contains(secret), "credential on stderr");
        }
        result
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/w-spec/test-scratch");
        if self.0.starts_with(base) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

pub(crate) fn runtime() -> tokio::runtime::Runtime {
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

struct Result {
    code: i32,
    out: String,
    err: String,
    requests: Vec<HttpRequest>,
}

#[derive(Clone, Default)]
struct Output {
    bytes: Rc<RefCell<Vec<u8>>>,
    flushed: Rc<Cell<bool>>,
}

impl Output {
    fn text(&self) -> String {
        String::from_utf8(self.bytes.borrow().clone()).unwrap()
    }
}

impl Write for Output {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.bytes.borrow_mut().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.flushed.set(true);
        Ok(())
    }
}

struct OnRead<F: FnMut()> {
    cursor: Cursor<Vec<u8>>,
    check: F,
}
impl<F: FnMut()> Read for OnRead<F> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.cursor.read(buf)
    }
}
impl<F: FnMut()> BufRead for OnRead<F> {
    fn fill_buf(&mut self) -> std::io::Result<&[u8]> {
        (self.check)();
        self.cursor.fill_buf()
    }
    fn consume(&mut self, amt: usize) {
        self.cursor.consume(amt);
    }
}

fn transport() -> RoutedTransport {
    let t = RoutedTransport::new();
    t.route_json_times(
        Method::Get,
        UNIVERSE,
        200,
        json!({"voiceChatEnabled":false}),
        1,
    );
    t.route_json(Method::Get, UNIVERSE, 200, json!({"voiceChatEnabled":true}));
    t.route_json(Method::Patch, PATCH, 200, json!({"voiceChatEnabled":true}));
    t
}

#[test]
fn no_changes_never_asks_or_takes_the_lock() {
    let p = Project::with("experience:\n  voiceChat: false\n");
    let result = p.apply(&["--env", "production"], "", &transport(), &[]);
    assert_eq!(result.code, 0, "{}", result.err);
    assert_eq!(
        result.out,
        "rollout plan: production (universe 100)\n\nPlan: no changes.\n"
    );
    assert_eq!(result.requests.len(), 1);
    assert!(!p.0.join(".rollout").exists());
}

#[test]
fn yes_applies_the_displayed_plan_once_and_reports_exactly() {
    let p = Project::with("experience:\n  voiceChat: true\n");
    let result = p.apply(
        &["--env", "production", "--yes"],
        "",
        &transport(),
        &[(Method::Patch, PATCH)],
    );
    assert_eq!(result.code, 0, "{}", result.err);
    assert_eq!(result.out, format!("{PLAN}{REPORT}"));
    assert_eq!(
        result.requests.iter().map(|r| r.method).collect::<Vec<_>>(),
        [Method::Get, Method::Patch, Method::Get]
    );
    assert_eq!(result.requests[0].url, UNIVERSE);
    assert_eq!(
        result.requests[1].body,
        Some(Body::Json(json!({"voiceChatEnabled":true})))
    );
    assert!(runtime().block_on(p.store().read_lock()).unwrap().is_none());
}

const ACTIVE_READ: &str = "https://develop.roblox.com/v1/universes/100";
const ACTIVATE_CALL: &str = "https://apis.roblox.com/legacy-develop/v1/universes/100/activate";
const ACTIVE_DOUBT: &str = "On 2026-12-07 Roblox refused the activate call for a test experience with a 403 (\"You are not authorized to configure this universe.\"), though the API key had the scope and could manage the experience. Why is not known. Deactivate was not tried.";

/// Apply shows a write in doubt as plan does: the doubt under the change and the note after the summary, both before
/// anything is written. `experience.active` is a built-in property in doubt.
#[test]
fn apply_shows_a_doubt_under_the_change_and_its_note_before_it_writes() {
    let p = Project::with("experience:\n  active: true\n");
    let t = RoutedTransport::new();
    t.route_json_times(Method::Get, ACTIVE_READ, 200, json!({"isActive":false}), 1);
    t.route_json(Method::Get, ACTIVE_READ, 200, json!({"isActive":true}));
    t.route_json(Method::Post, ACTIVATE_CALL, 200, json!({}));
    let result = p.apply(
        &["--env", "production", "--yes"],
        "",
        &t,
        &[(Method::Post, ACTIVATE_CALL)],
    );
    assert_eq!(result.code, 0, "{}", result.err);
    assert_eq!(
        result.out,
        format!(
            "rollout plan: production (universe 100)\n\n~ experience\n    active: false \u{2192} true\n        in doubt: {ACTIVE_DOUBT}\n\nPlan: 1 to update.\nSome of these writes are in doubt: Roblox may refuse them, or not do what they ask; each says why.\nexperience: updated\n    wrote: active\nApply complete: 0 created, 0 replaced, 1 updated, 0 removed, 0 skipped, 0 failed.\n"
        )
    );
    assert_eq!(
        result
            .requests
            .iter()
            .map(|r| (r.method, r.url.as_str()))
            .collect::<Vec<_>>(),
        [
            (Method::Get, ACTIVE_READ),
            (Method::Post, ACTIVATE_CALL),
            (Method::Get, ACTIVE_READ)
        ]
    );
}

/// With `--json`, apply's copy of the plan carries the doubt as plan's own JSON does, and the plan's text, which is
/// then on standard error, has the doubt and the note.
#[test]
fn with_json_apply_carries_the_doubt_in_its_plan_and_prints_it_on_standard_error() {
    let p = Project::with("experience:\n  active: true\n");
    let t = RoutedTransport::new();
    t.route_json_times(Method::Get, ACTIVE_READ, 200, json!({"isActive":false}), 1);
    t.route_json(Method::Get, ACTIVE_READ, 200, json!({"isActive":true}));
    t.route_json(Method::Post, ACTIVATE_CALL, 200, json!({}));
    let result = p.apply(
        &["--env", "production", "--yes", "--json"],
        "",
        &t,
        &[(Method::Post, ACTIVATE_CALL)],
    );
    assert_eq!(result.code, 0, "{}", result.err);
    let value: Value = serde_json::from_str(&result.out).unwrap();
    let change = &value["plan"]["resources"][0]["changes"][0];
    assert_eq!(change["name"], "active");
    assert_eq!(change["doubt"], ACTIVE_DOUBT);
    assert_eq!(value["apply"]["succeeded"], true);
    assert!(
        result.err.contains(&format!(
            "    active: false \u{2192} true\n        in doubt: {ACTIVE_DOUBT}\n\nPlan: 1 to update.\nSome of these writes are in doubt: Roblox may refuse them, or not do what they ask; each says why.\n"
        )),
        "{}",
        result.err
    );
}

/// Apply says what plan says of a section that an environment's overrides take away, the key with nothing under it
/// that is left when its one line is deleted: a warning on standard error, with and without `--json`.
#[test]
fn apply_warns_that_an_override_takes_a_whole_section_away() {
    const WARNING: &str = "warning: environments.production.overrides.experience is null or has nothing under it. That takes the whole `experience` section out of production, as if the project had none. If that is not meant, remove the line.\n";
    let p = Project::new();
    p.write(
        "rollout.yml",
        "environments:\n  production:\n    universe: 100\n    overrides:\n      experience:\nstate: local\nexperience:\n  voiceChat: true\n",
    );
    let result = p.apply(&["--env", "production", "--yes"], "", &transport(), &[]);
    assert_eq!(result.code, 0, "{}", result.err);
    assert_eq!(
        result.out,
        "rollout plan: production (universe 100)\n\nPlan: no changes.\n"
    );
    assert_eq!(result.err.matches("warning: ").count(), 1, "{}", result.err);
    assert!(result.err.contains(WARNING), "{}", result.err);
    // The experience is no part of this environment's project: it is not read, and nothing is written.
    assert!(result.requests.is_empty());

    let result = p.apply(
        &["--env", "production", "--yes", "--json"],
        "",
        &transport(),
        &[],
    );
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(result.err.contains(WARNING), "{}", result.err);
    let value: Value = serde_json::from_str(&result.out).unwrap();
    assert!(value["plan"].get("notes").is_none(), "{value}");
    assert!(value["apply"].is_null());
    assert!(result.requests.is_empty());
}

#[test]
fn confirmation_is_flushed_before_reading_and_before_any_write() {
    let p = Project::with("experience:\n  voiceChat: true\n");
    let t = transport();
    let out = Output::default();
    let checked = Cell::new(false);
    let mut reader = OnRead {
        cursor: Cursor::new(b"  yes \r\n".to_vec()),
        check: || {
            assert_eq!(out.text(), format!("{PLAN}{QUESTION}"));
            assert!(out.flushed.get());
            assert_eq!(t.requests().len(), 1);
            assert_eq!(t.requests()[0].method, Method::Get);
            checked.set(true);
        },
    };
    let result = p.apply_with_reader(
        &["--env", "production"],
        &mut reader,
        &t,
        &[(Method::Patch, PATCH)],
        out.clone(),
    );
    assert!(checked.get());
    assert_eq!(result.code, 0, "{}", result.err);
    assert_eq!(result.out, format!("{PLAN}{QUESTION}{REPORT}"));
}

#[test]
fn only_lowercase_yes_confirms() {
    for answer in ["no\n", "\n", "YES\n", ""] {
        let p = Project::with("experience:\n  voiceChat: true\n");
        let result = p.apply(&["--env", "production"], answer, &transport(), &[]);
        assert_eq!(result.code, 1);
        assert_eq!(
            result.out,
            format!("{PLAN}{QUESTION}Cancelled. Nothing was changed.\n")
        );
        assert!(!result.err.contains(CAUTION));
        assert!(!p.0.join(".rollout").exists());
    }
}

#[test]
fn write_failure_reports_one_failure_without_leaking_credentials() {
    let p = Project::with("experience:\n  voiceChat: true\n");
    let t = RoutedTransport::new();
    t.route_json(
        Method::Get,
        UNIVERSE,
        200,
        json!({"voiceChatEnabled":false}),
    );
    t.route_json(
        Method::Patch,
        PATCH,
        500,
        json!({"message": format!("failed {KEY} {COOKIE}")}),
    );
    let result = p.apply(
        &["--env", "production", "--yes"],
        "",
        &t,
        // The existing client marks PATCH as idempotent; the shared sender tries four times.
        &[(Method::Patch, PATCH); 4],
    );
    assert_eq!(result.code, 1);
    assert!(
        result.out.contains(
            "experience: failed\n    error: PATCH apis/cloud/v2/universes/{universeId}: HTTP 500:"
        ),
        "{}",
        result.out
    );
    assert!(result.out.ends_with(
        "Apply complete: 0 created, 0 replaced, 0 updated, 0 removed, 0 skipped, 1 failed.\n"
    ));
}

#[test]
fn json_is_one_object_and_reuses_the_plan_json_shape() {
    let p = Project::with("experience:\n  voiceChat: true\n");
    let result = p.apply(
        &["--env", "production", "--json", "--yes"],
        "",
        &transport(),
        &[(Method::Patch, PATCH)],
    );
    assert_eq!(result.code, 0);
    let value: Value = serde_json::from_str(&result.out).unwrap();
    assert_eq!(value.as_object().unwrap().len(), 2);
    assert_eq!(value["plan"]["environment"], "production");
    assert_eq!(
        value["plan"]["summary"],
        json!({"create":0,"replace":0,"update":1,"remove":0,"order":0,"skipped":0})
    );
    assert_eq!(value["apply"]["succeeded"], true);
    assert_eq!(
        value["apply"]["resources"][0]["written"],
        json!(["voiceChat"])
    );
    assert!(result.err.contains(PLAN));
    assert!(result.err.contains(REPORT));
    assert!(!result.err.contains(QUESTION));
}

#[test]
fn json_requires_yes_even_if_the_project_does_not_exist() {
    let p = Project::new();
    let result = p.apply(&["--json"], "yes\n", &RoutedTransport::new(), &[]);
    assert_eq!(result.code, 64);
    assert_eq!(result.err, "error: --json needs --yes\n");
    assert!(result.out.is_empty());
}

#[test]
fn json_no_changes_has_null_apply() {
    let p = Project::with("experience:\n  voiceChat: false\n");
    let result = p.apply(
        &["--env", "production", "--json", "--yes"],
        "",
        &transport(),
        &[],
    );
    assert_eq!(result.code, 0);
    let value: Value = serde_json::from_str(&result.out).unwrap();
    assert!(value["apply"].is_null());
    assert!(value["plan"].is_object());
    assert!(result.err.contains("Plan: no changes.\n"));
    assert!(!p.0.join(".rollout").exists());
}

#[test]
fn a_lock_held_by_another_run_stops_apply_before_roblox_is_read() {
    let p = Project::with(
        "experience:
  voiceChat: true
",
    );
    runtime()
        .block_on(acquire_lock(&p.store(), "other-run", NOW, 600, None))
        .unwrap();
    let result = p.apply(&["--env", "production", "--yes"], "", &transport(), &[]);
    assert_eq!(result.code, 1);
    assert_eq!(
        result.err.lines().last().unwrap(),
        format!(
            "error: another apply is running on production (owner other-run, until {}). Wait for it to finish and run again.",
            crate::import::rfc3339_utc(NOW + 600)
        )
    );
    // Nothing is read from Roblox, nothing printed of a plan, and no line about changes.
    assert!(result.requests.is_empty(), "{:?}", result.requests);
    assert!(result.out.is_empty(), "{}", result.out);
    assert!(!result.err.contains("Some changes may have been made"));
    assert_eq!(
        runtime()
            .block_on(p.store().read_lock())
            .unwrap()
            .unwrap()
            .owner,
        "other-run"
    );
}

#[test]
fn a_lock_that_ran_out_a_moment_ago_still_stops_apply_and_says_when_it_can_be_taken_over() {
    // Round 9, fix 3: the lock ran out 30 seconds ago. The run that holds it may have a clock
    // behind this one's and still be sending, so it is held for a grace of 60 seconds more.
    let p = Project::with(
        "experience:
  voiceChat: true
",
    );
    runtime()
        .block_on(acquire_lock(&p.store(), "other-run", NOW - 630, 600, None))
        .unwrap();
    let result = p.apply(&["--env", "production", "--yes"], "", &transport(), &[]);
    assert_eq!(result.code, 1);
    assert_eq!(
        result.err.lines().last().unwrap(),
        format!(
            "error: another apply is running on production (owner other-run, expired at {}; it can be taken over at {}). Wait for it to finish and run again.",
            crate::import::rfc3339_utc(NOW - 30),
            crate::import::rfc3339_utc(NOW + 30)
        )
    );
    assert!(result.requests.is_empty(), "{:?}", result.requests);
    assert_eq!(
        runtime()
            .block_on(p.store().read_lock())
            .unwrap()
            .unwrap()
            .owner,
        "other-run"
    );
}

#[test]
fn a_lock_that_ran_out_a_minute_ago_is_taken_over() {
    let p = Project::with(
        "experience:
  voiceChat: true
",
    );
    runtime()
        .block_on(acquire_lock(&p.store(), "dead-run", NOW - 660, 600, None))
        .unwrap();
    let result = p.apply(
        &["--env", "production", "--yes"],
        "",
        &transport(),
        &[(Method::Patch, PATCH)],
    );
    assert_eq!(result.code, 0, "{}", result.err);
}

#[test]
fn a_lock_that_has_expired_does_not_refuse_apply() {
    let p = Project::with(
        "experience:
  voiceChat: true
",
    );
    runtime()
        .block_on(acquire_lock(&p.store(), "dead-run", NOW - 1000, 600, None))
        .unwrap();
    let result = p.apply(
        &["--env", "production", "--yes"],
        "",
        &transport(),
        &[(Method::Patch, PATCH)],
    );
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(!result.err.contains("another apply is running"));
}

/// A transport that, when Roblox is first read, has another run take the lock: the lock was free
/// when `apply` looked, and is held by the time it asks for it.
#[derive(Clone)]
struct LockWhileReading {
    inner: RoutedTransport,
    store: std::sync::Arc<FileStore>,
    taken: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl rbx_web::http::Transport for LockWhileReading {
    async fn send(
        &self,
        request: &HttpRequest,
    ) -> std::result::Result<rbx_web::http::HttpResponse, rbx_web::http::TransportError> {
        if !self.taken.swap(true, std::sync::atomic::Ordering::SeqCst) {
            acquire_lock(&*self.store, "other-run", NOW, 600, None)
                .await
                .unwrap();
        }
        self.inner.send(request).await
    }
}

fn apply_while_another_run_takes_the_lock(p: &Project, flags: &[&str]) -> (i32, String, String) {
    let t = LockWhileReading {
        inner: transport(),
        store: std::sync::Arc::new(p.store()),
        taken: std::sync::Arc::default(),
    };
    let mut argv = vec!["rollout", "apply", "--project", p.0.to_str().unwrap()];
    argv.extend_from_slice(flags);
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let clock = FakeClock::new();
    clock.set_wall(NOW);
    let code = runtime().block_on(run_with_input_and_patches(
        argv.into_iter().map(str::to_owned),
        &lookup,
        t.clone(),
        clock,
        &mut Cursor::new(
            "yes
",
        ),
        &mut out,
        &mut err,
        None,
        &|| NOW,
    ));
    assert!(
        t.inner.requests().iter().all(|r| r.method == Method::Get),
        "{:?}",
        t.inner.requests()
    );
    (
        code,
        String::from_utf8(out).unwrap(),
        String::from_utf8(err).unwrap(),
    )
}

#[test]
fn a_lock_taken_after_the_plan_is_refused_with_the_force_hint_and_no_changes_line() {
    let p = Project::with(
        "experience:
  voiceChat: true
",
    );
    let (code, _, err) = apply_while_another_run_takes_the_lock(&p, &["--env", "production"]);
    assert_eq!(code, 1);
    assert!(
        err.contains(&format!(
            "error: another apply holds the lock on production (owner other-run, expires {}). If that run is dead, run rollout state unlock --env production --force.
",
            crate::import::rfc3339_utc(NOW + 600)
        )),
        "{err}"
    );
    assert!(!err.contains("Some changes may have been made"), "{err}");
}

/// A transport that has another writer save the state when the first write is sent, so that the
/// run's save after its create is refused.
#[derive(Clone)]
struct StateMovesOnWrite {
    inner: RoutedTransport,
    store: std::sync::Arc<FileStore>,
    moved: std::sync::Arc<std::sync::atomic::AtomicBool>,
}

impl rbx_web::http::Transport for StateMovesOnWrite {
    async fn send(
        &self,
        request: &HttpRequest,
    ) -> std::result::Result<rbx_web::http::HttpResponse, rbx_web::http::TransportError> {
        if request.method == Method::Post
            && !self.moved.swap(true, std::sync::atomic::Ordering::SeqCst)
        {
            let stored = self.store.read().await.unwrap().unwrap();
            let mut other = stored.value.clone();
            other.serial += 1;
            self.store
                .write(&other, Some(&stored.version))
                .await
                .unwrap();
        }
        self.inner.send(request).await
    }
}

#[test]
fn a_run_that_sent_a_write_before_it_failed_says_changes_may_have_been_made() {
    let p = Project::with(
        "passes:
  vip:
    name: VIP
",
    );
    let inner = RoutedTransport::new();
    inner.route_json(
        Method::Post,
        "game-passes/v1/universes/100/game-passes",
        200,
        json!({"gamePassId": 11}),
    );
    inner.route_json(
        Method::Get,
        "game-passes/11/creator",
        200,
        json!({"name": "VIP"}),
    );
    let t = StateMovesOnWrite {
        inner: inner.clone(),
        store: std::sync::Arc::new(p.store()),
        moved: std::sync::Arc::default(),
    };
    let argv = [
        "rollout",
        "apply",
        "--project",
        p.0.to_str().unwrap(),
        "--env",
        "production",
        "--yes",
    ];
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let clock = FakeClock::new();
    clock.set_wall(NOW);
    let code = runtime().block_on(run_with_input_and_patches(
        argv.into_iter().map(str::to_owned),
        &lookup,
        t,
        clock,
        &mut Cursor::new(""),
        &mut out,
        &mut err,
        None,
        &|| NOW,
    ));
    let err = String::from_utf8(err).unwrap();
    assert!(
        inner.requests().iter().any(|r| r.method == Method::Post),
        "the create was sent: {err}"
    );
    assert_eq!(code, 1, "{err}");
    assert!(
        err.contains("someone else saved it") && err.ends_with(CAUTION),
        "{err}"
    );
}

#[test]
fn publish_controls_the_builtin_place_upload_and_stamps_state() {
    for publish in [false, true] {
        let p = Project::with("places:\n  start:\n    file: build/start.rbxl\n");
        p.write("build/start.rbxl", "binary-place-fixture");
        p.bind(&[("places.start", "5")]);
        let t = RoutedTransport::new();
        t.route_json(
            Method::Get,
            "/place-version-history-api/v1/5/history",
            200,
            json!({"placeVersions":[{"version":1}]}),
        );
        t.route_json(Method::Post, UPLOAD, 200, json!({"versionNumber":2}));
        let mut flags = vec!["--env", "production", "--yes"];
        let expected = if publish {
            flags.push("--publish");
            vec![(Method::Post, UPLOAD)]
        } else {
            vec![]
        };
        let result = p.apply(&flags, "", &t, &expected);
        assert_eq!(result.code, 0, "{}\n{}", result.out, result.err);
        let state = runtime().block_on(p.store().read()).unwrap().unwrap().value;
        if publish {
            assert!(
                result
                    .out
                    .contains("places.start: updated\n    wrote: file\n")
            );
            assert_eq!(state.written_at, crate::import::rfc3339_utc(NOW));
            assert_eq!(
                state.written_by,
                format!("rollout {}", env!("CARGO_PKG_VERSION"))
            );
            assert_eq!(
                state.resource("places.start").unwrap().files["file"].remote_id,
                "2"
            );
            assert!(
                matches!(&result.requests.last().unwrap().body, Some(Body::Bytes { data, .. }) if data == b"binary-place-fixture")
            );
        } else {
            assert!(
                result
                    .out
                    .contains("places.start: skipped\n    skipped: file - needs --publish\n")
            );
            assert!(result.out.ends_with(
                "Apply complete: 0 created, 0 replaced, 0 updated, 0 removed, 1 skipped, 0 failed.\n"
            ));
            assert!(state.resource("places.start").unwrap().files.is_empty());
        }
    }
}

// ------------------------------------- a create started by an earlier run (round 10, fix 3)

/// The line `apply` ends with while a create that an earlier run started is still to be settled.
const SETTLING: &str = "1 create(s) started by an earlier run need settling: see above.\n";

/// A project that wants the pass `vip` (and `extra`), and a state in which an earlier run started
/// creating it and never recorded the outcome: the run lost its lock, or was killed.
fn with_a_started_create(extra: &str) -> Project {
    let p = Project::with(&format!("{extra}passes:\n  vip:\n    name: VIP\n"));
    let mut state = State::new();
    state.add_pending("passes.vip", "2026-12-01T10:00:00Z");
    state.stamp("an earlier run", "2026-12-01T10:00:00Z");
    runtime().block_on(p.store().write(&state, None)).unwrap();
    p
}

#[test]
fn an_apply_that_finds_only_a_started_create_exits_1_and_says_so_on_its_last_line() {
    let p = with_a_started_create("");
    let result = p.apply(&["--env", "production"], "", &RoutedTransport::new(), &[]);
    assert_eq!(result.code, 1, "{}\n{}", result.out, result.err);
    // The plan says what waits, in the skip's own words, and the last line says that it does.
    assert!(
        result
            .out
            .contains("a previous run started creating passes.vip and did not record the outcome."),
        "{}",
        result.out
    );
    assert!(result.out.ends_with(SETTLING), "{}", result.out);
    assert_eq!(result.out.matches("need settling").count(), 1);
    // Nothing was asked, sent or saved: the pending entry is what it was.
    assert!(result.requests.is_empty(), "{:?}", result.requests);
    let state = runtime().block_on(p.store().read()).unwrap().unwrap().value;
    assert!(state.is_pending("passes.vip"));
    assert_eq!(state.serial, 1);
    assert!(runtime().block_on(p.store().read_lock()).unwrap().is_none());
}

#[test]
fn an_apply_that_counts_each_started_create() {
    let p = Project::with("passes:\n  vip:\n    name: VIP\n  plus:\n    name: Plus\n");
    let mut state = State::new();
    state.add_pending("passes.vip", "2026-12-01T10:00:00Z");
    state.add_pending("passes.plus", "2026-12-01T10:00:00Z");
    state.stamp("an earlier run", "2026-12-01T10:00:00Z");
    runtime().block_on(p.store().write(&state, None)).unwrap();
    let result = p.apply(&["--env", "production"], "", &RoutedTransport::new(), &[]);
    assert_eq!(result.code, 1, "{}\n{}", result.out, result.err);
    assert!(
        result
            .out
            .ends_with("2 create(s) started by an earlier run need settling: see above.\n"),
        "{}",
        result.out
    );
}

#[test]
fn with_json_succeeded_is_false_whenever_the_run_exits_1_for_a_create_that_needs_settling() {
    // Round 13, the eleventh review's minor point. The experience is updated, as asked, and a
    // started create waits: the run exits 1, and `apply.succeeded` said true beside it. It means
    // what the exit code means.
    let p = with_a_started_create("experience:\n  voiceChat: true\n");
    let result = p.apply(
        &["--env", "production", "--yes", "--json"],
        "",
        &transport(),
        &[(Method::Patch, PATCH)],
    );
    assert_eq!(result.code, 1, "{}\n{}", result.out, result.err);
    let value: Value = serde_json::from_str(result.out.trim()).unwrap();
    assert_eq!(value["apply"]["succeeded"], json!(false), "{}", result.out);
    // The report is what it was: the change was made, and nothing failed.
    assert_eq!(value["apply"]["resources"][0]["outcome"], "updated");
    assert!(
        value["apply"]["resources"]
            .as_array()
            .unwrap()
            .iter()
            .all(|resource| resource["outcome"] != "failed")
    );
    assert!(result.err.ends_with(SETTLING), "{}", result.err);
}

#[test]
fn with_json_succeeded_is_still_true_when_the_run_exits_0() {
    let p = Project::with("experience:\n  voiceChat: true\n");
    let result = p.apply(
        &["--env", "production", "--yes", "--json"],
        "",
        &transport(),
        &[(Method::Patch, PATCH)],
    );
    assert_eq!(result.code, 0, "{}\n{}", result.out, result.err);
    let value: Value = serde_json::from_str(result.out.trim()).unwrap();
    assert_eq!(value["apply"]["succeeded"], json!(true));
}

#[test]
fn an_apply_that_does_its_changes_and_leaves_a_started_create_exits_1_with_the_line_last() {
    // The experience is updated, as asked. The pass is held back, and the run does not end green.
    let p = with_a_started_create("experience:\n  voiceChat: true\n");
    let result = p.apply(
        &["--env", "production", "--yes"],
        "",
        &transport(),
        &[(Method::Patch, PATCH)],
    );
    assert_eq!(result.code, 1, "{}\n{}", result.out, result.err);
    assert!(
        result
            .out
            .contains("experience: updated\n    wrote: voiceChat\n"),
        "{}",
        result.out
    );
    assert!(
        result.out.ends_with(&format!(
            "Apply complete: 0 created, 0 replaced, 1 updated, 0 removed, 0 skipped, 0 failed.\n{SETTLING}"
        )),
        "{}",
        result.out
    );
}

#[test]
fn with_json_the_settling_line_is_on_standard_error_and_standard_output_stays_one_object() {
    let p = with_a_started_create("");
    let result = p.apply(
        &["--env", "production", "--yes", "--json"],
        "",
        &RoutedTransport::new(),
        &[],
    );
    assert_eq!(result.code, 1, "{}\n{}", result.out, result.err);
    let value: Value = serde_json::from_str(&result.out).unwrap();
    // Round 15 (the twelfth review's minor point): the run exits 1 and `apply` was `null`, so a job
    // that reads `apply.succeeded` found nothing beside the exit code. It says what the exit code
    // says, with the shape of any report: nothing was applied.
    assert_eq!(
        value["apply"],
        json!({
            "succeeded": false,
            "resources": [],
            "orders": [],
            "warnings": [],
            "stateSaves": 0
        }),
        "{}",
        result.out
    );
    assert!(value["plan"].is_object());
    assert!(!result.out.contains("need settling"), "{}", result.out);
    assert!(result.err.ends_with(SETTLING), "{}", result.err);
}

#[test]
fn with_json_and_nothing_to_change_and_no_create_waiting_apply_is_still_null_at_exit_0() {
    // The other side of it: nothing was applied and nothing waits, the run exits 0, and there is no
    // report to speak of.
    let p = Project::with("experience:\n  voiceChat: false\n");
    let result = p.apply(
        &["--env", "production", "--yes", "--json"],
        "",
        &transport(),
        &[],
    );
    assert_eq!(result.code, 0, "{}\n{}", result.out, result.err);
    let value: Value = serde_json::from_str(&result.out).unwrap();
    assert!(value["apply"].is_null(), "{}", result.out);
}

#[test]
fn with_json_the_succeeded_of_a_run_that_changes_nothing_agrees_with_every_count_of_waiting_creates()
 {
    // Two started creates wait: still exit 1, still `succeeded: false`, still no report.
    let p = Project::with("passes:\n  vip:\n    name: VIP\n  plus:\n    name: Plus\n");
    let mut state = State::new();
    state.add_pending("passes.vip", "2026-12-01T10:00:00Z");
    state.add_pending("passes.plus", "2026-12-01T10:00:00Z");
    state.stamp("an earlier run", "2026-12-01T10:00:00Z");
    runtime().block_on(p.store().write(&state, None)).unwrap();
    let result = p.apply(
        &["--env", "production", "--yes", "--json"],
        "",
        &RoutedTransport::new(),
        &[],
    );
    assert_eq!(result.code, 1, "{}\n{}", result.out, result.err);
    let value: Value = serde_json::from_str(&result.out).unwrap();
    assert_eq!(value["apply"]["succeeded"], json!(false), "{}", result.out);
    assert_eq!(value["apply"]["resources"], json!([]));
    assert!(
        result
            .err
            .ends_with("2 create(s) started by an earlier run need settling: see above.\n"),
        "{}",
        result.err
    );
}

#[test]
fn an_ordinary_skip_keeps_apply_green_and_prints_no_settling_line() {
    // A place file that needs `--publish` is skipped, and the run is as green as it was: only a
    // create started by an earlier run makes a run that carried out its plan end in 1.
    let p = Project::with("places:\n  start:\n    file: build/start.rbxl\n");
    p.write("build/start.rbxl", "binary-place-fixture");
    p.bind(&[("places.start", "5")]);
    let t = RoutedTransport::new();
    t.route_json(
        Method::Get,
        "/place-version-history-api/v1/5/history",
        200,
        json!({"placeVersions":[{"version":1}]}),
    );
    let result = p.apply(&["--env", "production", "--yes"], "", &t, &[]);
    assert_eq!(result.code, 0, "{}\n{}", result.out, result.err);
    assert!(
        result
            .out
            .contains("places.start: skipped\n    skipped: file - needs --publish\n"),
        "{}",
        result.out
    );
    assert!(!result.out.contains("need settling"), "{}", result.out);
    assert!(!result.err.contains("need settling"), "{}", result.err);
}

// ----------- a started create whose label left the project (round 11, fix 1)

/// What the plan says of a started create whose label is no longer in `rollout.yml`.
const GONE: &str = "passes.vip: a create was started by an earlier run and not settled; its label is no longer in rollout.yml. Settle it. If Roblox has the item and rollout.yml names it under another label now: rollout state bind passes.<that label> <id>, then rollout state unbind passes.vip, in that order. If Roblox has it and the project should not: rollout state bind passes.vip <id>, and the next apply removes it as it removes anything taken out of rollout.yml. If Roblox does not have it: rollout state unbind passes.vip.";
/// The heading the entries that no resource of the plan holds are listed under.
const GONE_HEADING: &str = "Creates an earlier run started and never recorded:";
/// What the plan says of a create it does not make because of such an entry.
const NOT_CREATED: &str = "? (create): skipped (not created while passes.vip, a create an earlier run started, is unsettled: it may be this item under another label)";
const PASS_CREATE: &str = "https://apis.roblox.com/game-passes/v1/universes/100/game-passes";

/// A project with `extra` in it, and a state in which an earlier run started creating `passes.vip`
/// and never recorded the outcome, and (`bound`) which binds these addresses.
fn with_a_started_create_and(extra: &str, bound: &[(&str, &str)]) -> Project {
    let p = Project::with(extra);
    let mut state = State::new();
    for (address, id) in bound {
        state.bind(address, id);
    }
    state.add_pending("passes.vip", "2026-12-01T10:00:00Z");
    state.stamp("an earlier run", "2026-12-01T10:00:00Z");
    runtime().block_on(p.store().write(&state, None)).unwrap();
    p
}

/// `rollout state <args>` for the project: its exit code, and what it said.
fn state_command(p: &Project, args: &[&str]) -> (i32, String, String) {
    let mut argv = vec!["rollout", "state"];
    argv.extend_from_slice(args);
    argv.extend_from_slice(&["--project", p.0.to_str().unwrap(), "--env", "production"]);
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let clock = FakeClock::new();
    clock.set_wall(NOW);
    let code = runtime().block_on(run_with_input_and_patches(
        argv.into_iter().map(str::to_owned),
        &lookup,
        RoutedTransport::new(),
        clock,
        &mut std::io::empty(),
        &mut out,
        &mut err,
        None,
        &|| NOW,
    ));
    (
        code,
        String::from_utf8(out).unwrap(),
        String::from_utf8(err).unwrap(),
    )
}

/// Creating the pass `vip` succeeds, with the pass read back as the project says.
fn pass_creating_transport() -> RoutedTransport {
    let t = RoutedTransport::new();
    t.route_json(Method::Post, PASS_CREATE, 200, json!({"gamePassId": 12}));
    t.route_json(
        Method::Get,
        "game-passes/12/creator",
        200,
        json!({"gamePassId": 12, "name": "VIP", "description": "", "isForSale": false}),
    );
    t
}

#[test]
fn a_started_create_whose_label_left_the_project_is_counted_and_named_by_apply() {
    // An earlier run started creating `passes.vip` and never recorded the outcome, and the label
    // was then taken out of rollout.yml: nothing in the project names the entry any more, and a run
    // that ended green over it would leave a pass that may exist and that nothing remembers.
    let p = with_a_started_create_and("", &[]);
    let result = p.apply(&["--env", "production"], "", &RoutedTransport::new(), &[]);
    assert_eq!(result.code, 1, "{}\n{}", result.out, result.err);
    // The plan names the entry, one line under a heading, and the last line counts it.
    assert!(
        result.out.contains(&format!("{GONE_HEADING}\n  {GONE}\n")),
        "{}",
        result.out
    );
    assert!(result.out.ends_with(SETTLING), "{}", result.out);
    assert_eq!(result.out.matches("need settling").count(), 1);
    // Nothing was asked, sent or saved: the entry is what it was.
    assert!(result.requests.is_empty(), "{:?}", result.requests);
    let state = runtime().block_on(p.store().read()).unwrap().unwrap().value;
    assert!(state.is_pending("passes.vip"));
    assert_eq!(state.serial, 1);
}

#[test]
fn with_json_the_plan_lists_the_started_create_whose_label_left_the_project() {
    let p = with_a_started_create_and("", &[]);
    let result = p.apply(
        &["--env", "production", "--yes", "--json"],
        "",
        &RoutedTransport::new(),
        &[],
    );
    assert_eq!(result.code, 1, "{}\n{}", result.out, result.err);
    let value: Value = serde_json::from_str(&result.out).unwrap();
    assert_eq!(
        value["plan"]["unsettledCreates"],
        json!([{
            "address": "passes.vip",
            "reason": GONE.strip_prefix("passes.vip: ").unwrap()
        }])
    );
    // The human text, and the line that counts it, went to standard error.
    assert!(result.err.contains(GONE), "{}", result.err);
    assert!(result.err.ends_with(SETTLING), "{}", result.err);
}

#[test]
fn a_started_create_whose_label_was_renamed_makes_no_create_in_its_section() {
    // `vip` became `vipPass`. The plan would create a pass for the new label, and the pass the
    // first run may have made is the same pass: a second one cannot be deleted.
    let p = with_a_started_create_and("passes:\n  vipPass:\n    name: VIP\n", &[]);
    let result = p.apply(
        &["--env", "production", "--yes"],
        "",
        &pass_creating_transport(),
        &[],
    );
    assert_eq!(result.code, 1, "{}\n{}", result.out, result.err);
    // Both are said: why nothing was created, and the entry that needs settling.
    assert!(result.out.contains("~ passes.vipPass\n"), "{}", result.out);
    assert!(
        result.out.contains(&format!("    {NOT_CREATED}\n")),
        "{}",
        result.out
    );
    assert!(
        result.out.contains(&format!("{GONE_HEADING}\n  {GONE}\n")),
        "{}",
        result.out
    );
    assert!(result.out.ends_with(SETTLING), "{}", result.out);
    // No create was sent, and nothing was bound under the new label.
    assert!(result.requests.iter().all(|r| r.method == Method::Get));
    let state = runtime().block_on(p.store().read()).unwrap().unwrap().value;
    assert!(state.resource("passes.vipPass").is_none());
    assert!(state.is_pending("passes.vip"));
}

#[test]
fn an_unrelated_create_in_another_section_goes_on_while_a_section_waits() {
    let p = with_a_started_create_and(
        "badges:\n  first:\n    name: First\n    icon: badge.png\n",
        &[],
    );
    p.write("badge.png", "fake-png");
    const BADGE_CREATE: &str = "https://apis.roblox.com/legacy-badges/v1/universes/100/badges";
    let t = RoutedTransport::new();
    t.route_json(Method::Post, BADGE_CREATE, 200, json!({"id":123}));
    t.route_json(
        Method::Get,
        "https://badges.roblox.com/v1/badges/123",
        200,
        json!({"name":"First", "iconImageId":456}),
    );
    let result = p.apply(
        &["--env", "production", "--yes", "--allow-purchases"],
        "",
        &t,
        &[(Method::Post, BADGE_CREATE)],
    );
    // The badge is made. The run still ends in failure, because the pass needs settling.
    assert_eq!(result.code, 1, "{}\n{}", result.out, result.err);
    assert!(
        result.out.contains("badges.first: created (id 123)\n"),
        "{}",
        result.out
    );
    assert!(result.out.ends_with(&format!(
        "Apply complete: 1 created, 0 replaced, 0 updated, 0 removed, 0 skipped, 0 failed.\n{SETTLING}"
    )), "{}", result.out);
    let state = runtime().block_on(p.store().read()).unwrap().unwrap().value;
    assert_eq!(state.resource("badges.first").unwrap().id, "123");
    assert!(state.is_pending("passes.vip"));
}

// ----------- removals last (round 19)

const CONFIGURATION_CREATE: &str =
    "https://apis.roblox.com/matchmaking-api/v1/matchmaking/scoring-configuration";
const ATTRIBUTE_DELETE: &str =
    "https://apis.roblox.com/matchmaking-api/v1/matchmaking/player-attribute/attr-old";

/// Roblox as a run that makes the scoring configuration `fresh` and deletes the player attribute `old` sees it.
fn making_a_configuration_and_deleting_an_attribute() -> RoutedTransport {
    let t = RoutedTransport::new();
    t.route_json(
        Method::Post,
        CONFIGURATION_CREATE,
        200,
        json!({"scoringConfiguration": {"id": "cfg-9"}}),
    );
    t.route_json(
        Method::Get,
        "matchmaking/scoring-configuration/cfg-9",
        200,
        json!({"scoringConfiguration": {
            "id": "cfg-9", "name": "Fresh", "signalWeights": {}, "customSignals": {},
            "createdTime": "2026-12-01T00:00:00Z", "updatedTime": "2026-12-01T00:00:00Z"
        }}),
    );
    t.route_json(Method::Delete, ATTRIBUTE_DELETE, 200, json!({}));
    t
}

#[test]
fn the_plan_and_the_report_list_the_removal_last_and_apply_makes_it_last() {
    // The player attribute's kind comes before the scoring configuration's, and its removal still goes
    // after the create: the plan lists it so, apply does it so, and the JSON says the same twice.
    let p = Project::with("scoringConfigurations:\n  fresh:\n    name: Fresh\n");
    p.bind(&[("playerAttributes.old", "attr-old")]);
    let t = making_a_configuration_and_deleting_an_attribute();
    let result = p.apply(
        &["--env", "production", "--yes", "--json"],
        "",
        &t,
        &[
            (Method::Post, CONFIGURATION_CREATE),
            (Method::Delete, ATTRIBUTE_DELETE),
        ],
    );
    assert_eq!(result.code, 0, "{}\n{}", result.out, result.err);
    let value: Value = serde_json::from_str(&result.out).unwrap();
    // The experience is in every plan and every report, with nothing done to it: leave it out.
    let changed = |resources: &Value, key: &str, nothing: &str| -> Vec<(String, String)> {
        resources
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| r[key] != nothing)
            .map(|r| {
                (
                    r["address"].as_str().unwrap().to_owned(),
                    r[key].as_str().unwrap().to_owned(),
                )
            })
            .collect()
    };
    let planned = changed(&value["plan"]["resources"], "action", "none");
    let done = changed(&value["apply"]["resources"], "outcome", "unchanged");
    assert_eq!(
        planned,
        [
            (
                "scoringConfigurations.fresh".to_owned(),
                "create".to_owned()
            ),
            ("playerAttributes.old".to_owned(), "remove".to_owned()),
        ]
    );
    assert_eq!(
        done,
        [
            (
                "scoringConfigurations.fresh".to_owned(),
                "created".to_owned()
            ),
            ("playerAttributes.old".to_owned(), "removed".to_owned()),
        ]
    );
    assert_eq!(value["apply"]["succeeded"], true);
    // The text that went to standard error lists them in that order too.
    let create = result
        .err
        .find("+ scoringConfigurations.fresh (create)")
        .unwrap();
    let remove = result.err.find("- playerAttributes.old (remove)").unwrap();
    assert!(create < remove, "{}", result.err);
    let made = result
        .err
        .find("scoringConfigurations.fresh: created")
        .unwrap();
    let removed = result.err.find("playerAttributes.old: removed").unwrap();
    assert!(made < removed, "{}", result.err);
}

#[test]
fn a_run_that_goes_on_after_a_create_an_earlier_run_started_removes_last_and_still_exits_one() {
    // An earlier run started creating `passes.vip` and never recorded it, and the label left the project:
    // that section waits. The create in another section goes on, and so does the removal, which is the
    // last thing done; the run still ends in failure for the entry that needs settling.
    let p = with_a_started_create_and(
        "scoringConfigurations:\n  fresh:\n    name: Fresh\n",
        &[("playerAttributes.old", "attr-old")],
    );
    let t = making_a_configuration_and_deleting_an_attribute();
    let result = p.apply(
        &["--env", "production", "--yes"],
        "",
        &t,
        &[
            (Method::Post, CONFIGURATION_CREATE),
            (Method::Delete, ATTRIBUTE_DELETE),
        ],
    );
    assert_eq!(result.code, 1, "{}\n{}", result.out, result.err);
    let create = result
        .out
        .find("+ scoringConfigurations.fresh (create)")
        .unwrap();
    let remove = result.out.find("- playerAttributes.old (remove)").unwrap();
    let entry = result.out.find(GONE_HEADING).unwrap();
    assert!(create < remove && remove < entry, "{}", result.out);
    assert!(
        result.out.contains("scoringConfigurations.fresh: created"),
        "{}",
        result.out
    );
    assert!(
        result.out.contains("playerAttributes.old: removed"),
        "{}",
        result.out
    );
    assert!(result.out.ends_with(SETTLING), "{}", result.out);
    let state = runtime().block_on(p.store().read()).unwrap().unwrap().value;
    assert_eq!(
        state.resource("scoringConfigurations.fresh").unwrap().id,
        "cfg-9"
    );
    assert!(state.resource("playerAttributes.old").is_none());
    assert!(state.is_pending("passes.vip"));
}

#[test]
fn an_update_in_a_section_that_waits_goes_on_and_a_create_beside_it_does_not() {
    // `plus` is bound and its price changes: that is an update, and it is made. `fresh` is a label
    // state has never seen: that is a create, and it waits for the entry.
    let p = with_a_started_create_and(
        "passes:\n  plus:\n    price: 300\n  fresh:\n    name: Fresh\n",
        &[("passes.plus", "20")],
    );
    let pass = |price: u64| {
        json!({
            "gamePassId": 20, "name": "Plus", "description": "", "isForSale": true,
            "priceInformation": {"defaultPriceInRobux": price},
            "isManagedPricingEnabled": null, "isTrialEnabled": null, "iconAssetId": null
        })
    };
    const PASS_20: &str = "https://apis.roblox.com/game-passes/v1/universes/100/game-passes/20";
    let t = RoutedTransport::new();
    t.route_json_times(Method::Get, "game-passes/20/creator", 200, pass(100), 1);
    t.route_json(Method::Get, "game-passes/20/creator", 200, pass(300));
    t.route_json(Method::Patch, PASS_20, 200, json!({}));
    t.route_json(Method::Post, PASS_CREATE, 200, json!({"gamePassId": 12}));
    let result = p.apply(
        &["--env", "production", "--yes"],
        "",
        &t,
        &[(Method::Patch, PASS_20)],
    );
    assert_eq!(result.code, 1, "{}\n{}", result.out, result.err);
    assert!(
        result
            .out
            .contains("passes.plus: updated\n    wrote: price\n"),
        "{}",
        result.out
    );
    // The plan the person confirmed says why `fresh` is not made, and that entry is counted.
    assert!(
        result
            .out
            .contains(&format!("~ passes.fresh\n    {NOT_CREATED}\n")),
        "{}",
        result.out
    );
    assert!(
        result.out.contains(&format!("{GONE_HEADING}\n  {GONE}\n")),
        "{}",
        result.out
    );
    assert!(result.out.ends_with(&format!(
        "Apply complete: 0 created, 0 replaced, 1 updated, 0 removed, 0 skipped, 0 failed.\n{SETTLING}"
    )), "{}", result.out);
    let state = runtime().block_on(p.store().read()).unwrap().unwrap().value;
    assert!(state.resource("passes.fresh").is_none());
    assert!(state.is_pending("passes.vip"));
}

#[test]
fn settling_the_entry_with_state_unbind_lets_the_next_run_create() {
    let p = with_a_started_create_and("passes:\n  vipPass:\n    name: VIP\n", &[]);
    let waiting = p.apply(
        &["--env", "production", "--yes"],
        "",
        &pass_creating_transport(),
        &[],
    );
    assert_eq!(waiting.code, 1, "{}\n{}", waiting.out, waiting.err);
    // The person looks on Roblox, finds no such pass, and clears the entry.
    let (code, out, err) = state_command(&p, &["unbind", "passes.vip"]);
    assert_eq!(code, 0, "{out}\n{err}");
    let settled = p.apply(
        &["--env", "production", "--yes"],
        "",
        &pass_creating_transport(),
        &[(Method::Post, PASS_CREATE)],
    );
    assert_eq!(settled.code, 0, "{}\n{}", settled.out, settled.err);
    assert!(
        settled.out.contains("passes.vipPass: created (id 12)\n"),
        "{}",
        settled.out
    );
    assert!(!settled.out.contains("need settling"), "{}", settled.out);
    let state = runtime().block_on(p.store().read()).unwrap().unwrap().value;
    assert_eq!(state.resource("passes.vipPass").unwrap().id, "12");
    assert!(state.pending.is_empty(), "{:?}", state.pending);
}

// ---- the advice for a label that was renamed (round 13, fix 1: the eleventh review's finding 8)

/// Pass 12 as Roblox has it, which is what the project says of `vipPass`. Creating a pass and
/// changing pass 12 are routed too, so that a write that should not be sent is sent and seen.
fn pass_12_transport() -> RoutedTransport {
    let t = pass_creating_transport();
    t.route_json(
        Method::Get,
        "game-passes/12/creator",
        200,
        json!({"gamePassId": 12, "name": "VIP", "description": "", "isForSale": true}),
    );
    t.route_json(
        Method::Patch,
        "https://apis.roblox.com/game-passes/v1/universes/100/game-passes/12",
        200,
        json!({}),
    );
    t
}

/// `rollout plan` for the project: its exit code, and what it printed.
fn plan_command(p: &Project, flags: &[&str], transport: &RoutedTransport) -> (i32, String, String) {
    let mut argv = vec![
        "rollout",
        "plan",
        "--project",
        p.0.to_str().unwrap(),
        "--env",
        "production",
    ];
    argv.extend_from_slice(flags);
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let clock = FakeClock::new();
    clock.set_wall(NOW);
    let code = runtime().block_on(run_with_input_and_patches(
        argv.into_iter().map(str::to_owned),
        &lookup,
        transport.clone(),
        clock,
        &mut std::io::empty(),
        &mut out,
        &mut err,
        None,
        &|| NOW,
    ));
    (
        code,
        String::from_utf8(out).unwrap(),
        String::from_utf8(err).unwrap(),
    )
}

#[test]
fn following_the_advice_for_a_renamed_label_leaves_one_pass_under_the_new_label() {
    // `vip` became `vipPass` while the create of `passes.vip` was unsettled, and the pass is on
    // Roblox as 12. The plan said `rollout state bind passes.vip <id>`, and a person who ran it got
    // a second pass: the next apply took pass 12 off sale (its label was not in the project) and
    // created one for `vipPass`.
    let p = with_a_started_create_and("passes:\n  vipPass:\n    name: VIP\n", &[]);
    let t = pass_12_transport();
    let waiting = p.apply(&["--env", "production", "--yes"], "", &t, &[]);
    assert_eq!(waiting.code, 1, "{}\n{}", waiting.out, waiting.err);
    // The plan says what to do for each case, in the order that is safe to follow.
    assert!(
        waiting.out.contains(&format!("{GONE_HEADING}\n  {GONE}\n")),
        "{}",
        waiting.out
    );

    // Roblox has the pass, and rollout.yml names it `vipPass`: bind it under that label first.
    let (code, out, err) = state_command(&p, &["bind", "passes.vipPass", "12"]);
    assert_eq!(code, 0, "{out}\n{err}");

    // An apply between the two commands meets the entry, whose section still waits. It creates no
    // pass and removes none (no write at all is sent), and still ends in failure until the entry is
    // cleared.
    let between = p.apply(&["--env", "production", "--yes"], "", &t, &[]);
    assert_eq!(between.code, 1, "{}\n{}", between.out, between.err);
    assert!(between.out.ends_with(SETTLING), "{}", between.out);
    assert!(!between.out.contains("created"), "{}", between.out);
    assert!(!between.out.contains("removed"), "{}", between.out);
    let state = runtime().block_on(p.store().read()).unwrap().unwrap().value;
    assert_eq!(state.resource("passes.vipPass").unwrap().id, "12");
    assert!(state.resource("passes.vip").is_none());
    assert!(state.is_pending("passes.vip"));

    // Then clear the entry, which the first command made harmless to clear.
    let (code, out, err) = state_command(&p, &["unbind", "passes.vip"]);
    assert_eq!(code, 0, "{out}\n{err}");

    // One pass, bound under `vipPass`; nothing to create, remove or settle; and a plan with no
    // change.
    let clean = p.apply(&["--env", "production", "--yes"], "", &t, &[]);
    assert_eq!(clean.code, 0, "{}\n{}", clean.out, clean.err);
    assert!(!clean.out.contains("need settling"), "{}", clean.out);
    let state = runtime().block_on(p.store().read()).unwrap().unwrap().value;
    let bound: Vec<(&String, &str)> = state
        .resources
        .iter()
        .map(|(address, bound)| (address, bound.id.as_str()))
        .collect();
    assert_eq!(bound, [(&"passes.vipPass".to_owned(), "12")]);
    assert!(state.pending.is_empty(), "{:?}", state.pending);
    let (code, out, err) = plan_command(&p, &["--detailed-exitcode"], &t);
    assert_eq!(code, 0, "{out}\n{err}");
    assert!(out.contains("Plan: no changes."), "{out}");
}

#[test]
fn unbinding_the_old_label_first_would_let_the_next_apply_create_the_new_one() {
    // Why the advice names the bind first. With the entry cleared and `vipPass` not yet bound, a run
    // between the two commands finds a label to create and nothing that holds it back.
    let p = with_a_started_create_and("passes:\n  vipPass:\n    name: VIP\n", &[]);
    let (code, out, err) = state_command(&p, &["unbind", "passes.vip"]);
    assert_eq!(code, 0, "{out}\n{err}");
    let between = p.apply(
        &["--env", "production", "--yes"],
        "",
        &pass_12_transport(),
        &[(Method::Post, PASS_CREATE)],
    );
    assert!(
        between.out.contains("passes.vipPass: created (id 12)\n"),
        "{}",
        between.out
    );
}

#[test]
fn allow_purchases_controls_builtin_badge_creation() {
    const CREATE: &str = "https://apis.roblox.com/legacy-badges/v1/universes/100/badges";
    for allow in [false, true] {
        let p = Project::with("badges:\n  first:\n    name: First\n    icon: badge.png\n");
        p.write("badge.png", "fake-png");
        let t = RoutedTransport::new();
        t.route_json(Method::Post, CREATE, 200, json!({"id":123}));
        t.route_json(
            Method::Get,
            "https://badges.roblox.com/v1/badges/123",
            200,
            json!({"name":"First", "iconImageId":456}),
        );
        let mut flags = vec!["--env", "production", "--yes"];
        let expected = if allow {
            flags.push("--allow-purchases");
            vec![(Method::Post, CREATE)]
        } else {
            vec![]
        };
        let result = p.apply(&flags, "", &t, &expected);
        assert_eq!(result.code, 0, "{}\n{}", result.out, result.err);
        if allow {
            assert!(
                result
                    .out
                    .contains("badges.first: created (id 123)\n    wrote: name, icon\n"),
                "{}",
                result.out
            );
            assert_eq!(
                runtime()
                    .block_on(p.store().read())
                    .unwrap()
                    .unwrap()
                    .value
                    .resource("badges.first")
                    .unwrap()
                    .id,
                "123"
            );
        } else {
            assert!(result.out.contains("badges.first: skipped\n    skipped: (create) - creating this can cost Robux; pass --allow-purchases\n"));
        }
    }
}

#[test]
fn invalid_project_value_fails_before_asking_or_reading() {
    let p = Project::with("experience:\n  genre: invalid\n");
    let result = p.apply(
        &["--env", "production"],
        "yes\n",
        &RoutedTransport::new(),
        &[],
    );
    assert_eq!(result.code, 1);
    assert!(result.err.contains("error: experience.genre:"));
    assert!(!result.err.contains(CAUTION));
    assert!(result.out.is_empty());
    assert!(result.requests.is_empty());
}

#[test]
fn a_project_that_sets_the_experiences_visibility_is_refused_by_apply_before_asking_or_reading() {
    let p = Project::with("experience:\n  visibility: public\n");
    let result = p.apply(
        &["--env", "production"],
        "yes\n",
        &RoutedTransport::new(),
        &[],
    );
    assert_eq!(result.code, 1);
    assert!(
        result.err.contains(
            "error: experience.visibility: rollout cannot write this property: it is read-only (Roblox only reports it, or is known to refuse a write to it); remove it from the project. Roblox accepts a write of visibility and does not apply it: its document says so, and a write on 2026-12-07 answered 200 and changed nothing. Whether an experience is public or private is set in Creator Hub.\n"
        ),
        "{}",
        result.err
    );
    assert!(!result.err.contains(CAUTION));
    assert!(result.out.is_empty());
    assert!(result.requests.is_empty());
}

#[test]
fn a_damaged_lock_record_stops_apply_before_roblox_is_read_and_says_what_to_do() {
    for content in ["not json", "", "{\"owner\": \"x\", \"acquiredAt\": 1"] {
        let p = Project::with(
            "experience:
  voiceChat: true
",
        );
        p.write(".rollout/state/production/lock.json", content);
        let result = p.apply(
            &["--env", "production"],
            "yes
",
            &transport(),
            &[],
        );
        assert_eq!(result.code, 1);
        assert_eq!(
            result.err.lines().last().unwrap(),
            "error: the lock record for production is damaged; run rollout state unlock --env production --force"
        );
        assert!(result.requests.is_empty());
        assert!(!result.err.contains("Some changes may have been made"));
    }
}

#[test]
fn unconfirmed_values_are_reported_and_still_succeed() {
    let p = Project::with("experience:\n  voiceChat: true\n");
    let t = RoutedTransport::new();
    t.route_json(
        Method::Get,
        UNIVERSE,
        200,
        json!({"voiceChatEnabled":false}),
    );
    t.route_json(Method::Patch, PATCH, 200, json!({}));
    let result = p.apply(
        &["--env", "production", "--yes"],
        "",
        &t,
        &[(Method::Patch, PATCH)],
    );
    assert_eq!(result.code, 0);
    assert_eq!(
        result.out,
        format!(
            "{PLAN}experience: updated\n    wrote: voiceChat\n    unconfirmed: voiceChat - written, but the live value did not change\nApply complete: 0 created, 0 replaced, 1 updated, 0 removed, 0 skipped, 0 failed.\nSome values could not be confirmed. Run rollout plan to see what differs.\n"
        )
    );
}

#[test]
fn report_formats_every_outcome_and_partial_failure() {
    use rollout_engine::{ApplyReport, Outcome, ResourceResult, Skipped};
    let resource = |address: &str, outcome| ResourceResult {
        address: address.to_owned(),
        kind: "pass".to_owned(),
        id: Some("123456".to_owned()),
        outcome,
        written: vec![],
        unconfirmed: vec![],
        skipped: vec![],
        held: vec![],
        notes: vec![],
        error: None,
    };
    let mut created = resource("passes.vip", Outcome::Created);
    created.written = ["name", "price", "icon"].map(str::to_owned).to_vec();
    created.unconfirmed.push(Skipped {
        name: "icon".to_owned(),
        reason: "uploaded, but its new identity could not be read".to_owned(),
    });
    created.skipped.push(Skipped {
        name: "trial".to_owned(),
        reason: "this property cannot be written".to_owned(),
    });
    let mut failed = resource("places.start", Outcome::Failed);
    failed.written.push("name".to_owned());
    failed.error = Some("PATCH apis/cloud/v2/example: HTTP 500: failed".to_owned());
    let report = ApplyReport {
        resources: vec![
            created,
            failed,
            resource("passes.old", Outcome::Removed),
            resource("passes.skipped", Outcome::Skipped),
            resource("passes.same", Outcome::Unchanged),
        ],
        orders: vec![],
        warnings: rbx_web::lenient::Warnings::new(),
        state_saves: 0,
    };
    let mut out = Vec::new();
    crate::apply::print_report(&report, &mut out);
    crate::apply::print_summary(&report, &mut out);
    assert_eq!(
        String::from_utf8(out).unwrap(),
        "passes.vip: created (id 123456)\n    wrote: name, price, icon\n    unconfirmed: icon - uploaded, but its new identity could not be read\n    skipped: trial - this property cannot be written\nplaces.start: failed\n    wrote: name\n    error: PATCH apis/cloud/v2/example: HTTP 500: failed\npasses.old: removed\npasses.skipped: skipped\nApply complete: 1 created, 0 replaced, 0 updated, 1 removed, 1 skipped, 1 failed.\nSome values could not be confirmed. Run rollout plan to see what differs.\n"
    );
}

#[test]
fn a_change_held_at_apply_is_counted_in_the_summary_and_ends_the_report_with_what_to_do() {
    use rollout_engine::{ApplyReport, Outcome, ResourceResult, Skipped};
    let held = Skipped {
        name: "entries".to_owned(),
        reason: "held: entries read empty just before the call and was not confirmed 10 seconds later; run again.".to_owned(),
    };
    let report = ApplyReport {
        resources: vec![ResourceResult {
            address: "configs.DataStoresConfig".to_owned(),
            kind: "config".to_owned(),
            id: Some("DataStoresConfig".to_owned()),
            outcome: Outcome::Skipped,
            written: vec![],
            unconfirmed: vec![],
            skipped: vec![held.clone()],
            held: vec![held],
            notes: vec![],
            error: None,
        }],
        orders: vec![],
        warnings: rbx_web::lenient::Warnings::new(),
        state_saves: 0,
    };
    assert!(!report.succeeded());
    let mut out = Vec::new();
    crate::apply::print_summary(&report, &mut out);
    let text = String::from_utf8(out).unwrap();
    assert!(
        text.starts_with(
            "Apply complete: 0 created, 0 replaced, 0 updated, 0 removed, 1 skipped, 0 failed, 1 held.
"
        ),
        "{text}"
    );
    let last = text.lines().last().unwrap_or_default();
    assert!(
        last.starts_with("1 change(s)")
            && last.contains("held")
            && last.contains("run rollout apply again"),
        "{text}"
    );
    assert_eq!(report.to_json()["succeeded"], json!(false));
    assert_eq!(
        report.to_json()["resources"][0]["held"][0]["name"],
        json!("entries")
    );
}

#[test]
fn the_report_prints_the_notes_of_a_resource_below_what_was_written() {
    use rollout_engine::{ApplyReport, Note, Outcome, ResourceResult};
    let report = ApplyReport {
        resources: vec![ResourceResult {
            address: "adCampaigns.summer".to_owned(),
            kind: "adCampaign".to_owned(),
            id: Some("555".to_owned()),
            outcome: Outcome::Updated,
            written: vec!["budget.amountMicros".to_owned()],
            unconfirmed: vec![],
            skipped: vec![],
            held: vec![],
            notes: vec![Note {
                name: "budget.amountMicros".to_owned(),
                text: "scheduled: takes effect at 2026-12-02T08:00:00Z".to_owned(),
            }],
            error: None,
        }],
        orders: vec![],
        warnings: rbx_web::lenient::Warnings::new(),
        state_saves: 1,
    };
    let mut out = Vec::new();
    crate::apply::print_report(&report, &mut out);
    crate::apply::print_summary(&report, &mut out);
    assert_eq!(
        String::from_utf8(out).unwrap(),
        "adCampaigns.summer: updated
    wrote: budget.amountMicros
    note: budget.amountMicros - scheduled: takes effect at 2026-12-02T08:00:00Z
Apply complete: 0 created, 0 replaced, 1 updated, 0 removed, 0 skipped, 0 failed.
"
    );
    // The same note is in the report's JSON.
    assert_eq!(
        report.to_json()["resources"][0]["notes"],
        json!([{"name": "budget.amountMicros", "text": "scheduled: takes effect at 2026-12-02T08:00:00Z"}])
    );
}

#[test]
fn confirmation_read_errors_do_not_write() {
    struct BrokenReader;
    impl Read for BrokenReader {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            Err(std::io::Error::other("broken input"))
        }
    }
    impl BufRead for BrokenReader {
        fn fill_buf(&mut self) -> std::io::Result<&[u8]> {
            Err(std::io::Error::other("broken input"))
        }
        fn consume(&mut self, _: usize) {}
    }
    let p = Project::with("experience:\n  voiceChat: true\n");
    let result = p.apply_with_reader(
        &["--env", "production"],
        &mut BrokenReader,
        &transport(),
        &[],
        Output::default(),
    );
    assert_eq!(result.code, 1);
    assert!(
        result
            .err
            .ends_with("error: could not read confirmation: broken input\n")
    );
    assert!(!result.err.contains(CAUTION));
}

#[test]
fn apply_honors_environment_overrides() {
    let p = Project::new();
    p.write("rollout.yml", "environments:\n  production:\n    universe: 100\n    overrides:\n      experience:\n        voiceChat: false\nstate: local\nexperience:\n  voiceChat: true\n");
    let result = p.apply(&["--env", "production"], "", &transport(), &[]);
    assert_eq!(result.code, 0);
    assert_eq!(
        result.out,
        "rollout plan: production (universe 100)\n\nPlan: no changes.\n"
    );
}

#[test]
fn universe_is_an_assertion_and_mismatches_fail_before_any_request() {
    let p = Project::with("experience:\n  voiceChat: true\n");
    let result = p.apply(
        &["--env", "production", "--universe", "100", "--yes"],
        "",
        &transport(),
        &[(Method::Patch, PATCH)],
    );
    assert_eq!(result.code, 0);
    for universe in ["200", "invalid", ""] {
        let result = p.apply(
            &["--env", "production", "--universe", universe, "--yes"],
            "",
            &RoutedTransport::new(),
            &[],
        );
        // A universe that is not the project's is a failed run; one that is not digits is usage.
        let expected = if universe == "200" { 1 } else { 64 };
        assert_eq!(result.code, expected, "{universe}");
        assert!(result.err.contains("error: --universe"));
        assert!(result.out.is_empty());
        assert!(result.requests.is_empty());
    }
}

#[test]
fn post_confirmation_errors_keep_json_stdout_machine_readable() {
    let p = Project::with(
        "experience:
  voiceChat: true
",
    );
    let (code, out, err) =
        apply_while_another_run_takes_the_lock(&p, &["--env", "production", "--json", "--yes"]);
    assert_eq!(code, 1);
    let value: Value = serde_json::from_str(&out).unwrap();
    assert!(value["plan"].is_object());
    assert!(value["apply"].is_null());
    assert!(!err.contains("Some changes may have been made"));
}

// ------------------------------------------------ choosing the environment by git branch

/// Runs git in `dir`, with an identity, so a test can make its own repository. Git's automatic maintenance is off: after
/// a commit, git may start it in the background (on Linux and macOS it detaches), and it then writes
/// `.git/objects/maintenance.lock` while the test runs (seen in CI on 2026-12-06, where doctor's check that it writes
/// no file failed on that lock).
pub(crate) fn git(dir: &Path, args: &[&str]) {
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

/// Makes `dir` a repository of its own on this branch.
pub(crate) fn git_on_branch(dir: &Path, branch: &str) {
    git(
        dir,
        &["init", "--quiet", &format!("--initial-branch={branch}")],
    );
}

/// Makes `dir` a repository of its own whose `HEAD` is detached.
pub(crate) fn git_detached(dir: &Path) {
    git_on_branch(dir, "main");
    git(dir, &["commit", "--quiet", "--allow-empty", "-m", "first"]);
    git(dir, &["checkout", "--quiet", "--detach"]);
}

/// A directory under the system temporary directory, which is in no repository.
pub(crate) fn directory_outside_any_repository(name: &str) -> PathBuf {
    let dir = std::env::temp_dir()
        .join("rollout-cli-no-git-tests")
        .join(format!("{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

const NO_MATCH: &str = "No environment deploys from branch `scratch-branch` (environments: production, staging). Nothing to do. Pass --env to choose one.\n";

#[test]
fn a_known_branch_that_matches_no_environment_says_which_branch_and_which_environments() {
    let p = Project::with("experience:\n  voiceChat: true\n");
    git_on_branch(&p.0, "scratch-branch");
    let result = p.apply(&[], "yes\n", &RoutedTransport::new(), &[]);
    assert_eq!(result.code, 0, "{}", result.err);
    assert_eq!(result.out, NO_MATCH);
    assert!(result.requests.is_empty());
    let result = p.apply(&["--json", "--yes"], "", &RoutedTransport::new(), &[]);
    assert_eq!(result.code, 0, "{}", result.err);
    assert_eq!(result.err, NO_MATCH);
    assert_eq!(
        serde_json::from_str::<Value>(&result.out).unwrap(),
        json!({"plan":null,"apply":null})
    );
}

#[test]
fn outside_a_git_repository_apply_without_env_is_an_error_that_asks_for_env() {
    let dir = directory_outside_any_repository("apply-no-git");
    let p = Project(dir.clone());
    p.write(
        "rollout.yml",
        &format!("{BASE}experience:\n  voiceChat: true\n"),
    );
    let result = p.apply(&[], "yes\n", &RoutedTransport::new(), &[]);
    assert_eq!(result.code, 1);
    assert!(
        result.err.contains(
            "error: cannot tell which environment to use: this directory is not in a git repository, or git could not be run. Pass --env to choose one"
        ),
        "{}",
        result.err
    );
    assert!(result.out.is_empty(), "{}", result.out);
    assert!(result.requests.is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn on_a_detached_head_apply_without_env_is_an_error_that_asks_for_env() {
    let p = Project::with("experience:\n  voiceChat: true\n");
    git_detached(&p.0);
    let result = p.apply(&[], "yes\n", &RoutedTransport::new(), &[]);
    assert_eq!(result.code, 1);
    assert!(
        result.err.contains(
            "error: cannot tell which environment to use: git is on a detached HEAD, so there is no branch to look up. Pass --env to choose one"
        ),
        "{}",
        result.err
    );
    assert!(result.out.is_empty(), "{}", result.out);
    assert!(result.requests.is_empty());
}

#[test]
fn replacements_and_order_writes_are_printed_and_counted() {
    use rollout_engine::{ApplyReport, OrderOutcome, OrderResult, Outcome, ResourceResult};
    let resource = |address: &str, outcome, id: &str| ResourceResult {
        address: address.to_owned(),
        kind: "thumbnail".to_owned(),
        id: Some(id.to_owned()),
        outcome,
        written: vec![],
        unconfirmed: vec![],
        skipped: vec![],
        held: vec![],
        notes: vec![],
        error: None,
    };
    let mut replaced = resource("thumbnails.hero", Outcome::Replaced, "501");
    replaced.written.push("image".to_owned());
    let order = |outcome| OrderResult {
        section: "thumbnails".to_owned(),
        kind: "thumbnail".to_owned(),
        outcome,
    };
    let report = |orders: Vec<OrderResult>| ApplyReport {
        resources: vec![
            resource("thumbnails.new", Outcome::Created, "502"),
            replaced.clone(),
            resource("thumbnails.a", Outcome::Updated, "1"),
            resource("thumbnails.b", Outcome::Updated, "2"),
        ],
        orders,
        warnings: rbx_web::lenient::Warnings::new(),
        state_saves: 0,
    };
    let print = |report: &ApplyReport| {
        let mut out = Vec::new();
        crate::apply::print_report(report, &mut out);
        crate::apply::print_summary(report, &mut out);
        String::from_utf8(out).unwrap()
    };
    let resources = "thumbnails.new: created (id 502)\nthumbnails.hero: replaced (id 501)\n    wrote: image\nthumbnails.a: updated\nthumbnails.b: updated\n";
    let summary =
        "Apply complete: 1 created, 1 replaced, 2 updated, 0 removed, 0 skipped, 0 failed.\n";

    let written = report(vec![order(OrderOutcome::Written)]);
    assert_eq!(
        print(&written),
        format!("{resources}thumbnails: order written\n{summary}")
    );
    assert!(written.succeeded());

    let unconfirmed = report(vec![order(OrderOutcome::Unconfirmed(
        "written, but Roblox lists the items as: b, a".to_owned(),
    ))]);
    assert_eq!(
        print(&unconfirmed),
        format!(
            "{resources}thumbnails: order unconfirmed - written, but Roblox lists the items as: b, a\n{summary}Some values could not be confirmed. Run rollout plan to see what differs.\n"
        )
    );
    assert!(unconfirmed.succeeded());

    let failed = report(vec![order(OrderOutcome::Failed(
        "HTTP 500: boom".to_owned(),
    ))]);
    assert_eq!(
        print(&failed),
        format!("{resources}thumbnails: order failed\n    error: HTTP 500: boom\n{summary}")
    );
    assert!(!failed.succeeded());

    let skipped = report(vec![order(OrderOutcome::Skipped("no cookie".to_owned()))]);
    assert_eq!(
        print(&skipped),
        format!("{resources}thumbnails: order skipped - no cookie\n{summary}")
    );
    assert!(skipped.succeeded());

    // The JSON gives the replacement and the order result under clear keys.
    let value = written.to_json();
    assert_eq!(value["resources"][1]["outcome"], "replaced");
    assert_eq!(value["resources"][1]["id"], "501");
    assert_eq!(
        value["orders"],
        json!([{"section": "thumbnails", "kind": "thumbnail", "outcome": "written", "reason": null}])
    );
    assert_eq!(failed.to_json()["orders"][0]["reason"], "HTTP 500: boom");
}

/// A reader that records that something read it.
struct Untouched(Rc<Cell<bool>>);
impl Read for Untouched {
    fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
        self.0.set(true);
        Ok(0)
    }
}
impl BufRead for Untouched {
    fn fill_buf(&mut self) -> std::io::Result<&[u8]> {
        self.0.set(true);
        Ok(&[])
    }
    fn consume(&mut self, _: usize) {}
}

fn apply_without_a_terminal(p: &Project, flags: &[&str], t: &RoutedTransport) -> (Result, bool) {
    let read = Rc::new(Cell::new(false));
    let mut reader = Untouched(read.clone());
    let mut argv = vec!["rollout", "apply", "--project", p.0.to_str().unwrap()];
    argv.extend_from_slice(flags);
    let mut out = Output::default();
    let mut err = Vec::new();
    let code = runtime().block_on(crate::run_command(
        argv.into_iter().map(str::to_owned),
        &lookup,
        t.clone(),
        FakeClock::new(),
        &mut reader,
        false,
        &mut out,
        &mut err,
        None,
        &|| NOW,
    ));
    let result = Result {
        code,
        out: out.text(),
        err: String::from_utf8(err).unwrap(),
        requests: t.requests(),
    };
    (result, read.get())
}

#[test]
fn without_a_terminal_apply_prints_the_plan_and_says_why_it_does_not_ask() {
    let p = Project::with("experience:\n  voiceChat: true\n");
    let t = transport();
    let (result, read) = apply_without_a_terminal(&p, &["--env", "production"], &t);
    assert_eq!(result.code, 1, "{}", result.err);
    assert_eq!(
        result.out,
        format!(
            "{PLAN}Not applying: there is no terminal to ask. Run again with --yes to apply this plan without asking.\n"
        )
    );
    assert!(!read, "the input was read");
    assert!(
        result.requests.iter().all(|r| r.method == Method::Get),
        "a write was sent"
    );
    assert!(!result.out.contains(QUESTION));
    assert!(!p.0.join(".rollout").exists());
}

#[test]
fn without_a_terminal_yes_still_applies() {
    let p = Project::with("experience:\n  voiceChat: true\n");
    let t = transport();
    let (result, read) = apply_without_a_terminal(&p, &["--env", "production", "--yes"], &t);
    assert_eq!(result.code, 0, "{}", result.err);
    assert_eq!(result.out, format!("{PLAN}{REPORT}"));
    assert!(!read);
    assert_eq!(
        result
            .requests
            .iter()
            .filter(|r| r.method == Method::Patch)
            .count(),
        1
    );
}

#[test]
fn without_a_terminal_and_nothing_to_change_apply_says_nothing_extra() {
    let p = Project::with("experience:\n  voiceChat: false\n");
    let t = transport();
    let (result, read) = apply_without_a_terminal(&p, &["--env", "production"], &t);
    assert_eq!(result.code, 0, "{}", result.err);
    assert_eq!(
        result.out,
        "rollout plan: production (universe 100)\n\nPlan: no changes.\n"
    );
    assert!(!read);
}

// ------------------------------------------------ translators

const ROLES: &str = "https://translationroles.roblox.com/v1/game-localization-roles/games/100";
const ASSIGNEES: &str = "https://translationroles.roblox.com/v1/game-localization-roles/games/100/roles/translator/assignees";

#[test]
fn a_translator_to_add_is_shown_as_a_create_and_reported_as_created_with_its_one_patch() {
    let p = Project::with("translators:\n  200: {}\n");
    let t = RoutedTransport::new();
    // The list lacks the user when the plan reads it, and has the user when the write is confirmed.
    t.route_json_times(Method::Get, ASSIGNEES, 200, json!({"data": []}), 1);
    t.route_json(
        Method::Get,
        ASSIGNEES,
        200,
        json!({"data": [{"id": 200, "type": "user", "name": "carol"}]}),
    );
    t.route_json(Method::Patch, ROLES, 200, json!({}));
    let result = p.apply(
        &["--env", "production", "--yes"],
        "",
        &t,
        &[(Method::Patch, ROLES)],
    );
    assert_eq!(result.code, 0, "{}", result.err);
    assert_eq!(
        result.out,
        "rollout plan: production (universe 100)\n\n+ translators.200 (create)\n\nPlan: 1 to create.\ntranslators.200: created (id 200)\nApply complete: 1 created, 0 replaced, 0 updated, 0 removed, 0 skipped, 0 failed.\n"
    );
    let writes: Vec<_> = result
        .requests
        .iter()
        .filter(|r| r.method != Method::Get)
        .collect();
    assert_eq!(
        writes[0].body,
        Some(Body::Json(json!({
            "assigneeId": 200,
            "assigneeType": "user",
            "role": "translator",
            "revoke": false
        })))
    );
    let state = runtime().block_on(p.store().read()).unwrap().unwrap().value;
    assert_eq!(state.resource("translators.200").unwrap().id, "200");
}

#[test]
fn a_translator_the_list_does_not_show_after_the_write_is_created_with_a_note() {
    let p = Project::with("translators:\n  200: {}\n");
    let t = RoutedTransport::new();
    t.route_json(Method::Get, ASSIGNEES, 200, json!({"data": []}));
    t.route_json(Method::Patch, ROLES, 200, json!({}));
    let result = p.apply(
        &["--env", "production", "--yes"],
        "",
        &t,
        &[(Method::Patch, ROLES)],
    );
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(
        result.out.contains(
            "translators.200: created (id 200)\n    unconfirmed: (list) - Roblox's list does not have it yet\n"
        ),
        "{}",
        result.out
    );
}

// Finding 4 (fourth review): an owner another machine's run could also have.

#[test]
fn a_lock_held_under_the_name_an_older_run_would_have_had_is_not_taken() {
    // Two CI containers started in the same second with the same process ID used to share the
    // owner `rollout-<pid>-<second>`, and a matching owner replaced a live lock. This lock is the
    // other container's, under exactly that name.
    let p = Project::with("experience:\n  voiceChat: true\n");
    let other = format!("rollout-{}-{NOW}", std::process::id());
    runtime()
        .block_on(acquire_lock(&p.store(), &other, NOW, 600, None))
        .unwrap();
    let result = p.apply(&["--env", "production", "--yes"], "", &transport(), &[]);
    assert_eq!(result.code, 1, "{}", result.err);
    assert!(
        result.err.contains("another apply is running"),
        "{}",
        result.err
    );
    let held = runtime().block_on(p.store().read_lock()).unwrap().unwrap();
    assert_eq!(held.owner, other);
    assert_eq!(held.expires_at, NOW + 600);
}

// -------------------------------------------------------- ad campaigns

const CAMPAIGNS_URL: &str = "https://apis.roblox.com/ads-management/v1/campaigns";

/// A campaign that needs nothing but what Roblox requires.
const SUMMER: &str = "\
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
    creativeAssetIds: [\"111\"]
";

const SKIPPED_FOR_SPENDING: &str = "adCampaigns.summer: skipped\n    skipped: (create) - this spends money; pass --allow-spending\n";

fn campaign_transport() -> RoutedTransport {
    let t = RoutedTransport::new();
    t.route_json(Method::Post, CAMPAIGNS_URL, 200, json!({"id": "555"}));
    t.route_json(
        Method::Get,
        &format!("{CAMPAIGNS_URL}/555"),
        200,
        json!({
            "id": "555",
            "name": "Summer Sale",
            "objective": "PLAYS",
            "paymentType": "CREDIT_CARD",
            "billingAccountId": "7",
            "budget": {"type": "DAILY", "amountMicros": "5000000"},
            "schedule": {"startTime": "2027-01-01T00:00:00Z", "durationInDays": 7},
            "status": "ACTIVE",
            "autoReloadAdCreditEnabled": false,
            "creativeAssetIds": ["111"],
            "targeting": {"audienceType": "ALL_PLAYERS"},
            "video": {"source": "IMAGE_ONLY"},
            "deliveryStatus": "IN_REVIEW"
        }),
    );
    t
}

#[test]
fn a_campaign_create_is_skipped_without_allow_spending_and_the_run_does_not_fail() {
    let p = Project::with(SUMMER);
    let result = p.apply(
        &["--env", "production", "--yes"],
        "",
        &campaign_transport(),
        &[],
    );
    // A skip is a skip: the exit code is the one any other skip has.
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(result.out.contains(SKIPPED_FOR_SPENDING), "{}", result.out);
    assert!(
        result.out.contains(
            "Apply complete: 0 created, 0 replaced, 0 updated, 0 removed, 1 skipped, 0 failed.\n"
        ),
        "{}",
        result.out
    );
    // The plan the person confirmed said what it would commit.
    assert!(
        result
            .out
            .contains("    spends money: budget.amountMicros \"5000000\"\n"),
        "{}",
        result.out
    );
    assert!(result.requests.iter().all(|r| r.method == Method::Get));
}

#[test]
fn allow_spending_lets_the_create_through_with_a_key_and_the_experience() {
    let p = Project::with(SUMMER);
    let result = p.apply(
        &["--env", "production", "--yes", "--allow-spending"],
        "",
        &campaign_transport(),
        &[(Method::Post, CAMPAIGNS_URL)],
    );
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(
        result
            .out
            .contains("adCampaigns.summer: created (id 555)\n"),
        "{}",
        result.out
    );
    assert!(!result.out.contains("skipped:"), "{}", result.out);
    let post = result
        .requests
        .iter()
        .find(|r| r.method == Method::Post)
        .unwrap();
    let Some(Body::Json(body)) = &post.body else {
        panic!("expected a JSON body, found {:?}", post.body);
    };
    assert_eq!(body["targetUniverseId"], json!("100"));
    assert_eq!(
        body["budget"],
        json!({"type": "DAILY", "amountMicros": "5000000"})
    );
    let key = body["idempotencyKey"].as_str().unwrap();
    assert_eq!(key.len(), 36, "{key}");
    assert_eq!(key.as_bytes()[14], b'8', "{key}");
}

#[test]
fn allow_purchases_does_not_stand_for_allow_spending() {
    let p = Project::with(SUMMER);
    let result = p.apply(
        &["--env", "production", "--yes", "--allow-purchases"],
        "",
        &campaign_transport(),
        &[],
    );
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(result.out.contains(SKIPPED_FOR_SPENDING), "{}", result.out);
}

#[test]
fn allow_spending_is_a_flag_of_apply_and_not_of_plan() {
    let p = Project::with("experience:\n  voiceChat: false\n");
    let result = p.apply(
        &["--env", "production", "--allow-spending"],
        "",
        &transport(),
        &[],
    );
    assert_eq!(result.code, 0, "{}", result.err);
    assert_eq!(
        result.out,
        "rollout plan: production (universe 100)\n\nPlan: no changes.\n"
    );
}

#[test]
fn the_json_of_an_apply_marks_the_plan_that_spends_and_reports_the_skip() {
    let p = Project::with(SUMMER);
    let result = p.apply(
        &["--env", "production", "--yes", "--json"],
        "",
        &campaign_transport(),
        &[],
    );
    assert_eq!(result.code, 0, "{}", result.err);
    let value: Value = serde_json::from_str(&result.out).unwrap();
    let plan = value["plan"]["resources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["address"] == "adCampaigns.summer")
        .unwrap();
    assert_eq!(plan["spendsMoney"], json!(true));
    let applied = value["apply"]["resources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["address"] == "adCampaigns.summer")
        .unwrap();
    assert_eq!(applied["outcome"], "skipped");
    assert_eq!(
        applied["skipped"],
        json!([{"name": "(create)", "reason": "this spends money; pass --allow-spending"}])
    );
    assert_eq!(applied["notes"], json!([]));
    // The human text, with its closing line, went to standard error.
    assert!(
        result.err.contains("1 resource would commit money; rollout apply skips it unless --allow-spending is given."),
        "{}",
        result.err
    );
}

// ---------------------------------------- resuming a campaign is spending (round 11, fix 5)

const SPENDING_FLAG: &str = "this spends money; pass --allow-spending";
const CAMPAIGN_555: &str = "https://apis.roblox.com/ads-management/v1/campaigns/555";

/// A campaign bound to 555 that Roblox has with the `live` status, and whose project says the same
/// as Roblox in everything but `status`, which the project sets to `wanted`. After a PATCH the
/// campaign reads as `wanted`.
fn a_campaign_whose_status_changes(live: &str, wanted: &str) -> (Project, RoutedTransport) {
    let p = Project::with(&format!("{SUMMER}    status: {wanted}\n"));
    p.bind(&[("adCampaigns.summer", "555")]);
    let body = |status: &str| {
        json!({
            "id": "555",
            "name": "Summer Sale",
            "objective": "PLAYS",
            "paymentType": "CREDIT_CARD",
            "billingAccountId": "7",
            "budget": {"type": "DAILY", "amountMicros": "5000000"},
            "schedule": {"startTime": "2027-01-01T00:00:00Z", "durationInDays": 7},
            "status": status,
            "autoReloadAdCreditEnabled": false,
            "creativeAssetIds": ["111"],
            "targeting": {"audienceType": "ALL_PLAYERS"},
            "video": {"source": "IMAGE_ONLY"},
            "deliveryStatus": "SERVING"
        })
    };
    let t = RoutedTransport::new();
    t.route_json_times(
        Method::Get,
        CAMPAIGN_555,
        200,
        body(&live.to_uppercase()),
        1,
    );
    t.route_json(Method::Get, CAMPAIGN_555, 200, body(&wanted.to_uppercase()));
    t.route_json(Method::Patch, CAMPAIGN_555, 200, json!({}));
    (p, t)
}

#[test]
fn resuming_a_paused_campaign_is_skipped_without_allow_spending_and_sends_nothing() {
    // Setting `status` to `active` runs the campaign and raises its spend, so it is guarded as the
    // budget is, and a project that resumes a campaign does not do it by accident.
    let (p, t) = a_campaign_whose_status_changes("paused", "active");
    let result = p.apply(&["--env", "production", "--yes"], "", &t, &[]);
    assert_eq!(result.code, 0, "{}\n{}", result.out, result.err);
    assert!(
        result.out.contains(&format!(
            "adCampaigns.summer: skipped\n    skipped: status - {SPENDING_FLAG}\n"
        )),
        "{}",
        result.out
    );
    assert!(result.requests.iter().all(|r| r.method == Method::Get));
}

#[test]
fn allow_spending_lets_the_resume_through_as_one_patch() {
    let (p, t) = a_campaign_whose_status_changes("paused", "active");
    let result = p.apply(
        &["--env", "production", "--yes", "--allow-spending"],
        "",
        &t,
        &[(Method::Patch, CAMPAIGN_555)],
    );
    assert_eq!(result.code, 0, "{}\n{}", result.out, result.err);
    assert!(
        result
            .out
            .contains("adCampaigns.summer: updated\n    wrote: status\n"),
        "{}",
        result.out
    );
    let patch = result
        .requests
        .iter()
        .find(|r| r.method == Method::Patch)
        .unwrap();
    let Some(Body::Json(body)) = &patch.body else {
        panic!("expected a JSON body, found {:?}", patch.body);
    };
    assert_eq!(body, &json!({"status": "ACTIVE"}));
}

#[test]
fn pausing_an_active_campaign_needs_no_flag_and_is_one_patch() {
    // Pausing saves money, so it is not held behind the flag.
    let (p, t) = a_campaign_whose_status_changes("active", "paused");
    let result = p.apply(
        &["--env", "production", "--yes"],
        "",
        &t,
        &[(Method::Patch, CAMPAIGN_555)],
    );
    assert_eq!(result.code, 0, "{}\n{}", result.out, result.err);
    assert!(
        result
            .out
            .contains("adCampaigns.summer: updated\n    wrote: status\n"),
        "{}",
        result.out
    );
    assert!(!result.out.contains("--allow-spending"), "{}", result.out);
    let patch = result
        .requests
        .iter()
        .find(|r| r.method == Method::Patch)
        .unwrap();
    let Some(Body::Json(body)) = &patch.body else {
        panic!("expected a JSON body, found {:?}", patch.body);
    };
    assert_eq!(body, &json!({"status": "PAUSED"}));
}

#[test]
fn the_plan_says_a_resume_spends_money_and_a_pause_does_not() {
    let (resume, t) = a_campaign_whose_status_changes("paused", "active");
    let resumed = resume.apply(&["--env", "production", "--yes", "--json"], "", &t, &[]);
    assert_eq!(resumed.code, 0, "{}\n{}", resumed.out, resumed.err);
    // The text, which --json puts on standard error: the line under the change, and the count.
    assert!(
        resumed.err.contains("    status: paused \u{2192} active\n"),
        "{}",
        resumed.err
    );
    assert!(
        resumed.err.contains("    spends money: status active\n"),
        "{}",
        resumed.err
    );
    assert!(
        resumed.err.contains("1 resource would commit money; rollout apply skips it unless --allow-spending is given."),
        "{}",
        resumed.err
    );
    let value: Value = serde_json::from_str(&resumed.out).unwrap();
    let campaign = value["plan"]["resources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["address"] == "adCampaigns.summer")
        .unwrap();
    assert_eq!(campaign["spendsMoney"], json!(true));

    let (pause, t) = a_campaign_whose_status_changes("active", "paused");
    let paused = pause.apply(
        &["--env", "production", "--yes", "--json"],
        "",
        &t,
        &[(Method::Patch, CAMPAIGN_555)],
    );
    assert_eq!(paused.code, 0, "{}\n{}", paused.out, paused.err);
    assert!(
        paused.err.contains("    status: active \u{2192} paused\n"),
        "{}",
        paused.err
    );
    assert!(!paused.err.contains("spends money"), "{}", paused.err);
    assert!(!paused.err.contains("would commit money"), "{}", paused.err);
    let value: Value = serde_json::from_str(&paused.out).unwrap();
    let campaign = value["plan"]["resources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["address"] == "adCampaigns.summer")
        .unwrap();
    assert!(campaign.get("spendsMoney").is_none(), "{campaign}");
}

// ------------------------------------- the schedule and the creatives are money (round 12, fix 1)

/// A campaign bound to 555 whose project starts it a month sooner than Roblox has it and gives it
/// no end (the eleventh reading's s1). After a PATCH it reads as the project says.
fn a_campaign_whose_schedule_changes() -> (Project, RoutedTransport) {
    let wanted = SUMMER
        .replace("2027-01-01T00:00:00Z", "2026-12-03T00:00:00Z")
        .replace("durationInDays: 7", "durationInDays: 0");
    let p = Project::with(&wanted);
    p.bind(&[("adCampaigns.summer", "555")]);
    let body = |start: &str, days: u32| {
        json!({
            "id": "555",
            "name": "Summer Sale",
            "objective": "PLAYS",
            "paymentType": "CREDIT_CARD",
            "billingAccountId": "7",
            "budget": {"type": "DAILY", "amountMicros": "5000000"},
            "schedule": {"startTime": start, "durationInDays": days},
            "status": "ACTIVE",
            "autoReloadAdCreditEnabled": false,
            "creativeAssetIds": ["111"],
            "targeting": {"audienceType": "ALL_PLAYERS"},
            "video": {"source": "IMAGE_ONLY"},
            "deliveryStatus": "NOT_SERVING"
        })
    };
    let t = RoutedTransport::new();
    t.route_json_times(
        Method::Get,
        CAMPAIGN_555,
        200,
        body("2027-01-01T00:00:00Z", 7),
        1,
    );
    t.route_json(
        Method::Get,
        CAMPAIGN_555,
        200,
        body("2026-12-03T00:00:00Z", 0),
    );
    t.route_json(Method::Patch, CAMPAIGN_555, 200, json!({}));
    (p, t)
}

#[test]
fn a_schedule_that_makes_a_campaign_spend_sooner_is_skipped_without_the_flag_and_the_plan_says_so()
{
    let (p, t) = a_campaign_whose_schedule_changes();
    let result = p.apply(&["--env", "production", "--yes", "--json"], "", &t, &[]);
    assert_eq!(result.code, 0, "{}\n{}", result.out, result.err);
    // The plan names each change as spending, and counts the campaign once.
    assert!(
        result
            .err
            .contains("    spends money: schedule.startTime \"2026-12-03T00:00:00Z\"\n"),
        "{}",
        result.err
    );
    assert!(
        result
            .err
            .contains("    spends money: schedule.durationInDays 0\n"),
        "{}",
        result.err
    );
    assert!(
        result.err.contains(
            "1 resource would commit money; rollout apply skips it unless --allow-spending is given."
        ),
        "{}",
        result.err
    );
    let value: Value = serde_json::from_str(&result.out).unwrap();
    let plan = value["plan"]["resources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["address"] == "adCampaigns.summer")
        .unwrap();
    assert_eq!(plan["spendsMoney"], json!(true));
    // Applied without the flag it is skipped, each with the reason, and nothing is sent: `apply`
    // checked that no request but a GET was made.
    let applied = value["apply"]["resources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["address"] == "adCampaigns.summer")
        .unwrap();
    assert_eq!(applied["outcome"], "skipped");
    assert_eq!(
        applied["skipped"],
        json!([
            {"name": "schedule.startTime", "reason": SPENDING_FLAG},
            {"name": "schedule.durationInDays", "reason": SPENDING_FLAG}
        ])
    );
    assert!(result.requests.iter().all(|r| r.method == Method::Get));
}

#[test]
fn the_same_schedule_is_one_patch_with_the_flag() {
    let (p, t) = a_campaign_whose_schedule_changes();
    let result = p.apply(
        &["--env", "production", "--yes", "--allow-spending"],
        "",
        &t,
        &[(Method::Patch, CAMPAIGN_555)],
    );
    assert_eq!(result.code, 0, "{}\n{}", result.out, result.err);
    assert!(
        result.out.contains(
            "adCampaigns.summer: updated\n    wrote: schedule.startTime, schedule.durationInDays\n"
        ),
        "{}",
        result.out
    );
    let patch = result
        .requests
        .iter()
        .find(|r| r.method == Method::Patch)
        .unwrap();
    assert_eq!(
        patch.body,
        Some(Body::Json(json!({
            "schedule": {"startTime": "2026-12-03T00:00:00Z", "durationInDays": 0}
        })))
    );
}

// --------------------------------- a cancel answered 404 is not a cancel (round 12, fix 2)

#[test]
fn a_cancel_answered_404_exits_1_says_what_the_404_means_and_keeps_the_campaign() {
    // The campaign is taken out of the project, and Roblox answers the cancel with a 404.
    let p = Project::with("");
    p.bind(&[("adCampaigns.summer", "555")]);
    let t = RoutedTransport::new();
    t.route_json(
        Method::Patch,
        CAMPAIGN_555,
        404,
        json!({"code": "NOT_FOUND", "message": "Campaign not found"}),
    );
    let result = p.apply(
        &["--env", "production", "--yes"],
        "",
        &t,
        &[(Method::Patch, CAMPAIGN_555)],
    );
    assert_eq!(result.code, 1, "{}\n{}", result.out, result.err);
    // The one write was the cancel, and nothing but the status was in it.
    let cancel = result
        .requests
        .iter()
        .find(|r| r.method == Method::Patch)
        .unwrap();
    assert_eq!(
        cancel.body,
        Some(Body::Json(json!({"status": "CANCELLED"})))
    );
    assert!(
        result
            .out
            .contains("adCampaigns.summer: failed\n    error: "),
        "{}",
        result.out
    );
    for said in [
        "HTTP 404",
        "Campaign not found",
        "can't manage it",
        "was not cancelled",
        "rollout state unbind adCampaigns.summer",
    ] {
        assert!(result.out.contains(said), "{said}: {}", result.out);
    }
    assert!(
        result.out.contains(
            "Apply complete: 0 created, 0 replaced, 0 updated, 0 removed, 0 skipped, 1 failed.\n"
        ),
        "{}",
        result.out
    );
    // It is still bound, so the next run asks again.
    let stored = runtime().block_on(p.store().read()).unwrap().unwrap();
    assert_eq!(
        stored.value.resource("adCampaigns.summer").unwrap().id,
        "555"
    );
}

// ------------------------- a change that cannot be judged fails the run (round 14, fix 3)

/// A campaign bound to 555 whose project says it is paused (and says the rest as Roblox has it),
/// and whose read Roblox answers with `status` and `answer`. Every PATCH would be accepted, so a
/// request that should not be made is seen by the test as a write it did not expect.
fn a_campaign_whose_read_answers(status: u16, answer: Value) -> (Project, RoutedTransport) {
    let p = Project::with(&format!("{SUMMER}    status: paused\n"));
    p.bind(&[("adCampaigns.summer", "555")]);
    let t = RoutedTransport::new();
    t.route_json(Method::Get, CAMPAIGN_555, status, answer);
    t.route_json(Method::Patch, CAMPAIGN_555, 200, json!({}));
    (p, t)
}

/// What Roblox reads for campaign 555, with every field the kind reads, as the project says it
/// but for the status, which is `ACTIVE`.
fn the_running_campaign() -> Value {
    json!({
        "id": "555",
        "name": "Summer Sale",
        "objective": "PLAYS",
        "paymentType": "CREDIT_CARD",
        "billingAccountId": "7",
        "budget": {"type": "DAILY", "amountMicros": "5000000"},
        "schedule": {"startTime": "2027-01-01T00:00:00Z", "durationInDays": 7},
        "status": "ACTIVE",
        "autoReloadAdCreditEnabled": false,
        "creativeAssetIds": ["111"],
        "targeting": {"audienceType": "ALL_PLAYERS"},
        "video": {"source": "IMAGE_ONLY"},
        "deliveryStatus": "SERVING"
    })
}

#[test]
fn a_pause_that_cannot_be_read_fails_the_run_says_why_and_sends_nothing() {
    // The twelfth reading's r1: the campaign the project says is paused cannot be judged, so
    // nothing is sent, and the run used to pass (exit 0) while the campaign kept spending.
    let mut without_status = the_running_campaign();
    without_status.as_object_mut().unwrap().remove("status");
    for (label, status, answer) in [
        ("status missing", 200, without_status),
        ("read fails", 500, json!({"message": "internal"})),
    ] {
        let (p, t) = a_campaign_whose_read_answers(status, answer);
        // `apply` checks that no request but a GET was made.
        let result = p.apply(&["--env", "production", "--yes"], "", &t, &[]);
        assert_eq!(result.code, 1, "{label}: {}\n{}", result.out, result.err);
        // The plan the person sees says it, beside the skip, and so does the end of the run.
        assert!(
            result.out.contains("    ? status: skipped ("),
            "{label}: {}",
            result.out
        );
        // When only the status is missing it is the one named; when nothing can be read, every
        // property that commits money is, in one line.
        let said = if status == 200 {
            "    ! status commits money and could not be judged: nothing is sent for it, and rollout apply fails this resource\n"
        } else {
            "    ! budget.amountMicros, schedule.startTime, schedule.durationInDays, creativeAssetIds and status commit money and could not be judged: nothing is sent for them, and rollout apply fails this resource\n"
        };
        assert!(result.out.contains(said), "{label}: {}", result.out);
        assert!(
            result.out.contains(
                "1 resource(s) with a change that commits money could not be judged: see above. Nothing was sent for them, and the run fails.\n"
            ),
            "{label}: {}",
            result.out
        );
        assert!(result.requests.iter().all(|r| r.method == Method::Get));
    }
}

#[test]
fn a_pause_that_cannot_be_read_fails_the_json_run_too_and_the_plan_says_which() {
    let (p, t) = a_campaign_whose_read_answers(500, json!({"message": "internal"}));
    let result = p.apply(&["--env", "production", "--yes", "--json"], "", &t, &[]);
    assert_eq!(result.code, 1, "{}\n{}", result.out, result.err);
    let value: Value = serde_json::from_str(&result.out).unwrap();
    let campaign = value["plan"]["resources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["address"] == "adCampaigns.summer")
        .unwrap();
    let unjudged: Vec<&str> = campaign["unjudged"]
        .as_array()
        .unwrap()
        .iter()
        .map(|u| u["name"].as_str().unwrap())
        .collect();
    assert!(unjudged.contains(&"status"), "{campaign}");
    assert!(result.err.contains("could not be judged"), "{}", result.err);
}

#[test]
fn with_json_a_run_that_exits_1_with_nothing_to_change_gives_the_empty_report_whatever_the_reason()
{
    // Round 16, the thirteenth review's finding 6 (its `s1`). Round 15 gave the empty report, with
    // `succeeded` false, to a run with nothing to change that exits 1 for a create that waits, and
    // round 14 made a run exit 1 for a campaign that could not be judged: merged, that run exited 1
    // with `"apply": null`, and a job that reads `apply.succeeded` found nothing beside the exit code.
    let (p, t) = a_campaign_whose_read_answers(500, json!({"message": "internal"}));
    let result = p.apply(&["--env", "production", "--yes", "--json"], "", &t, &[]);
    assert_eq!(result.code, 1, "{}\n{}", result.out, result.err);
    let value: Value = serde_json::from_str(&result.out).unwrap();
    assert_eq!(
        value["apply"],
        json!({
            "succeeded": false,
            "resources": [],
            "orders": [],
            "warnings": [],
            "stateSaves": 0
        }),
        "{}",
        result.out
    );
    assert!(value["plan"].is_object());
    // Standard output is the one object: the line that says what failed is on standard error.
    assert!(
        !result.out.contains("could not be judged: see above"),
        "{}",
        result.out
    );
    assert!(
        result.err.ends_with(
            "1 resource(s) with a change that commits money could not be judged: see above. Nothing was sent for them, and the run fails.\n"
        ),
        "{}",
        result.err
    );
}

#[test]
fn with_json_both_reasons_at_once_give_the_one_empty_report_and_both_lines() {
    // A started create waits and a campaign cannot be judged: two reasons for one exit 1.
    let p = Project::with(&format!(
        "{SUMMER}    status: paused\npasses:\n  vip:\n    name: VIP\n"
    ));
    let mut state = State::new();
    state.bind("adCampaigns.summer", "555");
    state.add_pending("passes.vip", "2026-12-01T10:00:00Z");
    state.stamp("an earlier run", "2026-12-01T10:00:00Z");
    runtime().block_on(p.store().write(&state, None)).unwrap();
    let t = RoutedTransport::new();
    t.route_json(
        Method::Get,
        CAMPAIGN_555,
        500,
        json!({"message": "internal"}),
    );
    let result = p.apply(&["--env", "production", "--yes", "--json"], "", &t, &[]);
    assert_eq!(result.code, 1, "{}\n{}", result.out, result.err);
    let value: Value = serde_json::from_str(&result.out).unwrap();
    assert_eq!(value["apply"]["succeeded"], json!(false), "{}", result.out);
    assert_eq!(value["apply"]["resources"], json!([]));
    assert!(result.err.contains("need settling"), "{}", result.err);
    assert!(result.err.contains("could not be judged"), "{}", result.err);
}

#[test]
fn with_json_the_apply_of_a_run_that_changes_nothing_and_fails_nothing_is_still_null() {
    // The other side: exit 0, nothing applied, nothing unjudged, nothing waiting.
    let p = Project::with(&format!("{SUMMER}    status: active\n"));
    p.bind(&[("adCampaigns.summer", "555")]);
    let t = RoutedTransport::new();
    t.route_json(Method::Get, CAMPAIGN_555, 200, the_running_campaign());
    let result = p.apply(&["--env", "production", "--yes", "--json"], "", &t, &[]);
    assert_eq!(result.code, 0, "{}\n{}", result.out, result.err);
    let value: Value = serde_json::from_str(&result.out).unwrap();
    assert!(value["apply"].is_null(), "{}", result.out);
}

#[test]
fn a_property_that_commits_no_money_and_cannot_be_read_is_skipped_and_the_run_passes() {
    // Every other kind of skip keeps its exit code: the name is unreadable, the project does not
    // pause anything, and the run exits 0 as it always did.
    let mut without_name = the_running_campaign();
    without_name.as_object_mut().unwrap().remove("name");
    let p = Project::with(SUMMER);
    p.bind(&[("adCampaigns.summer", "555")]);
    let t = RoutedTransport::new();
    t.route_json(Method::Get, CAMPAIGN_555, 200, without_name);
    let result = p.apply(&["--env", "production", "--yes"], "", &t, &[]);
    assert_eq!(result.code, 0, "{}\n{}", result.out, result.err);
    assert!(
        result.out.contains("    ? name: skipped ("),
        "{}",
        result.out
    );
    assert!(
        !result.out.contains("could not be judged"),
        "{}",
        result.out
    );
}

#[test]
fn a_pause_that_can_be_read_is_sent_and_the_run_passes_as_before() {
    let (p, t) = a_campaign_whose_status_changes("active", "paused");
    let result = p.apply(
        &["--env", "production", "--yes"],
        "",
        &t,
        &[(Method::Patch, CAMPAIGN_555)],
    );
    assert_eq!(result.code, 0, "{}\n{}", result.out, result.err);
    assert!(
        !result.out.contains("could not be judged"),
        "{}",
        result.out
    );
}

#[test]
fn a_campaign_that_cannot_be_judged_fails_the_run_though_another_resource_is_applied() {
    // The experience has a change to apply, so the plan has changes and the run goes on: the
    // voiceChat is written, and the campaign, whose read fails, is reported as failed with the
    // reason, so that the run exits 1 all the same.
    let p = Project::with(&format!(
        "experience:\n  voiceChat: true\n{SUMMER}    status: paused\n"
    ));
    p.bind(&[("adCampaigns.summer", "555")]);
    let t = transport();
    t.route_json(
        Method::Get,
        CAMPAIGN_555,
        500,
        json!({"message": "internal"}),
    );
    t.route_json(Method::Patch, CAMPAIGN_555, 200, json!({}));
    let result = p.apply(
        &["--env", "production", "--yes"],
        "",
        &t,
        &[(Method::Patch, PATCH)],
    );
    assert_eq!(result.code, 1, "{}\n{}", result.out, result.err);
    assert!(
        result
            .out
            .contains("experience: updated\n    wrote: voiceChat\n"),
        "{}",
        result.out
    );
    assert!(
        result
            .out
            .contains("adCampaigns.summer: failed\n    skipped: "),
        "{}",
        result.out
    );
    assert!(
        result
            .out
            .contains("    error: a change that commits money could not be judged, and nothing was sent for it: budget.amountMicros, schedule.startTime, schedule.durationInDays, creativeAssetIds and status (HTTP 500: internal). rollout writes only what it can read, and does not let a change that commits money pass unjudged\n"),
        "{}",
        result.out
    );
    assert!(
        result.out.contains(
            "Apply complete: 0 created, 0 replaced, 1 updated, 0 removed, 0 skipped, 1 failed.\n"
        ),
        "{}",
        result.out
    );
}

// -------------------------------------------------------------- round 31: held records and unread files

const THUMBS: &str =
    "https://apis.roblox.com/thumbnail-personalization-api/v1/universes/100/thumbnails";

fn thumbnail_row(id: &str, asset: u64, moderation: &str) -> Value {
    json!({
        "homepageThumbnailId": id, "assetId": asset, "moderationStatus": moderation,
        "personalizedConfigStatus": "Inactive", "homepageThumbnailStatus": "Active",
    })
}

fn thumbnails_listed(rows: Vec<Value>) -> RoutedTransport {
    let t = RoutedTransport::new();
    t.route_json(
        Method::Get,
        THUMBS,
        200,
        json!({"homepageThumbnails": rows, "nextCursor": null}),
    );
    t
}

const HERO_PROJECT: &str = "homepageThumbnails:\n  hero:\n    image: art/hero.png\n";

#[test]
fn a_held_record_that_needs_a_person_is_a_note_of_plan_json_and_one_that_waits_for_review_is_not() {
    // The label is in the project and state binds it to nothing: the record waits for a person.
    let p = Project::with(HERO_PROJECT);
    p.write("art/hero.png", "HERO-PNG");
    let mut state = State::new();
    state.bind("homepageThumbnails.hero~old=t-new", "t-old");
    runtime().block_on(p.store().write(&state, None)).unwrap();
    let t = thumbnails_listed(vec![thumbnail_row("t-old", 9000, "Approved")]);
    let (code, out, err) = plan_command(&p, &["--json"], &t);
    assert_eq!(code, 0, "{err}");
    let value: Value = serde_json::from_str(&out).unwrap();
    let notes = value["notes"].as_array().unwrap();
    assert_eq!(notes.len(), 1, "{value}");
    assert!(
        notes[0]
            .as_str()
            .unwrap()
            .starts_with("homepageThumbnails.hero~old=t-new: "),
        "{value}"
    );
    // The text form says it as a `note:` line under the heading.
    let (_, text, _) = plan_command(&p, &[], &t);
    assert!(
        text.contains("note: homepageThumbnails.hero~old=t-new: "),
        "{text}"
    );

    // A record that only waits for Roblox's review is held too, and is no note: it ends by itself.
    let waiting = Project::with(HERO_PROJECT);
    waiting.write("art/hero.png", "HERO-PNG");
    let hash = rollout_engine::file_sha256(&waiting.0.join("art/hero.png")).unwrap();
    let mut state = State::new();
    state.bind("homepageThumbnails.hero", "t-new");
    state.bind_file(
        "homepageThumbnails.hero",
        "image",
        rollout_state::FileBinding::new(&hash, "9002", false),
    );
    state.bind("homepageThumbnails.hero~old=t-new", "t-old");
    runtime()
        .block_on(waiting.store().write(&state, None))
        .unwrap();
    let t = thumbnails_listed(vec![
        thumbnail_row("t-old", 9000, "Approved"),
        thumbnail_row("t-new", 9002, "Reviewing"),
    ]);
    let (code, out, err) = plan_command(&waiting, &["--json"], &t);
    assert_eq!(code, 0, "{err}");
    let value: Value = serde_json::from_str(&out).unwrap();
    assert!(value.get("notes").is_none(), "{value}");
    let held = value["resources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["address"] == "homepageThumbnails.hero~old=t-new")
        .unwrap();
    assert!(
        held["skipped"][0]["reason"]
            .as_str()
            .unwrap()
            .contains("not approved yet"),
        "{held}"
    );
}

#[test]
fn an_apply_with_no_change_records_the_identity_of_an_unread_file_without_asking_or_writing_to_roblox()
 {
    let p = Project::with(HERO_PROJECT);
    p.write("art/hero.png", "HERO-PNG");
    let hash = rollout_engine::file_sha256(&p.0.join("art/hero.png")).unwrap();
    let mut state = State::new();
    state.bind("homepageThumbnails.hero", "t-1");
    state.bind_file(
        "homepageThumbnails.hero",
        "image",
        rollout_state::FileBinding::new(&hash, rollout_state::UNREAD_FILE_IDENTITY, false),
    );
    runtime().block_on(p.store().write(&state, None)).unwrap();
    let t = thumbnails_listed(vec![thumbnail_row("t-1", 9001, "Approved")]);
    // No --yes and no terminal: nothing on Roblox changes, so nothing is asked.
    let result = p.apply(&["--env", "production"], "", &t, &[]);
    assert_eq!(result.code, 0, "{}{}", result.out, result.err);
    assert!(
        result.out.contains("Nothing on Roblox changes. Recording in state the identity Roblox shows for each file that was recorded without one."),
        "{}",
        result.out
    );
    assert!(!result.out.contains("Type \"yes\""), "{}", result.out);
    let saved = runtime().block_on(p.store().read()).unwrap().unwrap().value;
    assert_eq!(
        saved.resource("homepageThumbnails.hero").unwrap().files["image"].remote_id,
        "9001"
    );
    // The next apply has nothing to do at all.
    let again = p.apply(&["--env", "production"], "", &t, &[]);
    assert_eq!(again.code, 0);
    assert!(!again.out.contains("Recording in state"), "{}", again.out);
}
