//! Tests for the asset's remaining readable metadata: the experience that created it, whether its
//! current revision is published, and when that revision was made.
//!
//! The asset's creator group and moderation state were already defined; these tests check the three
//! properties that were not, that the spec has the fields they name, and that nothing else about
//! the kind changed. Nothing here has been run against Roblox, so none of the three is checked,
//! and none says Roblox leaves it out while it is unset.

use rbx_web::lenient::Warnings;
use rbx_web::spec::Spec;
use serde_json::{Value, json};

use super::*;

const READ: &str = "GET apis/assets/v1/assets/{assetId}";
const CREATE: &str = "POST apis/assets/v1/assets";
const UPDATE: &str = "PATCH apis/assets/v1/assets/{assetId}";
const POLL: &str = "GET apis/assets/v1/operations/{operationId}";

fn asset() -> Definition {
    Definition::from_yaml_str(include_str!("../../../resources/asset.yml")).unwrap()
}

fn context() -> ParamContext<'static> {
    ParamContext {
        id: Some("123"),
        experience_id: None,
        parent_id: None,
        value: None,
        context: &[],
        fresh: &[],
    }
}

fn desired(items: &[(&str, Value)]) -> Vec<(String, Value)> {
    items
        .iter()
        .map(|(n, v)| ((*n).to_owned(), v.clone()))
        .collect()
}

fn names(d: &Definition) -> Vec<&str> {
    d.properties.iter().map(|(n, _)| n.as_str()).collect()
}

fn document(call: &WriteCall) -> Value {
    let WriteBody::Multipart { fields, .. } = &call.body else {
        panic!("expected a multipart body, got {:?}", call.body);
    };
    let requests: Vec<&(String, String)> = fields.iter().filter(|(n, _)| n == "request").collect();
    assert_eq!(requests.len(), 1, "exactly one `request` field");
    serde_json::from_str(&requests[0].1).unwrap()
}

/// The asset as Roblox answers for one: every field of the spec's `AssetsUploadApi.Asset` that a
/// read returns, so not the three that the spec marks write-only (`published`, `expectedPrice`
/// and `assetPrivacy`). The creator is the one that is given, and the others are null.
fn asset_body(creator: Value) -> Value {
    json!({
        "path": "assets/123",
        "revisionId": "4",
        "revisionCreateTime": "2026-12-01T12:30:00.123Z",
        "assetId": "123",
        "displayName": "Rig",
        "description": "A rig",
        "assetType": "Model",
        "creationContext": {"creator": creator, "creatingUniverseId": 5},
        "moderationResult": {"moderationState": "Approved"},
        "icon": null,
        "previews": null,
        "state": "Active",
        "facebookSocialLink": null,
        "twitterSocialLink": null,
        "youtubeSocialLink": null,
        "twitchSocialLink": null,
        "discordSocialLink": null,
        "githubSocialLink": null,
        "robloxSocialLink": null,
        "guildedSocialLink": null,
        "devForumSocialLink": null,
        "tryAssetSocialLink": null,
        "isPublished": true
    })
}

fn creator(user: Option<&str>, group: Option<&str>, experience: Option<&str>) -> Value {
    json!({"userId": user, "groupId": group, "experienceId": experience})
}

fn observed(body: Value) -> (Vec<(String, Observed)>, Warnings) {
    let mut sources = Sources::new();
    sources.insert("main", body);
    let mut warnings = Warnings::new();
    let out = observe(&asset(), &sources, "assets.rig", &mut warnings);
    (out, warnings)
}

fn value_of(out: &[(String, Observed)], name: &str) -> Observed {
    out.iter().find(|(n, _)| n == name).unwrap().1.clone()
}

#[test]
fn it_still_matches_the_pinned_spec() {
    assert_eq!(validate(&asset(), &Spec::embedded().unwrap()), []);
}

