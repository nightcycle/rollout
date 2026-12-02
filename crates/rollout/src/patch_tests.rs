#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::{Path, PathBuf};

use rollout_http::testing::{FakeClock, FakeTransport};
use rollout_overlay::Origin;
use rollout_resources::ReadRef;
use rollout_state::{FileStore, State, StateStore};
use serde_json::json;

use crate::context::definitions;
use crate::run_with_input_and_patches;

/// 2026-12-01T00:00:00Z.
const NOW: u64 = 1_796_083_200;
const KEY: &str = "patch-test-key-placeholder";

const BASE: &str = "\
environments:
  production:
    universe: 100
    branches: [no-such-branch-xyz]
state: local
";

struct Outcome {
    code: i32,
    out: String,
    err: String,
    transport: FakeTransport,
}

struct Project(PathBuf);

impl Project {
    fn new() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/w-cli2/patch-scratch")
            .join(format!(
                "patch-{}-{stamp}-{}",
                std::process::id(),
                NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            ));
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

    fn exists(&self, name: &str) -> bool {
        self.0.join(name).exists()
    }

    /// `rollout <command...> --project <dir>`.
    fn run(&self, command: &[&str], transport: FakeTransport) -> Outcome {
        let dir = self.0.to_str().unwrap();
        let mut argv = vec!["rollout"];
        argv.extend_from_slice(command);
        argv.extend_from_slice(&["--project", dir]);
        run_argv(argv, transport)
    }

    fn patch_new(&self, args: &[&str]) -> Outcome {
        let mut command = vec!["patch", "new"];
        command.extend_from_slice(args);
        self.run(&command, FakeTransport::new())
    }

