use std::path::{Path, PathBuf};

use rollout_state::FileBinding;
use serde_json::{Map, json};

use super::*;
use crate::testing::{TestClient, client, definition};

fn sections(value: Value) -> Map<String, Value> {
    value.as_object().cloned().unwrap()
}

fn dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../target/w-engine-plan-tests")
}

async fn run(
    client: &TestClient,
    kinds: &[&str],
    project: Value,
    state: &State,
) -> Result<Plan, EngineError> {
    let definitions: Vec<Definition> = kinds.iter().map(|k| definition(k)).collect();
    let project = sections(project);
    plan(
        client,
        &PlanInput {
            definitions: &definitions,
            sections: &project,
            state,
            universe: "100",
            project_dir: &dir(),
            other_tables: &[],
            unknown_tables: &[],
        },
    )
    .await
}

fn cloud_body() -> Value {
    json!({
        "path": "universes/100",
        "displayName": "My Game",
        "visibility": "PRIVATE",
        "desktopEnabled": true,
        "mobileEnabled": true,
        "tabletEnabled": false,
        "consoleEnabled": false,
        "vrEnabled": false,
        "voiceChatEnabled": false,
        "discordSocialLink": {"title": "Join us", "uri": "https://discord.gg/x"}
    })
}

fn pass_body(name: &str, price: i64) -> Value {
    json!({
        "gamePassId": 555,
        "name": name,
        "description": null,
        "isForSale": true,
        "priceInformation": {"defaultPriceInRobux": price},
        "isManagedPricingEnabled": null,
        "isTrialEnabled": null,
        "iconAssetId": 123
    })
}

fn bound(label: &str, id: &str) -> State {
    let mut state = State::new();
    state.bind(label, id);
    state
}

fn find<'a>(plan: &'a Plan, address: &str) -> &'a ResourcePlan {
    plan.resources
        .iter()
        .find(|r| r.address == address)
        .unwrap()
}

#[tokio::test]
async fn experience_with_nothing_set_makes_no_calls() {
    let (client, transport) = client();
    let plan = run(&client, &["experience"], json!({}), &State::new())
        .await
        .unwrap();
    assert!(transport.requests().is_empty());
    assert_eq!(plan.resources.len(), 1);
    let r = &plan.resources[0];
    assert_eq!(
        (r.address.as_str(), r.id.as_deref()),
        ("experience", Some("100"))
    );
    assert_eq!(r.action, Action::None);
    assert!(r.changes.is_empty() && r.skipped.is_empty());
    assert!(!plan.has_changes());
}

#[tokio::test]
async fn experience_voice_chat_equal_and_different() {
    let (client, transport) = client();
    transport.push_json(200, cloud_body());
    let same = run(
        &client,
        &["experience"],
        json!({"experience": {"voiceChat": false}}),
        &State::new(),
    )
    .await
    .unwrap();
    assert_eq!(same.resources[0].action, Action::None);

    transport.push_json(200, cloud_body());
    let different = run(
        &client,
        &["experience"],
        json!({"experience": {"voiceChat": true}}),
        &State::new(),
    )
    .await
    .unwrap();
    let r = &different.resources[0];
    assert_eq!(r.action, Action::Update);
    assert_eq!(r.changes.len(), 1);
    assert_eq!(r.changes[0].name, "voiceChat");
    assert_eq!(r.changes[0].from, Some(json!(false)));
    assert_eq!(r.changes[0].to, json!(true));
    assert!(different.has_changes());
}

#[tokio::test]
async fn experience_devices_as_flags() {
    let (client, transport) = client();
    transport.push_json(200, cloud_body());
    let same = run(
        &client,
        &["experience"],
        json!({"experience": {"devices": ["mobile", "desktop"]}}),
        &State::new(),
    )
    .await
    .unwrap();
    assert_eq!(same.resources[0].action, Action::None);

    transport.push_json(200, cloud_body());
    let different = run(
        &client,
        &["experience"],
        json!({"experience": {"devices": ["desktop", "console"]}}),
        &State::new(),
    )
    .await
    .unwrap();
    let c = &different.resources[0].changes[0];
    assert_eq!(c.from, Some(json!(["desktop", "mobile"])));
    assert_eq!(c.to, json!(["console", "desktop"]));
}

#[tokio::test]
async fn experience_nested_social_link() {
    let (client, transport) = client();
    transport.push_json(200, cloud_body());
    let plan = run(
        &client,
        &["experience"],
        // The title and the address are written together, so the project sets both.
        json!({"experience": {"socialLinks": {"discord": {
            "title": "Chat with us",
            "uri": "https://discord.gg/x"
        }}}}),
        &State::new(),
    )
    .await
    .unwrap();
    let c = &plan.resources[0].changes[0];
    assert_eq!(plan.resources[0].changes.len(), 1);
    assert_eq!(c.name, "socialLinks.discord.title");
    assert_eq!(c.from, Some(json!("Join us")));
    assert_eq!(c.to, json!("Chat with us"));
}

