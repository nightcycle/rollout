//! Tests for a JSON document in a form field, waiting for an operation, kinds that cannot be
//! listed, and a file import that takes a URL the item carries ("Writes" in `docs/13`). Every
//! definition here is over real operations of the embedded spec.

use rbx_web::spec::Spec;
use serde_json::{Value, json};

use super::*;

/// An uploaded asset: a form with a `request` document and a `fileContent` file, an operation to
/// wait for, and no list.
const ASSET: &str = r#"
kind: asset
section: assets
read:
  main:
    op: GET apis/assets/v1/assets/{assetId}
    params: { assetId: $id }
create:
  op: POST apis/assets/v1/assets
  body: multipart
  fixed:
    /request/assetType: Decal
    /request/creationContext/creator/userId: $experience.id
  wait:
    op: GET apis/assets/v1/operations/{operationId}
    operation: /operationId
    param: operationId
    done: /done
    failed: /error/message
  id: /response/assetId
update:
  main:
    op: PATCH apis/assets/v1/assets/{assetId}
    params: { assetId: $id }
    body: multipart
    mask: updateMask
    fixed:
      /request/published: true
    wait:
      op: GET apis/assets/v1/operations/{operationId}
      operation: /operationId
      param: operationId
      done: /done
    identity: /response/revisionId
properties:
  name:
    type: string
    read: main:/displayName
    write: [create:/request/displayName, main:/request/displayName]
  description:
    type: string
    read: main:/description
    write: [create:/request/description, main:/request/description]
  price:
    type: integer
    write: create:/request/creationContext/expectedPrice
  privacy:
    type: string
    write: main:/request/creationContext/assetPrivacy
  alias:
    type: string
    write: main:/request/displayName
  previews:
    type: json
    write: [create:/request/previews, main:/request/previews]
  tag:
    type: string
    write: [create:/additionalParameters, main:/additionalParameters]
  file:
    type: file
    extension: png
    read: main:/revisionId
    write: [create:/fileContent, main:/fileContent]
"#;

fn asset() -> Definition {
    Definition::from_yaml_str(ASSET).unwrap()
}

fn spec() -> Spec {
    Spec::embedded().unwrap()
}

fn context() -> ParamContext<'static> {
    ParamContext {
        id: Some("77"),
        experience_id: Some("5"),
        parent_id: None,
        value: None,
        context: &[],
        fresh: &[],
    }
}

fn problems(definition: &Definition) -> Vec<(String, String)> {
    validate(definition, &spec())
        .into_iter()
        .map(|p| (p.kind, p.location))
        .collect()
}

fn pair(kind: &str, location: &str) -> (String, String) {
    (kind.to_owned(), location.to_owned())
}

fn parse_err(text: &str) -> (String, String) {
    match Definition::from_yaml_str(text) {
        Err(DefinitionError::Invalid { location, message }) => (location, message),
        other => panic!("expected an Invalid error, got {other:?}"),
    }
}

fn desired(items: &[(&str, Value)]) -> Vec<(String, Value)> {
    items
        .iter()
        .map(|(n, v)| ((*n).to_owned(), v.clone()))
        .collect()
}

fn form(call: &WriteCall) -> (&[(String, String)], &[FilePart]) {
    match &call.body {
        WriteBody::Multipart { fields, files } => (fields, files),
        other => panic!("expected a multipart body, got {other:?}"),
    }
}

/// `ASSET` with one line replaced, parsed.
fn changed(from: &str, to: &str) -> Definition {
    assert!(ASSET.contains(from), "`{from}` is not in the definition");
    Definition::from_yaml_str(&ASSET.replacen(from, to, 1)).unwrap()
}

// ------------------------------------------------- a JSON document in a form field

#[test]
fn the_asset_definition_passes_the_contract() {
    assert_eq!(problems(&asset()), Vec::<(String, String)>::new());
}