    fn write_state(&self, bindings: &[(&str, &str)]) {
        let mut state = State::new();
        for (label, id) in bindings {
            state.bind(label, id);
        }
        let store = FileStore::new(self.0.join(".rollout").join("state").join("production"));
        runtime().block_on(store.write(&state, None)).unwrap();
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/w-cli2/patch-scratch");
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
    (name == "ROLLOUT_API_KEY").then(|| KEY.to_owned())
}

fn run_argv(argv: Vec<&str>, transport: FakeTransport) -> Outcome {
    let mut out = Vec::new();
    let mut err = Vec::new();
    let code = runtime().block_on(run_with_input_and_patches(
        argv.into_iter().map(str::to_owned),
        &lookup,
        transport.clone(),
        FakeClock::new(),
        &mut std::io::empty(),
        &mut out,
        &mut err,
        None,
        &|| NOW,
    ));
    Outcome {
        code,
        out: String::from_utf8_lossy(&out).into_owned(),
        err: String::from_utf8_lossy(&err).into_owned(),
        transport,
    }
}

/// The second line `patch new` prints when it was not asked to record a verification.
const NEXT_STEP: &str = "Run rollout plan to check it. Once it comes back clean, run this command again with --verified --force to record the date.\n";

const PRICE: &str = "/priceInformation/defaultPriceInRobux";

#[test]
fn one_read_is_written_as_a_string_with_the_default_reason() {
    let project = Project::new();
    let read = format!("main:{PRICE}");
    let result = project.patch_new(&["fix", "--property", "pass.price", "--read", &read]);
    assert_eq!(result.code, 0, "{}", result.err);
    assert_eq!(result.out, format!("Wrote patches/fix.yml\n{NEXT_STEP}"));
    assert_eq!(
        project.read("patches/fix.yml"),
        format!(
            "rollout-patch:\n  reason: Read pass.price from main:{PRICE}.\n\
             resources:\n  pass:\n    properties:\n      price:\n        read: main:{PRICE}\n"
        )
    );
}

#[test]
fn two_reads_are_written_as_a_list_in_the_order_given() {
    let project = Project::new();
    let result = project.patch_new(&[
        "two",
        "--property",
        "pass.price",
        "--read",
        "main:/priceInformation/defaultPriceInRobux",
        "--read",
        "main:/priceInformation/enabledFeatures",
        "--reason",
        "Roblox moved the price.",
    ]);
    assert_eq!(result.code, 0, "{}", result.err);
    assert_eq!(
        project.read("patches/two.yml"),
        "rollout-patch:\n  reason: Roblox moved the price.\n\
         resources:\n  pass:\n    properties:\n      price:\n        read:\n          \
         - main:/priceInformation/defaultPriceInRobux\n          \
         - main:/priceInformation/enabledFeatures\n"
    );
}

#[test]
fn a_write_and_a_read_with_a_reason() {
    let project = Project::new();
    let result = project.patch_new(&[
        "both",
        "--property",
        "pass.name",
        "--read",
        "main:/name",
        "--write",
        "create:/name",
        "--write",
        "main:/name",
        "--reason",
        "Check it.",
    ]);
    assert_eq!(result.code, 0, "{}", result.err);
    assert_eq!(
        project.read("patches/both.yml"),
        "rollout-patch:\n  reason: Check it.\n\
         resources:\n  pass:\n    properties:\n      name:\n        read: main:/name\n        \
         write:\n          - create:/name\n          - main:/name\n"
    );
    let write_only = project.patch_new(&[
        "w",
        "--property",
        "pass.name",
        "--write",
        "create:/name",
        "--write",
        "main:/name",
    ]);
    assert_eq!(write_only.code, 0, "{}", write_only.err);
    assert_eq!(
        project.read("patches/w.yml"),
        "rollout-patch:\n  reason: Write pass.name to create:/name, main:/name.\n\
         resources:\n  pass:\n    properties:\n      name:\n        \
         write:\n          - create:/name\n          - main:/name\n"
    );
}

#[test]
fn a_property_name_with_dots_is_one_key_and_the_default_reason_states_both_changes() {
    let project = Project::new();
    let result = project.patch_new(&[
        "social",
        "--property",
        "experience.socialLinks.facebook.title",
        "--read",
        "cloud:/facebookSocialLink/title",
        "--write",
        "cloud:/facebookSocialLink/title",
    ]);
    assert_eq!(result.code, 0, "{}", result.err);
    let text = project.read("patches/social.yml");
    assert!(
        text.contains(
            "      socialLinks.facebook.title:\n        read: cloud:/facebookSocialLink/title\n"
        ),
        "{text}"
    );
    assert!(
        text.contains(
            "reason: Read experience.socialLinks.facebook.title from cloud:/facebookSocialLink/title. \
             Write experience.socialLinks.facebook.title to cloud:/facebookSocialLink/title.
"
        ),
        "{text}"
    );
}

#[test]
fn the_written_file_loads_and_changes_the_definition() {
    let project = Project::new();
    let result = project.patch_new(&[
        "load",
        "--property",
        "pass.price",
        "--read",
        "main:/priceInformation/other",
        "--read",
        "main:/priceInformation/defaultPriceInRobux",
    ]);
    assert_eq!(result.code, 0, "{}", result.err);
    let overlays = rollout_overlay::load_dir(&project.0.join("patches"), Origin::Project).unwrap();
    assert_eq!(overlays.len(), 1);
    assert_eq!(overlays[0].verified, None);
    let defs = definitions(&overlays).unwrap();
    let pass = defs.iter().find(|d| d.kind == "pass").unwrap();
    let read = &pass.property("price").unwrap().read;
    assert_eq!(
        read,
        &vec![
            ReadRef {
                source: "main".to_owned(),
                pointer: "/priceInformation/other".to_owned()
            },
            ReadRef {
                source: "main".to_owned(),
                pointer: PRICE.to_owned()
            },
        ]
    );
}

fn assert_refused(result: &Outcome, project: &Project, code: i32, needles: &[&str]) {
    assert_eq!(result.code, code, "out: {} err: {}", result.out, result.err);
    for needle in needles {
        assert!(result.err.contains(needle), "{needle}: {}", result.err);
    }
    assert!(!project.exists("patches"), "something was written");
    assert!(result.transport.requests().is_empty());
}

#[test]
fn an_unknown_kind_lists_the_kinds() {
    let project = Project::new();
    let result = project.patch_new(&["x", "--property", "nope.price", "--read", "main:/a"]);
    assert_refused(
        &result,
        &project,
        1,
        &["unknown kind `nope`", "kinds: ", "pass"],
    );
}

#[test]
fn an_unknown_property_lists_the_kinds_properties() {
    let project = Project::new();
    let result = project.patch_new(&["x", "--property", "pass.cost", "--read", "main:/a"]);
    assert_refused(
        &result,
        &project,
        1,
        &["`pass` has no property `cost`", "properties: ", "price"],
    );
}

#[test]
fn an_unknown_source_or_target_lists_the_valid_names() {
    let project = Project::new();
    let result = project.patch_new(&["x", "--property", "pass.price", "--read", "side:/a"]);
    assert_refused(
        &result,
        &project,
        1,
        &[
            "--read `side:/a`",
            "unknown name `side`",
            "valid names: item, main",
        ],
    );
    let result = project.patch_new(&["x", "--property", "pass.price", "--write", "side:/a"]);
    assert_refused(
        &result,
        &project,
        1,
        &["--write `side:/a`", "valid names: create, main"],
    );
    let result = project.patch_new(&["x", "--property", "pass.price", "--write", "item:/a"]);
    assert_refused(&result, &project, 1, &["unknown name `item`"]);
}

#[test]
fn a_malformed_reference_lists_the_valid_names() {
    let project = Project::new();
    for bad in ["main", "main:price", ":/a", "a/b:/c", "main:/a~2"] {
        let result = project.patch_new(&["x", "--property", "pass.price", "--read", bad]);
        assert_refused(
            &result,
            &project,
            1,
            &["expected `name:/pointer`", "item, main"],
        );
    }
    let result = project.patch_new(&["x", "--property", "pass.price", "--write", "main"]);
    assert_refused(
        &result,
        &project,
        1,
        &["expected `name:/pointer`", "create, main"],
    );
}

#[test]
fn usage_errors_exit_64() {
    let project = Project::new();
    let result = project.patch_new(&["x", "--property", "pass.price"]);
    assert_refused(
        &result,
        &project,
        64,
        &["--read, --write or --omitted-when-unset"],
    );
    for name in ["", "a b", "a.b", "../x", &"a".repeat(65)] {
        let result = project.patch_new(&[name, "--property", "pass.price", "--read", "main:/a"]);
        assert_refused(&result, &project, 64, &["not a valid patch name"]);
    }
    let result = project.patch_new(&["x", "--property", "price", "--read", "main:/a"]);
    assert_refused(&result, &project, 64, &["<kind>.<property>"]);
    let result = project.patch_new(&["x", "--read", "main:/a"]);
    assert_refused(&result, &project, 64, &[]);
    let result = project.patch_new(&[
        &"a".repeat(64),
        "--property",
        "pass.price",
        "--read",
        "main:/a",
    ]);
    assert_eq!(result.code, 0, "{}", result.err);
}

#[test]
fn a_project_that_is_not_a_directory_is_an_error() {
    let project = Project::new();
    let missing = project.0.join("missing");
    let result = run_argv(
        vec![
            "rollout",
            "patch",
            "new",
            "x",
            "--property",
            "pass.price",
            "--read",
            "main:/a",
            "--project",
            missing.to_str().unwrap(),
        ],
        FakeTransport::new(),
    );
    assert_eq!(result.code, 1);
    assert!(result.err.contains("is not a directory"), "{}", result.err);
}

#[test]
fn an_existing_file_is_kept_without_force_and_replaced_with_it() {
    let project = Project::new();
    let args = [
        "keep",
        "--property",
        "pass.name",
        "--read",
        "main:/name",
        "--reason",
        "first",
    ];
    assert_eq!(project.patch_new(&args).code, 0);
    let first = project.read("patches/keep.yml");
    let second_args = [
        "keep",
        "--property",
        "pass.name",
        "--read",
        "main:/description",
        "--reason",
        "second",
    ];
    let result = project.patch_new(&second_args);
    assert_eq!(result.code, 1);
    assert!(result.err.contains("already exists"), "{}", result.err);
    assert!(result.err.contains("--force"));
    assert_eq!(project.read("patches/keep.yml"), first);
    let mut forced = second_args.to_vec();
    forced.push("--force");
    let result = project.patch_new(&forced);
    assert_eq!(result.code, 0, "{}", result.err);
    let text = project.read("patches/keep.yml");
    assert!(text.contains("reason: second") && text.contains("main:/description"));
}

#[test]
fn a_pointer_the_spec_lacks_marks_the_property_undocumented() {
    let project = Project::new();
    let result = project.patch_new(&[
        "u",
        "--property",
        "pass.price",
        "--read",
        "main:/priceInRobux",
    ]);
    assert_eq!(result.code, 0, "{}", result.err);
    assert_eq!(
        result.out,
        format!(
            "The spec does not document that field, so the property is marked undocumented.\nWrote patches/u.yml\n{NEXT_STEP}"
        )
    );
    assert_eq!(
        project.read("patches/u.yml"),
        "rollout-patch:\n  reason: Read pass.price from main:/priceInRobux.\n\
         resources:\n  pass:\n    properties:\n      price:\n        \
         read: main:/priceInRobux\n        undocumented: true\n"
    );
    // A write pointer the spec lacks is treated the same way.
    let result = project.patch_new(&[
        "uw",
        "--property",
        "pass.description",
        "--write",
        "main:/priceInRobux",
    ]);
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(result.out.starts_with("The spec does not document"));
    assert!(
        project
            .read("patches/uw.yml")
            .contains("undocumented: true")
    );
}

#[test]
fn a_pointer_the_spec_has_is_not_marked() {
    let project = Project::new();
    let read = format!("main:{PRICE}");
    let result = project.patch_new(&["d", "--property", "pass.price", "--read", &read]);
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(!result.out.contains("undocumented"));
    assert!(!project.read("patches/d.yml").contains("undocumented"));
}

#[test]
fn a_patch_that_breaks_the_definition_in_another_way_writes_nothing() {
    let project = Project::new();
    // `activate` is a call with no body, so it takes no fields.
    let result = project.patch_new(&[
        "bad",
        "--property",
        "experience.voiceChat",
        "--write",
        "activate:/foo",
    ]);
    assert_refused(&result, &project, 1, &["activate"]);
    assert!(
        result.err.contains("would break") || result.err.contains("does not load"),
        "{}",
        result.err
    );
}

#[test]
fn existing_problems_in_other_patches_are_not_blamed_on_the_new_one() {
    let project = Project::new();
    project.write(
        "patches/older.yml",
        "rollout-patch:\n  reason: older\nresources:\n  pass:\n    properties:\n      name:\n        read: main:/nameOld\n",
    );
    let result = project.patch_new(&[
        "newer",
        "--property",
        "pass.description",
        "--read",
        "main:/description",
    ]);
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(!result.out.contains("undocumented"));
}

#[test]
fn the_project_needs_no_rollout_yml() {
    let project = Project::new();
    assert!(!project.exists("rollout.yml"));
    let result = project.patch_new(&["n", "--property", "pass.name", "--read", "main:/name"]);
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(result.transport.requests().is_empty());
}

#[test]
fn a_renamed_field_is_fixed_by_a_patch_alone() {
    let project = Project::new();
    project.write(
        "rollout.yml",
        &format!(
            "{BASE}passes:
  vip:
    price: 499
"
        ),
    );
    project.write_state(&[("passes.vip", "555")]);
    // Roblox renamed `defaultPriceInRobux`; the old field is simply gone.
    let renamed = || {
        let transport = FakeTransport::new();
        transport.push_json(
            200,
            json!({
                "gamePassId": 555,
                "name": "VIP",
                "isForSale": true,
                "priceInformation": {"defaultPrice": 499}
            }),
        );
        transport
    };

    let before = project.run(&["plan", "--env", "production"], renamed());
    assert_eq!(before.code, 0, "{}", before.err);
    assert!(before.out.contains("? price: skipped"), "{}", before.out);
    assert!(before.out.contains("1 property skipped."), "{}", before.out);
    assert!(!before.out.contains("price: 499"), "{}", before.out);
    assert!(
        before.err.contains(PRICE) && before.err.contains("no such field"),
        "the warning names the missing field: {}",
        before.err
    );
    assert!(
        before.err.ends_with(
            "If Roblox renamed a field, rollout patch new writes a patch for it.
"
        ),
        "{}",
        before.err
    );

    let fix = project.patch_new(&[
        "price-renamed",
        "--property",
        "pass.price",
        "--read",
        "main:/priceInformation/defaultPrice",
    ]);
    assert_eq!(fix.code, 0, "{}", fix.err);
    assert!(fix.transport.requests().is_empty());

    let after = project.run(&["plan", "--env", "production"], renamed());
    assert_eq!(after.code, 0, "{}", after.err);
    assert!(after.out.contains("Plan: no changes."), "{}", after.out);
    assert!(!after.out.contains("skipped"), "{}", after.out);
    assert!(
        !after.err.contains("renamed a field"),
        "a clean plan has no hint: {}",
        after.err
    );
}

#[test]
fn a_restructured_field_is_fixed_by_a_patch_alone() {
    let project = Project::new();
    project.write(
        "rollout.yml",
        &format!("{BASE}passes:\n  vip:\n    price: 499\n"),
    );
    project.write_state(&[("passes.vip", "555")]);
    let renamed = || {
        let transport = FakeTransport::new();
        transport.push_json(
            200,
            json!({
                "gamePassId": 555,
                "name": "VIP",
                "isForSale": true,
                "priceInformation": {"defaultPriceInRobux": {"robux": 499}}
            }),
        );
        transport
    };

    let before = project.run(&["plan", "--env", "production"], renamed());
    assert_eq!(before.code, 0, "{}", before.err);
    assert!(before.out.contains("? price: skipped"), "{}", before.out);
    assert!(before.out.contains("1 property skipped."), "{}", before.out);
    assert!(
        before
            .err
            .ends_with("If Roblox renamed a field, rollout patch new writes a patch for it.\n"),
        "{}",
        before.err
    );

    let fix = project.patch_new(&[
        "price-renamed",
        "--property",
        "pass.price",
        "--read",
        "main:/priceInformation/defaultPriceInRobux/robux",
    ]);
    assert_eq!(fix.code, 0, "{}", fix.err);
    assert!(fix.transport.requests().is_empty());

    let after = project.run(&["plan", "--env", "production"], renamed());
    assert_eq!(after.code, 0, "{}", after.err);
    assert!(after.out.contains("Plan: no changes."), "{}", after.out);
    assert!(!after.out.contains("skipped"), "{}", after.out);
    assert!(
        !after.err.contains("renamed a field"),
        "a clean plan has no hint: {}",
        after.err
    );
}

#[test]
fn omitted_when_unset_alone_is_a_change_with_its_own_default_reason() {
    let project = Project::new();
    let result = project.patch_new(&["om", "--property", "pass.price", "--omitted-when-unset"]);
    assert_eq!(result.code, 0, "{}", result.err);
    assert_eq!(result.out, format!("Wrote patches/om.yml\n{NEXT_STEP}"));
    assert_eq!(
        project.read("patches/om.yml"),
        "rollout-patch:\n  reason: Roblox leaves pass.price out of the response when it is not set.\n\
         resources:\n  pass:\n    properties:\n      price:\n        \
         omitted-when-unset: true\n"
    );
}

#[test]
fn omitted_when_unset_combines_with_read_and_write() {
    let project = Project::new();
    let result = project.patch_new(&[
        "both",
        "--property",
        "pass.name",
        "--read",
        "main:/name",
        "--write",
        "create:/name",
        "--write",
        "main:/name",
        "--omitted-when-unset",
    ]);
    assert_eq!(result.code, 0, "{}", result.err);
    assert_eq!(
        project.read("patches/both.yml"),
        "rollout-patch:\n  reason: Read pass.name from main:/name. Write pass.name to create:/name, main:/name. \
         Roblox leaves pass.name out of the response when it is not set.\n\
         resources:\n  pass:\n    properties:\n      name:\n        read: main:/name\n        \
         write:\n          - create:/name\n          - main:/name\n        omitted-when-unset: true\n"
    );
}

#[test]
fn after_the_patch_a_missing_field_reads_as_unset_and_plan_stops_skipping_it() {
    let project = Project::new();
    project.write(
        "rollout.yml",
        &format!(
            "{BASE}passes:
  vip:
    price: 499
"
        ),
    );
    project.write_state(&[("passes.vip", "555")]);
    let unset = || {
        let transport = FakeTransport::new();
        transport.push_json(
            200,
            json!({"gamePassId": 555, "name": "VIP", "isForSale": true, "priceInformation": {}}),
        );
        transport
    };
    let before = project.run(&["plan", "--env", "production"], unset());
    assert!(before.out.contains("? price: skipped"), "{}", before.out);

    let fix = project.patch_new(&[
        "price-unset",
        "--property",
        "pass.price",
        "--omitted-when-unset",
    ]);
    assert_eq!(fix.code, 0, "{}", fix.err);

    let after = project.run(&["plan", "--env", "production"], unset());
    assert_eq!(after.code, 0, "{}", after.err);
    assert!(!after.out.contains("skipped"), "{}", after.out);
    assert!(after.out.contains("price"), "{}", after.out);
    assert!(after.out.contains("499"), "{}", after.out);
    assert!(
        !after.err.contains("no such field"),
        "no warning: {}",
        after.err
    );
}

#[test]
fn a_patch_is_not_marked_verified_unless_asked() {
    let project = Project::new();
    let read = format!("main:{PRICE}");
    let result = project.patch_new(&["plain", "--property", "pass.price", "--read", &read]);
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(!project.read("patches/plain.yml").contains("verified"));
    let overlays = rollout_overlay::load_dir(&project.0.join("patches"), Origin::Project).unwrap();
    assert_eq!(overlays[0].verified, None);
}

#[test]
fn the_verified_flag_records_todays_date_and_says_so() {
    let project = Project::new();
    let read = format!("main:{PRICE}");
    let first = project.patch_new(&["checked", "--property", "pass.price", "--read", &read]);
    assert_eq!(first.code, 0, "{}", first.err);
    let again = project.patch_new(&[
        "checked",
        "--property",
        "pass.price",
        "--read",
        &read,
        "--verified",
        "--force",
    ]);
    assert_eq!(again.code, 0, "{}", again.err);
    assert_eq!(
        again.out,
        "Wrote patches/checked.yml\nRecorded verified: 2026-12-01.\n"
    );
    assert_eq!(
        project.read("patches/checked.yml"),
        format!(
            "rollout-patch:\n  reason: Read pass.price from main:{PRICE}.\n  verified: 2026-12-01\n\
             resources:\n  pass:\n    properties:\n      price:\n        read: main:{PRICE}\n"
        )
    );
    let overlays = rollout_overlay::load_dir(&project.0.join("patches"), Origin::Project).unwrap();
    assert_eq!(overlays[0].verified.as_deref(), Some("2026-12-01"));
}

// ------------------------------------------------------------------------ patch check

/// The definition part of a patch that moves the pass price to a field the built-in definition
/// does not read, and of one that restates what the built-in definition already says.
const MOVES_PART: &str = "resources:\n  pass:\n    properties:\n      price:\n        read: 'main:/priceInformation/other'\n";
const RESTATES_PART: &str = "resources:\n  pass:\n    properties:\n      price:\n        read: 'main:/priceInformation/defaultPriceInRobux'\n";
const MOVES_A_READ: &str = "rollout-patch: {reason: Roblox moved the price}\nresources:\n  pass:\n    properties:\n      price:\n        read: 'main:/priceInformation/other'\n";
const RESTATES_A_READ: &str = "rollout-patch: {reason: Already so}\nresources:\n  pass:\n    properties:\n      price:\n        read: 'main:/priceInformation/defaultPriceInRobux'\n";
/// A spec part that changes the document, and one the built-in overlays already made true.
const SPEC_CHANGES: &str =
    "operations:\n  'GET badges/v1/badges/{badgeId}': {summary: Local summary}\n";
const SPEC_STALE: &str = "operations:\n  'GET badges/v1/badges/{badgeId}': {security: []}\n";

fn check(project: &Project) -> Outcome {
    project.run(&["patch", "check"], FakeTransport::new())
}

fn line<'a>(outcome: &'a Outcome, name: &str) -> &'a str {
    outcome
        .out
        .lines()
        .find(|line| line.starts_with(&format!("{name} (project): ")))
        .unwrap_or_else(|| panic!("no line for {name}: {}", outcome.out))
}

