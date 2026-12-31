#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Round 65: an environment's override that names a `$json` file counts. Each case is run twice through the
//! command's own entry point, once with the value written inline and once in a `$json` file, and the plan's output and
//! the requests an apply sends are the same. Every request goes to a `RoutedTransport`, with made-up credentials:
//! nothing here can open a connection. Nothing here has been run against Roblox.

use std::path::{Path, PathBuf};

use rbx_web::http::testing::{FakeClock, RoutedTransport};
use rbx_web::http::{Body, HttpRequest, Method};
use rollout_state::{FileStore, State, StateStore};
use serde_json::{Value, json};

use crate::run_with_input_and_patches;

const NOW: u64 = 1_800_000_000;

const KEY: &str = "r65-placeholder-key-not-a-credential";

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
                "round65-{name}-{}-{}",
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
    requests: Vec<HttpRequest>,
}

/// What Roblox has for the config repository of a universe, and the calls an apply makes.
fn config_routes(universe: &str, live_entries: &Value) -> RoutedTransport {
    let t = RoutedTransport::new();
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
        json!({"entries": live_entries, "conditionalRules": null, "metadata": {"configVersion": 3}}),
    );
    t
}

/// The writes a run sent: method, URL and the JSON body.
fn sent(ran: &Ran) -> Vec<(String, String, Value)> {
    ran.requests
        .iter()
        .filter(|r| r.method != Method::Get)
        .map(|r| {
            let body = match &r.body {
                Some(Body::Json(value)) => value.clone(),
                Some(other) => json!(format!("{other:?}")),
                None => Value::Null,
            };
            (format!("{:?}", r.method), r.url.clone(), body)
        })
        .collect()
}

/// The body of the one `draft:overwrite` a run sent.
fn overwrite(ran: &Ran) -> Value {
    let found: Vec<Value> = sent(ran)
        .into_iter()
        .filter(|(method, url, _)| method == "Put" && url.contains("draft:overwrite"))
        .map(|(_, _, body)| body)
        .collect();
    assert_eq!(found.len(), 1, "{found:?}\n{}", ran.err);
    found[0].clone()
}

fn plan_of(ran: &Ran) -> Value {
    serde_json::from_str(&ran.out).unwrap_or(Value::Null)
}