#[tokio::test]
async fn experience_read_only_property_is_invalid() {
    let (client, transport) = client();
    let err = run(
        &client,
        &["experience"],
        json!({"experience": {"name": "New"}}),
        &State::new(),
    )
    .await
    .unwrap_err();
    assert!(
        matches!(&err, EngineError::Invalid { location, message }
        if location == "experience.name" && message.contains("read-only")),
        "{err}"
    );
    assert!(transport.requests().is_empty());
}

#[tokio::test]
async fn unknown_property_suggests_the_nearest() {
    let (client, _) = client();
    let err = run(
        &client,
        &["experience"],
        json!({"experience": {"visibilty": "public"}}),
        &State::new(),
    )
    .await
    .unwrap_err();
    assert!(
        matches!(&err, EngineError::Invalid { location, message }
        if location == "experience.visibilty" && message.contains("`visibility`")),
        "{err}"
    );

    let err = run(
        &client,
        &["pass"],
        json!({"passes": {"vip": {"zzzzzzzzzzzzzzz": 1}}}),
        &State::new(),
    )
    .await
    .unwrap_err();
    assert!(
        matches!(&err, EngineError::Invalid { location, message }
        if location == "passes.vip.zzzzzzzzzzzzzzz" && !message.contains("did you mean")),
        "{err}"
    );
}

const EXTRA_MESSAGE: &str = "rollout has no pass-through fields. To use a field rollout does not know, add it as a property in a patch file under patches/ (see docs/guide/when-roblox-changes.md).";

#[tokio::test]
async fn extra_key_under_a_resource_is_an_error_at_the_resource_and_no_request_is_made() {
    let (client, transport) = client();
    let err = run(
        &client,
        &["pass"],
        json!({"passes": {"vip": {"extra": {"anything": 1}}}}),
        &State::new(),
    )
    .await
    .unwrap_err();
    assert!(
        matches!(&err, EngineError::Invalid { location, message }
        if location == "passes.vip.extra" && message == EXTRA_MESSAGE),
        "{err}"
    );
    assert!(transport.requests().is_empty());
}

#[tokio::test]
async fn extra_key_on_the_experience_is_an_error_too_and_a_scalar_one_as_well() {
    let (client, transport) = client();
    for project in [
        json!({"experience": {"extra": {"a": {"b": 1}}}}),
        json!({"experience": {"extra": true}}),
    ] {
        let err = run(&client, &["experience"], project, &State::new())
            .await
            .unwrap_err();
        assert!(
            matches!(&err, EngineError::Invalid { location, message }
            if location == "experience.extra" && message == EXTRA_MESSAGE),
            "{err}"
        );
    }
    assert!(transport.requests().is_empty());
}

#[tokio::test]
async fn extra_is_reported_with_the_other_project_errors_before_any_call() {
    let (client, transport) = client();
    // A valid, bound resource comes first: the whole project is checked before it is read.
    let err = run(
        &client,
        &["experience", "pass"],
        json!({"experience": {"voiceChat": true}, "passes": {"vip": {"extra": 1}}}),
        &bound("passes.vip", "555"),
    )
    .await
    .unwrap_err();
    assert!(
        matches!(&err, EngineError::Invalid { location, .. } if location == "passes.vip.extra"),
        "{err}"
    );
    assert!(transport.requests().is_empty());
}

fn credential_definition() -> Definition {
    Definition::from_yaml_str(
        r#"
kind: experience
singleton: true
read:
  cloud:
    op: GET apis/cloud/v2/universes/{universeId}
    params: { universeId: $id }
update:
  cloud:
    op: PATCH apis/cloud/v2/universes/{universeId}
    params: { universeId: $id }
    body: json
    mask: updateMask
  legacy:
    op: PATCH develop/v2/universes/{universeId}/configuration
    params: { universeId: $id }
    body: json
properties:
  visibility:
    type: string
    read: cloud:/visibility
    write: cloud:/visibility
  chat:
    type: boolean
    read: cloud:/voiceChatEnabled
    write: legacy:/voiceChatEnabled
"#,
    )
    .unwrap()
}

async fn plan_with_missing_cookie(forbidden_by_project: bool) -> (Plan, usize) {
    let (client, transport) = crate::testing::routed_client_without_cookie(forbidden_by_project);
    transport.route_json(
        rbx_web::http::Method::Get,
        "cloud/v2/universes/100",
        200,
        json!({"visibility": "PRIVATE", "voiceChatEnabled": false}),
    );
    let definitions = [credential_definition()];
    let project = sections(json!({"experience": {"visibility": "PUBLIC", "chat": true}}));
    let planned = plan(
        &client,
        &PlanInput {
            definitions: &definitions,
            sections: &project,
            state: &State::new(),
            universe: "100",
            project_dir: &dir(),
            other_tables: &[],
            unknown_tables: &[],
        },
    )
    .await
    .unwrap();
    let writes = transport
        .requests()
        .iter()
        .filter(|r| r.method != rbx_web::http::Method::Get)
        .count();
    (planned, writes)
}

