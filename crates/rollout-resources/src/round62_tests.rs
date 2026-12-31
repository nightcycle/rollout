//! Round 62: a file property's accepted content types (`content-types`) and the writes Roblox refuses for some values
//! of another property (`refused-when`) ("Files" and "A write Roblox refuses for some values of another property" in
//! `docs/13`): what the asset kind says, what loading and the contract refuse, and what a write call carries.
//! Nothing here has been run against Roblox.

use rbx_web::spec::Spec;

use super::*;

fn asset() -> Definition {
    builtin_definition("asset").unwrap().unwrap()
}

fn text() -> &'static str {
    include_str!("../../../resources/asset.yml")
}

fn load(text: &str) -> Result<Definition, (String, String)> {
    match Definition::from_yaml_str(text) {
        Ok(definition) => Ok(definition),
        Err(DefinitionError::Invalid { location, message }) => Err((location, message)),
        Err(other) => panic!("{other:?}"),
    }
}

fn refuse(text: &str) -> (String, String) {
    load(text).expect_err("the definition must be refused")
}

/// The asset's file with one passage changed.
fn with(from: &str, to: &str) -> String {
    assert!(text().contains(from), "`{from}` is not in the definition");
    text().replacen(from, to, 1)
}

/// The asset's file with its `content-types` entry replaced by `block`.
fn with_types(block: &str) -> String {
    let start = text()
        .find("    content-types:\n")
        .expect("content-types in asset.yml");
    let end = text()
        .find("    # A changed file for an asset that exists")
        .expect("the comment after content-types");
    format!("{}{block}{}", &text()[..start], &text()[end..])
}

fn contract(definition: &Definition) -> Vec<(String, String)> {
    validate(definition, &Spec::embedded().unwrap())
        .into_iter()
        .map(|p| (p.kind, p.location))
        .collect()
}

fn file_types(definition: &Definition) -> Vec<(String, String)> {
    let PropertyKind::File { content_types, .. } = &definition.property("file").unwrap().kind
    else {
        panic!("file is a file");
    };
    content_types.clone()
}

// ------------------------------------------------------------------------------ content-types

#[test]
fn the_asset_kind_gives_the_guides_table_and_jpg() {
    let types = file_types(&asset());
    let found = |ext: &str| {
        types
            .iter()
            .find(|(e, _)| e == ext)
            .map(|(_, t)| t.as_str())
    };
    for (ext, expected) in [
        ("fbx", "model/fbx"),
        ("gltf", "model/gltf+json"),
        ("glb", "model/gltf-binary"),
        ("rbxm", "model/x-rbxm"),
        ("rbxmx", "model/x-rbxm"),
        ("mp3", "audio/mpeg"),
        ("ogg", "audio/ogg"),
        ("wav", "audio/wav"),
        ("flac", "audio/flac"),
        ("png", "image/png"),
        ("jpeg", "image/jpeg"),
        ("jpg", "image/jpeg"),
        ("bmp", "image/bmp"),
        ("tga", "image/tga"),
        ("mp4", "video/mp4"),
        ("mov", "video/mov"),
        ("rbxl", "application/octet-stream"),
        ("rbxlx", "application/xml"),
    ] {
        assert_eq!(found(ext), Some(expected), "{ext}");
    }
    // Mesh is "Roblox only", and rollout's old guesses are not carried over.
    assert_eq!(types.len(), 18, "{types:?}");
    assert_eq!(found("gif"), None);
    assert_eq!(found("webp"), None);
    assert_eq!(found("xml"), None);
}

#[test]
fn a_property_that_names_no_types_accepts_any_extension_and_keeps_its_old_types() {
    // Another kind's file property says nothing.
    let icon = builtin_definition("icon").unwrap().unwrap();
    let PropertyKind::File { content_types, .. } = &icon.property("image").unwrap().kind else {
        panic!("image is a file");
    };
    assert!(content_types.is_empty());
    assert_eq!(
        file_extension_problem(icon.property("image").unwrap(), "anything.xyz"),
        None
    );
    // The asset's call carries its map, and a plain call carries none.
    let pairs = [(
        "file".to_owned(),
        vec![("png".to_owned(), "image/png".to_owned())],
    )];
    let mut call = bare_call();
    call.content_types = pairs.to_vec();
    assert_eq!(
        call.content_type_of("file", "A.PNG"),
        Ok(Some("image/png".to_owned()))
    );
    assert_eq!(call.content_type_of("other", "a.xyz"), Ok(None));
    let refused = call.content_type_of("file", "a.gif").unwrap_err();
    assert_eq!(refused, ".png");
}