#[test]
fn the_spec_gives_the_read_and_the_writes_the_fields_they_name() {
    let spec = Spec::embedded().unwrap();
    let operation = |id: &str| spec.pointer(&spec.operation(id).unwrap().transports[0].pointer);
    let read = operation(READ).unwrap();
    let asset_schema =
        spec.resolve(&read["responses"]["200"]["content"]["application/json"]["schema"]);
    let fields = &asset_schema["properties"];

    let published = &fields["isPublished"];
    assert_eq!(published["type"], "boolean");
    assert_eq!(published["readOnly"], true);
    assert_eq!(
        published["description"],
        "Whether the current revision of the asset is published."
    );
    let time = &fields["revisionCreateTime"];
    assert_eq!(time["type"], "string");
    assert_eq!(time["format"], "date-time");
    assert_eq!(time["readOnly"], true);
    assert_eq!(time["nullable"], true);
    assert_eq!(
        time["description"],
        "The creation timestamp of the current revision."
    );
    let creator = spec.resolve(&fields["creationContext"]);
    let creator = spec.resolve(&creator["properties"]["creator"]);
    let experience = &creator["properties"]["experienceId"];
    assert_eq!(experience["type"], "string");
    assert_eq!(experience["nullable"], true);
    // The document gives it no description: that is what the `doubt` on the property says.
    assert!(experience.get("description").is_none());
    assert_eq!(
        creator["description"],
        "Represents a creator. Only one creator ID is set, according to the creator type."
    );

    // The field that is written is another: `published` is write-only, and is a request that
    // publishes the version the request creates. The create and the update both take it.
    let write = &fields["published"];
    assert_eq!(write["type"], "boolean");
    assert_eq!(write["writeOnly"], true);
    assert_eq!(
        write["description"],
        "Whether to publish the asset version created by the request. To check whether the current revision is published, see `isPublished`."
    );
    let update = operation(UPDATE).unwrap();
    assert!(
        update["description"]
            .as_str()
            .unwrap()
            .contains("For Places, set `published` to `true` to publish the new version.")
    );
    assert!(
        update["description"]
            .as_str()
            .unwrap()
            .contains("is supported for **Models** and **Places**")
    );
    for id in [CREATE, UPDATE] {
        let transport = &spec.operation(id).unwrap().transports[0];
        let found = rbx_web::spec::request_fields(&spec, transport);
        assert!(found.contains_key("/request/published"), "{id}");
        assert!(
            found.contains_key("/request/creationContext/creator/experienceId"),
            "{id}"
        );
    }

    // The fixture of these tests has the fields the read returns, and not the write-only ones.
    let transport = &spec.operation(READ).unwrap().transports[0];
    let response = rbx_web::spec::response_fields(&spec, transport);
    let top: std::collections::BTreeSet<String> = response
        .keys()
        .filter(|p| p.matches('/').count() == 1)
        .map(|p| p.trim_start_matches('/').to_owned())
        .collect();
    let fixture: std::collections::BTreeSet<String> = asset_body(creator_none())
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect();
    let write_only = ["published"];
    let expected: std::collections::BTreeSet<String> = top
        .into_iter()
        .filter(|name| !write_only.contains(&name.as_str()))
        .collect();
    assert_eq!(fixture, expected);
}

fn creator_none() -> Value {
    creator(None, None, None)
}