fn assert_cookie_change_is_noted(planned: &Plan, writes: usize, expected_reason: &str) {
    assert_eq!(writes, 0);
    let r = &planned.resources[0];
    // Both differences stay in the plan, and nothing moves to `skipped`.
    assert_eq!(r.action, Action::Update);
    assert!(r.skipped.is_empty(), "{r:?}");
    let names: Vec<&str> = r.changes.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["visibility", "chat"]);
    assert_eq!(r.changes[0].note, None);
    let note = r.changes[1].note.as_deref().unwrap();
    assert!(note.starts_with("apply will skip this: "), "{note}");
    assert!(note.contains(expected_reason), "{note}");
    let shown = planned.to_json().to_string();
    assert!(!shown.contains(crate::testing::KEY), "{shown}");
}

#[tokio::test]
async fn plan_notes_a_change_only_a_cookie_can_write_when_there_is_no_cookie() {
    let (planned, writes) = plan_with_missing_cookie(false).await;
    assert_cookie_change_is_noted(&planned, writes, "set ROBLOSECURITY");
}

#[tokio::test]
async fn plan_notes_a_cookie_only_change_when_the_project_is_key_only() {
    let (planned, writes) = plan_with_missing_cookie(true).await;
    assert_cookie_change_is_noted(&planned, writes, "key-only");
}

#[tokio::test]
async fn plan_adds_no_note_when_a_cookie_is_available() {
    let (client, transport) = crate::testing::routed_client();
    transport.route_json(
        rbx_web::http::Method::Get,
        "cloud/v2/universes/100",
        200,
        json!({"visibility": "PRIVATE", "voiceChatEnabled": false}),
    );
    let definitions = [credential_definition()];
    let project = sections(json!({"experience": {"visibility": "PUBLIC", "chat": true}}));
    let planned = plan(
        &client,
        &PlanInput {
            definitions: &definitions,
            sections: &project,
            state: &State::new(),
            universe: "100",
            project_dir: &dir(),
            other_tables: &[],
            unknown_tables: &[],
        },
    )
    .await
    .unwrap();
    assert!(
        planned.resources[0]
            .changes
            .iter()
            .all(|c| c.note.is_none()),
        "{:?}",
        planned.resources[0]
    );
}

#[tokio::test]
async fn wrongly_typed_value_is_invalid() {
    let (client, _) = client();
    let err = run(
        &client,
        &["experience"],
        json!({"experience": {"active": "yes"}}),
        &State::new(),
    )
    .await
    .unwrap_err();
    assert!(
        matches!(&err, EngineError::Invalid { location, message }
        if location == "experience.active" && message.contains("true or false")),
        "{err}"
    );
}

#[tokio::test]
async fn unknown_top_level_section_is_invalid() {
    let (client, _) = client();
    let err = run(
        &client,
        &["experience", "pass"],
        json!({"gamepasses": {}}),
        &State::new(),
    )
    .await
    .unwrap_err();
    assert!(
        matches!(&err, EngineError::Invalid { location, message }
        if location == "gamepasses" && message.contains("experience, passes")),
        "{err}"
    );
}

#[tokio::test]
async fn unbound_pass_is_created_without_a_call() {
    let (client, transport) = client();
    let plan = run(
        &client,
        &["pass"],
        json!({"passes": {"vip": {"name": "VIP", "price": 100}}}),
        &State::new(),
    )
    .await
    .unwrap();
    assert!(transport.requests().is_empty());
    let r = &plan.resources[0];
    assert_eq!(
        (r.address.as_str(), r.action, r.id.clone()),
        ("passes.vip", Action::Create, None)
    );
    assert_eq!(r.changes.len(), 2);
    assert_eq!(r.changes[0].name, "name");
    assert_eq!(r.changes[0].from, None);
    assert_eq!(r.changes[1].to, json!(100));
}

#[tokio::test]
async fn an_unbound_label_of_a_kind_with_no_create_is_a_skip_and_no_change() {
    // With a `list`: create it on Roblox, then import. Without one: adopt an existing one.
    let mut with_list = definition("pass");
    with_list.create = None;
    let mut without_list = with_list.clone();
    without_list.list = None;
    for (definition, reason) in [
        (
            with_list,
            "rollout cannot create a pass: create it on Roblox, then run rollout import",
        ),
        (
            without_list,
            "rollout cannot create a pass: adopt an existing one with rollout state bind passes.vip <id>",
        ),
    ] {
        let (client, transport) = client();
        let project = sections(json!({"passes": {"vip": {"name": "VIP", "price": 100}}}));
        let planned = plan(
            &client,
            &PlanInput {
                definitions: &[definition],
                sections: &project,
                state: &State::new(),
                universe: "100",
                project_dir: &dir(),
                other_tables: &[],
                unknown_tables: &[],
            },
        )
        .await
        .unwrap();
        assert!(transport.requests().is_empty());
        let r = &planned.resources[0];
        assert_eq!((r.address.as_str(), r.action), ("passes.vip", Action::None));
        assert!(r.changes.is_empty());
        assert_eq!(r.skipped.len(), 1);
        assert_eq!(r.skipped[0].name, "(create)");
        assert_eq!(r.skipped[0].reason, reason);
        assert!(!planned.has_changes());
    }
}

