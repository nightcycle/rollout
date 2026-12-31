#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};

use rbx_web::http::testing::{FakeClock, FakeTransport};
use serde_json::Value;

use crate::run_with_patches;
use crate::schema_validator::validate;

const PATCH: &str = "\
rollout-patch:
  reason: Roblox added a field to game passes that rollout does not know yet.
resources:
  pass:
    properties:
      shinyNew:
        type: string
        read: main:/shinyNew
        write: [create:/shinyNew, main:/shinyNew]
";

struct Dir(PathBuf);

fn base() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/w-spec/test-scratch")
}

impl Dir {
    fn new() -> Self {
        static NEXT_DIR: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = base().join(format!(
            "schema-{}-{stamp}-{}",
            std::process::id(),
            NEXT_DIR.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn with_patch(text: &str) -> Self {
        let dir = Self::new();
        std::fs::create_dir_all(dir.0.join("patches")).unwrap();
        std::fs::write(dir.0.join("patches/fix.yml"), text).unwrap();
        dir
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        if self.0.starts_with(base()) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

struct Outcome {
    code: i32,
    out: String,
    err: String,
}

/// Runs `rollout schema --project <dir>` in-process with no credential to look up and no transport to use: the test
/// fails on either.
fn schema(project: &Path, args: &[&str]) -> Outcome {
    let mut argv = vec!["rollout", "schema", "--project", project.to_str().unwrap()];
    argv.extend_from_slice(args);
    let transport = FakeTransport::new();
    let mut out = Vec::new();
    let mut err = Vec::new();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let code = runtime.block_on(run_with_patches(
        argv.into_iter().map(str::to_owned),
        &|name| panic!("schema looked up {name}"),
        transport.clone(),
        FakeClock::new(),
        &mut out,
        &mut err,
        Some(&project.join("patches")),
    ));
    assert!(transport.requests().is_empty(), "schema made a request");
    Outcome {
        code,
        out: String::from_utf8(out).unwrap(),
        err: String::from_utf8(err).unwrap(),
    }
}

fn checked_in() -> String {
    std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schema/rollout.schema.json"),
    )
    .unwrap()
    .replace("\r\n", "\n")
}

const PASS_WITH_NEW_FIELD: &str =
    "environments:\n  production:\n    universe: 1\npasses:\n  vip:\n    shinyNew: hello\n";

#[test]
fn a_project_with_no_patches_gets_the_schema_that_is_checked_in() {
    let dir = Dir::new();
    let outcome = schema(&dir.0, &[]);
    assert_eq!(outcome.code, 0, "{}", outcome.err);
    assert!(outcome.err.is_empty());
    assert_eq!(outcome.out, checked_in());
    assert!(!outcome.out.contains('\r'));
}

#[test]
fn it_needs_no_rollout_yml_no_credentials_and_no_state() {
    let dir = Dir::new();
    assert!(!dir.0.join("rollout.yml").exists());
    // `schema` fails the test if it looks up a credential or sends a request.
    assert_eq!(schema(&dir.0, &[]).code, 0);
    assert!(!dir.0.join(".rollout").exists());
}

#[test]
fn a_property_a_project_patch_adds_is_in_its_schema() {
    let without = Dir::new();
    let plain: Value = serde_json::from_str(&schema(&without.0, &[]).out).unwrap();
    let project: Value = serde_json::from_str(&checked_in()).unwrap();
    assert_eq!(plain, project);
    assert!(
        !validate(
            &project,
            &serde_yaml_ng::from_str(PASS_WITH_NEW_FIELD).unwrap()
        )
        .is_empty()
    );

    let dir = Dir::with_patch(PATCH);
    let outcome = schema(&dir.0, &[]);
    assert_eq!(outcome.code, 0, "{}", outcome.err);
    assert!(outcome.out.contains("shinyNew"));
    let patched: Value = serde_json::from_str(&outcome.out).unwrap();
    assert_ne!(patched, project);
    let errors = validate(
        &patched,
        &serde_yaml_ng::from_str(PASS_WITH_NEW_FIELD).unwrap(),
    );
    assert!(errors.is_empty(), "{errors:?}");
    // The property has hover text like the rest.
    assert!(
        patched["properties"]["passes"]["additionalProperties"]["anyOf"][0]["properties"]["shinyNew"]
            ["description"]
            .as_str()
            .unwrap()
            .starts_with("string.")
    );
    // The rest of the project's format is as it was.
    assert!(
        !validate(
            &patched,
            &serde_yaml_ng::from_str(
                "environments:\n  a:\n    universe: 1\npasses:\n  vip:\n    shinyOld: 1\n"
            )
            .unwrap()
        )
        .is_empty()
    );
}

#[test]
fn out_writes_the_same_text_to_a_file_and_says_so() {
    let dir = Dir::with_patch(PATCH);
    let printed = schema(&dir.0, &[]).out;
    let target = dir.0.join("rollout.schema.json");
    let outcome = schema(&dir.0, &["--out", target.to_str().unwrap()]);
    assert_eq!(outcome.code, 0, "{}", outcome.err);
    assert_eq!(outcome.out, format!("Wrote {}\n", target.display()));
    assert_eq!(std::fs::read_to_string(&target).unwrap(), printed);
}

#[test]
fn a_file_that_cannot_be_written_is_an_error_and_prints_no_schema() {
    let dir = Dir::new();
    let target = dir.0.join("no-such-folder").join("rollout.schema.json");
    let outcome = schema(&dir.0, &["--out", target.to_str().unwrap()]);
    assert_eq!(outcome.code, 1);
    assert!(outcome.out.is_empty());
    assert!(
        outcome.err.starts_with("error: cannot write "),
        "{}",
        outcome.err
    );
}

#[test]
fn a_patch_that_cannot_be_loaded_is_an_error_and_prints_no_schema() {
    let dir = Dir::with_patch("this is: [not a patch\n");
    let outcome = schema(&dir.0, &[]);
    assert_eq!(outcome.code, 1);
    assert!(outcome.out.is_empty());
    assert!(outcome.err.starts_with("error: "), "{}", outcome.err);
}

#[test]
fn schema_is_a_command_of_the_command_line() {
    let transport = FakeTransport::new();
    let mut out = Vec::new();
    let mut err = Vec::new();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let code = runtime.block_on(run_with_patches(
        ["rollout", "schema", "--help"].map(str::to_owned),
        &|_| None,
        transport,
        FakeClock::new(),
        &mut out,
        &mut err,
        None,
    ));
    assert_eq!(code, 0);
    let help = String::from_utf8(out).unwrap();
    assert!(
        help.contains("--project") && help.contains("--out"),
        "{help}"
    );
}