#[test]
fn a_definition_patch_that_changes_a_read_is_active() {
    let project = Project::new();
    project.write("patches/moves.yml", MOVES_A_READ);
    let result = check(&project);
    assert_eq!(result.code, 0, "{}", result.err);
    assert_eq!(
        line(&result, "moves"),
        "moves (project): active - Roblox moved the price"
    );
}

#[test]
fn a_definition_patch_that_restates_the_built_in_definition_is_stale() {
    let project = Project::new();
    project.write("patches/restates.yml", RESTATES_A_READ);
    let result = check(&project);
    assert_eq!(result.code, 1, "{}", result.err);
    assert_eq!(
        line(&result, "restates"),
        "restates (project): stale - changes no definition; it can be deleted"
    );
}

#[test]
fn a_definition_patch_another_patch_already_makes_is_stale_whichever_it_is() {
    // Each says the same thing, so with the other applied, neither adds anything.
    let project = Project::new();
    project.write("patches/a.yml", MOVES_A_READ);
    project.write("patches/b.yml", MOVES_A_READ);
    let result = check(&project);
    assert_eq!(result.code, 1, "{}", result.err);
    assert!(line(&result, "a").contains("stale - changes no definition"));
    assert!(line(&result, "b").contains("stale - changes no definition"));
}