#[tokio::test]
async fn bound_pass_equal_and_different() {
    let (client, transport) = client();
    let state = bound("passes.vip", "555");
    transport.push_json(200, pass_body("VIP", 100));
    let same = run(
        &client,
        &["pass"],
        json!({"passes": {"vip": {"name": "VIP", "price": 100}}}),
        &state,
    )
    .await
    .unwrap();
    assert_eq!(same.resources[0].action, Action::None);
    assert_eq!(same.resources[0].id.as_deref(), Some("555"));
    assert!(transport.requests()[0].url.contains("/555/"));

    transport.push_json(200, pass_body("VIP", 100));
    let different = run(
        &client,
        &["pass"],
        json!({"passes": {"vip": {"name": "VIP", "price": 250}}}),
        &state,
    )
    .await
    .unwrap();
    let r = &different.resources[0];
    assert_eq!(r.action, Action::Update);
    assert_eq!(r.changes.len(), 1);
    assert_eq!(r.changes[0].name, "price");
    assert_eq!(r.changes[0].from, Some(json!(100)));
    assert_eq!(r.changes[0].to, json!(250));
}

#[tokio::test]
async fn pass_in_state_but_not_in_project_is_removed() {
    let (client, transport) = client();
    let mut state = bound("passes.old", "9");
    state.bind("badges.keep", "8");
    let plan = run(&client, &["pass"], json!({}), &state).await.unwrap();
    assert!(transport.requests().is_empty());
    assert_eq!(plan.resources.len(), 1);
    let r = &plan.resources[0];
    assert_eq!(
        (r.address.as_str(), r.action),
        ("passes.old", Action::Remove)
    );
    assert_eq!(r.id.as_deref(), Some("9"));
    assert!(r.changes.is_empty());
    assert!(plan.has_changes());
}

#[tokio::test]
async fn absent_description_equals_desired_empty_string() {
    let (client, transport) = client();
    transport.push_json(200, pass_body("VIP", 100));
    let plan = run(
        &client,
        &["pass"],
        json!({"passes": {"vip": {"description": ""}}}),
        &bound("passes.vip", "555"),
    )
    .await
    .unwrap();
    assert_eq!(plan.resources[0].action, Action::None);
    assert!(plan.resources[0].skipped.is_empty());
}

#[tokio::test]
async fn a_property_whose_field_is_missing_is_skipped_not_changed() {
    let (client, transport) = client();
    let mut body = pass_body("VIP", 100);
    body.as_object_mut().unwrap().remove("priceInformation");
    transport.push_json(200, body);
    let plan = run(
        &client,
        &["pass"],
        json!({"passes": {"vip": {"price": 100}}}),
        &bound("passes.vip", "555"),
    )
    .await
    .unwrap();
    let r = &plan.resources[0];
    assert_eq!(r.action, Action::None);
    assert!(r.changes.is_empty(), "{:?}", r.changes);
    assert_eq!(r.skipped.len(), 1, "{:?}", r.skipped);
    assert_eq!(r.skipped[0].name, "price");
    let warnings: Vec<_> = plan.warnings.iter().collect();
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert_eq!(warnings[0].pointer, "/priceInformation/defaultPriceInRobux");
    assert_eq!(warnings[0].found, "no such field");
    assert!(!plan.has_changes());
}

#[tokio::test]
async fn a_property_whose_field_is_null_is_a_change_from_nothing() {
    let (client, transport) = client();
    let mut body = pass_body("VIP", 100);
    body["priceInformation"] = json!({"defaultPriceInRobux": null});
    transport.push_json(200, body);
    let plan = run(
        &client,
        &["pass"],
        json!({"passes": {"vip": {"price": 100}}}),
        &bound("passes.vip", "555"),
    )
    .await
    .unwrap();
    let r = &plan.resources[0];
    assert_eq!(r.action, Action::Update);
    assert!(r.skipped.is_empty(), "{:?}", r.skipped);
    assert_eq!(r.changes.len(), 1, "{:?}", r.changes);
    assert_eq!(r.changes[0].name, "price");
    assert_eq!(r.changes[0].from, None);
    assert_eq!(r.changes[0].to, json!(100));
    assert!(plan.warnings.is_empty());
}

