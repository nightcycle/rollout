#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};

use clap::Parser;
use rollout_http::testing::{FakeClock, FakeTransport};
use rollout_spec::Spec;
use serde_json::{Value, json};

use super::{SpecCommand, grouped_count};
use crate::{Cli, Command, run_with_patches};

struct Dir(PathBuf);

fn base() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/w-spec/test-scratch")
}

impl Dir {
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = base().join(format!(
            "spec-{}-{stamp}-{}",
            std::process::id(),
            NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn patch(&self, name: &str, text: &str) {
        let patches = self.0.join("patches");
        std::fs::create_dir_all(&patches).unwrap();
        std::fs::write(patches.join(name), text).unwrap();
    }

    fn run(&self, extra: &[&str]) -> (i32, String, String) {
        let mut args = vec![
            "rollout",
            "spec",
            "status",
            "--project",
            self.0.to_str().unwrap(),
        ];
        args.extend_from_slice(extra);
        let transport = FakeTransport::new();
        let mut out = Vec::new();
        let mut err = Vec::new();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        // A non-directory would break generic spec dispatch. Only --project supplies patches.
        let code = runtime.block_on(run_with_patches(
            args.into_iter().map(str::to_owned),
            &|_| panic!("spec status must not look up credentials"),
            transport.clone(),
            FakeClock::new(),
            &mut out,
            &mut err,
            Some(Path::new(file!())),
        ));
        assert!(
            transport.requests().is_empty(),
            "spec status made a request"
        );
        assert!(!self.0.join(".rollout").exists());
        (
            code,
            String::from_utf8(out).unwrap(),
            String::from_utf8(err).unwrap(),
        )
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        if self.0.starts_with(base()) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

fn expected_text(project_overlays: usize) -> String {
    let spec = Spec::embedded().unwrap();
    let pin: Value = serde_json::from_str(crate::PIN).unwrap();
    let commit = pin["commit"].as_str().unwrap();
    let date = pin["committed_at"]
        .as_str()
        .unwrap()
        .split('T')
        .next()
        .unwrap();
    let builtin = rollout_overlay::builtin().unwrap().len();
    format!(
        "Roblox OpenAPI document\n  commit:      {} ({date})\n  operations:  {} ({} before merging duplicates)\n  overlays:    {builtin} built-in, {project_overlays} project\n",
        commit.chars().take(12).collect::<String>(),
        grouped_count(spec.len()),
        grouped_count(spec.raw_operation_count()),
    )
}

#[test]
fn status_matches_the_embedded_spec_without_a_project_file_or_credentials() {
    let dir = Dir::new();
    assert!(!dir.0.join("rollout.yml").exists());
    let (code, out, err) = dir.run(&[]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(out, expected_text(0));
    assert!(err.is_empty());
    assert!(!dir.0.join("rollout.yml").exists());
}

#[test]
fn status_counts_project_patches_without_changing_embedded_operation_counts() {
    let dir = Dir::new();
    // This valid merge patch removes all paths if applied. Status identifies the embedded copy.
    dir.patch(
        "local.yaml",
        "rollout-patch:\n  reason: Test local document replacement\nspec:\n  paths: null\n",
    );
    dir.patch("ignored.txt", "not an overlay");
    std::fs::create_dir_all(dir.0.join("patches/subdirectory.yml")).unwrap();
    let (code, out, err) = dir.run(&[]);
    assert_eq!(code, 0, "{err}");
    assert_eq!(out, expected_text(1));
    assert!(err.is_empty());
}

#[test]
fn json_has_exact_keys_types_and_values_from_the_spec_and_pin() {
    let dir = Dir::new();
    dir.patch(
        "local.yml",
        "rollout-patch:\n  reason: Test overlay count\nresources: {}\n",
    );
    // Even an invalid rollout.yml is irrelevant to status.
    std::fs::write(dir.0.join("rollout.yml"), "[").unwrap();
    let (code, out, err) = dir.run(&["--json"]);
    assert_eq!(code, 0, "{err}");
    assert!(err.is_empty());
    let value: Value = serde_json::from_str(&out).unwrap();
    let pin: Value = serde_json::from_str(crate::PIN).unwrap();
    let spec = Spec::embedded().unwrap();
    assert_eq!(
        value,
        json!({
            "commit": pin["commit"],
            "date": pin["committed_at"].as_str().unwrap().split('T').next().unwrap(),
            "sha256": pin["sha256"],
            "operations": spec.len(),
            "rawOperations": spec.raw_operation_count(),
            "overlays": {"builtin": rollout_overlay::builtin().unwrap().len(), "project": 1},
        })
    );
    for key in ["commit", "date", "sha256"] {
        assert!(value[key].is_string(), "{key}");
    }
    for key in ["operations", "rawOperations"] {
        assert!(value[key].is_u64(), "{key}");
    }
    for key in ["builtin", "project"] {
        assert!(value["overlays"][key].is_u64(), "{key}");
    }
}

#[test]
fn malformed_project_overlay_is_reported_without_partial_output() {
    let dir = Dir::new();
    dir.patch("broken.yml", "[");
    let (code, out, err) = dir.run(&[]);
    assert_eq!(code, 1);
    assert!(out.is_empty());
    assert!(
        err.contains("broken.yml") && err.contains("invalid YAML"),
        "{err}"
    );
}

#[test]
fn project_defaults_to_current_directory() {
    let cli = Cli::try_parse_from(["rollout", "spec", "status"]).unwrap();
    let Some(Command::Spec(args)) = cli.command else {
        panic!("expected spec")
    };
    let SpecCommand::Status(args) = args.command;
    assert_eq!(args.project, Path::new("."));
    assert!(!args.json);
}

#[test]
fn operation_counts_are_grouped_in_thousands() {
    for (value, text) in [
        (0, "0"),
        (12, "12"),
        (999, "999"),
        (1_000, "1,000"),
        (1_029, "1,029"),
        (12_345_678, "12,345,678"),
    ] {
        assert_eq!(grouped_count(value), text);
    }
}