#[test]
fn the_three_properties_are_declared_as_the_file_says() {
    let d = asset();
    let experience = d.property("creator.experience").unwrap();
    assert_eq!(experience.kind, PropertyKind::String);
    assert_eq!(
        experience.read,
        [ReadRef {
            source: "main".to_owned(),
            pointer: "/creationContext/creator/experienceId".to_owned()
        }]
    );
    assert_eq!(
        experience.write,
        [WriteRef {
            target: "create".to_owned(),
            pointer: "/request/creationContext/creator/experienceId".to_owned()
        }]
    );
    assert!(!experience.read_only);
    assert!(
        experience
            .doubt
            .as_deref()
            .unwrap()
            .contains("experienceId")
    );

    let published = d.property("published").unwrap();
    assert_eq!(published.kind, PropertyKind::Boolean);
    assert_eq!(
        published.read,
        [ReadRef {
            source: "main".to_owned(),
            pointer: "/isPublished".to_owned()
        }]
    );
    assert_eq!(
        published.write,
        [
            WriteRef {
                target: "create".to_owned(),
                pointer: "/request/published".to_owned()
            },
            WriteRef {
                target: "main".to_owned(),
                pointer: "/request/published".to_owned()
            }
        ]
    );
    assert!(!published.read_only);
    assert!(published.doubt.as_deref().unwrap().contains("publish"));
    assert!(published.sent_with.is_empty());

    let time = d.property("revisionTime").unwrap();
    assert_eq!(time.kind, PropertyKind::Time);
    assert_eq!(
        time.read,
        [ReadRef {
            source: "main".to_owned(),
            pointer: "/revisionCreateTime".to_owned()
        }]
    );
    assert!(time.read_only);
    assert!(time.write.is_empty());
    assert!(time.write_when.is_empty());
    assert!(time.doubt.is_none());

    for name in ["creator.experience", "published", "revisionTime"] {
        let property = d.property(name).unwrap();
        assert_eq!(property.verified, Verified::Documented, "{name}");
        assert!(!property.omitted_when_unset, "{name}");
        // Seen live on 2026-12-01: an asset a user made has no `experienceId` in its creator.
        let omitted =
            (name == "creator.experience").then_some("/creationContext/creator/experienceId");
        assert_eq!(property.omitted_at.as_deref(), omitted, "{name}");
        assert!(property.default.is_none(), "{name}");
        assert!(!property.undocumented, "{name}");
        assert!(!property.recreate, "{name}");
    }
}

#[test]
fn nothing_else_about_the_kind_changed() {
    let d = asset();
    assert_eq!(
        names(&d),
        [
            "type",
            "name",
            "description",
            "creator.user",
            "creator.group",
            "creator.experience",
            "file",
            "state",
            "published",
            "moderation",
            "revisionTime"
        ]
    );
    // The eight properties that were there: what each reads and writes, and how it is marked.
    let read = |pointer: &str| {
        vec![ReadRef {
            source: "main".to_owned(),
            pointer: pointer.to_owned(),
        }]
    };
    let write = |target: &str, pointer: &str| WriteRef {
        target: target.to_owned(),
        pointer: pointer.to_owned(),
    };
    let was = [
        (
            "type",
            read("/assetType"),
            vec![write("create", "/request/assetType")],
            false,
            Verified::Verified,
        ),
        (
            "name",
            read("/displayName"),
            vec![
                write("create", "/request/displayName"),
                write("main", "/request/displayName"),
            ],
            false,
            Verified::Verified,
        ),
        (
            "description",
            read("/description"),
            vec![
                write("create", "/request/description"),
                write("main", "/request/description"),
            ],
            true,
            Verified::Verified,
        ),
        (
            "creator.user",
            read("/creationContext/creator/userId"),
            vec![write("create", "/request/creationContext/creator/userId")],
            true,
            Verified::Documented,
        ),
        (
            "creator.group",
            read("/creationContext/creator/groupId"),
            vec![write("create", "/request/creationContext/creator/groupId")],
            true,
            Verified::Documented,
        ),
        (
            "file",
            read("/revisionId"),
            vec![
                write("create", "/fileContent"),
                write("main", "/fileContent"),
            ],
            false,
            Verified::Verified,
        ),
        ("state", read("/state"), vec![], false, Verified::Verified),
        (
            "moderation",
            read("/moderationResult/moderationState"),
            vec![],
            false,
            Verified::Documented,
        ),
    ];
    for (name, reads, writes, omitted, verified) in was {
        let property = d.property(name).unwrap();
        assert_eq!(property.read, reads, "{name}");
        assert_eq!(property.write, writes, "{name}");
        assert_eq!(property.omitted_when_unset, omitted, "{name}");
        assert_eq!(property.verified, verified, "{name}");
    }
    // Both choose a call that is the write itself: no field is named.
    let chooses = |target: &str| WriteRef {
        target: target.to_owned(),
        pointer: String::new(),
    };
    assert_eq!(
        d.property("state").unwrap().write_when,
        [
            (json!("archived"), chooses("archive")),
            (json!("active"), chooses("restore"))
        ]
    );
    assert!(d.property("moderation").unwrap().read_only);
    assert!(d.property("file").unwrap().doubt.is_some());
    let doubts: Vec<&str> = d
        .properties
        .iter()
        .filter(|(_, p)| p.doubt.is_some())
        .map(|(n, _)| n.as_str())
        .collect();
    assert_eq!(doubts, ["creator.experience", "file", "published"]);

    // The calls: the upload, its wait and its price, the update and its mask, and what removing
    // does are what they were.
    assert!(d.list.is_none());
    assert!(d.parent.is_none());
    let sources: Vec<&str> = d.read.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(sources, ["main"]);
    assert_eq!(d.source("main").unwrap().op, READ);
    assert_eq!(d.source("main").unwrap().params.len(), 1, "no readMask");
    let create = d.create.as_ref().unwrap();
    assert_eq!(create.op, CREATE);
    assert_eq!(create.body, BodyKind::Multipart);
    assert!(create.costs_robux);
    assert_eq!(create.id.as_deref(), Some("/response/assetId"));
    assert_eq!(create.fixed.len(), 1);
    let wait = create.wait.as_ref().unwrap();
    assert_eq!(wait.op, POLL);
    assert_eq!(wait.done, crate::Done::Flag("/done".to_owned()));
    assert_eq!(wait.failed.as_deref(), Some("/error/message"));
    let targets: Vec<&str> = d.update.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(targets, ["restore", "main", "archive"]);
    let main = &d.update.iter().find(|(n, _)| n == "main").unwrap().1;
    assert_eq!(main.op, UPDATE);
    assert_eq!(main.mask.as_deref(), Some("updateMask"));
    assert_eq!(main.identity.as_deref(), Some("/response/revisionId"));
    assert_eq!(main.fixed.len(), 1);
    assert!(main.wait.is_some());
    assert!(matches!(d.remove, RemoveDef::None), "{:?}", d.remove);
}

