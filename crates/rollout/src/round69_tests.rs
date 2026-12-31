#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Round 69: the fifty-third reading. An import for a second environment leaves a project that loads when a member of
//! a group comes from a `$json` file (F1); the schema line ends at every break the YAML reader knows (F2); the
//! way-out command joins a value that starts with `-` to its flag (L5); "values added" counts a group's `null` once
//! (L6).
//! Each case runs through the command's own entry point over a `RoutedTransport`, with made-up credentials: nothing
//! here can open a connection. Nothing here has been run against Roblox.

use std::path::{Path, PathBuf};

use rbx_web::http::testing::{FakeClock, RoutedTransport};
use rbx_web::http::{HttpRequest, Method};
use rollout_state::{FileStore, State, StateStore};
use serde_json::{Value, json};

use crate::run_with_input_and_patches;

const NOW: u64 = 1_800_000_000;

const KEY: &str = "r69-placeholder-key-not-a-credential";

fn key_only(name: &str) -> Option<String> {
    (name == "ROLLOUT_API_KEY").then(|| KEY.to_owned())
}

/// A project folder of its own, removed on drop.
struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/w-a/test-scratch")
            .join(format!(
                "round69-{name}-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn write(&self, name: &str, text: &str) {
        let path = self.0.join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn read(&self, name: &str) -> String {
        std::fs::read_to_string(self.0.join(name)).unwrap()
    }

    fn bind(&self, environment: &str, bindings: &[(&str, &str)]) {
        let mut state = State::new();
        for (label, id) in bindings {
            state.bind(label, id);
        }
        let store = FileStore::new(self.0.join(".rollout").join("state").join(environment));
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(store.write(&state, None)).unwrap();
    }

    fn run(&self, args: &[&str], transport: &RoutedTransport) -> Ran {
        let mut argv = vec!["rollout".to_owned()];
        argv.extend(args.iter().map(|a| (*a).to_owned()));
        argv.push("--project".to_owned());
        argv.push(self.0.to_str().unwrap().to_owned());
        let mut out = Vec::new();
        let mut err = Vec::new();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let before = transport.requests().len();
        let clock = FakeClock::new();
        clock.set_wall(NOW);
        let code = runtime.block_on(run_with_input_and_patches(
            argv,
            &key_only,
            transport.clone(),
            clock,
            &mut std::io::empty(),
            &mut out,
            &mut err,
            Some(&self.0.join("no-patches")),
            &|| NOW,
        ));
        Ran {
            code,
            out: String::from_utf8(out)
                .unwrap()
                .replace(self.0.to_str().unwrap(), "<project>"),
            err: String::from_utf8(err)
                .unwrap()
                .replace(self.0.to_str().unwrap(), "<project>"),
            requests: transport.requests()[before..].to_vec(),
        }
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/w-a/test-scratch");
        if self.0.starts_with(&base) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

struct Ran {
    code: i32,
    out: String,
    err: String,
    #[allow(dead_code)]
    requests: Vec<HttpRequest>,
}

/// What Roblox has for the config repository of each universe, and the calls an apply makes. A config with no rules
/// reads `conditionalRules: null`, as Roblox answers.
fn config_routes(live: &[(&str, Value)]) -> RoutedTransport {
    let t = RoutedTransport::new();
    for (universe, entries) in live {
        let repo = format!("configs/universes/{universe}/repositories/InExperienceConfig");
        t.route_json(
            Method::Get,
            &format!("experimentation/universes/{universe}/experiments"),
            200,
            json!({"experiments": [], "total": 0}),
        );
        t.route_json(
            Method::Get,
            &format!("{repo}/revisions"),
            200,
            json!({"revisions": [{"revisionId": "r1"}]}),
        );
        t.route_json(
            Method::Put,
            &format!("{repo}/draft:overwrite"),
            200,
            json!({"draftHash": "h"}),
        );
        t.route_json(
            Method::Post,
            &format!("{repo}/publish"),
            200,
            json!({"configVersion": 4}),
        );
        t.route_json(
            Method::Get,
            &repo,
            200,
            json!({"entries": entries, "conditionalRules": null, "metadata": {"configVersion": 3}}),
        );
    }
    t
}

fn both(entries: &Value) -> RoutedTransport {
    config_routes(&[("100", entries.clone()), ("200", entries.clone())])
}

const ENVIRONMENTS: &str =
    "environments:\n  production:\n    universe: 100\n  staging:\n    universe: 200\n";

/// A project whose staging environment has these overrides for the config, and the base of the config.
fn project(name: &str, overrides: &str, base: &str) -> Dir {
    let dir = Dir::new(name);
    dir.write(
        "rollout.yml",
        &format!(
            "{ENVIRONMENTS}    overrides:\n      configs:\n        InExperienceConfig:\n{overrides}state: local\nconfigs:\n  InExperienceConfig:\n{base}"
        ),
    );
    dir.bind(
        "staging",
        &[("configs.InExperienceConfig", "InExperienceConfig")],
    );
    dir.bind(
        "production",
        &[("configs.InExperienceConfig", "InExperienceConfig")],
    );
    dir
}

fn environment(name: &str) -> rollout_engine::Environment {
    rollout_engine::Environment {
        name: name.to_owned(),
        universe: "200".to_owned(),
        branches: Vec::new(),
        overrides: None,
    }
}

fn way_out(name: &str, project: &str) -> String {
    let error = rollout_engine::EngineError::Invalid {
        location: "assets.thing.file".to_owned(),
        message: format!(
            "refused. record it with `rollout state bind {} assets.thing 555 --file-is-current`",
            rollout_engine::THIS_ENVIRONMENT_FLAG
        ),
    };
    crate::plan::engine_message(
        &error,
        &rollout_engine::Origins::default(),
        &environment(name),
        Path::new(project),
    )
}

/// What a command line of the way-out reads as, by the rules of a POSIX shell: words split at spaces, single quotes
/// literal, `'\''` a single quote. Enough for what `shell_word` writes; a word of two parts (`--env='a b'`) is one.
pub(crate) fn posix_words(line: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut started = false;
    let mut quoted = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\'' => {
                quoted = !quoted;
                started = true;
            }
            '\\' if !quoted => {
                if let Some(next) = chars.next() {
                    word.push(next);
                    started = true;
                }
            }
            ' ' if !quoted => {
                if started {
                    words.push(std::mem::take(&mut word));
                    started = false;
                }
            }
            other => {
                word.push(other);
                started = true;
            }
        }
    }
    if started {
        words.push(word);
    }
    words
}

/// The printed command, as the arguments `rollout` is given when it is pasted.
fn printed_argv(printed: &str) -> Vec<String> {
    let start = printed.find("`rollout ").unwrap() + 1;
    let end = start + printed[start..].find('`').unwrap();
    posix_words(&printed[start..end])
}

// ------------------------------------------------------------------------------------------------ F1

const BASE: &str = "    entries: { a: 1 }\n    conditionalRules: { rules: { r1: { tokens: [ { type: PlaceId, values: [\"1\"] } ], overrides: { a: 9 } } }, rulesOrder: [r1] }\n";

fn member_project(name: &str, member: &str, file: &str) -> Dir {
    let dir = project(
        name,
        &format!(
            "          entries: {{ a: 1 }}\n          conditionalRules:\n            {member}: {{ $json: configs/staging-member.json }}\n"
        ),
        BASE,
    );
    dir.write("configs/staging-member.json", file);
    dir
}

/// The overrides of staging in `rollout.yml`, as data.
fn staging_overrides(dir: &Dir) -> Value {
    let all: Value = serde_yaml_ng::from_str(&dir.read("rollout.yml")).unwrap();
    all["environments"]["staging"]["overrides"].clone()
}

/// A member of the group comes from a `$json` file that holds `null`, and Roblox's config has no rules: the import
/// writes nothing for the group and says what to do, the project loads, and nothing else in the override changes.
#[test]
fn an_import_does_not_empty_a_group_whose_member_comes_from_a_file_that_holds_null() {
    for member in ["rules", "rulesOrder"] {
        let dir = member_project(&format!("f1-{member}"), member, "null\n");
        let live = both(&json!({"a": 1}));
        let before = dir.run(&["plan", "--env", "staging", "--json"], &live);
        assert_eq!(before.code, 0, "{member}: {}", before.err);
        let overrides_before = staging_overrides(&dir);
        let import = dir.run(&["import", "--env", "staging", "--no-files"], &live);
        assert_eq!(import.code, 0, "{member}: {}\n{}", import.out, import.err);
        assert!(
            import
                .out
                .contains("configs.InExperienceConfig.conditionalRules: "),
            "{member}: the note names the group:\n{}",
            import.out
        );
        assert!(
            import.out.contains("configs/staging-member.json"),
            "{member}: the note names the file:\n{}",
            import.out
        );
        assert!(
            import.out.contains("`conditionalRules: null`"),
            "{member}: {}",
            import.out
        );
        assert_eq!(
            staging_overrides(&dir),
            overrides_before,
            "{member}: nothing in the override changes\n{}",
            dir.read("rollout.yml")
        );
        let after = dir.run(&["plan", "--env", "staging", "--json"], &live);
        assert_eq!(
            after.code,
            0,
            "{member}: the project loads: {}\n{}",
            after.err,
            dir.read("rollout.yml")
        );
        let again = dir.run(&["plan", "--env", "production", "--json"], &live);
        assert_eq!(again.code, 0, "{member}: {}", again.err);
    }
}

/// The file holds a value that is not `null`: the group is not empty, the import writes what it always wrote (a
/// `null` for the other member), says nothing about the group, and the project loads.
#[test]
fn an_import_keeps_its_behaviour_when_the_file_holds_a_value() {
    let dir = member_project(
        "f1-real",
        "rules",
        "{\"r2\": {\"tokens\": [], \"overrides\": {\"a\": 3}}}\n",
    );
    let live = both(&json!({"a": 1}));
    let import = dir.run(&["import", "--env", "staging", "--no-files"], &live);
    assert_eq!(import.code, 0, "{}\n{}", import.out, import.err);
    assert!(!import.out.contains("Notes:"), "{}", import.out);
    let written = dir.read("rollout.yml");
    assert!(written.contains("rulesOrder: null"), "{written}");
    assert!(
        written.contains("$json: configs/staging-member.json"),
        "{written}"
    );
    let after = dir.run(&["plan", "--env", "staging", "--json"], &live);
    assert_eq!(after.code, 0, "{}\n{written}", after.err);
}

// ------------------------------------------------------------------------------------------------ L6

/// The count of values added is the values written: a group's `null` is one, not one with the members it stands for.
#[test]
fn the_count_of_values_added_counts_a_group_once() {
    let dir = project(
        "l6",
        "          conditionalRules:\n            rules: { r2: { tokens: [], overrides: { a: 3 } } }\n            rulesOrder: [r2]\n          entries: { a: 1 }\n",
        BASE,
    );
    let live = both(&json!({"a": 1}));
    let import = dir.run(&["import", "--env", "staging", "--no-files"], &live);
    assert_eq!(import.code, 0, "{}\n{}", import.out, import.err);
    assert!(
        import
            .out
            .contains("Wrote rollout.yml (1 value added under environments.staging.overrides;"),
        "{}\n{}",
        import.out,
        dir.read("rollout.yml")
    );
    let after = dir.run(&["plan", "--env", "staging", "--json"], &live);
    assert_eq!(after.code, 0, "{}", after.err);
}

// ------------------------------------------------------------------------------------------------ F2

const SCHEMA: &str = "# yaml-language-server: $schema=./rollout.schema.json";

const SINGLE_BODY: &str = "environments:\n  production:\n    universe: 200\nstate: local\nconfigs:\n  InExperienceConfig: { entries: { a: 1 } }\n";

/// The set of line breaks is the YAML reader's: for every character, a comment that holds it and then `k: 1` is a
/// mapping exactly when the character is a break to the reader, and that is the set import ends the line at.
#[test]
fn the_breaks_the_schema_line_ends_at_are_the_ones_the_yaml_reader_knows() {
    let mut breaks = Vec::new();
    for code in 0..=0x10FFFFu32 {
        let Some(c) = char::from_u32(code) else {
            continue;
        };
        let text = format!("#{c}k: 1\n");
        let is_break = matches!(
            serde_yaml_ng::from_str::<Value>(&text),
            Ok(Value::Object(map)) if map.contains_key("k")
        );
        // The reader reads CR and LF alone as breaks too, which the comment test shows the same way.
        assert_eq!(
            crate::import::is_yaml_line_break(c),
            is_break,
            "U+{code:04X}"
        );
        if is_break {
            breaks.push(code);
        }
    }
    assert_eq!(breaks, [0x0A, 0x0D, 0x85, 0x2028, 0x2029]);
}

#[test]
fn the_schema_line_ends_at_every_break_the_reader_accepts() {
    use crate::import::schema_line_for;
    let kept = format!("{SCHEMA}\n");
    for c in ['\r', '\n', '\u{85}', '\u{2028}', '\u{2029}'] {
        let text = format!("{SCHEMA}{c}environments: {{}}\n");
        assert_eq!(
            schema_line_for(Some(text.as_bytes())),
            kept,
            "U+{:04X}",
            c as u32
        );
    }
    // A byte that is not UTF-8 in the line keeps no line; one after the line changes nothing.
    assert_eq!(schema_line_for(Some(b"# yaml-language-server: \xFF\n")), "");
    let mut late = format!("{SCHEMA}\u{2028}").into_bytes();
    late.push(0xFF);
    assert_eq!(schema_line_for(Some(&late)), kept);
}

/// The fifty-fourth reading's finding 1: a line that holds U+FFFD, written as a character in a UTF-8 file, is kept as
/// it was, as are other characters and trailing spaces. A file of one line with no break is kept whole, as before.
#[test]
fn a_schema_line_keeps_every_character_it_holds() {
    use crate::import::schema_line_for;
    for line in [
        "# yaml-language-server: $schema=https://example.invalid/sch\u{FFFD}ma.json",
        "# yaml-language-server: $schema=https://example.invalid/schéma.json  ",
        "# yaml-language-server: $schema=x # \u{FFFD} a remark",
    ] {
        let text = format!("{line}\nenvironments: {{}}\n");
        assert_eq!(schema_line_for(Some(text.as_bytes())), format!("{line}\n"));
    }
    assert_eq!(
        schema_line_for(Some(SCHEMA.as_bytes())),
        format!("{SCHEMA}\n")
    );
    // A byte that is not UTF-8 before any break leaves the line incomplete, so none is kept.
    let mut cut = SCHEMA.as_bytes().to_vec();
    cut.push(0xC3);
    assert_eq!(schema_line_for(Some(&cut)), "");
}

/// A file whose schema line is ended by NEL, LS or PS loads before the import, and after it.
#[test]
fn an_import_over_a_schema_line_ended_by_nel_ls_or_ps_writes_a_file_that_loads() {
    let live = || config_routes(&[("200", json!({"a": 2}))]);
    for (name, c) in [("nel", '\u{85}'), ("ls", '\u{2028}'), ("ps", '\u{2029}')] {
        let dir = Dir::new(&format!("f2-{name}"));
        dir.write("rollout.yml", &format!("{SCHEMA}{c}{SINGLE_BODY}"));
        dir.bind(
            "production",
            &[("configs.InExperienceConfig", "InExperienceConfig")],
        );
        let before = dir.run(&["plan", "--env", "production"], &live());
        assert_eq!(before.code, 0, "{name}: {}", before.err);
        let import = dir.run(&["import", "--env", "production", "--no-files"], &live());
        assert_eq!(import.code, 0, "{name}: {}\n{}", import.out, import.err);
        let written = dir.read("rollout.yml");
        assert!(
            written.starts_with(&format!("{SCHEMA}\nenvironments:\n")),
            "{name}: {written:?}"
        );
        assert_eq!(written.matches("environments:").count(), 1, "{name}");
        let after = dir.run(&["plan", "--env", "production"], &live());
        assert_eq!(after.code, 0, "{name}: {}\n{written:?}", after.err);
    }
}

// ------------------------------------------------------------------------------------------------ L5

/// Every way-out command parses with the CLI's own definition, whatever the environment and the project are called,
/// and what it parses to is the name and the folder that were given.
#[test]
fn a_way_out_command_parses_with_the_clis_own_definition() {
    use clap::Parser;
    for (name, project) in [
        ("staging", "."),
        ("-x", "."),
        ("--env", "."),
        ("-x", "-games"),
        ("staging", "-shop"),
        ("qa env", "games/my game"),
        ("-qa env", "-my games"),
        ("it's", "shop"),
    ] {
        let printed = way_out(name, project);
        let argv = printed_argv(&printed);
        let cli = crate::Cli::try_parse_from(&argv)
            .unwrap_or_else(|error| panic!("{name:?} {project:?}: {printed}\n{error}"));
        let text = format!("{cli:?}");
        assert!(text.contains(&format!("{name:?}")), "{name:?}: {text}");
        if project != "." {
            assert!(
                text.contains(&format!("{project:?}")),
                "{project:?}: {text}"
            );
        }
    }
}

/// The form this replaces is refused by clap: it is why a value that starts with `-` is joined to its flag.
#[test]
fn a_name_that_starts_with_a_dash_is_joined_to_its_flag() {
    use clap::Parser;
    let printed = way_out("-x", ".");
    assert!(
        printed.contains("rollout state bind --env=-x assets.thing 555 --file-is-current"),
        "{printed}"
    );
    let apart = [
        "rollout",
        "state",
        "bind",
        "--env",
        "-x",
        "assets.thing",
        "555",
        "--file-is-current",
    ];
    assert!(crate::Cli::try_parse_from(apart).is_err());
    let given = way_out("staging", "-shop");
    assert!(
        given.contains("--env staging --project=-shop assets.thing"),
        "{given}"
    );
    // A name that does not start with `-` keeps the form it had.
    assert!(way_out("a-x", ".").contains("--env a-x assets.thing"));
}
