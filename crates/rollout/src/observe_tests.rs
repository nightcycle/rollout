#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! `observe:` in a project, through the commands: a kind read on request (`observed.on-request`) is read by `plan`
//! and `import` only when the project names its section, and by `check` when `--kind` names it or the project does.
//! The report here is `videoThumbnails`, the videos of the experience's page. Nothing here has been run against
//! Roblox.

use std::path::{Path, PathBuf};

use rbx_web::http::testing::{FakeClock, RoutedTransport};
use rbx_web::http::{HttpRequest, Method};
use serde_json::{Value, json};

use crate::run_with_patches;

const KEY: &str = "sk-test-key-123456";
const COOKIE: &str = "_|WARNING:-DO-NOT-SHARE|_cookievalue987";

const BASE: &str = "\
environments:
  production:
    universe: 100
    branches: [no-such-branch-xyz]
state: local
";

const MEDIA: &str = "/v2/games/100/media";

struct Outcome {
    code: i32,
    out: String,
    err: String,
    transport: RoutedTransport,
}

impl Outcome {
    fn requests(&self) -> Vec<HttpRequest> {
        self.transport.requests()
    }

    /// The requests for the media list.
    fn media_calls(&self) -> usize {
        self.requests()
            .iter()
            .filter(|r| r.url.contains("/media"))
            .count()
    }
}

/// A project directory of its own, removed on drop.
struct Project(PathBuf);