#[test]
fn a_creator_that_is_an_experience_is_read_and_the_other_two_are_absent() {
    let (out, warnings) = observed(asset_body(creator(None, None, Some("987"))));
    assert!(warnings.is_empty());
    assert_eq!(
        value_of(&out, "creator.experience"),
        Observed::Known(json!("987"))
    );
    // Only one creator ID is set, so the other two are null and read as not set.
    assert_eq!(value_of(&out, "creator.user"), Observed::Absent);
    assert_eq!(value_of(&out, "creator.group"), Observed::Absent);

    let (out, warnings) = observed(asset_body(creator(None, Some("9"), None)));
    assert!(warnings.is_empty());
    assert_eq!(value_of(&out, "creator.group"), Observed::Known(json!("9")));
    assert_eq!(value_of(&out, "creator.experience"), Observed::Absent);

    let (out, warnings) = observed(asset_body(creator(Some("42"), None, None)));
    assert!(warnings.is_empty());
    assert_eq!(value_of(&out, "creator.user"), Observed::Known(json!("42")));
    assert_eq!(value_of(&out, "creator.experience"), Observed::Absent);
}

#[test]
fn published_and_the_revision_time_are_observed_from_a_realistic_asset() {
    let (out, warnings) = observed(asset_body(creator(Some("42"), None, None)));
    assert!(
        warnings.is_empty(),
        "{:?}",
        warnings.iter().collect::<Vec<_>>()
    );
    let known = |n: &str, v: Value| (n.to_owned(), Observed::Known(v));
    assert_eq!(
        out,
        [
            known("type", json!("model")),
            known("name", json!("Rig")),
            known("description", json!("A rig")),
            known("creator.user", json!("42")),
            ("creator.group".to_owned(), Observed::Absent),
            ("creator.experience".to_owned(), Observed::Absent),
            known("file", json!("4")),
            known("state", json!("active")),
            known("published", json!(true)),
            known("moderation", json!("approved")),
            known("revisionTime", json!("2026-12-01T12:30:00.123Z")),
        ]
    );
    // Not published reads as false, and not as a missing value.
    let mut body = asset_body(creator(Some("42"), None, None));
    body["isPublished"] = json!(false);
    let (out, _) = observed(body);
    assert_eq!(value_of(&out, "published"), Observed::Known(json!(false)));
}