/// The change a plan offers for the config's property.
fn planned(ran: &Ran, property: &str) -> Value {
    plan_of(ran)["resources"]
        .as_array()
        .and_then(|all| {
            all.iter()
                .find(|r| r["address"] == "configs.InExperienceConfig")
        })
        .and_then(|config| {
            config["changes"]
                .as_array()?
                .iter()
                .find(|change| change["name"] == property)
                .map(|change| change["to"].clone())
        })
        .unwrap_or(Value::Null)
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

/// Runs the plan (as JSON) and then the apply of both projects against the same Roblox, and says that what they print
/// and what they send is the same. Returns the body of the overwrite the inline project sent.
fn same_plan_and_apply(inline: &Dir, from_file: &Dir, live: &Value) -> Value {
    let args = ["plan", "--env", "staging", "--json"];
    let plan_inline = inline.run(&args, &config_routes("200", live));
    let plan_file = from_file.run(&args, &config_routes("200", live));
    assert_eq!(plan_inline.code, 0, "{}", plan_inline.err);
    assert_eq!(plan_file.code, 0, "{}", plan_file.err);
    assert_eq!(plan_file.out, plan_inline.out);
    assert_eq!(plan_file.err, plan_inline.err);
    assert!(sent(&plan_file).is_empty());

    let args = ["apply", "--env", "staging", "--yes"];
    let apply_inline = inline.run(&args, &config_routes("200", live));
    let apply_file = from_file.run(&args, &config_routes("200", live));
    assert_eq!(apply_inline.code, 0, "{}", apply_inline.err);
    assert_eq!(apply_file.code, 0, "{}", apply_file.err);
    assert_eq!(sent(&apply_file), sent(&apply_inline));
    assert_eq!(apply_file.out, apply_inline.out);
    assert!(
        sent(&apply_file)
            .iter()
            .any(|(method, url, _)| method == "Post" && url.contains("/publish")),
        "{:?}",
        sent(&apply_file)
    );
    overwrite(&apply_inline)
}

const LIVE: fn() -> Value = || json!({"a": 1, "b": 2, "c": 3});

/// The base has entries and the override names a file: the file's value is merged over the base, as the inline value is.
#[test]
fn an_override_file_is_merged_over_a_base_with_entries_as_the_inline_value_is() {
    let base = "    entries: { a: 1, b: 2, c: 3 }\n";
    let inline = project("a-inline", "          entries: { a: 5 }\n", base);
    let from_file = project(
        "a-file",
        "          entries: { $json: configs/staging.json }\n",
        base,
    );
    from_file.write("configs/staging.json", "{\"a\": 5}\n");
    let put = same_plan_and_apply(&inline, &from_file, &LIVE());
    assert_eq!(put["entries"], json!({"a": 5, "b": 2, "c": 3}));
    let plan = from_file.run(
        &["plan", "--env", "staging", "--json"],
        &config_routes("200", &LIVE()),
    );
    assert_eq!(
        planned(&plan, "entries"),
        json!({"a": 5, "b": 2, "c": 3}),
        "{}",
        plan.out
    );
    assert!(!plan.out.contains("$json"), "{}", plan.out);
}

/// The base sets no entries: the override's file is the property's only value, and the entries are the file's, not a map
/// with one entry named `$json`.
#[test]
fn an_override_file_where_the_base_sets_no_entries_sends_the_files_entries() {
    let base = "    conditionalRules: { rules: {}, rulesOrder: [] }\n";
    let inline = project(
        "b-inline",
        "          entries: { a: 1, b: 2, c: 9 }\n",
        base,
    );
    let from_file = project(
        "b-file",
        "          entries: { $json: configs/staging.json }\n",
        base,
    );
    from_file.write("configs/staging.json", "{\"a\": 1, \"b\": 2, \"c\": 9}\n");
    let put = same_plan_and_apply(&inline, &from_file, &LIVE());
    assert_eq!(put["entries"], json!({"a": 1, "b": 2, "c": 9}));
}

/// Both the base and the override name files.
#[test]
fn a_base_file_and_an_override_file_merge_as_the_two_inline_values_do() {
    let inline = project(
        "c-inline",
        "          entries: { a: 5 }\n",
        "    entries: { a: 1, b: 2, c: 3 }\n",
    );
    let from_file = project(
        "c-file",
        "          entries: { $json: configs/staging.json }\n",
        "    entries: { $json: configs/base.json }\n",
    );
    from_file.write("configs/base.json", "{\"a\": 1, \"b\": 2, \"c\": 3}\n");
    from_file.write("configs/staging.json", "{\"a\": 5}\n");
    let put = same_plan_and_apply(&inline, &from_file, &LIVE());
    assert_eq!(put["entries"], json!({"a": 5, "b": 2, "c": 3}));
    // Production has no override and plans the base file's value, which Roblox has: no change.
    let plan = from_file.run(
        &["plan", "--env", "production", "--json"],
        &config_routes("100", &LIVE()),
    );
    assert_eq!(plan.code, 0, "{}", plan.err);
    assert_eq!(planned(&plan, "entries"), Value::Null, "{}", plan.out);
}

/// The override names files for `conditionalRules.rules` and `conditionalRules.rulesOrder`.
#[test]
fn override_files_for_the_rules_and_their_order_are_sent_as_the_inline_values_are() {
    let base =
        "    entries: { a: 1, b: 2, c: 3 }\n    conditionalRules: { rules: {}, rulesOrder: [] }\n";
    let rules = "{\"r1\": {\"tokens\": [{\"type\": \"PlaceId\", \"values\": [\"1\"]}], \"overrides\": {\"a\": 9}}}";
    let inline = project(
        "d-inline",
        &format!(
            "          conditionalRules:\n            rules: {rules}\n            rulesOrder: [r1]\n"
        ),
        base,
    );
    let from_file = project(
        "d-file",
        "          conditionalRules:\n            rules: { $json: configs/rules.json }\n            rulesOrder: { $json: configs/order.json }\n",
        base,
    );
    from_file.write("configs/rules.json", &format!("{rules}\n"));
    from_file.write("configs/order.json", "[\"r1\"]\n");
    let put = same_plan_and_apply(&inline, &from_file, &LIVE());
    assert_eq!(put["conditionalRules"]["rulesOrder"], json!(["r1"]));
    assert_eq!(
        put["conditionalRules"]["rules"]["r1"]["overrides"],
        json!({"a": 9})
    );
    let plan = from_file.run(
        &["plan", "--env", "staging", "--json"],
        &config_routes("200", &LIVE()),
    );
    assert!(!plan.out.contains("$json"), "{}", plan.out);
}

/// The base comes from a fragment.
#[test]
fn an_override_file_over_a_base_from_a_fragment_is_merged_as_the_inline_value_is() {
    let inline = Dir::new("e-inline");
    inline.write(
        "rollout.yml",
        &format!(
            "{ENVIRONMENTS}    overrides:\n      configs:\n        InExperienceConfig:\n          entries: {{ a: 5 }}\nstate: local\nconfigs:\n  $include: configs/*.config.yml\n"
        ),
    );
    inline.write(
        "configs/InExperienceConfig.config.yml",
        "entries: { a: 1, b: 2, c: 3 }\n",
    );
    let from_file = Dir::new("e-file");
    from_file.write(
        "rollout.yml",
        &format!(
            "{ENVIRONMENTS}    overrides:\n      configs:\n        InExperienceConfig:\n          entries: {{ $json: data/staging.json }}\nstate: local\nconfigs:\n  $include: configs/*.config.yml\n"
        ),
    );
    from_file.write(
        "configs/InExperienceConfig.config.yml",
        "entries: { a: 1, b: 2, c: 3 }\n",
    );
    from_file.write("data/staging.json", "{\"a\": 5}\n");
    for dir in [&inline, &from_file] {
        dir.bind(
            "staging",
            &[("configs.InExperienceConfig", "InExperienceConfig")],
        );
    }
    let put = same_plan_and_apply(&inline, &from_file, &LIVE());
    assert_eq!(put["entries"], json!({"a": 5, "b": 2, "c": 3}));
}

/// After an additional import, the next plan uses the file's value, and the file's `$json` is still in `rollout.yml`.
#[test]
fn after_an_additional_import_the_next_plan_uses_the_files_value() {
    let dir = project(
        "f-import",
        "          entries: { $json: configs/staging.json }\n",
        "    entries: { a: 1, b: 2, c: 3 }\n",
    );
    dir.write("configs/staging.json", "{\"a\": 5}\n");
    let live = json!({"a": 7, "b": 2, "c": 3});
    let before = dir.run(
        &["plan", "--env", "staging", "--json"],
        &config_routes("200", &live),
    );
    assert_eq!(
        planned(&before, "entries"),
        json!({"a": 5, "b": 2, "c": 3}),
        "{}",
        before.out
    );
    let import = dir.run(
        &["import", "--env", "staging", "--no-files"],
        &config_routes("200", &live),
    );
    assert_eq!(import.code, 0, "{}\n{}", import.out, import.err);
    // Import never writes a value into a file or in place of a `$json`: the override still names it.
    let yml = dir.read("rollout.yml");
    assert!(yml.contains("$json: configs/staging.json"), "{yml}");
    assert_eq!(dir.read("configs/staging.json"), "{\"a\": 5}\n");
    let after = dir.run(
        &["plan", "--env", "staging", "--json"],
        &config_routes("200", &live),
    );
    assert_eq!(after.code, 0, "{}", after.err);
    assert_eq!(
        planned(&after, "entries"),
        json!({"a": 5, "b": 2, "c": 3}),
        "{}",
        after.out
    );
    assert_eq!(after.out, before.out);
}

/// `check` reads the project as the inline value gives it: the same calls.
#[test]
fn check_reads_the_override_file_as_the_inline_value() {
    let base = "    entries: { a: 1, b: 2, c: 3 }\n";
    let inline = project("check-inline", "          entries: { a: 5 }\n", base);
    let from_file = project(
        "check-file",
        "          entries: { $json: configs/staging.json }\n",
        base,
    );
    from_file.write("configs/staging.json", "{\"a\": 5}\n");
    let args = ["check", "--env", "staging", "--kind", "config", "--json"];
    let a = inline.run(&args, &config_routes("200", &LIVE()));
    let b = from_file.run(&args, &config_routes("200", &LIVE()));
    assert_eq!(b.code, a.code, "{}", b.err);
    assert_eq!(b.out, a.out);
    let urls = |ran: &Ran| -> Vec<String> { ran.requests.iter().map(|r| r.url.clone()).collect() };
    assert!(
        urls(&b)
            .iter()
            .any(|url| url.contains("InExperienceConfig")),
        "{:?}",
        urls(&b)
    );
    assert_eq!(urls(&b), urls(&a));
}

/// A `$json` file whose value is `null` removes the property the base sets, as an inline `null` does: what `doctor`
/// reports of the project is what it reports of the inline value, and not of a map that has a key `$json`.
#[test]
fn doctor_reads_the_override_file_as_the_inline_value() {
    let base =
        "    entries: { a: 1, b: 2, c: 3 }\n    conditionalRules: { rules: {}, rulesOrder: [] }\n";
    for (name, inline_value, file_value) in [
        ("object", "{ a: 5 }", "{\"a\": 5}\n"),
        ("null", "null", "null\n"),
    ] {
        let inline = project(
            &format!("doctor-inline-{name}"),
            &format!("          entries: {inline_value}\n"),
            base,
        );
        let from_file = project(
            &format!("doctor-file-{name}"),
            "          entries: { $json: configs/staging.json }\n",
            base,
        );
        from_file.write("configs/staging.json", file_value);
        let args = ["doctor", "--env", "staging", "--offline", "--json"];
        let t = RoutedTransport::new();
        let a = inline.run(&args, &t);
        let b = from_file.run(&args, &t);
        assert_eq!(b.code, a.code, "{name}: {}", b.err);
        assert_eq!(b.out, a.out, "{name}");
        assert_eq!(b.err, a.err, "{name}");
    }
}

/// A `$json` file whose value is `null` is the same as an inline `null` for the plan too: the property is not sent.
#[test]
fn a_null_override_file_removes_the_property_as_an_inline_null_does() {
    let base = "    entries: { a: 1, b: 2, c: 3 }\n";
    let inline = project("null-inline", "          entries: null\n", base);
    let from_file = project(
        "null-file",
        "          entries: { $json: configs/none.json }\n",
        base,
    );
    from_file.write("configs/none.json", "null\n");
    let args = ["plan", "--env", "staging", "--json"];
    let a = inline.run(&args, &config_routes("200", &LIVE()));
    let b = from_file.run(&args, &config_routes("200", &LIVE()));
    assert_eq!(b.code, a.code, "{}", b.err);
    assert_eq!(b.out, a.out);
}

/// What the command prints for an engine error that names a command needing `--env` says which environment it is for.
#[test]
fn an_engine_message_that_needs_the_environment_names_this_one() {
    let environment = rollout_engine::Environment {
        name: "staging".to_owned(),
        universe: "200".to_owned(),
        branches: Vec::new(),
        overrides: None,
    };
    let error = rollout_engine::EngineError::Invalid {
        location: "assets.thing.file".to_owned(),
        message: format!(
            "the file: refused. record it with `rollout state bind {} assets.thing 555 --file-is-current`",
            rollout_engine::THIS_ENVIRONMENT_FLAG
        ),
    };
    let text = crate::plan::engine_message(
        &error,
        &rollout_engine::Origins::default(),
        &environment,
        Path::new("."),
    );
    assert!(
        text.contains("`rollout state bind --env staging assets.thing 555 --file-is-current`"),
        "{text}"
    );
    assert!(!text.contains("<this environment>"), "{text}");
    // A message that does not name it is as it was.
    let other = rollout_engine::EngineError::Invalid {
        location: "passes.vip.price".to_owned(),
        message: "unknown property".to_owned(),
    };
    assert_eq!(
        crate::plan::engine_message(
            &other,
            &rollout_engine::Origins::default(),
            &environment,
            Path::new(".")
        ),
        other.to_string()
    );
}