#[test]
fn a_patch_with_a_spec_part_and_a_definition_part_is_stale_only_when_both_are() {
    let cases = [
        (SPEC_CHANGES, MOVES_PART, false),
        (SPEC_CHANGES, RESTATES_PART, false),
        (SPEC_STALE, MOVES_PART, false),
        (SPEC_STALE, RESTATES_PART, true),
    ];
    for (index, (spec, definition, stale)) in cases.into_iter().enumerate() {
        let project = Project::new();
        let text = format!("rollout-patch: {{reason: Mixed}}\n{spec}{definition}");
        project.write("patches/mixed.yml", &text);
        let result = check(&project);
        let expected_code = i32::from(stale);
        assert_eq!(
            result.code, expected_code,
            "case {index}: {}\n{text}",
            result.out
        );
        let status = line(&result, "mixed");
        if stale {
            assert_eq!(
                status,
                "mixed (project): stale - changes neither the spec nor a definition; it can be deleted",
                "case {index}"
            );
        } else {
            assert_eq!(status, "mixed (project): active - Mixed", "case {index}");
        }
    }
}

#[test]
fn a_spec_only_patch_that_no_longer_changes_the_spec_still_prints_its_reason() {
    let project = Project::new();
    project.write(
        "patches/old.yml",
        &format!("rollout-patch: {{reason: Already public}}\n{SPEC_STALE}"),
    );
    let result = check(&project);
    assert_eq!(result.code, 1, "{}", result.err);
    assert_eq!(
        line(&result, "old"),
        "old (project): stale - Already public"
    );
}

#[test]
fn check_reads_the_patches_of_the_project_it_is_given_and_nothing_else() {
    let stale = Project::new();
    stale.write("patches/restates.yml", RESTATES_A_READ);
    let clean = Project::new();
    // A project with no patches folder at all lists the built-in overlays and is fine.
    let result = check(&clean);
    assert_eq!(result.code, 0, "{}", result.err);
    assert!(!result.out.contains("(project)"), "{}", result.out);
    assert!(result.out.contains("public-reads (built-in): active"));
    // The other project's stale patch is found by naming that project, from anywhere.
    let result = check(&stale);
    assert_eq!(result.code, 1, "{}", result.err);
    assert!(result.out.contains("restates (project): stale"));
    assert!(result.transport.requests().is_empty());
}

#[test]
fn check_names_a_broken_patch_in_the_project_it_is_given() {
    let project = Project::new();
    project.write("patches/broken.yml", "[");
    let result = check(&project);
    assert_eq!(result.code, 1);
    assert!(result.err.contains("broken.yml"), "{}", result.err);
    assert!(result.out.is_empty());
}