fn bare_call() -> WriteCall {
    WriteCall {
        target: "create".to_owned(),
        op: "POST x".to_owned(),
        params: serde_json::Map::new(),
        body: WriteBody::None,
        properties: Vec::new(),
        costs_robux: false,
        spends_money: false,
        idempotency: None,
        id_pointer: None,
        new_id: None,
        identity_pointer: None,
        wait: None,
        then: None,
        failed: None,
        judged_by_read: false,
        masked: false,
        content_types: Vec::new(),
        chunked: None,
    }
}

#[test]
fn the_extension_check_names_the_file_and_what_is_accepted_and_ignores_case() {
    let definition = asset();
    let file = definition.property("file").unwrap();
    assert_eq!(file_extension_problem(file, "art/Logo.PNG"), None);
    assert_eq!(file_extension_problem(file, "m.rbxmx"), None);
    let problem = file_extension_problem(file, "art/logo.gif").unwrap();
    assert!(
        problem.starts_with("art/logo.gif has the extension .gif"),
        "{problem}"
    );
    assert!(problem.contains(".fbx, .gltf"), "{problem}");
    assert!(problem.contains(" and .rbxlx"), "{problem}");
    let none = file_extension_problem(file, "art/logo").unwrap();
    assert!(none.contains("has no extension"), "{none}");
    // A property that is not a file is never judged.
    assert_eq!(
        file_extension_problem(definition.property("name").unwrap(), "x.gif"),
        None
    );
}

#[test]
fn loading_refuses_every_bad_content_types_with_its_location() {
    let cases: [(&str, &str, &str); 9] = [
        (
            "a list",
            "    content-types: [png]\n",
            "a map from extension",
        ),
        (
            "a string",
            "    content-types: png\n",
            "a map from extension",
        ),
        ("empty", "    content-types: {}\n", "is empty"),
        (
            "a dot",
            "    content-types:\n      .png: image/png\n",
            "has a dot",
        ),
        (
            "upper case",
            "    content-types:\n      PNG: image/png\n",
            "upper case",
        ),
        (
            "no slash",
            "    content-types:\n      png: png\n",
            "not a content type",
        ),
        (
            "a second slash",
            "    content-types:\n      png: image/png/x\n",
            "not a content type",
        ),
        (
            "a space",
            "    content-types:\n      png: image/png; charset=x\n",
            "not a content type",
        ),
        (
            "not text",
            "    content-types:\n      png: 3\n",
            "expected text",
        ),
    ];
    for (what, block, says) in cases {
        let (location, message) = refuse(&with_types(block));
        assert!(
            location.starts_with("properties.file.content-types"),
            "{what}: {location}"
        );
        assert!(message.contains(says), "{what}: {message}");
    }
    // The key is for a file only.
    let (location, _) = refuse(&with(
        "  name:\n    verified: verified\n    type: string\n",
        "  name:\n    verified: verified\n    type: string\n    content-types: { png: image/png }\n",
    ));
    assert_eq!(location, "properties.name.content-types");
}

#[test]
fn the_contract_says_it_of_a_definition_built_another_way() {
    let mut definition = asset();
    assert!(
        !contract(&definition)
            .iter()
            .any(|(kind, _)| kind == "bad-content-types"),
        "{:?}",
        contract(&definition)
    );
    let property = &mut definition
        .properties
        .iter_mut()
        .find(|(name, _)| name == "file")
        .unwrap()
        .1;
    let PropertyKind::File { content_types, .. } = &mut property.kind else {
        panic!("file");
    };
    content_types.push(("TGA".to_owned(), "image/tga".to_owned()));
    content_types.push(("x.y".to_owned(), "image/x".to_owned()));
    content_types.push(("zip".to_owned(), "zip".to_owned()));
    let found = contract(&definition);
    for location in [
        "properties.file.content-types",
        "properties.file.content-types.zip",
    ] {
        assert!(
            found.contains(&("bad-content-types".to_owned(), location.to_owned())),
            "{location}: {found:?}"
        );
    }
    assert_eq!(
        found
            .iter()
            .filter(|(kind, _)| kind == "bad-content-types")
            .count(),
        3,
        "{found:?}"
    );
}