#[tokio::test]
async fn failed_source_skips_its_properties_and_the_plan_completes() {
    let (client, transport) = client();
    // The experience's cloud source fails; its public source works.
    transport.push_json(
        403,
        json!({"code": "PERMISSION_DENIED", "message": "missing scope"}),
    );
    transport.push_json(200, json!({"isActive": false}));
    // The pass reads fine.
    transport.push_json(200, pass_body("VIP", 100));
    let plan = run(
        &client,
        &["experience", "pass"],
        json!({
            "experience": {"voiceChat": true, "active": true},
            "passes": {"vip": {"price": 300}}
        }),
        &bound("passes.vip", "555"),
    )
    .await
    .unwrap();
    let experience = find(&plan, "experience");
    assert_eq!(experience.skipped.len(), 1);
    assert_eq!(experience.skipped[0].name, "voiceChat");
    assert!(experience.skipped[0].reason.starts_with("HTTP 403: "));
    assert_eq!(experience.changes.len(), 1);
    assert_eq!(experience.changes[0].name, "active");
    assert_eq!(experience.action, Action::Update);
    let pass = find(&plan, "passes.vip");
    assert_eq!(pass.changes.len(), 1);
    assert!(pass.skipped.is_empty());
    assert!(!plan.warnings.is_empty());
}

#[tokio::test]
async fn only_the_sources_needed_are_called() {
    let (first, transport) = client();
    transport.push_json(200, pass_body("VIP", 100));
    run(
        &first,
        &["pass"],
        json!({"passes": {"vip": {"name": "VIP"}}}),
        &bound("passes.vip", "555"),
    )
    .await
    .unwrap();
    assert_eq!(transport.requests().len(), 1);

    let (client, transport) = crate::testing::client();
    transport.push_json(200, json!({"isActive": true}));
    let plan = run(
        &client,
        &["experience"],
        json!({"experience": {"active": true}}),
        &State::new(),
    )
    .await
    .unwrap();
    assert_eq!(plan.resources[0].action, Action::None);
    let requests = transport.requests();
    assert_eq!(requests.len(), 1);
    assert!(
        requests[0].url.ends_with("/v1/universes/100"),
        "{}",
        requests[0].url
    );
}

fn write_file(name: &str, contents: &str) -> String {
    let dir = dir();
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(name), contents).unwrap();
    name.to_owned()
}

fn with_file_binding(file: &str, hash_of: &str, remote: &str) -> State {
    let mut state = bound("passes.vip", "555");
    let hash = file_sha256(&dir().join(hash_of)).unwrap();
    state.bind_file("passes.vip", file, FileBinding::new(&hash, remote, false));
    state
}

