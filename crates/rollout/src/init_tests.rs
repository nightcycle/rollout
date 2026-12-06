#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};

use clap::Parser;
use rollout_engine::{AuthMode, Project, select_environment};
use rollout_http::testing::{FakeClock, FakeTransport};
use rollout_resources::{Definition, PropertyKind, normalize_desired};
use serde_json::Value;

use crate::{Cli, Command, context, run_with_patches};

const DEFAULT_FILE: &str = concat!(
    "# yaml-language-server: $schema=https://raw.githubusercontent.com/nightcycle/rollout/v",
    env!("CARGO_PKG_VERSION"),
    "/schema/rollout.schema.json\n",
    "\
# Starting from an existing experience? Use `rollout import` instead.
environments:
  production:
    universe: YOUR_UNIVERSE_ID

# State is kept in a data store in the experience. `state: local` keeps it in the project folder instead.
state: datastore

# auth: key-only # Reject properties that require a .ROBLOSECURITY cookie.

experience: {} # Remove {} when uncommenting settings below.
  # visibility: private # Allowed: public, private.
  # devices: [desktop, mobile, tablet] # Allowed: desktop, mobile, tablet, console, vr.
  # voiceChat: false # Allowed: true, false.

# passes:
#   vip:
#     name: VIP
#     price: 100
#     icon: assets/passes/vip.png

# badges:
#   welcome:
#     name: Welcome
#     icon: assets/badges/welcome.png

# Next: run rollout plan --env <name> to preview changes.
"
);
const GITIGNORE: &str = "# Local credentials.\n.env\n# Local rollout state and cache.\n.rollout/\n";
/// Init's last line for a run given `--project <dir>`, as every run here is: the command names the project, so that it
/// works when pasted in the folder init was run from. A scratch path always has a separator, so it is quoted.
fn next(dir: &Dir, env: &str) -> String {
    format!(
        "Next: set ROLLOUT_API_KEY, then run rollout doctor --env {env} --project '{}'.\n",
        dir.0.display()
    )
}
const PLACEHOLDER_NOTE: &str =
    "First: replace YOUR_UNIVERSE_ID in rollout.yml with your universe ID.\n";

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
            "init-{}-{stamp}-{}",
            std::process::id(),
            NEXT_DIR.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn init(&self, args: &[&str]) -> Outcome {
        command(&self.0, "init", args)
    }

    fn read(&self, file: &str) -> String {
        std::fs::read_to_string(self.0.join(file)).unwrap()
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

fn command(project: &Path, name: &str, args: &[&str]) -> Outcome {
    let mut argv = vec!["rollout", name, "--project", project.to_str().unwrap()];
    argv.extend_from_slice(args);
    let transport = FakeTransport::new();
    let mut out = Vec::new();
    let mut err = Vec::new();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    let code = runtime.block_on(run_with_patches(
        argv.into_iter().map(str::to_owned),
        &|_| {
            assert_ne!(name, "init", "init must not look up credentials");
            None
        },
        transport.clone(),
        FakeClock::new(),
        &mut out,
        &mut err,
        Some(&project.join("patches")),
    ));
    assert!(transport.requests().is_empty(), "{name} made a request");
    Outcome {
        code,
        out: String::from_utf8(out).unwrap(),
        err: String::from_utf8(err).unwrap(),
    }
}

fn ok(outcome: &Outcome) {
    assert_eq!(outcome.code, 0, "{}", outcome.err);
    assert!(outcome.err.is_empty(), "{}", outcome.err);
}

#[test]
fn defaults_write_the_exact_starter_and_gitignore() {
    let dir = Dir::new();
    let outcome = dir.init(&[]);
    ok(&outcome);
    assert_eq!(dir.read("rollout.yml"), DEFAULT_FILE);
    assert_eq!(dir.read(".gitignore"), GITIGNORE);
    assert_eq!(
        outcome.out,
        format!(
            "Wrote rollout.yml\nWrote .gitignore\n{PLACEHOLDER_NOTE}{}",
            next(&dir, "production")
        )
    );
    let yaml: Value = serde_yaml_ng::from_str(&dir.read("rollout.yml")).unwrap();
    assert_eq!(
        yaml["environments"]["production"]["universe"],
        "YOUR_UNIVERSE_ID"
    );
}

#[test]
fn explicit_environment_and_universe_write_an_exact_valid_project() {
    let dir = Dir::new();
    let outcome = dir.init(&["--env", "staging", "--universe", "1234567890"]);
    ok(&outcome);
    assert_eq!(
        dir.read("rollout.yml"),
        DEFAULT_FILE
            .replace("  production:", "  staging:")
            .replace("YOUR_UNIVERSE_ID", "1234567890")
    );
    assert_eq!(
        outcome.out,
        format!(
            "Wrote rollout.yml\nWrote .gitignore\n{}",
            next(&dir, "staging")
        )
    );
    let project = context::load_project(&dir.0).unwrap();
    let environment = select_environment(&project, Some("staging"), None)
        .unwrap()
        .unwrap();
    assert_eq!(environment.universe, "1234567890");
    assert_eq!(project.auth, AuthMode::AllowCookie);
    assert_eq!(project.sections["experience"], serde_json::json!({}));
    assert_eq!(project.environments.len(), 1);
}

#[test]
fn default_environment_is_selectable_with_a_real_universe() {
    let dir = Dir::new();
    ok(&dir.init(&["--universe", "123"]));
    let project = context::read_project(&dir.0).unwrap().unwrap();
    let environment = select_environment(&project, Some("production"), None)
        .unwrap()
        .unwrap();
    assert_eq!(environment.universe, "123");
}

/// The starter keeps state in a data store, which needs a key and requests. With `state: local`,
/// the choice its comment names, it is a complete project that plans with neither.
#[test]
fn real_universe_starter_with_local_state_is_a_complete_project_that_plans_without_requests() {
    let dir = Dir::new();
    ok(&dir.init(&["--env", "staging", "--universe", "123"]));
    let text = dir.read("rollout.yml");
    assert!(text.contains("\nstate: datastore\n"));
    std::fs::write(
        dir.0.join("rollout.yml"),
        text.replace("\nstate: datastore\n", "\nstate: local\n"),
    )
    .unwrap();
    let outcome = command(&dir.0, "plan", &["--env", "staging"]);
    assert_eq!(outcome.code, 0, "{}", outcome.err);
    assert_eq!(
        outcome.out,
        "rollout plan: staging (universe 123)\n\nPlan: no changes.\n"
    );
    assert!(!dir.0.join(".rollout").exists());
}

#[test]
fn the_starter_keeps_state_in_a_data_store_so_a_plan_without_a_key_says_both_ways_out() {
    let dir = Dir::new();
    ok(&dir.init(&["--env", "staging", "--universe", "123"]));
    assert!(dir.read("rollout.yml").contains("\nstate: datastore\n"));
    // `command` fails the test on any request, and gives no credential.
    let outcome = command(&dir.0, "plan", &["--env", "staging"]);
    assert_eq!(outcome.code, 1, "{}", outcome.out);
    assert!(outcome.out.is_empty());
    assert_eq!(
        outcome.err,
        format!("error: {}\n", context::DATA_STORE_KEY_ERROR)
    );
    assert!(outcome.err.contains("add `state: local` to rollout.yml"));
    assert!(!dir.0.join(".rollout").exists());
}

#[test]
fn environment_names_and_digit_strings_are_serialized_without_yaml_injection() {
    for (environment, universe) in [
        ("123", "00123"),
        ("true", "184467440737095516160"),
        ("staging: blue\n# comment", "123"),
        ("it's staging", "123"),
    ] {
        let dir = Dir::new();
        ok(&dir.init(&["--env", environment, "--universe", universe]));
        let project = context::load_project(&dir.0).unwrap();
        assert_eq!(project.environments.len(), 1);
        assert_eq!(
            select_environment(&project, Some(environment), None)
                .unwrap()
                .unwrap()
                .universe,
            universe
        );
        assert_eq!(project.sections.len(), 1);
    }
}

#[test]
fn placeholder_fails_plan_with_the_exact_project_validation_error() {
    let dir = Dir::new();
    ok(&dir.init(&[]));
    for args in [&[][..], &["--env", "production"][..]] {
        let outcome = command(&dir.0, "plan", args);
        assert_eq!(outcome.code, 1);
        assert!(outcome.out.is_empty());
        assert_eq!(
            outcome.err,
            format!(
                "error: {}: invalid project: environments.production.universe: universe must be a positive integer or string of digits, found `YOUR_UNIVERSE_ID`\n",
                dir.0.join("rollout.yml").display()
            )
        );
        assert!(!outcome.err.contains("invalid YAML"));
        assert!(!dir.0.join(".rollout").exists());
    }
}

#[test]
fn commented_properties_and_every_allowed_value_match_the_resource_definitions() {
    let dir = Dir::new();
    ok(&dir.init(&["--universe", "123"]));
    let text = dir.read("rollout.yml");
    // Activate exactly the settings shown in the file, including all pass and badge examples.
    let expanded: String = text
        .lines()
        .map(|line| {
            let line = if line.starts_with("experience: {}") {
                "experience:".to_owned()
            } else if let Some(setting) = line.strip_prefix("  # ") {
                format!("  {setting}")
            } else if line.starts_with("# passes:")
                || line.starts_with("# badges:")
                || line.starts_with("#   ")
                || line.starts_with("# auth:")
            {
                line.strip_prefix("# ").unwrap().to_owned()
            } else {
                line.to_owned()
            };
            format!("{line}\n")
        })
        .collect();
    let project = Project::from_yaml_str(&expanded).unwrap();
    assert_eq!(project.auth, AuthMode::KeyOnly);
    for (kind, section) in [
        ("experience", "experience"),
        ("pass", "passes"),
        ("badge", "badges"),
    ] {
        // Read the owning files so editing a property name or enum invalidates this test.
        let path =
            Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../../resources/{kind}.yml"));
        let definition =
            Definition::from_yaml_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        assert_eq!(
            definition,
            rollout_resources::builtin_definition(kind)
                .unwrap()
                .unwrap()
        );
        let entries: Vec<_> = if definition.singleton {
            vec![&project.sections[section]]
        } else {
            project.sections[section]
                .as_object()
                .unwrap()
                .values()
                .collect()
        };
        assert_eq!(entries.len(), 1);
        for entry in entries {
            for (name, value) in entry.as_object().unwrap() {
                let property = definition
                    .property(name)
                    .unwrap_or_else(|| panic!("unknown {kind}.{name}"));
                normalize_desired(name, property, value).unwrap();
            }
            if !definition.singleton {
                assert!(entry.as_object().unwrap().keys().any(|name| matches!(
                    definition.property(name).unwrap().kind,
                    PropertyKind::File { .. }
                )));
            }
        }
        if definition.singleton {
            let mut commented = 0;
            for line in text.lines().filter_map(|line| line.strip_prefix("  # ")) {
                let (setting, allowed) = line.split_once(" # Allowed: ").unwrap();
                let (name, _) = setting.split_once(':').unwrap();
                let property = definition.property(name).unwrap();
                let mut stated: Vec<_> = allowed
                    .trim_end_matches('.')
                    .split(", ")
                    .map(str::to_owned)
                    .collect();
                let mut actual: Vec<String> = match &property.kind {
                    PropertyKind::Enum { values } => {
                        values.iter().map(|value| value.name.clone()).collect()
                    }
                    PropertyKind::Flags { members } => {
                        members.iter().map(|(name, _)| name.clone()).collect()
                    }
                    PropertyKind::Boolean => vec!["true".to_owned(), "false".to_owned()],
                    other => panic!("missing allowed-value test for {other:?}"),
                };
                stated.sort();
                actual.sort();
                assert_eq!(stated, actual, "{name}");
                commented += 1;
            }
            assert!((2..=3).contains(&commented));
        }
    }
}

#[test]
fn existing_project_is_kept_unless_force_is_given() {
    let dir = Dir::new();
    let original = b"# keep this even if it is not valid YAML\r\n[";
    std::fs::write(dir.0.join("rollout.yml"), original).unwrap();
    let outcome = dir.init(&[]);
    assert_eq!(outcome.code, 1);
    assert_eq!(
        outcome.err,
        "error: rollout.yml already exists; use --force to replace it\n"
    );
    assert!(outcome.out.is_empty());
    assert_eq!(std::fs::read(dir.0.join("rollout.yml")).unwrap(), original);
    assert!(!dir.0.join(".gitignore").exists());
    ok(&dir.init(&["--force", "--universe", "123"]));
    assert_eq!(
        dir.read("rollout.yml"),
        DEFAULT_FILE.replace("YOUR_UNIVERSE_ID", "123")
    );
}

#[test]
fn gitignore_adds_only_missing_patterns_and_keeps_every_existing_byte() {
    for (original, addition, message) in [
        (
            "target/\n.env\n",
            "# Local rollout state and cache.\n.rollout/\n",
            "Added .rollout/ to .gitignore\n",
        ),
        (
            "# existing\n.rollout/\nbuild/\n",
            "# Local credentials.\n.env\n",
            "Added .env to .gitignore\n",
        ),
        (
            "# existing\nassets/",
            "\n# Local credentials.\n.env\n# Local rollout state and cache.\n.rollout/\n",
            "Added .env and .rollout/ to .gitignore\n",
        ),
        ("", GITIGNORE, "Added .env and .rollout/ to .gitignore\n"),
        (
            "target/\r\n.env\r\n",
            "# Local rollout state and cache.\r\n.rollout/\r\n",
            "Added .rollout/ to .gitignore\n",
        ),
        (
            "# .env\n# .rollout/\n",
            GITIGNORE,
            "Added .env and .rollout/ to .gitignore\n",
        ),
    ] {
        let dir = Dir::new();
        std::fs::write(dir.0.join(".gitignore"), original).unwrap();
        let outcome = dir.init(&["--universe", "123"]);
        ok(&outcome);
        assert_eq!(dir.read(".gitignore"), format!("{original}{addition}"));
        assert_eq!(
            outcome.out,
            format!("Wrote rollout.yml\n{message}{}", next(&dir, "production"))
        );
    }
}

#[test]
fn complete_gitignore_is_left_alone_including_missing_final_newline_and_non_utf8() {
    for original in [
        b"# keep\n.env\n.rollout/\n!assets/\n".as_slice(),
        b"build/\r\n.rollout/\r\n.env",
        b"# \xff\n.env\n.rollout/\n",
    ] {
        let dir = Dir::new();
        let path = dir.0.join(".gitignore");
        std::fs::write(&path, original).unwrap();
        let modified = std::fs::metadata(&path).unwrap().modified().unwrap();
        let outcome = dir.init(&["--universe", "123"]);
        ok(&outcome);
        assert_eq!(std::fs::read(&path).unwrap(), original);
        assert_eq!(
            std::fs::metadata(&path).unwrap().modified().unwrap(),
            modified
        );
        assert_eq!(
            outcome.out,
            format!("Wrote rollout.yml\n{}", next(&dir, "production"))
        );
    }
}

#[test]
fn invalid_universe_is_usage_error_before_any_files_are_written() {
    for universe in ["abc", "12x", "1.5", "", " 123", "１２３", "0", "000"] {
        let dir = Dir::new();
        let missing = dir.0.join("missing");
        let outcome = command(&missing, "init", &["--universe", universe]);
        assert_eq!(outcome.code, 64, "{}", outcome.err);
        assert!(outcome.err.contains("--universe"), "{}", outcome.err);
        assert!(outcome.out.is_empty());
        assert!(!missing.exists());
    }
}

#[test]
fn missing_directory_is_created() {
    let dir = Dir::new();
    let missing = dir.0.join("new/nested/project");
    ok(&command(&missing, "init", &["--universe", "123"]));
    assert_eq!(
        std::fs::read_to_string(missing.join("rollout.yml")).unwrap(),
        DEFAULT_FILE.replace("YOUR_UNIVERSE_ID", "123")
    );
    assert_eq!(
        std::fs::read_to_string(missing.join(".gitignore")).unwrap(),
        GITIGNORE
    );
}

#[test]
fn init_is_dispatched_before_the_spec_or_patches_are_loaded() {
    let dir = Dir::new();
    std::fs::create_dir(dir.0.join("patches")).unwrap();
    std::fs::write(dir.0.join("patches/broken.yml"), "[").unwrap();
    ok(&dir.init(&["--universe", "123"]));
}

#[test]
fn clap_defaults_and_empty_environment_validation() {
    let cli = Cli::try_parse_from(["rollout", "init"]).unwrap();
    let Some(Command::Init(args)) = cli.command else {
        panic!("expected init")
    };
    assert_eq!(args.project, Path::new("."));
    assert_eq!(args.env, "production");
    assert_eq!(args.universe, None);
    assert!(!args.force);
    let dir = Dir::new();
    let outcome = dir.init(&["--env", ""]);
    assert_eq!(outcome.code, 64);
    assert!(!dir.0.join("rollout.yml").exists());
}

#[test]
fn filesystem_errors_are_reported() {
    let dir = Dir::new();
    let file = dir.0.join("not-a-directory");
    std::fs::write(&file, "keep").unwrap();
    let outcome = command(&file, "init", &[]);
    assert_eq!(outcome.code, 1);
    assert!(outcome.err.contains("cannot create"), "{}", outcome.err);
    assert_eq!(std::fs::read_to_string(file).unwrap(), "keep");

    std::fs::create_dir(dir.0.join(".gitignore")).unwrap();
    let outcome = dir.init(&[]);
    assert_eq!(outcome.code, 1);
    assert!(
        outcome.err.contains("cannot read") && outcome.err.contains(".gitignore"),
        "{}",
        outcome.err
    );
    assert_eq!(outcome.out, "Wrote rollout.yml\n");
}

#[test]
fn the_first_line_links_the_schema_of_this_version_of_rollout() {
    let dir = Dir::new();
    ok(&dir.init(&[]));
    let text = dir.read("rollout.yml");
    let first = text.lines().next().unwrap();
    let version = env!("CARGO_PKG_VERSION");
    assert_eq!(
        first,
        format!(
            "# yaml-language-server: $schema=https://raw.githubusercontent.com/nightcycle/rollout/v{version}/schema/rollout.schema.json"
        )
    );
    assert!(version.chars().next().unwrap().is_ascii_digit());
    // Only the line was added: the rest is what init wrote before.
    assert_eq!(&text[first.len() + 1..], &DEFAULT_FILE[first.len() + 1..]);
    // `--force` writes it again, and a different environment or universe does not change it.
    ok(&dir.init(&["--force", "--env", "staging", "--universe", "9"]));
    assert_eq!(dir.read("rollout.yml").lines().next().unwrap(), first);
}

/// What init writes is accepted by the checked-in schema the line points at, once the universe is a real one; with
/// the placeholder the schema flags the universe, as `rollout plan` does.
#[test]
fn what_init_writes_is_accepted_by_the_schema() {
    let schema: Value = serde_json::from_str(
        &std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schema/rollout.schema.json"),
        )
        .unwrap(),
    )
    .unwrap();
    let dir = Dir::new();
    ok(&dir.init(&["--env", "staging", "--universe", "1234567890"]));
    let written: Value = serde_yaml_ng::from_str(&dir.read("rollout.yml")).unwrap();
    let errors = crate::schema_validator::validate(&schema, &written);
    assert!(errors.is_empty(), "{errors:?}");

    let placeholder = Dir::new();
    ok(&placeholder.init(&[]));
    let written: Value = serde_yaml_ng::from_str(&placeholder.read("rollout.yml")).unwrap();
    let errors = crate::schema_validator::validate(&schema, &written);
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(
        errors[0].contains("environments.production.universe"),
        "{errors:?}"
    );
}