#[test]
fn a_write_call_carries_the_types_of_the_file_properties_that_name_them() {
    let definition = asset();
    // The built call for a create with a file carries the asset's map for the property.
    let desired = [
        ("type".to_owned(), serde_json::json!("model")),
        ("name".to_owned(), serde_json::json!("Thing")),
        ("file".to_owned(), serde_json::json!("thing.rbxmx")),
    ];
    let context = ParamContext {
        id: None,
        experience_id: Some("5"),
        parent_id: None,
        value: None,
        context: &[],
        fresh: &[],
    };
    let (call, _) = plan_create(&definition, &desired, &context).unwrap();
    assert_eq!(call.content_types.len(), 1);
    assert_eq!(call.content_types[0].0, "file");
    assert_eq!(call.content_types[0].1, file_types(&definition));
    // Without a file there is nothing to say.
    let (call, _) = plan_create(&definition, &desired[..2], &context).unwrap();
    assert!(call.content_types.is_empty());
}

// ------------------------------------------------------------------------------ refused-when

#[test]
fn the_asset_kind_refuses_archiving_a_model_and_changing_a_files_other_than_a_models() {
    let definition = asset();
    let state = &definition.property("state").unwrap().refused_when;
    assert_eq!(state.len(), 1);
    assert_eq!(state[0].property, "type");
    assert_eq!(state[0].is, ["model"]);
    assert!(!state[0].is_not);
    assert_eq!(state[0].value.as_deref(), Some("archived"));
    assert!(!state[0].updates_only);
    assert_eq!(
        state[0].source,
        RefusalSource::Seen("2026-12-05".to_owned())
    );
    assert!(state[0].reason.contains("does not archive Models"));
    assert!(state[0].applies_to("model"));
    assert!(!state[0].applies_to("decal"));

    let file = &definition.property("file").unwrap().refused_when;
    assert_eq!(file.len(), 1);
    assert_eq!(file[0].property, "type");
    assert_eq!(file[0].is, ["model", "place"]);
    assert!(file[0].is_not);
    assert_eq!(file[0].value, None);
    assert!(file[0].updates_only);
    assert!(matches!(file[0].source, RefusalSource::Documented(_)));
    assert!(file[0].reason.contains("new label"));
    assert!(file[0].reason.contains("a Model or a Place"));
    assert!(file[0].reason.contains("state: archived"));
    assert!(!file[0].applies_to("model"));
    assert!(!file[0].applies_to("place"));
    assert!(file[0].applies_to("decal"));
    assert!(file[0].applies_to("audio"));
    assert_eq!(
        file[0].source.describe().split(':').next(),
        Some("documented")
    );
    assert_eq!(state[0].source.describe(), "seen live on 2026-12-05");
}

const STATE_REFUSAL: &str =
    "      - property: type\n        is: [model]\n        value: archived\n";

#[test]
fn loading_refuses_a_refusal_with_an_unknown_property_value_or_shape() {
    // The other property is not there.
    let (location, message) = refuse(&with(STATE_REFUSAL, &STATE_REFUSAL.replace("type", "kind")));
    assert_eq!(location, "properties.state.refused-when[0].property");
    assert!(message.contains("there is no property `kind`"), "{message}");
    // It is not an enum.
    let (location, message) = refuse(&with(
        STATE_REFUSAL,
        &STATE_REFUSAL.replace("property: type", "property: name"),
    ));
    assert_eq!(location, "properties.state.refused-when[0].property");
    assert!(message.contains("not an `enum`"), "{message}");
    // A value of the other property that does not exist.
    let (location, message) = refuse(&with(
        STATE_REFUSAL,
        &STATE_REFUSAL.replace("[model]", "[modle]"),
    ));
    assert_eq!(location, "properties.state.refused-when[0].is");
    assert!(
        message.contains("`modle` is not a value of `type`"),
        "{message}"
    );
    assert!(message.contains("`model`"), "{message}");
    // The API's spelling is not the name.
    let (location, _) = refuse(&with(
        STATE_REFUSAL,
        &STATE_REFUSAL.replace("[model]", "[Model]"),
    ));
    assert_eq!(location, "properties.state.refused-when[0].is");
    // A value of this property that does not exist.
    let (location, message) = refuse(&with(
        STATE_REFUSAL,
        &STATE_REFUSAL.replace("archived", "gone"),
    ));
    assert_eq!(location, "properties.state.refused-when[0].value");
    assert!(
        message.contains("not a value of this property"),
        "{message}"
    );
    // `value` on a property that is not an enum.
    let (location, _) = refuse(&with(
        "        is-not: [model, place]\n        on: update\n",
        "        is-not: [model, place]\n        value: x\n        on: update\n",
    ));
    assert_eq!(location, "properties.file.refused-when[0].value");
    // Neither `is` nor `is-not`, and both.
    let (location, _) = refuse(&with(
        STATE_REFUSAL,
        "      - property: type\n        value: archived\n",
    ));
    assert_eq!(location, "properties.state.refused-when[0]");
    let (location, _) = refuse(&with(
        STATE_REFUSAL,
        "      - property: type\n        is: [model]\n        is-not: [decal]\n        value: archived\n",
    ));
    assert_eq!(location, "properties.state.refused-when[0].is-not");
    // A list of nothing.
    let (location, _) = refuse(&with(
        STATE_REFUSAL,
        &STATE_REFUSAL.replace("[model]", "[]"),
    ));
    assert_eq!(location, "properties.state.refused-when[0].is");
}

