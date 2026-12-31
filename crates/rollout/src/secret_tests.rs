#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! `rollout plan` and `rollout apply` with a secret: the lines the plan prints for a sealed value,
//! the `--rewrite` flag, and the exit code of each misuse. Every transport is a `RoutedTransport`
//! with a `FakeClock`, the project directory is a scratch directory of its own, and the value of
//! the variable is a distinctive text that no output may hold.

use std::io::Cursor;

use rbx_web::http::testing::{FakeClock, RoutedTransport};
use rbx_web::http::{HttpRequest, Method};
use serde_json::{Value, json};

use crate::apply_tests::{Project, runtime};
use crate::run_with_input_and_patches;

const KEY: &str = "fake-secret-key-never-real";
const PLAINTEXT: &str = "https://discord.example/api/webhooks/distinctive-plaintext-9031";
const NOW: u64 = 1_800_000_000;
/// The value, in base64: it must not be anywhere either.
const ENCODED: &str =
    "aHR0cHM6Ly9kaXNjb3JkLmV4YW1wbGUvYXBpL3dlYmhvb2tzL2Rpc3RpbmN0aXZlLXBsYWludGV4dC05MDMx";
/// 32 bytes, in base64: a key Roblox might hand out.
const PUBLIC_KEY: &str = "BQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQU=";

const PROJECT: &str =
    "secrets:\n  DISCORD_WEBHOOK:\n    value: { env: DISCORD }\n    domain: discord.com\n";

struct Run {
    code: i32,
    out: String,
    err: String,
    requests: Vec<HttpRequest>,
}

impl Run {
    fn writes(&self) -> Vec<&HttpRequest> {
        self.requests
            .iter()
            .filter(|r| r.method != Method::Get)
            .collect()
    }
}

fn lookup(name: &str) -> Option<String> {
    match name {
        "ROLLOUT_API_KEY" => Some(KEY.to_owned()),
        "DISCORD" => Some(PLAINTEXT.to_owned()),
        _ => None,
    }
}

fn without_variable(name: &str) -> Option<String> {
    (name == "ROLLOUT_API_KEY").then(|| KEY.to_owned())
}

/// The transport of a universe with the given secrets, and a key Roblox hands out.
fn transport(secrets: &[(&str, &str)]) -> RoutedTransport {
    transport_after(None, secrets)
}

/// As `transport`, but the first read of the list answers with `first`, and later ones with
/// `secrets`. With no `first`, every read answers with `secrets`.
fn transport_after(first: Option<&[(&str, &str)]>, secrets: &[(&str, &str)]) -> RoutedTransport {
    let transport = RoutedTransport::new();
    transport.route_json(
        Method::Get,
        "/secrets/public-key",
        200,
        json!({"secret": PUBLIC_KEY, "key_id": "key-1"}),
    );
    let listing = |items: &[(&str, &str)]| {
        let items: Vec<Value> = items
            .iter()
            .map(|(id, domain)| json!({"id": id, "domain": domain}))
            .collect();
        json!({"secrets": items, "nextPageCursor": null})
    };
    if let Some(first) = first {
        transport.route_json_times(Method::Get, "/secrets", 200, listing(first), 1);
    }
    transport.route_json(Method::Get, "/secrets", 200, listing(secrets));
    transport.route_json(
        Method::Post,
        "/secrets",
        200,
        json!({"id": "DISCORD_WEBHOOK"}),
    );
    transport.route_json(
        Method::Patch,
        "/secrets/DISCORD_WEBHOOK",
        200,
        json!({"id": "DISCORD_WEBHOOK"}),
    );
    transport
}

fn exec(
    command: &str,
    flags: &[&str],
    project: &Project,
    transport: &RoutedTransport,
    env: &dyn Fn(&str) -> Option<String>,
) -> Run {
    let mut argv = vec!["rollout", command, "--project", project.0.to_str().unwrap()];
    argv.extend_from_slice(&["--env", "production"]);
    argv.extend_from_slice(flags);
    let mut out = Vec::new();
    let mut err = Vec::new();
    let code = runtime().block_on(run_with_input_and_patches(
        argv.into_iter().map(str::to_owned),
        env,
        transport.clone(),
        FakeClock::new(),
        &mut Cursor::new(""),
        &mut out,
        &mut err,
        None,
        &|| NOW,
    ));
    assert!(transport.unmatched().is_empty(), "unmatched request");
    let run = Run {
        code,
        out: String::from_utf8(out).unwrap(),
        err: String::from_utf8(err).unwrap(),
        requests: transport.requests(),
    };
    for (what, text) in [("stdout", &run.out), ("stderr", &run.err)] {
        assert!(!text.contains(PLAINTEXT), "the value is on {what}");
        assert!(!text.contains(KEY), "the key is on {what}");
    }
    assert!(!run.out.contains(ENCODED) && !run.err.contains(ENCODED));
    run
}