#[test]
fn a_document_is_one_text_field_of_compact_json_beside_a_file_and_a_plain_field() {
    let values = desired(&[
        ("file", json!("art/logo.png")),
        ("tag", json!("plain")),
        ("price", json!(0)),
        ("name", json!("Logo")),
        ("description", json!("The logo")),
    ]);
    let (call, left) = plan_create(&asset(), &values, &context()).unwrap();
    assert!(left.is_empty());
    let (fields, files) = form(&call);
    // `fixed` comes first, so the document sits where its first entry is; the plain field after.
    let names: Vec<&str> = fields.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, ["request", "additionalParameters"]);
    let expected = json!({
        "request": {
            "assetType": "Decal",
            "creationContext": { "creator": { "userId": "5" }, "expectedPrice": 0 },
            "displayName": "Logo",
            "description": "The logo",
        }
    });
    assert_eq!(
        serde_json::from_str::<Value>(&fields[0].1).unwrap(),
        expected["request"]
    );
    // Compact: exactly what `serde_json` writes with no spaces.
    assert_eq!(fields[0].1, expected["request"].to_string());
    assert!(!fields[0].1.contains(": "));
    assert_eq!(fields[1], ("additionalParameters".into(), "plain".into()));
    assert_eq!(
        files,
        [FilePart {
            field: "fileContent".to_owned(),
            property: "file".to_owned(),
            path: "art/logo.png".to_owned()
        }]
    );
    assert_eq!(
        call.properties,
        ["name", "description", "price", "tag", "file"]
    );
    // A form with no `mask` has no mask parameter.
    assert_eq!(call.params.get("updateMask"), None);
}

#[test]
fn a_json_property_is_written_into_a_document_with_its_type() {
    let values = desired(&[("previews", json!([{ "asset": "assets/1", "altText": "a" }]))]);
    let (call, _) = plan_create(&asset(), &values, &context()).unwrap();
    let (fields, _) = form(&call);
    let document: Value = serde_json::from_str(&fields[0].1).unwrap();
    assert_eq!(
        document["previews"],
        json!([{ "asset": "assets/1", "altText": "a" }])
    );
    assert_eq!(document["assetType"], "Decal");
}

#[test]
fn an_integer_fixed_value_inside_a_document_is_a_number() {
    let def = changed(
        "    /request/creationContext/creator/userId: $experience.id\n",
        "    /request/creationContext/expectedPrice: { value: $experience.id, type: integer }\n",
    );
    let (call, _) = plan_create(&def, &[], &context()).unwrap();
    let (fields, _) = form(&call);
    let document: Value = serde_json::from_str(&fields[0].1).unwrap();
    assert_eq!(document["creationContext"]["expectedPrice"], json!(5));
}

#[test]
fn the_mask_of_a_multipart_target_lists_document_paths_without_duplicates() {
    let values = desired(&[
        ("name", json!("Logo")),
        ("tag", json!("plain")),
        ("privacy", json!("OpenUse")),
        ("alias", json!("Logo again")),
        ("description", json!("d")),
        ("file", json!("art/logo.png")),
    ]);
    let (calls, left) = plan_update(&asset(), &values, &context()).unwrap();
    assert!(left.is_empty());
    assert_eq!(calls.len(), 1);
    // In the order written, nested paths joined with dots, `displayName` once. The plain field,
    // the file and the fixed `published` are not in it.
    assert_eq!(
        calls[0].params.get("updateMask"),
        Some(&json!(
            "displayName,description,creationContext.assetPrivacy"
        ))
    );
    let (fields, files) = form(&calls[0]);
    let names: Vec<&str> = fields.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, ["request", "additionalParameters"]);
    assert_eq!(files.len(), 1);
    let document: Value = serde_json::from_str(&fields[0].1).unwrap();
    assert_eq!(document["published"], json!(true));
    assert_eq!(document["displayName"], "Logo again");
}

#[test]
fn a_mask_that_has_nothing_in_a_document_is_left_out() {
    let values = desired(&[("tag", json!("plain"))]);
    let (calls, _) = plan_update(&asset(), &values, &context()).unwrap();
    assert_eq!(calls[0].params.get("updateMask"), None);
}

#[test]
fn a_form_field_written_as_a_plain_field_and_a_document_cannot_be_built() {
    let def = changed(
        "    write: main:/request/displayName\n",
        "    write: main:/request\n",
    );
    let values = desired(&[("name", json!("a")), ("alias", json!("b"))]);
    let error = plan_update(&def, &values, &context()).unwrap_err();
    assert!(error.contains("request"), "{error}");
    assert!(
        error.contains("plain field and as a JSON document"),
        "{error}"
    );
}