#[test]
fn a_null_time_is_not_set_and_a_missing_or_mistyped_field_is_unknown_with_a_warning() {
    // Null is not set.
    let mut body = asset_body(creator(Some("42"), None, None));
    body["revisionCreateTime"] = Value::Null;
    let (out, warnings) = observed(body);
    assert_eq!(value_of(&out, "revisionTime"), Observed::Absent);
    assert!(warnings.is_empty());

    // Nothing says Roblox leaves these fields out while they are unset, so a missing one is not
    // taken for unset: it is unknown, and the warning names the field.
    for (field, property, pointer) in [
        ("revisionCreateTime", "revisionTime", "/revisionCreateTime"),
        ("isPublished", "published", "/isPublished"),
    ] {
        let mut body = asset_body(creator(Some("42"), None, None));
        body.as_object_mut().unwrap().remove(field);
        let (out, warnings) = observed(body);
        assert_eq!(value_of(&out, property), Observed::Unknown, "{property}");
        assert_eq!(warnings.len(), 1, "{property}");
        assert_eq!(warnings.iter().next().unwrap().pointer, pointer);
    }
    // Roblox leaves `experienceId` out of a creator that is a user (seen live on 2026-12-01), and
    // the definition says so: missing from an intact creator, it is not set. Without the creator
    // object itself, it is unknown, with a warning.
    let mut body = asset_body(creator(Some("42"), None, None));
    body["creationContext"]["creator"]
        .as_object_mut()
        .unwrap()
        .remove("experienceId");
    let (out, warnings) = observed(body);
    assert_eq!(value_of(&out, "creator.experience"), Observed::Absent);
    assert!(warnings.is_empty());
    let mut body = asset_body(creator(Some("42"), None, None));
    body["creationContext"]
        .as_object_mut()
        .unwrap()
        .remove("creator");
    let (out, warnings) = observed(body);
    assert_eq!(value_of(&out, "creator.experience"), Observed::Unknown);
    assert!(
        warnings
            .iter()
            .any(|w| w.pointer.starts_with("/creationContext/creator")),
        "{warnings:?}"
    );

    // A value of the wrong type is unknown as well.
    for (field, value, property) in [
        ("isPublished", json!("yes"), "published"),
        ("revisionCreateTime", json!("last tuesday"), "revisionTime"),
        ("revisionCreateTime", json!(1_700_000_000), "revisionTime"),
    ] {
        let mut body = asset_body(creator(Some("42"), None, None));
        body[field] = value;
        let (out, warnings) = observed(body);
        assert_eq!(value_of(&out, property), Observed::Unknown, "{property}");
        assert_eq!(warnings.len(), 1, "{property}");
    }
}

#[test]
fn create_sends_the_experience_and_the_publication_in_the_document() {
    let values = desired(&[
        ("type", json!("model")),
        ("name", json!("Rig")),
        ("description", json!("A rig")),
        ("creator.experience", json!("987")),
        ("published", json!(true)),
        ("file", json!("art/rig.fbx")),
    ]);
    let (call, left) = plan_create(&asset(), &values, &context()).unwrap();
    assert!(left.is_empty());
    assert_eq!(call.target, "create");
    assert_eq!(call.op, CREATE);
    assert!(call.costs_robux);
    assert_eq!(
        document(&call),
        json!({
            "assetType": "Model",
            "displayName": "Rig",
            "description": "A rig",
            "creationContext": {
                "creator": {"experienceId": "987"},
                "expectedPrice": 0
            },
            "published": true
        })
    );
    // The experience's ID is text, and the publication is a boolean, as the spec types them.
    let document = document(&call);
    assert!(document["creationContext"]["creator"]["experienceId"].is_string());
    assert!(document["published"].is_boolean());
    assert!(call.wait.is_some());
}