#[test]
fn loading_refuses_a_refusal_that_does_not_say_where_it_comes_from() {
    let seen = "        seen: 2026-12-05\n";
    let (location, message) = refuse(&with(seen, ""));
    assert_eq!(location, "properties.state.refused-when[0]");
    assert!(
        message.contains("where the refusal comes from"),
        "{message}"
    );
    let (location, message) = refuse(&with(seen, "        seen: yesterday\n"));
    assert_eq!(location, "properties.state.refused-when[0].seen");
    assert!(message.contains("YYYY-MM-DD"), "{message}");
    let (location, _) = refuse(&with(
        seen,
        "        seen: 2026-12-05\n        documented: the guide\n",
    ));
    assert_eq!(location, "properties.state.refused-when[0].documented");
    // `on` is `update` or nothing.
    let (location, _) = refuse(&with("        on: update\n", "        on: create\n"));
    assert_eq!(location, "properties.file.refused-when[0].on");
    // An entry with no reason, and an unknown key.
    let (location, _) = refuse(&with(
        "        value: archived\n        reason:",
        "        value: archived\n        because:",
    ));
    assert!(
        location.starts_with("properties.state.refused-when[0]"),
        "{location}"
    );
    // An empty list, and a property with no write.
    let (location, _) = refuse(&with(
        "    read: main:/displayName\n",
        "    read: main:/displayName\n    refused-when: []\n",
    ));
    assert_eq!(location, "properties.name.refused-when");
    let (location, message) = refuse(&with(
        "    read: main:/moderationResult/moderationState\n",
        "    read: main:/moderationResult/moderationState\n    refused-when:\n      - { property: type, is: [model], reason: x, seen: 2026-12-05 }\n",
    ));
    assert_eq!(location, "properties.moderation.refused-when");
    assert!(message.contains("has none"), "{message}");
}

#[test]
fn the_contract_says_it_of_a_refusal_built_another_way() {
    let mut definition = asset();
    assert!(
        !contract(&definition)
            .iter()
            .any(|(kind, _)| kind == "bad-refusal"),
        "{:?}",
        contract(&definition)
    );
    let set = |definition: &mut Definition, refusals: Vec<Refusal>| {
        definition
            .properties
            .iter_mut()
            .find(|(name, _)| name == "state")
            .unwrap()
            .1
            .refused_when = refusals;
    };
    let good = definition.property("state").unwrap().refused_when[0].clone();
    for (change, location) in [
        (
            Refusal {
                property: "nothing".to_owned(),
                ..good.clone()
            },
            "properties.state.refused-when[0].property",
        ),
        (
            Refusal {
                property: "name".to_owned(),
                ..good.clone()
            },
            "properties.state.refused-when[0].property",
        ),
        (
            Refusal {
                is: vec!["modle".to_owned()],
                ..good.clone()
            },
            "properties.state.refused-when[0].is",
        ),
        (
            Refusal {
                is_not: true,
                is: vec!["modle".to_owned()],
                ..good.clone()
            },
            "properties.state.refused-when[0].is-not",
        ),
        (
            Refusal {
                value: Some("gone".to_owned()),
                ..good.clone()
            },
            "properties.state.refused-when[0].value",
        ),
        (
            Refusal {
                property: "state".to_owned(),
                ..good.clone()
            },
            "properties.state.refused-when[0].property",
        ),
    ] {
        set(&mut definition, vec![change]);
        let found = contract(&definition);
        assert!(
            found.contains(&("bad-refusal".to_owned(), location.to_owned())),
            "{location}: {found:?}"
        );
    }
}