impl Project {
    fn with(extra: &str) -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/w-a/test-scratch")
            .join(format!(
                "observe-{}-{stamp}-{}",
                std::process::id(),
                NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            ));
        std::fs::create_dir_all(&path).unwrap();
        std::fs::write(path.join("rollout.yml"), format!("{BASE}{extra}")).unwrap();
        Self(path)
    }

    fn yml(&self) -> String {
        std::fs::read_to_string(self.0.join("rollout.yml")).unwrap()
    }

    fn run(&self, command: &str, args: &[&str], transport: RoutedTransport) -> Outcome {
        let dir = self.0.to_str().unwrap();
        let mut argv = vec!["rollout", command, "--project", dir];
        argv.extend_from_slice(args);
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let clock = FakeClock::new();
        clock.set_wall(1_800_000_000);
        let code = runtime().block_on(run_with_patches(
            argv.into_iter().map(str::to_owned),
            &lookup,
            transport.clone(),
            clock,
            &mut out,
            &mut err,
            Some(&self.0.join("unrelated-patches")),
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
        let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/w-a/test-scratch");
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

fn media() -> RoutedTransport {
    let transport = RoutedTransport::new();
    transport.route_json(
        Method::Get,
        MEDIA,
        200,
        json!({"data": [
            {"assetType": "Image", "imageId": 1, "approved": true},
            {"assetType": "YouTubeVideo", "videoId": "vid1", "videoTitle": "Trailer 1", "videoHash": "h1", "altText": "a1", "approved": true},
            {"assetType": "Image", "imageId": 2, "approved": true},
            {"assetType": "YouTubeVideo", "videoId": "vid2", "videoTitle": "Trailer 2", "videoHash": "h2", "altText": "a2", "approved": false},
        ]}),
    );
    transport
}

const SHOWN: &str = "\
rollout plan: production (universe 100)

Observed (rollout reads these and never writes them):
  videoThumbnails: 2 in all
    trailer1 (vid1): videoHash: h1, videoTitle: Trailer 1, assetType: YouTubeVideo, approved: true, altText: a1
    trailer2 (vid2): videoHash: h2, videoTitle: Trailer 2, assetType: YouTubeVideo, approved: false, altText: a2

Plan: no changes.
";

// ------------------------------------------------------------------------------------------- plan

#[test]
fn a_plan_of_a_project_that_does_not_ask_makes_no_request_and_prints_no_observed_block() {
    let project = Project::with("");
    let result = project.run("plan", &["--env", "production"], media());
    assert_eq!(result.code, 0, "{}{}", result.out, result.err);
    assert_eq!(
        result.out,
        "rollout plan: production (universe 100)\n\nPlan: no changes.\n"
    );
    assert!(result.requests().is_empty(), "{:?}", result.requests());
    // An empty list asks for nothing either.
    let project = Project::with("observe: []\n");
    let result = project.run("plan", &["--env", "production"], media());
    assert_eq!(result.code, 0, "{}{}", result.out, result.err);
    assert!(result.requests().is_empty());
}

#[test]
fn a_plan_of_a_project_that_asks_reads_the_kind_and_shows_it() {
    let project = Project::with("observe: [videoThumbnails]\n");
    let result = project.run(
        "plan",
        &["--env", "production", "--detailed-exitcode"],
        media(),
    );
    // A report is no change.
    assert_eq!(result.code, 0, "{}{}", result.out, result.err);
    assert_eq!(result.out, SHOWN);
    assert_eq!(result.media_calls(), 1);
    assert_eq!(result.requests().len(), 1);
    assert_eq!(result.requests()[0].method, Method::Get);
}

#[test]
fn the_json_form_of_the_plan_has_what_was_asked_for_under_observed() {
    let project = Project::with("observe: [videoThumbnails]\n");
    let result = project.run("plan", &["--env", "production", "--json"], media());
    assert_eq!(result.code, 0, "{}", result.err);
    let value: Value = serde_json::from_str(&result.out).unwrap();
    let observed = &value["observed"];
    assert_eq!(observed.as_array().unwrap().len(), 1, "{value}");
    assert_eq!(observed[0]["section"], "videoThumbnails");
    assert_eq!(observed[0]["kind"], "videoThumbnail");
    assert_eq!(observed[0]["place"], Value::Null);
    assert_eq!(observed[0]["total"], 2);
    assert_eq!(observed[0]["incomplete"], Value::Null);
    assert_eq!(observed[0]["shown"][0]["id"], "vid1");
    assert_eq!(observed[0]["shown"][0]["values"]["videoTitle"], "Trailer 1");
    assert_eq!(value["summary"]["create"], 0);
    // Not asked for: no `observed` key at all.
    let project = Project::with("");
    let result = project.run("plan", &["--env", "production", "--json"], media());
    let value: Value = serde_json::from_str(&result.out).unwrap();
    assert!(value.get("observed").is_none(), "{value}");
}

#[test]
fn a_name_in_observe_that_is_not_an_observed_kind_is_refused_before_anything_is_read() {
    for (observe, location, said) in [
        (
            "observe: [experience]\n",
            "observe[0]",
            "is a section rollout manages, not one it only observes",
        ),
        (
            "observe: [videoThumbnails, nothing]\n",
            "observe[1]",
            "is not a section of any kind",
        ),
    ] {
        let project = Project::with(observe);
        let result = project.run("plan", &["--env", "production"], media());
        assert_eq!(result.code, 1, "{}", result.out);
        assert!(
            result.err.contains(&format!("error: {location}: ")),
            "{}",
            result.err
        );
        assert!(result.err.contains(said), "{}", result.err);
        assert!(result.out.is_empty());
        assert!(result.requests().is_empty(), "{:?}", result.requests());
    }
}

#[test]
fn observe_that_is_not_a_list_is_refused_when_the_project_is_read() {
    for (observe, said) in [
        (
            "observe: videoThumbnails\n",
            "observe: expected a list of section names, found string",
        ),
        (
            "observe: [videoThumbnails, 7]\n",
            "observe[1]: expected a section name",
        ),
        (
            "observe:\n  videoThumbnails: {}\n",
            "observe: expected a list of section names, found map",
        ),
    ] {
        let project = Project::with(observe);
        let result = project.run("plan", &["--env", "production"], media());
        assert_eq!(result.code, 1, "{}", result.out);
        assert!(result.err.contains(said), "{}", result.err);
        assert!(result.requests().is_empty());
    }
}

#[test]
fn naming_the_section_as_a_section_is_still_refused_and_observe_is_not_a_way_around_it() {
    let project = Project::with("observe: [videoThumbnails]\nvideoThumbnails:\n  first: {}\n");
    let result = project.run("plan", &["--env", "production"], media());
    assert_eq!(result.code, 1);
    assert!(result.err.contains("never writes it"), "{}", result.err);
    assert!(result.requests().is_empty());
}

#[test]
fn an_environment_may_override_what_is_observed() {
    let project = Project::with("observe: [videoThumbnails]\n");
    project.set_yml_environment_override("[]");
    let result = project.run("plan", &["--env", "production"], media());
    assert_eq!(result.code, 0, "{}{}", result.out, result.err);
    // The environment replaces the list with an empty one: nothing is asked for.
    assert!(result.requests().is_empty(), "{:?}", result.requests());
    assert!(!result.out.contains("Observed"), "{}", result.out);
}

impl Project {
    /// The same project, whose production environment overrides `observe` with `list`.
    fn set_yml_environment_override(&self, list: &str) {
        let text = self.yml().replace(
            "    branches: [no-such-branch-xyz]\n",
            &format!("    branches: [no-such-branch-xyz]\n    overrides:\n      observe: {list}\n"),
        );
        std::fs::write(self.0.join("rollout.yml"), text).unwrap();
    }
}

// ---------------------------------------------------------------------------------------- import

#[test]
fn import_of_a_project_that_does_not_ask_does_not_read_the_kind_or_mention_it() {
    let project = Project::with("");
    let result = project.run("import", &["--env", "production", "--no-files"], media());
    assert_eq!(result.media_calls(), 0, "{:?}", result.requests());
    assert!(!result.out.contains("videoThumbnails"), "{}", result.out);
    assert!(!result.err.contains("videoThumbnails"), "{}", result.err);
}

#[test]
fn import_of_a_project_that_asks_binds_the_videos_and_keeps_observe_in_the_file() {
    let project = Project::with("observe: [videoThumbnails]\n");
    let result = project.run("import", &["--env", "production", "--no-files"], media());
    assert_eq!(result.code, 0, "{}{}", result.out, result.err);
    assert_eq!(result.media_calls(), 1);
    assert!(
        result
            .out
            .contains("videoThumbnails: 2 bound, none written to rollout.yml"),
        "{}",
        result.out
    );
    assert!(
        result.out.contains("  videoThumbnails: 2 in all"),
        "{}",
        result.out
    );
    // The file still asks, and holds no section for the videos.
    let yml = project.yml();
    assert!(yml.contains("observe:"), "{yml}");
    assert!(yml.contains("- videoThumbnails"), "{yml}");
    assert!(!yml.contains("videoThumbnails:"), "{yml}");
    // And `rollout outputs` lists what was bound.
    let outputs = project.run("outputs", &["--env", "production"], RoutedTransport::new());
    assert_eq!(outputs.code, 0, "{}", outputs.err);
    let value: Value = serde_json::from_str(&outputs.out).unwrap();
    assert_eq!(value["videoThumbnails"]["trailer1"], "vid1");
    assert_eq!(value["videoThumbnails"]["trailer2"], "vid2");
}

#[test]
fn import_refuses_a_name_in_observe_that_is_not_an_observed_kind() {
    let project = Project::with("observe: [nothing]\n");
    let result = project.run("import", &["--env", "production", "--no-files"], media());
    assert_eq!(result.code, 1, "{}", result.out);
    assert!(result.err.contains("observe[0]: "), "{}", result.err);
    assert_eq!(result.media_calls(), 0);
}

// ----------------------------------------------------------------------------------------- check

fn check_kinds(out: &str) -> Vec<String> {
    let value: Value = serde_json::from_str(out).unwrap();
    value["kinds"]
        .as_array()
        .unwrap()
        .iter()
        .map(|kind| kind["section"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn check_reads_a_kind_read_on_request_when_it_is_named_with_kind() {
    // `--kind` reads it, with or without `observe`; a check reads nothing from the project's list.
    let project = Project::with("");
    let result = project.run(
        "check",
        &["--env", "production", "--kind", "videoThumbnails", "--json"],
        media(),
    );
    assert_eq!(result.code, 0, "{}{}", result.out, result.err);
    assert_eq!(check_kinds(&result.out), ["videoThumbnails"]);
    assert_eq!(result.media_calls(), 1);
    // The kind's name works as the section's does.
    let result = project.run(
        "check",
        &["--env", "production", "--kind", "videoThumbnail"],
        media(),
    );
    assert_eq!(result.code, 0, "{}{}", result.out, result.err);
    assert!(
        result.out.contains("videoThumbnails (2 read)"),
        "{}",
        result.out
    );
}

#[test]
fn a_plain_check_reads_every_kind_including_one_read_on_request_whatever_the_project_asks() {
    // `check` probes the reads of every built-in kind and takes nothing from `observe`: a plain check lists the three
    // reports whether the project names them or not, as it lists every other kind, and each is read once.
    for extra in ["", "observe: [videoThumbnails]\n"] {
        let project = Project::with(extra);
        let result = project.run("check", &["--env", "production", "--json"], media());
        let kinds = check_kinds(&result.out);
        for section in [
            "autoGeneratedLogRules",
            "ignoredLogRules",
            "videoThumbnails",
        ] {
            assert!(kinds.contains(&section.to_owned()), "{section}: {kinds:?}");
        }
        assert_eq!(result.media_calls(), 1);
    }
}

#[test]
fn an_environment_may_ask_for_what_the_project_does_not() {
    let project = Project::with("");
    project.set_yml_environment_override("[videoThumbnails]");
    let result = project.run("plan", &["--env", "production"], media());
    assert_eq!(result.code, 0, "{}{}", result.out, result.err);
    assert_eq!(result.out, SHOWN);
    assert_eq!(result.media_calls(), 1);
}

#[test]
fn import_of_a_project_that_stops_asking_lets_go_of_the_bindings_and_says_so_once() {
    let project = Project::with("observe: [videoThumbnails]\n");
    let first = project.run("import", &["--env", "production", "--no-files"], media());
    assert_eq!(first.code, 0, "{}{}", first.out, first.err);
    assert!(
        first
            .out
            .contains("videoThumbnails: 2 bound, none written to rollout.yml")
    );
    // The project stops asking.
    let text = project.yml().replace("observe:\n- videoThumbnails\n", "");
    assert!(!text.contains("observe"), "{text}");
    std::fs::write(project.0.join("rollout.yml"), text).unwrap();
    let second = project.run("import", &["--env", "production", "--no-files"], media());
    assert_eq!(second.code, 0, "{}{}", second.out, second.err);
    assert_eq!(second.media_calls(), 0);
    assert!(
        second
            .out
            .contains("videoThumbnails: not asked for in observe; let go of 2 bindings\n"),
        "{}",
        second.out
    );
    assert!(!second.out.contains("Observed"), "{}", second.out);
    let outputs = project.run("outputs", &["--env", "production"], RoutedTransport::new());
    let value: Value = serde_json::from_str(&outputs.out).unwrap();
    assert!(value.get("videoThumbnails").is_none(), "{value}");
    // Once they are gone, a third import says nothing of the kind.
    let third = project.run("import", &["--env", "production", "--no-files"], media());
    assert!(!third.out.contains("videoThumbnails"), "{}", third.out);
}

#[test]
fn import_of_a_project_that_never_asked_says_nothing_of_the_kind() {
    let project = Project::with("");
    let result = project.run("import", &["--env", "production", "--no-files"], media());
    assert_eq!(result.code, 0, "{}{}", result.out, result.err);
    assert!(!result.out.contains("not asked for"), "{}", result.out);
    assert!(!result.out.contains("videoThumbnails"), "{}", result.out);
}

#[test]
fn a_plan_of_a_project_that_does_not_ask_ignores_bindings_an_earlier_import_made() {
    let project = Project::with("observe: [videoThumbnails]\n");
    let first = project.run("import", &["--env", "production", "--no-files"], media());
    assert_eq!(first.code, 0, "{}{}", first.out, first.err);
    let text = project.yml().replace("observe:\n- videoThumbnails\n", "");
    std::fs::write(project.0.join("rollout.yml"), text).unwrap();
    let result = project.run("plan", &["--env", "production"], media());
    assert_eq!(result.code, 0, "{}{}", result.out, result.err);
    assert_eq!(result.media_calls(), 0);
    assert!(!result.out.contains("videoThumbnails"), "{}", result.out);
    assert!(
        result.out.ends_with("Plan: no changes.\n"),
        "{}",
        result.out
    );
}