#[test]
fn the_contract_flags_a_form_field_used_both_ways_at_the_second_use() {
    let def = changed(
        "    write: main:/request/displayName\n",
        "    write: main:/request\n",
    );
    // `name` writes `/request/displayName` first; `alias` then writes `/request` plainly.
    assert_eq!(
        problems(&def),
        [pair("bad-write", "properties.alias.write")]
    );
    // A `fixed` entry counts as a use, and comes before the properties: a plain `/request` there
    // makes every later document use of the field the second use.
    let def = changed(
        "    /request/assetType: Decal
",
        "    /request: whole
",
    );
    assert_eq!(
        problems(&def),
        [
            pair(
                "bad-write",
                "create.fixed./request/creationContext/creator/userId"
            ),
            pair("bad-write", "properties.name.write[0]"),
            pair("bad-write", "properties.description.write[0]"),
            pair("bad-write", "properties.price.write"),
            pair("bad-write", "properties.previews.write[0]"),
        ]
    );
}

#[test]
fn the_contract_checks_a_document_pointer_when_the_spec_describes_the_field() {
    // The spec gives the `request` field of the asset upload an object schema (an `allOf` of
    // `AssetsUploadApi.Asset`), so a name that is not in it is an error.
    let def = changed(
        "    write: main:/request/creationContext/assetPrivacy\n",
        "    write: main:/request/creationContext/nothing\n",
    );
    assert_eq!(
        problems(&def),
        [pair("unknown-write-pointer", "properties.privacy.write")]
    );
    // A field the spec gives no contents is not checked inside.
    let def = changed(
        "    write: [create:/additionalParameters, main:/additionalParameters]\n",
        "    write: [create:/additionalParameters/anything, main:/additionalParameters]\n",
    );
    assert_eq!(problems(&def), Vec::<(String, String)>::new());
    // An unknown form field is an error, as it always was.
    let def = changed(
        "    write: [create:/additionalParameters, main:/additionalParameters]\n",
        "    write: [create:/nothing/at/all, main:/additionalParameters]\n",
    );
    assert_eq!(
        problems(&def),
        [pair("unknown-write-pointer", "properties.tag.write[0]")]
    );
}

#[test]
fn a_file_cannot_be_written_into_a_document_and_a_json_property_only_into_one() {
    let (location, _) = parse_err(&ASSET.replace(
        "write: [create:/fileContent, main:/fileContent]",
        "write: [create:/request/file, main:/fileContent]",
    ));
    assert_eq!(location, "properties.file.write");
    // A json property in a plain form field is still refused by the contract.
    let def = changed(
        "    write: [create:/request/previews, main:/request/previews]\n",
        "    write: [create:/additionalParameters, main:/request/previews]\n",
    );
    assert_eq!(
        problems(&def),
        [pair("bad-write", "properties.previews.write[0]")]
    );
}

// ------------------------------------------------------------- waiting for an operation

#[test]
fn a_wait_parses_with_each_key_and_reaches_the_call() {
    let def = asset();
    let create = def.create.as_ref().unwrap();
    let wait = create.wait.as_ref().unwrap();
    assert_eq!(wait.op, "GET apis/assets/v1/operations/{operationId}");
    assert_eq!(wait.operation, "/operationId");
    assert_eq!(wait.param, "operationId");
    assert_eq!(wait.done, crate::Done::Flag("/done".to_owned()));
    assert_eq!(wait.failed.as_deref(), Some("/error/message"));
    assert!(wait.params.is_empty());
    // `failed` is optional, and an update target may wait too.
    let update = &def.update[0].1;
    assert_eq!(update.wait.as_ref().unwrap().failed, None);

    let values = desired(&[("name", json!("Logo"))]);
    let (call, _) = plan_create(&def, &values, &context()).unwrap();
    let carried = call.wait.unwrap();
    assert_eq!(carried.op, wait.op);
    assert_eq!(carried.operation, "/operationId");
    assert_eq!(carried.param, "operationId");
    assert_eq!(carried.done, crate::Done::Flag("/done".to_owned()));
    assert_eq!(carried.failed.as_deref(), Some("/error/message"));
    let (calls, _) = plan_update(&def, &values, &context()).unwrap();
    assert!(calls[0].wait.is_some());
}

#[test]
fn a_wait_resolves_its_other_parameters_like_any_call() {
    let def = changed(
        "    wait:\n      op: GET apis/assets/v1/operations/{operationId}\n      operation: /operationId\n",
        "    wait:\n      op: GET apis/assets/v1/operations/{operationId}\n      params: { operationId: $id }\n      operation: /operationId\n",
    );
    let values = desired(&[("name", json!("Logo"))]);
    let (calls, _) = plan_update(&def, &values, &context()).unwrap();
    let wait = calls[0].wait.as_ref().unwrap();
    assert_eq!(wait.params.get("operationId"), Some(&json!("77")));
}