#[test]
fn a_plan_names_the_variable_a_new_secret_is_sealed_from() {
    let project = Project::with(PROJECT);
    let run = exec("plan", &[], &project, &transport(&[]), &lookup);
    assert_eq!(run.code, 0, "{}", run.err);
    assert_eq!(
        run.out,
        "\
rollout plan: production (universe 100)

+ secrets.DISCORD_WEBHOOK (create)
    value: (sealed, from $DISCORD)
    domain: discord.com
        caution: Roblox refuses a change of domain that does not carry the value (seen live on 2026-12-01: Secret content required), so the value is sealed from its environment variable and sent again. If the variable holds a different value, the secret changes with the domain.

Plan: 1 to create.
"
    );
    assert!(run.writes().is_empty());
}

#[test]
fn a_plan_without_the_variable_says_so_and_has_nothing_to_create() {
    let project = Project::with(PROJECT);
    let run = exec("plan", &[], &project, &transport(&[]), &without_variable);
    assert_eq!(run.code, 0, "{}", run.err);
    assert!(
        run.out
            .contains("? value: skipped (the environment variable DISCORD is not set)\n"),
        "{}",
        run.out
    );
    assert!(run.out.ends_with("Plan: no changes. 1 property skipped.\n"));
}

#[test]
fn an_existing_secret_has_no_value_change_unless_it_is_rewritten() {
    let project = Project::with(PROJECT);
    let plain = exec(
        "plan",
        &[],
        &project,
        &transport(&[("DISCORD_WEBHOOK", "discord.com")]),
        &lookup,
    );
    assert_eq!(plain.code, 0, "{}", plain.err);
    assert_eq!(
        plain.out,
        "rollout plan: production (universe 100)\n\nPlan: no changes.\n"
    );

    let rewrite = exec(
        "plan",
        &["--rewrite", "secrets.DISCORD_WEBHOOK.value"],
        &project,
        &transport(&[("DISCORD_WEBHOOK", "discord.com")]),
        &lookup,
    );
    assert_eq!(rewrite.code, 0, "{}", rewrite.err);
    assert_eq!(
        rewrite.out,
        "\
rollout plan: production (universe 100)

~ secrets.DISCORD_WEBHOOK
    value: (sealed, from $DISCORD; sent again because of --rewrite)

Plan: 1 to update.
"
    );
}

#[test]
fn a_rewrite_may_be_repeated() {
    let project = Project::with(PROJECT);
    let run = exec(
        "plan",
        &[
            "--rewrite",
            "secrets.DISCORD_WEBHOOK.value",
            "--rewrite",
            "secrets.DISCORD_WEBHOOK.value",
        ],
        &project,
        &transport(&[("DISCORD_WEBHOOK", "discord.com")]),
        &lookup,
    );
    assert_eq!(run.code, 0, "{}", run.err);
    assert_eq!(run.out.matches("value: (sealed").count(), 1);
}