#[test]
fn updating_the_publication_sends_it_in_the_document_and_names_it_in_the_mask() {
    let (calls, left) = plan_update(
        &asset(),
        &desired(&[("published", json!(true))]),
        &context(),
    )
    .unwrap();
    assert!(left.is_empty());
    assert_eq!(calls.len(), 1);
    let call = &calls[0];
    assert_eq!(call.target, "main");
    assert_eq!(call.op, UPDATE);
    assert_eq!(call.params.get("assetId"), Some(&json!("123")));
    assert_eq!(call.params.get("updateMask"), Some(&json!("published")));
    assert_eq!(document(call), json!({"assetId": "123", "published": true}));
    assert_eq!(call.properties, ["published"]);
    assert!(call.wait.is_some());
    assert_eq!(
        call.identity_pointer.as_deref(),
        Some("/response/revisionId")
    );

    // With the name, in the order of the properties; and with a file, which names no mask.
    let (calls, _) = plan_update(
        &asset(),
        &desired(&[("published", json!(false)), ("name", json!("Rig"))]),
        &context(),
    )
    .unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(
        calls[0].params.get("updateMask"),
        Some(&json!("displayName,published"))
    );
    assert_eq!(
        document(&calls[0]),
        json!({"assetId": "123", "displayName": "Rig", "published": false})
    );
    let (calls, _) = plan_update(
        &asset(),
        &desired(&[("published", json!(true)), ("file", json!("art/rig.fbx"))]),
        &context(),
    )
    .unwrap();
    assert_eq!(calls.len(), 1);
    assert_eq!(
        document(&calls[0]),
        json!({"assetId": "123", "published": true})
    );
    let WriteBody::Multipart { files, .. } = &calls[0].body else {
        panic!("expected a multipart body");
    };
    assert_eq!(files.len(), 1);
}

#[test]
fn the_creator_and_the_revision_time_cannot_be_updated() {
    let (calls, left) = plan_update(
        &asset(),
        &desired(&[
            ("creator.experience", json!("988")),
            ("revisionTime", json!("2026-12-02T00:00:00Z")),
        ]),
        &context(),
    )
    .unwrap();
    assert!(calls.is_empty());
    assert_eq!(left, ["creator.experience", "revisionTime"]);
}

#[test]
fn the_contract_flags_a_wrong_pointer_in_any_of_the_three() {
    // Controls: each pointer is checked against the response and the request schemas.
    let spec = Spec::embedded().unwrap();
    for (name, wrong) in [
        ("creator.experience", "/creationContext/creator/experience"),
        ("published", "/isPublishedNow"),
        ("revisionTime", "/revisionCreatedAt"),
    ] {
        let mut definition = asset();
        let property = definition
            .properties
            .iter_mut()
            .find(|(n, _)| n == name)
            .unwrap();
        property.1.read[0].pointer = wrong.to_owned();
        // Keep the field Roblox leaves out in step with the read, so only the schema objects.
        if property.1.omitted_at.is_some() {
            property.1.omitted_at = Some(wrong.to_owned());
        }
        let problems = validate(&definition, &spec);
        assert_eq!(problems.len(), 1, "{name}: {problems:?}");
        assert!(problems[0].location.contains(name), "{problems:?}");
    }
    let mut definition = asset();
    let property = definition
        .properties
        .iter_mut()
        .find(|(n, _)| n == "published")
        .unwrap();
    property.1.write[1].pointer = "/request/publish".to_owned();
    let problems = validate(&definition, &spec);
    assert_eq!(problems.len(), 1, "{problems:?}");
}