/// The command init's last line says to run, as the words a POSIX shell gives `rollout`.
fn next_command(out: &str) -> Vec<String> {
    let line = out.lines().last().unwrap();
    let command = line
        .strip_prefix("Next: set ROLLOUT_API_KEY, then run ")
        .and_then(|rest| rest.strip_suffix('.'))
        .unwrap_or_else(|| panic!("not the Next line: {line}"));
    crate::round69_tests::posix_words(command)
}

#[test]
fn the_next_line_names_the_environment_and_quotes_it_for_a_shell() {
    for (name, line) in [
        (
            "production",
            "Next: set ROLLOUT_API_KEY, then run rollout doctor --env production.",
        ),
        (
            "-x",
            "Next: set ROLLOUT_API_KEY, then run rollout doctor --env=-x.",
        ),
        (
            "qa env",
            "Next: set ROLLOUT_API_KEY, then run rollout doctor --env 'qa env'.",
        ),
        (
            "it's",
            r"Next: set ROLLOUT_API_KEY, then run rollout doctor --env 'it'\''s'.",
        ),
    ] {
        let dir = Dir::new();
        let outcome = dir.init(&[&format!("--env={name}")]);
        ok(&outcome);
        let line = format!(
            "{} --project '{}'.",
            line.strip_suffix('.').unwrap(),
            dir.0.display()
        );
        assert_eq!(outcome.out.lines().last().unwrap(), line);
        let words = next_command(&outcome.out);
        let cli = Cli::try_parse_from(&words)
            .unwrap_or_else(|error| panic!("{name:?}: {words:?}\n{error}"));
        let text = format!("{cli:?}");
        assert!(text.contains(&format!("{name:?}")), "{name:?}: {text}");
        assert!(text.contains("Doctor"), "{text}");
        assert!(text.contains(&format!("{:?}", dir.0)), "{text}");
    }
}

/// The project is named only when init was given one, and in the way-out commands' form.
#[test]
fn the_next_line_names_the_project_only_when_init_was_given_one() {
    for (env, project, line) in [
        (
            "production",
            ".",
            "Next: set ROLLOUT_API_KEY, then run rollout doctor --env production.",
        ),
        (
            "production",
            "game",
            "Next: set ROLLOUT_API_KEY, then run rollout doctor --env production --project game.",
        ),
        (
            "staging",
            "-proj",
            "Next: set ROLLOUT_API_KEY, then run rollout doctor --env staging --project=-proj.",
        ),
        (
            "qa env",
            "my game",
            "Next: set ROLLOUT_API_KEY, then run rollout doctor --env 'qa env' --project 'my game'.",
        ),
    ] {
        assert_eq!(crate::init::next_line(env, Path::new(project)), line);
        let words = next_command(line);
        let cli = Cli::try_parse_from(&words)
            .unwrap_or_else(|error| panic!("{line}: {words:?}\n{error}"));
        let text = format!("{cli:?}");
        assert!(text.contains(&format!("{env:?}")), "{text}");
        assert!(text.contains(&format!("{project:?}")), "{text}");
    }
}