#[test]
fn the_json_plan_has_the_name_of_the_variable_and_never_its_value() {
    let project = Project::with(PROJECT);
    let run = exec("plan", &["--json"], &project, &transport(&[]), &lookup);
    assert_eq!(run.code, 0, "{}", run.err);
    let plan: Value = serde_json::from_str(&run.out).unwrap();
    let secret = plan["resources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["address"] == "secrets.DISCORD_WEBHOOK")
        .unwrap();
    let change = &secret["changes"][0];
    assert_eq!(change["name"], "value");
    assert_eq!(change["to"], json!({"env": "DISCORD"}));
    assert_eq!(change["from"], Value::Null);
}

#[test]
fn a_misused_rewrite_is_a_usage_error_for_plan_and_for_apply() {
    for (flags, said) in [
        (
            vec!["--rewrite", "DISCORD"],
            "--rewrite DISCORD: write <section>.<label>.<property>",
        ),
        (
            vec!["--rewrite", "secrets.NOPE.value"],
            "--rewrite secrets.NOPE.value: no item of that name is in rollout.yml",
        ),
        (
            vec!["--rewrite", "secrets.DISCORD_WEBHOOK.nope"],
            "a secret has no property `nope`",
        ),
        (
            vec!["--rewrite", "secrets.DISCORD_WEBHOOK.domain"],
            "`domain` is not a sealed property",
        ),
    ] {
        for command in ["plan", "apply"] {
            let project = Project::with(PROJECT);
            let mut flags = flags.clone();
            if command == "apply" {
                flags.push("--yes");
            }
            let run = exec(
                command,
                &flags,
                &project,
                &transport(&[("DISCORD_WEBHOOK", "discord.com")]),
                &lookup,
            );
            assert_eq!(run.code, 64, "{command} {flags:?}: {}", run.err);
            assert!(run.err.contains(said), "{command}: {}", run.err);
            assert!(run.err.contains("error: --rewrite "), "{}", run.err);
            assert!(run.writes().is_empty(), "{command}");
        }
    }
}

#[test]
fn a_rewrite_of_a_secret_that_is_not_on_roblox_yet_is_a_usage_error() {
    for command in ["plan", "apply"] {
        let project = Project::with(PROJECT);
        let mut flags = vec!["--rewrite", "secrets.DISCORD_WEBHOOK.value"];
        if command == "apply" {
            flags.push("--yes");
        }
        let run = exec(command, &flags, &project, &transport(&[]), &lookup);
        assert_eq!(run.code, 64, "{command}: {}", run.err);
        assert!(
            run.err
                .contains("secrets.DISCORD_WEBHOOK does not exist on Roblox yet"),
            "{}",
            run.err
        );
        assert!(run.writes().is_empty());
    }
}

#[test]
fn a_literal_value_in_the_project_is_refused_with_its_location() {
    let project = Project::with(&format!(
        "secrets:\n  DISCORD_WEBHOOK:\n    value: \"{PLAINTEXT}\"\n"
    ));
    let run = exec("plan", &[], &project, &transport(&[]), &lookup);
    assert_eq!(run.code, 1);
    assert!(
        run.err.ends_with(
            "error: secrets.DISCORD_WEBHOOK.value: a secret's value is not written in rollout.yml; name an environment variable: value: { env: NAME }\n"
        ),
        "{}",
        run.err
    );
    assert!(run.requests.is_empty());
}

#[test]
fn apply_creates_a_secret_and_reports_its_value_as_written() {
    let project = Project::with(PROJECT);
    // Roblox's list has no secret when the plan reads it, and has it when the apply reads it back.
    let transport = transport_after(Some(&[]), &[("DISCORD_WEBHOOK", "discord.com")]);
    let run = exec("apply", &["--yes"], &project, &transport, &lookup);
    assert_eq!(run.code, 0, "{}\n{}", run.out, run.err);
    let writes = run.writes();
    assert_eq!(writes.len(), 1, "{writes:?}");
    assert_eq!(writes[0].method, Method::Post);
    assert!(
        run.out.contains(
            "secrets.DISCORD_WEBHOOK: created (id DISCORD_WEBHOOK)\n    wrote: value, domain\n"
        ),
        "{}",
        run.out
    );
    assert!(!run.out.contains("unconfirmed"), "{}", run.out);
}

#[test]
fn apply_with_a_rewrite_sends_the_value_again_and_nothing_else() {
    let project = Project::with(PROJECT);
    let transport = transport(&[("DISCORD_WEBHOOK", "discord.com")]);
    let run = exec(
        "apply",
        &["--yes", "--rewrite", "secrets.DISCORD_WEBHOOK.value"],
        &project,
        &transport,
        &lookup,
    );
    assert_eq!(run.code, 0, "{}\n{}", run.out, run.err);
    let writes = run.writes();
    assert_eq!(writes.len(), 1, "{writes:?}");
    assert_eq!(writes[0].method, Method::Patch);
    assert!(
        run.out
            .contains("secrets.DISCORD_WEBHOOK: updated\n    wrote: value\n"),
        "{}",
        run.out
    );
}

#[test]
fn a_changed_domain_is_planned_with_the_value_under_it_as_its_variable_and_the_caution() {
    let project = Project::with(PROJECT);
    let run = exec(
        "plan",
        &[],
        &project,
        &transport(&[("DISCORD_WEBHOOK", "old.example")]),
        &lookup,
    );
    assert_eq!(run.code, 0, "{}", run.err);
    assert_eq!(
        run.out,
        "\
rollout plan: production (universe 100)

~ secrets.DISCORD_WEBHOOK
    domain: old.example \u{2192} discord.com
        sent with it:
            value: (sealed, from $DISCORD)
        caution: Roblox refuses a change of domain that does not carry the value (seen live on 2026-12-01: Secret content required), so the value is sealed from its environment variable and sent again. If the variable holds a different value, the secret changes with the domain.

Plan: 1 to update.
"
    );
    let json = exec(
        "plan",
        &["--json"],
        &project,
        &transport(&[("DISCORD_WEBHOOK", "old.example")]),
        &lookup,
    );
    let value: Value = serde_json::from_str(&json.out).unwrap();
    let resource = value["resources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["address"] == "secrets.DISCORD_WEBHOOK")
        .unwrap();
    let change = &resource["changes"][0];
    assert_eq!(change["name"], "domain");
    assert_eq!(
        change["sentWith"],
        json!([{"name": "value", "value": "DISCORD", "from": "environment"}])
    );
    assert!(
        change["caution"]
            .as_str()
            .unwrap()
            .contains("Secret content required")
    );
    // The plain output and the JSON carry neither the value nor the sealed text (`exec` checks).
}