#[test]
fn a_call_without_a_wait_carries_none() {
    let (call, _) = plan_create(&asset(), &[], &context()).unwrap();
    assert!(call.wait.is_some());
    let text = "kind: thing\nsingleton: true\nread:\n  m: { op: 'GET apis/assets/v1/assets/{assetId}' }\ncreate:\n  op: POST apis/assets/v1/assets\n  body: multipart\nproperties: {}\n";
    let def = Definition::from_yaml_str(text).unwrap();
    let (call, _) = plan_create(&def, &[], &context()).unwrap();
    assert_eq!(call.wait, None);
}

#[test]
fn wait_parse_errors_have_locations() {
    let with = |wait: &str| {
        format!(
            "kind: thing\nsingleton: true\nread:\n  m: {{ op: GET x/ID }}\ncreate:\n  op: POST x\n  body: json\n  wait:\n{wait}\nproperties: {{}}\n"
        )
    };
    let err = |wait: &str| parse_err(&with(wait)).0;
    let full = "    op: GET y\n    operation: /a\n    param: p\n    done: /d\n";
    assert!(Definition::from_yaml_str(&with(full)).is_ok());
    assert_eq!(
        err("    operation: /a\n    param: p\n    done: /d\n"),
        "create.wait.op"
    );
    assert_eq!(
        err("    op: GET y\n    param: p\n    done: /d\n"),
        "create.wait.operation"
    );
    assert_eq!(
        err("    op: GET y\n    operation: /a\n    done: /d\n"),
        "create.wait.param"
    );
    assert_eq!(
        err("    op: GET y\n    operation: /a\n    param: p\n"),
        "create.wait.done"
    );
    assert_eq!(err(&format!("{full}    nope: 1\n")), "create.wait.nope");
    assert_eq!(
        err("    op: GET y\n    operation: a\n    param: p\n    done: /d\n"),
        "create.wait.operation"
    );
    assert_eq!(
        err("    op: GET y\n    operation: ''\n    param: p\n    done: /d\n"),
        "create.wait.operation"
    );
    assert_eq!(
        err(&format!("{full}    failed: ''\n")),
        "create.wait.failed"
    );
    assert_eq!(err(&format!("{full}    failed: 3\n")), "create.wait.failed");
    assert_eq!(err(&format!("{full}    params: 3\n")), "create.wait.params");
    assert_eq!(
        err(&format!("{full}    anonymous: true\n")),
        "create.wait.anonymous"
    );
    assert_eq!(err("    3"), "create.wait");
}

#[test]
fn wait_is_allowed_on_remove_and_refused_on_order() {
    // A discard that answers with an operation waits for it (experiments); `then` still is not allowed there.
    let text = "kind: thing\nsingleton: true\nread:\n  m: { op: GET x/ID }\nremove:\n  op: DELETE x\n  body: none\n  wait: { op: GET y, operation: /a, param: p, done: /d }\nproperties: {}\n";
    let definition = Definition::from_yaml_str(text).unwrap();
    let RemoveDef::Call(call) = &definition.remove else {
        unreachable!("the removal is a call");
    };
    assert!(call.wait.is_some());
    let text = "kind: thing\nsingleton: true\nread:\n  m: { op: GET x/ID }\nremove:\n  op: DELETE x\n  body: none\n  then: { op: POST z, body: none }\nproperties: {}\n";
    assert_eq!(parse_err(text).0, "remove.then");
    let text = "kind: thing\nsection: things\nlist: { op: GET x, items: /a, id: /b }\nlabel: { from: 'item:/n' }\nread:\n  m: { op: GET x/ID }\norder:\n  op: POST o\n  ids: /ids\n  wait: { op: GET y, operation: /a, param: p, done: /d }\nproperties: {}\n";
    assert_eq!(parse_err(text).0, "order.wait");
}