#[tokio::test]
async fn file_hash_is_lower_case_hex_sha256() {
    let name = write_file("hash-abc.png", "abc");
    assert_eq!(
        file_sha256(&dir().join(name)).unwrap(),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
}

#[tokio::test]
async fn file_without_a_binding_is_a_change() {
    let (client, transport) = client();
    let path = write_file("icon-none.png", "one");
    // The icon's live identity is read all the same: an upload is confirmed against it.
    transport.push_json(200, pass_body("VIP", 100));
    let plan = run(
        &client,
        &["pass"],
        json!({"passes": {"vip": {"icon": path}}}),
        &bound("passes.vip", "555"),
    )
    .await
    .unwrap();
    assert_eq!(transport.requests().len(), 1);
    let c = &plan.resources[0].changes[0];
    assert_eq!((c.from.clone(), c.to.clone()), (None, json!(path)));
    assert_eq!(c.note.as_deref(), Some("not uploaded by rollout yet"));
    // The plan records the hash of the file it saw.
    let upload = &plan.resources[0].uploads[0];
    assert_eq!(upload.property, "icon");
    assert_eq!(upload.sha256, file_sha256(&dir().join(&path)).unwrap());
}

#[tokio::test]
async fn file_changed_locally_is_a_change_from_the_bound_id() {
    let (client, transport) = client();
    let old = write_file("icon-old.png", "old");
    let path = write_file("icon-new.png", "new");
    let state = with_file_binding("icon", &old, "777");
    transport.push_json(200, {
        let mut body = pass_body("VIP", 100);
        body["iconAssetId"] = json!(777);
        body
    });
    let plan = run(
        &client,
        &["pass"],
        json!({"passes": {"vip": {"icon": path}}}),
        &state,
    )
    .await
    .unwrap();
    assert_eq!(transport.requests().len(), 1);
    let c = &plan.resources[0].changes[0];
    assert_eq!(c.from, Some(json!("777")));
    assert_eq!(c.note.as_deref(), Some("the local file changed"));
    assert_eq!(plan.resources[0].action, Action::Update);
    // What Roblox has for the icon now is on record, for the upload to be told from it.
    assert_eq!(
        plan.resources[0].uploads[0].live,
        crate::plan::LiveFile::Identity("777".to_owned())
    );
}

#[tokio::test]
async fn file_unchanged_and_live_same_is_no_change() {
    let (client, transport) = client();
    let path = write_file("icon-same.png", "same");
    let state = with_file_binding("icon", &path, "123");
    transport.push_json(200, pass_body("VIP", 100));
    let plan = run(
        &client,
        &["pass"],
        json!({"passes": {"vip": {"icon": path}}}),
        &state,
    )
    .await
    .unwrap();
    assert_eq!(transport.requests().len(), 1);
    assert_eq!(plan.resources[0].action, Action::None);
    assert!(plan.resources[0].skipped.is_empty());
}

#[tokio::test]
async fn file_unchanged_but_live_different_is_a_change() {
    let (client, transport) = client();
    let path = write_file("icon-live.png", "live");
    let state = with_file_binding("icon", &path, "999");
    transport.push_json(200, pass_body("VIP", 100));
    let plan = run(
        &client,
        &["pass"],
        json!({"passes": {"vip": {"icon": path}}}),
        &state,
    )
    .await
    .unwrap();
    let c = &plan.resources[0].changes[0];
    assert_eq!(c.from, Some(json!("123")));
    assert_eq!(c.to, json!(path));
    assert_eq!(
        c.note.as_deref(),
        Some("changed on Roblox since the last apply")
    );
}

#[tokio::test]
async fn file_unchanged_and_live_unknown_is_skipped() {
    let (client, transport) = client();
    let path = write_file("icon-unknown.png", "unknown");
    let state = with_file_binding("icon", &path, "123");
    transport.push_json(
        403,
        json!({"code": "PERMISSION_DENIED", "message": "denied"}),
    );
    let plan = run(
        &client,
        &["pass"],
        json!({"passes": {"vip": {"icon": path}}}),
        &state,
    )
    .await
    .unwrap();
    let r = &plan.resources[0];
    assert_eq!(r.action, Action::None);
    assert_eq!(r.skipped.len(), 1);
    assert_eq!(r.skipped[0].name, "icon");
    assert!(r.skipped[0].reason.starts_with("HTTP 403"));
}

#[tokio::test]
async fn missing_local_file_is_a_file_error() {
    let (client, transport) = client();
    let err = run(
        &client,
        &["pass"],
        json!({"passes": {"vip": {"icon": "no-such-file.png"}}}),
        &bound("passes.vip", "555"),
    )
    .await
    .unwrap_err();
    assert!(matches!(err, EngineError::File { .. }), "{err}");
    assert!(transport.requests().is_empty());
    assert!(matches!(
        file_sha256(Path::new("no-such-file.png")),
        Err(EngineError::File { .. })
    ));
}

#[tokio::test]
async fn resources_follow_definition_and_project_order() {
    let (client, transport) = client();
    transport.push_json(200, pass_body("A", 1));
    transport.push_json(200, pass_body("B", 2));
    let mut state = bound("passes.zeta", "1");
    state.bind("passes.alpha", "2");
    state.bind("passes.gone", "3");
    let plan = run(
        &client,
        &["experience", "pass"],
        json!({"passes": {"zeta": {"name": "A"}, "alpha": {"name": "B"}, "new": {"name": "C"}}}),
        &state,
    )
    .await
    .unwrap();
    let addresses: Vec<&str> = plan.resources.iter().map(|r| r.address.as_str()).collect();
    assert_eq!(
        addresses,
        [
            "experience",
            "passes.zeta",
            "passes.alpha",
            "passes.new",
            "passes.gone"
        ]
    );
    assert_eq!(plan.resources[4].action, Action::Remove);
}

#[tokio::test]
async fn to_json_has_a_stable_shape() {
    let (client, transport) = client();
    transport.push_json(200, pass_body("VIP", 100));
    let plan = run(
        &client,
        &["pass"],
        json!({"passes": {"vip": {"price": 250}, "new": {"name": "N"}}}),
        &bound("passes.vip", "555"),
    )
    .await
    .unwrap();
    let value = plan.to_json();
    assert_eq!(value["universe"], "100");
    assert_eq!(value["warnings"], json!([]));
    assert_eq!(
        value["resources"][0],
        json!({
            "address": "passes.vip",
            "kind": "pass",
            "id": "555",
            "action": "update",
            "changes": [{"name": "price", "from": 100, "to": 250, "note": null, "sentWith": []}],
            "skipped": [],
            "notes": []
        })
    );
    assert_eq!(value["resources"][1]["action"], "create");
    assert_eq!(value["resources"][1]["id"], Value::Null);
}

#[tokio::test]
async fn an_invalid_later_section_is_reported_before_any_call() {
    // The experience section is valid and would need a read. The passes section, which comes
    // later, is invalid. The whole project must be checked before the first request.
    let (client, transport) = client();
    let error = run(
        &client,
        &["experience", "pass"],
        json!({
            "experience": {"voiceChat": true},
            "passes": {"vip": {"price": "a lot"}}
        }),
        &bound("passes.vip", "555"),
    )
    .await
    .unwrap_err();
    match error {
        EngineError::Invalid { location, .. } => assert_eq!(location, "passes.vip.price"),
        other => panic!("expected Invalid, got {other:?}"),
    }
    assert!(transport.requests().is_empty());
}

#[tokio::test]
async fn a_plan_lists_the_resources_it_holds_back_for_a_create_an_earlier_run_started() {
    // Round 10, fix 3. `vip` has a pending create in state: the plan holds it back, and says so in
    // a way a caller can ask about. `plus` is an ordinary create, and `bare` is a create skipped
    // for another reason (the project does not set what Roblox requires): neither is held back
    // for a started create, and neither is listed.
    let (client, _transport) = client();
    let mut state = State::new();
    state.add_pending("passes.vip", "2026-12-01T10:00:00Z");
    let planned = run(
        &client,
        &["pass"],
        json!({"passes": {"vip": {"name": "VIP"}, "plus": {"name": "Plus"}, "bare": {}}}),
        &state,
    )
    .await
    .unwrap();
    assert_eq!(planned.pending_creates(), ["passes.vip"]);
    let vip = find(&planned, "passes.vip");
    assert_eq!(vip.action, Action::None);
    assert!(vip.is_held_for_pending_create());
    let plus = find(&planned, "passes.plus");
    assert_eq!(plus.action, Action::Create);
    assert!(!plus.is_held_for_pending_create());
    let bare = find(&planned, "passes.bare");
    assert!(!bare.skipped.is_empty(), "{bare:?}");
    assert!(!bare.is_held_for_pending_create(), "{bare:?}");
    // Holding a create back is not a change: the plan's own answer to `has_changes` is the
    // creation of `plus` alone.
    assert!(planned.has_changes());
    let held_only = run(
        &client,
        &["pass"],
        json!({"passes": {"vip": {"name": "VIP"}}}),
        &state,
    )
    .await
    .unwrap();
    assert!(!held_only.has_changes());
    assert_eq!(held_only.pending_creates(), ["passes.vip"]);
}

// Round 11, fix 1: a create an earlier run started is counted whatever the project says of it.

#[tokio::test]
async fn a_started_create_whose_label_left_the_project_is_counted_by_the_plan() {
    // `vip` is not in the project any more, so no resource of the plan is the entry's: the entry
    // is still there, and the plan says so.
    let (client, _transport) = client();
    let mut state = State::new();
    state.add_pending("passes.vip", "2026-12-01T10:00:00Z");
    let planned = run(&client, &["pass"], json!({}), &state).await.unwrap();
    assert_eq!(planned.pending_creates(), ["passes.vip"]);
    assert_eq!(
        planned.unsettled,
        [UnsettledCreate {
            address: "passes.vip".to_owned(),
            reason: "a create was started by an earlier run and not settled; its label is no longer in rollout.yml. Settle it. If Roblox has the item and rollout.yml names it under another label now: rollout state bind passes.<that label> <id>, then rollout state unbind passes.vip, in that order. If Roblox has it and the project should not: rollout state bind passes.vip <id>, and the next apply removes it as it removes anything taken out of rollout.yml. If Roblox does not have it: rollout state unbind passes.vip.".to_owned()
        }]
    );
    // It is something to settle and not a change to carry out.
    assert!(!planned.has_changes());
    assert!(planned.resources.is_empty(), "{:?}", planned.resources);
}

#[tokio::test]
async fn a_create_waits_in_a_section_whose_started_create_left_the_project_and_an_update_does_not()
{
    // `vip` became `vipPass`: the plan would create a pass for the new label. `plus` is bound, so
    // its price is an update, and an update goes on.
    let (client, transport) = client();
    transport.push_json(200, pass_body("Plus", 100));
    let mut state = bound("passes.plus", "555");
    state.add_pending("passes.vip", "2026-12-01T10:00:00Z");
    let planned = run(
        &client,
        &["pass"],
        json!({"passes": {"plus": {"price": 300}, "vipPass": {"name": "VIP"}}}),
        &state,
    )
    .await
    .unwrap();
    assert_eq!(find(&planned, "passes.plus").action, Action::Update);
    let renamed = find(&planned, "passes.vipPass");
    assert_eq!(renamed.action, Action::None);
    assert!(renamed.changes.is_empty(), "{renamed:?}");
    assert_eq!(
        renamed.skipped,
        [Skipped {
            name: "(create)".to_owned(),
            reason: "not created while passes.vip, a create an earlier run started, is unsettled: it may be this item under another label".to_owned()
        }]
    );
    // It is a skip, and is not mistaken for the entry that needs settling.
    assert!(!renamed.is_held_for_pending_create());
    assert_eq!(planned.pending_creates(), ["passes.vip"]);
}

#[tokio::test]
async fn a_section_with_two_started_creates_that_left_the_project_names_both() {
    let (client, _transport) = client();
    let mut state = State::new();
    state.add_pending("passes.vip", "2026-12-01T10:00:00Z");
    state.add_pending("passes.old", "2026-12-01T10:00:00Z");
    let planned = run(
        &client,
        &["pass"],
        json!({"passes": {"fresh": {"name": "Fresh"}}}),
        &state,
    )
    .await
    .unwrap();
    assert_eq!(planned.pending_creates(), ["passes.old", "passes.vip"]);
    assert_eq!(
        find(&planned, "passes.fresh").skipped[0].reason,
        "not created while passes.old, passes.vip, creates an earlier run started, are unsettled: one of them may be this item under another label"
    );
}

#[tokio::test]
async fn a_started_create_in_another_section_does_not_hold_this_sections_creates() {
    // The entry is a pass's. A create in another section is nobody's duplicate.
    let (client, _transport) = client();
    let mut state = State::new();
    state.add_pending("passes.vip", "2026-12-01T10:00:00Z");
    let planned = run(
        &client,
        &["pass", "badge"],
        json!({"badges": {"first": {"name": "First", "description": "d"}}}),
        &state,
    )
    .await
    .unwrap();
    assert_eq!(find(&planned, "badges.first").action, Action::Create);
    assert_eq!(planned.pending_creates(), ["passes.vip"]);
}

#[tokio::test]
async fn a_bound_address_whose_replacement_was_started_is_counted_when_the_plan_is_no_replacement()
{
    // `vip` is bound to 555, and an earlier run started a replacement of it. The project has not
    // changed in a way that replaces it now, so the plan is no create or replace, and nothing held
    // the entry back: it is counted all the same.
    let (client, transport) = client();
    transport.push_json(200, pass_body("VIP", 499));
    let mut state = bound("passes.vip", "555");
    state.add_pending("passes.vip", "2026-12-01T10:00:00Z");
    let planned = run(
        &client,
        &["pass"],
        json!({"passes": {"vip": {"name": "VIP"}}}),
        &state,
    )
    .await
    .unwrap();
    let vip = find(&planned, "passes.vip");
    assert_eq!(vip.action, Action::None);
    assert!(!vip.is_held_for_pending_create(), "{vip:?}");
    assert_eq!(planned.pending_creates(), ["passes.vip"]);
    // The old item is named, and so is what adopting the new one costs: `bind` needs `--force` for
    // an address that is bound, and the old item then stays on Roblox.
    assert_eq!(
        planned.unsettled[0].reason,
        "a replacement was started by an earlier run and not settled: it may have made a new item, and passes.vip is still bound to 555, the item it would replace. Settle it: rollout state bind passes.vip <id> --force if Roblox has the new item (555, which passes.vip is bound to now, then stays on Roblox, unmanaged), or rollout state bind passes.vip 555 if not."
    );
}

#[tokio::test]
async fn a_started_create_whose_create_the_plan_cannot_make_now_is_counted() {
    // `bare` sets nothing Roblox requires, so the plan has no create for it, and nothing held the
    // entry back. The item may exist, so the entry is counted.
    let (client, _transport) = client();
    let mut state = State::new();
    state.add_pending("passes.bare", "2026-12-01T10:00:00Z");
    let planned = run(&client, &["pass"], json!({"passes": {"bare": {}}}), &state)
        .await
        .unwrap();
    assert!(!find(&planned, "passes.bare").skipped.is_empty());
    assert_eq!(planned.pending_creates(), ["passes.bare"]);
    assert_eq!(
        planned.unsettled[0].reason,
        "a create was started by an earlier run and not settled; the plan makes no create for it now, but the item may exist on Roblox. Settle it: rollout state bind passes.bare <id> if Roblox has it, or rollout state unbind passes.bare if not."
    );
}

#[tokio::test]
async fn check_sections_gives_the_error_plan_gives_before_it_reads_and_nothing_for_a_sound_project()
{
    let definitions: Vec<Definition> = ["experience", "pass"]
        .iter()
        .map(|kind| definition(kind))
        .collect();
    let sound = sections(json!({"experience": {"voiceChat": true}}));
    assert!(check_sections(&definitions, &sound).is_ok());

    for project in [
        json!({"experience": {"voiceChatt": true}}),
        json!({"nonsense": {}}),
        json!({"experience": {"voiceChat": true}, "passes": {"vip": {"pric": 5}}}),
    ] {
        let project = sections(project);
        let checked = check_sections(&definitions, &project).unwrap_err();
        // The client has no answer queued: `plan` stops on the same error before any request.
        let (client, _transport) = client();
        let input = PlanInput {
            definitions: &definitions,
            sections: &project,
            state: &State::new(),
            universe: "100",
            project_dir: &dir(),
            other_tables: &[],
            unknown_tables: &[],
        };
        let planned = plan(&client, &input).await.unwrap_err();
        assert_eq!(checked.to_string(), planned.to_string());
    }
}