#[test]
fn bad_wait_cases_are_reported_at_the_key() {
    // Not a GET.
    let def = changed(
        "  wait:\n    op: GET apis/assets/v1/operations/{operationId}\n",
        "  wait:\n    op: POST apis/assets/v1/assets/{assetId}:archive\n",
    );
    let found = problems(&def);
    assert!(
        found.contains(&pair("bad-wait", "create.wait.op")),
        "{found:?}"
    );
    // The parameter is not one the wait operation has.
    let def = changed("    param: operationId\n", "    param: wrongId\n");
    assert_eq!(problems(&def), [pair("bad-wait", "create.wait.param")]);
    // `done` and `failed` are not in the wait operation's response.
    let def = changed(
        "    done: /done\n    failed: /error/message\n",
        "    done: /finished\n    failed: /error/why\n",
    );
    assert_eq!(
        problems(&def),
        [
            pair("bad-wait", "create.wait.done"),
            pair("bad-wait", "create.wait.failed"),
        ]
    );
    // The pointer to the operation is not in the write's response.
    let def = changed(
        "    operation: /operationId\n    param: operationId\n    done: /done\n    failed",
        "    operation: /nothing\n    param: operationId\n    done: /done\n    failed",
    );
    assert_eq!(problems(&def), [pair("bad-wait", "create.wait.operation")]);
    // The operation does not exist; the usual code applies, at the wait's own `op`.
    let def = changed(
        "    op: GET apis/assets/v1/operations/{operationId}\n    operation: /operationId\n    param: operationId\n    done: /done\n    failed",
        "    op: GET apis/assets/v1/nothing/{operationId}\n    operation: /operationId\n    param: operationId\n    done: /done\n    failed",
    );
    assert_eq!(
        problems(&def),
        [pair("unknown-operation", "create.wait.op")]
    );
    // An update target's wait is located under `update.<target>`.
    let def = changed(
        "      param: operationId\n      done: /done\n",
        "      param: wrongId\n      done: /gone\n",
    );
    assert_eq!(
        problems(&def),
        [
            pair("bad-wait", "update.main.wait.param"),
            pair("bad-wait", "update.main.wait.done"),
        ]
    );
}

#[test]
fn with_a_wait_id_and_identity_are_checked_against_the_wait_response() {
    // Asset has `/assetId` at its top; the operation that created it has it under `/response`.
    let def = changed("  id: /response/assetId\n", "  id: /assetId\n");
    assert_eq!(problems(&def), [pair("unknown-pointer", "create.id")]);
    // Waiting on a call that answers with an asset makes `/assetId` the place to read it.
    let def = changed(
        "    op: GET apis/assets/v1/operations/{operationId}\n    operation: /operationId\n    param: operationId\n    done: /done\n    failed: /error/message\n  id: /response/assetId\n",
        "    op: GET apis/assets/v1/assets/{assetId}\n    operation: /operationId\n    param: assetId\n    done: /path\n  id: /assetId\n",
    );
    assert_eq!(problems(&def), Vec::<(String, String)>::new());
}

// -------------------------------------------------------------- kinds rollout cannot list

#[test]
fn a_kind_with_a_section_and_no_list_parses_with_and_without_a_label() {
    let def = asset();
    assert_eq!(def.section.as_deref(), Some("assets"));
    assert!(def.list.is_none() && def.label.is_none() && !def.singleton);
    let labelled = format!("label: {{ from: 'main:/displayName' }}\n{ASSET}");
    let def = Definition::from_yaml_str(&labelled).unwrap();
    assert!(def.list.is_none() && def.label.is_some());
    assert_eq!(problems(&def), Vec::<(String, String)>::new());
    // A kind with a list still needs its label rules.
    let text = "kind: k\nsection: s\nlist: { op: x, items: /a, id: /b }\nread: { m: { op: y } }\nproperties: {}\n";
    assert_eq!(parse_err(text).0, "label");
    // And a kind with neither section nor `singleton: true` is as invalid as ever.
    let text = "kind: k\nread: { m: { op: y } }\nproperties: {}\n";
    assert_eq!(parse_err(text).0, "section");
}

#[test]
fn a_kind_with_no_list_cannot_read_from_item_or_have_an_order() {
    let def = changed(
        "    read: main:/displayName\n",
        "    read: item:/displayName\n",
    );
    assert_eq!(
        problems(&def),
        [pair("unknown-source", "properties.name.read")]
    );
    let text = format!(
        "{ASSET}order:\n  op: POST gameinternationalization/v1/game-thumbnails/games/{{gameId}}/language-codes/{{languageCode}}/images/order\n  params: {{ gameId: $experience.id, languageCode: en-us }}\n  ids: /mediaAssetIds\n  type: integer\n"
    );
    let def = Definition::from_yaml_str(&text).unwrap();
    assert_eq!(problems(&def), [pair("bad-order", "order")]);
}

// --------------------------------------------- a file import from a URL the item carries

const THUMBNAIL: &str = r#"
kind: thumbnail
section: thumbnails
parent: experience
label:
  from: item:/mediaAssetAltText
list:
  op: GET gameinternationalization/v1/game-thumbnails/games/{gameId}/images
  params: { gameId: $experience.id }
  items: /data/[languageCode=en-us]/mediaAssets
  id: /mediaAssetId
read:
  language:
    op: GET gameinternationalization/v1/source-language/games/{gameId}
    params: { gameId: $experience.id }
properties:
  image:
    type: file
    read: item:/mediaAssetId
    extension: png
    import:
      - op: GET apis/asset-delivery-api/v1/assetId/{assetId}
        params: { assetId: $value }
        location: /location
      - url: item:/mediaAssetUrl
        lossy: true
"#;

fn thumbnail_imports(definition: &Definition) -> Vec<ImportSource> {
    match &definition.property("image").unwrap().kind {
        PropertyKind::File { import, .. } => import.clone(),
        other => panic!("not a file: {other:?}"),
    }
}

#[test]
fn an_import_entry_may_give_a_url_instead_of_an_operation() {
    let def = Definition::from_yaml_str(THUMBNAIL).unwrap();
    let import = thumbnail_imports(&def);
    assert_eq!(import.len(), 2);
    assert_eq!(import[0].url, None);
    assert_eq!(import[0].location.as_deref(), Some("/location"));
    assert_eq!(
        import[1].url,
        Some(ReadRef {
            source: "item".to_owned(),
            pointer: "/mediaAssetUrl".to_owned()
        })
    );
    assert!(import[1].lossy && !import[1].body && import[1].location.is_none());
    assert!(import[1].op.is_empty() && import[1].params.is_empty());
    assert_eq!(problems(&def), Vec::<(String, String)>::new());
}

#[test]
fn an_import_entry_has_either_op_or_url_never_both() {
    let with = |entry: &str| {
        THUMBNAIL.replace(
            "      - url: item:/mediaAssetUrl\n        lossy: true\n",
            entry,
        )
    };
    let err = |entry: &str| parse_err(&with(entry)).0;
    assert_eq!(
        err("      - { op: GET x, url: 'item:/mediaAssetUrl', location: /l }\n"),
        "properties.image.import[1]"
    );
    assert_eq!(
        err("      - { url: 'item:/mediaAssetUrl', location: /l }\n"),
        "properties.image.import[1].location"
    );
    assert_eq!(
        err("      - { url: 'item:/mediaAssetUrl', body: true }\n"),
        "properties.image.import[1].body"
    );
    assert_eq!(
        err("      - { url: 'item:/mediaAssetUrl', params: { a: 1 } }\n"),
        "properties.image.import[1].params"
    );
    assert_eq!(
        err("      - { url: 'item:/mediaAssetUrl', anonymous: true }\n"),
        "properties.image.import[1].anonymous"
    );
    assert_eq!(
        err("      - { lossy: true }\n"),
        "properties.image.import[1].op"
    );
    assert_eq!(
        err("      - { url: '/mediaAssetUrl' }\n"),
        "properties.image.import[1].url"
    );
    assert_eq!(
        err("      - { url: 3 }\n"),
        "properties.image.import[1].url"
    );
    // The old forms are unchanged.
    assert_eq!(err("      - { op: GET x }\n"), "properties.image.import[1]");
}

#[test]
fn the_contract_checks_the_source_and_pointer_of_an_import_url() {
    let with = |url: &str| {
        Definition::from_yaml_str(&THUMBNAIL.replace("item:/mediaAssetUrl", url)).unwrap()
    };
    assert_eq!(
        problems(&with("item:/nowhere")),
        [pair("unknown-pointer", "properties.image.import[1].url")]
    );
    assert_eq!(
        problems(&with("elsewhere:/mediaAssetUrl")),
        [pair("unknown-source", "properties.image.import[1].url")]
    );
    // A named source is checked against its own response.
    assert_eq!(
        problems(&with("language:/languageCode")),
        Vec::<(String, String)>::new()
    );
    assert_eq!(
        problems(&with("language:/mediaAssetUrl")),
        [pair("unknown-pointer", "properties.image.import[1].url")]
    );
}
