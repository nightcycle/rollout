//! Tests for a file sent in chunks ("A file sent in chunks" in `docs/13`): the `chunked` block of `create` and an update
//! target, what loading refuses, what the contract check says against the spec, and the pure parts of the upload (the
//! chunk plan, the start body and the body that records a chunk). Every definition is the built-in asset with one thing
//! changed, over the embedded spec.

use rbx_web::spec::{Method, Spec};
use serde_json::{Map, Value, json};

use super::*;

const BASE: &str = include_str!("../../../resources/asset.yml");

/// The built-in asset with the first `from` (it is in `create`, which comes first) replaced.
fn changed_text(from: &str, to: &str) -> String {
    assert!(BASE.contains(from), "`{from}` is not in the definition");
    BASE.replacen(from, to, 1)
}

fn changed(from: &str, to: &str) -> Definition {
    Definition::from_yaml_str(&changed_text(from, to)).unwrap()
}

fn parse_err(text: &str) -> (String, String) {
    match Definition::from_yaml_str(text) {
        Err(DefinitionError::Invalid { location, message }) => (location, message),
        other => panic!("expected an Invalid error, got {other:?}"),
    }
}

fn refused(from: &str, to: &str) -> (String, String) {
    parse_err(&changed_text(from, to))
}

fn problems(definition: &Definition) -> Vec<(String, String)> {
    validate(definition, &Spec::embedded().unwrap())
        .into_iter()
        .map(|p| (p.kind, p.location))
        .collect()
}

fn pair(kind: &str, location: &str) -> (String, String) {
    (kind.to_owned(), location.to_owned())
}

fn builtin_asset() -> Definition {
    Definition::from_yaml_str(BASE).unwrap()
}

// ------------------------------------------------------------------- the built-in definition

#[test]
fn the_built_in_asset_has_the_block_on_its_two_upload_targets_and_passes_the_contract() {
    let definition = builtin_asset();
    assert_eq!(problems(&definition), Vec::<(String, String)>::new());

    let create = definition
        .create
        .as_ref()
        .unwrap()
        .chunked
        .as_ref()
        .unwrap();
    // The guide's 20 MB, taken as 10^6 bytes; and 16 MiB.
    assert_eq!(create.above, 20_000_000);
    assert_eq!(create.chunk_size, 16_777_216);
    assert_eq!(
        create.start.op,
        "POST apis/assets/v1/assets:multipartUpload"
    );
    assert!(create.start.params.is_empty());
    assert_eq!(create.start.form_field, "request");
    assert_eq!(create.start.asset, "/asset");
    assert_eq!(create.start.content_type, "/file/contentType");
    assert_eq!(create.start.size, "/file/filesize");
    assert_eq!(
        create.start.md5,
        Some(("/file/md5Checksum".to_owned(), Md5Encoding::Hex))
    );
    assert_eq!(create.url.omitted_when_zero, ["offset"]);
    assert_eq!(create.start.chunk_plan, "/file/chunkPlan");
    assert_eq!(create.start.operation, "/operationPath");
    assert_eq!(
        create.start.operation_prefix.as_deref(),
        Some("operations/")
    );
    assert_eq!(create.start.urls, "/uploadUrls");
    assert_eq!(create.url.verb, "/httpVerb");
    assert_eq!(create.url.url, "/url");
    assert_eq!(create.url.chunk, "/chunkNum");
    assert_eq!(create.url.offset, "/contentStart");
    assert_eq!(create.url.length, "/contentLength");
    assert_eq!(create.url.expires.as_deref(), Some("/expirationTimeMs"));
    assert_eq!(
        create.chunk_done.op,
        "POST apis/assets/v1/operations/{operationId}:multipartUploadChunkComplete"
    );
    assert_eq!(create.chunk_done.param, "operationId");
    assert_eq!(create.chunk_done.chunk, "/chunkNum");
    assert_eq!(create.chunk_done.etag, "/eTag");
    assert_eq!(
        create.done.op,
        "POST apis/assets/v1/operations/{operationId}:multipartUploadComplete"
    );
    assert_eq!(
        create.abort.op,
        "DELETE apis/assets/v1/operations/{operationId}:multipartUpload"
    );

    let update = &definition
        .update
        .iter()
        .find(|(name, _)| name == "main")
        .unwrap()
        .1;
    let chunked = update.chunked.as_ref().unwrap();
    assert_eq!(chunked.above, 20_000_000);
    assert_eq!(chunked.chunk_size, 16_777_216);
    assert_eq!(
        chunked.start.op,
        "PATCH apis/assets/v1/assets/{assetId}:multipartUpload"
    );
    assert_eq!(chunked.start.params.len(), 1);
    // The ordinary update names a mask; the chunked one cannot, and the definition says none.
    assert!(update.mask.is_some());

    // Nothing else of the kind has the block.
    let others = [
        definition
            .update
            .iter()
            .filter(|(name, _)| name != "main")
            .filter(|(_, t)| t.chunked.is_some())
            .count(),
        usize::from(matches!(&definition.remove, RemoveDef::Call(t) if t.chunked.is_some())),
    ];
    assert_eq!(others, [0, 0]);
}

#[test]
fn only_the_asset_has_a_chunked_block_among_the_built_in_kinds() {
    for definition in builtin().unwrap() {
        let any = definition
            .create
            .iter()
            .chain(definition.update.iter().map(|(_, t)| t))
            .any(|t| t.chunked.is_some());
        assert_eq!(any, definition.kind == "asset", "{}", definition.kind);
    }
}

#[test]
fn a_project_patch_can_lower_above_and_the_chunk_size() {
    let patch = json!({
        "create": {"chunked": {"above": 10, "chunk-size": 8}},
        "update": {"main": {"chunked": {"above": 10, "chunk-size": 8}}}
    });
    let definitions = builtin_with_patches(&[("asset", &patch)]).unwrap();
    let asset = definitions.iter().find(|d| d.kind == "asset").unwrap();
    let create = asset.create.as_ref().unwrap().chunked.as_ref().unwrap();
    assert_eq!((create.above, create.chunk_size), (10, 8));
    // What the patch did not name is as it was.
    assert_eq!(
        create.start.op,
        "POST apis/assets/v1/assets:multipartUpload"
    );
    assert_eq!(problems(asset), Vec::<(String, String)>::new());
}

#[test]
fn above_may_be_zero_so_that_every_file_goes_in_chunks() {
    let definition = changed("above: 20000000", "above: 0");
    assert_eq!(definition.create.unwrap().chunked.unwrap().above, 0);
}

#[test]
fn md5_may_be_left_out_and_base64_is_the_other_encoding() {
    let base64 = changed(
        "      md5-encoding: hex
",
        "      md5-encoding: base64
",
    );
    assert_eq!(
        base64.create.unwrap().chunked.unwrap().start.md5,
        Some(("/file/md5Checksum".to_owned(), Md5Encoding::Base64))
    );
    let without = changed(
        "      md5: /file/md5Checksum\n      md5-encoding: hex\n",
        "",
    );
    assert_eq!(without.create.unwrap().chunked.unwrap().start.md5, None);
}

#[test]
fn the_operation_prefix_and_the_expiry_are_optional() {
    let definition = changed("      operation-prefix: operations/\n", "");
    let chunked = definition.create.unwrap().chunked.unwrap();
    assert_eq!(chunked.start.operation_prefix, None);
    let definition = changed("      expires: /expirationTimeMs\n", "");
    assert_eq!(
        definition.create.unwrap().chunked.unwrap().url.expires,
        None
    );
}

// ------------------------------------------------------------------- what loading refuses

#[test]
fn above_and_chunk_size_must_be_whole_numbers_of_bytes() {
    for (from, to, location) in [
        ("above: 20000000", "above: big", "create.chunked.above"),
        ("above: 20000000", "above: -1", "create.chunked.above"),
        ("above: 20000000", "above: 1.5", "create.chunked.above"),
        ("above: 20000000", "above: \"20\"", "create.chunked.above"),
        (
            "chunk-size: 16777216",
            "chunk-size: 0",
            "create.chunked.chunk-size",
        ),
        (
            "chunk-size: 16777216",
            "chunk-size: [1]",
            "create.chunked.chunk-size",
        ),
    ] {
        let (at, message) = refused(from, to);
        assert_eq!(at, location, "{to}");
        assert!(message.contains("whole number of bytes"), "{to}: {message}");
    }
    let (at, message) = refused("    above: 20000000\n", "");
    assert_eq!(
        (at.as_str(), message.as_str()),
        ("create.chunked.above", "required key is missing")
    );
    let (at, _) = refused("    chunk-size: 16777216\n", "");
    assert_eq!(at, "create.chunked.chunk-size");
}

#[test]
fn every_part_of_the_block_is_required() {
    for (from, location) in [
        (
            "      form-field: request\n",
            "create.chunked.start.form-field",
        ),
        ("      asset: /asset\n", "create.chunked.start.asset"),
        (
            "      content-type: /file/contentType\n",
            "create.chunked.start.content-type",
        ),
        ("      size: /file/filesize\n", "create.chunked.start.size"),
        (
            "      chunk-plan: /file/chunkPlan\n",
            "create.chunked.start.chunk-plan",
        ),
        (
            "      operation: /operationPath\n",
            "create.chunked.start.operation",
        ),
        ("      urls: /uploadUrls\n", "create.chunked.start.urls"),
        ("      verb: /httpVerb\n", "create.chunked.url.verb"),
        ("      url: /url\n", "create.chunked.url.url"),
        (
            "      chunk: /chunkNum\n      offset",
            "create.chunked.url.chunk",
        ),
        ("      offset: /contentStart\n", "create.chunked.url.offset"),
        (
            "      length: /contentLength\n",
            "create.chunked.url.length",
        ),
        ("      etag: /eTag\n", "create.chunked.chunk-done.etag"),
    ] {
        let to = if from.ends_with("offset") {
            "      offset"
        } else {
            ""
        };
        let (at, message) = refused(from, to);
        assert_eq!(at, location, "{from}");
        assert_eq!(message, "required key is missing", "{from}");
    }
    for key in ["start", "url", "chunk-done", "done", "abort"] {
        // The block without the part.
        let mut value: Value = serde_yaml_ng::from_str(BASE).unwrap();
        value["create"]["chunked"]
            .as_object_mut()
            .unwrap()
            .remove(key);
        let (at, message) = parse_err(&serde_yaml_ng::to_string(&value).unwrap());
        assert_eq!(at, format!("create.chunked.{key}"));
        assert_eq!(message, "required key is missing");
    }
}

#[test]
fn an_unknown_key_in_the_block_is_refused_where_it_is() {
    let (at, message) = refused(
        "    above: 20000000\n",
        "    above: 20000000\n    chunky: 1\n",
    );
    assert_eq!(at, "create.chunked.chunky");
    assert!(message.contains("unknown key"), "{message}");
    let (at, _) = refused(
        "      form-field: request\n",
        "      form-field: request\n      extra: 1\n",
    );
    assert_eq!(at, "create.chunked.start.extra");
    let (at, _) = refused(
        "      verb: /httpVerb\n",
        "      verb: /httpVerb\n      extra: 1\n",
    );
    assert_eq!(at, "create.chunked.url.extra");
    let (at, _) = refused(
        "      param: operationId\n      chunk:",
        "      param: operationId\n      extra: 1\n      chunk:",
    );
    assert_eq!(at, "create.chunked.chunk-done.extra");
}

#[test]
fn the_checksum_needs_its_encoding_and_the_encoding_its_checksum() {
    let (at, message) = refused("      md5-encoding: hex\n", "");
    assert_eq!(at, "create.chunked.start.md5-encoding");
    assert!(message.contains("`md5` needs `md5-encoding`"), "{message}");
    let (at, message) = refused("      md5: /file/md5Checksum\n", "");
    assert_eq!(at, "create.chunked.start.md5");
    assert!(message.contains("`md5-encoding` needs `md5`"), "{message}");
    let (at, message) = refused("      md5-encoding: hex\n", "      md5-encoding: base32\n");
    assert_eq!(at, "create.chunked.start.md5-encoding");
    assert!(message.contains("expected `base64` or `hex`"), "{message}");
}

#[test]
fn a_pointer_must_name_a_field_and_not_a_position_or_the_whole_body() {
    let (at, message) = refused(
        "chunk-plan: /file/chunkPlan",
        "chunk-plan: /file/chunkPlan/0",
    );
    assert_eq!(at, "create.chunked.start.chunk-plan");
    assert!(message.contains("not a position in a list"), "{message}");
    let (at, message) = refused("asset: /asset", "asset: \"\"");
    assert_eq!(at, "create.chunked.start.asset");
    assert!(message.contains("not the whole body"), "{message}");
    let (at, _) = refused("chunk: /chunkNum\n      offset", "chunk: /0\n      offset");
    assert_eq!(at, "create.chunked.url.chunk");
}

#[test]
fn the_places_of_the_start_body_must_not_overlap() {
    let (at, message) = refused("size: /file/filesize", "size: /file");
    assert_eq!(at, "create.chunked.start.size");
    assert!(
        message.contains("each of these goes to a place of its own"),
        "{message}"
    );
    let (at, _) = refused(
        "content-type: /file/contentType",
        "content-type: /file/filesize",
    );
    assert_eq!(at, "create.chunked.start.size");
    // The asset document may not hold the places the file's facts go to, whichever comes later.
    let (at, _) = refused("asset: /asset", "asset: /file/chunkPlan");
    assert_eq!(at, "create.chunked.start.chunk-plan");
}

#[test]
fn the_chunk_and_the_etag_of_the_record_must_not_overlap() {
    let (at, message) = refused("      etag: /eTag", "      etag: /chunkNum/tag");
    assert_eq!(at, "create.chunked.chunk-done.etag");
    assert!(
        message.contains("each goes to a place of its own"),
        "{message}"
    );
}

#[test]
fn chunked_needs_a_multipart_target_that_waits_and_is_not_a_removal() {
    // A json body.
    let text = changed_text(
        "  body: multipart\n  # Uploading",
        "  body: json\n  # Uploading",
    );
    let (at, message) = parse_err(&text);
    assert_eq!(at, "create.chunked");
    assert!(message.contains("needs `body: multipart`"), "{message}");
    // No wait: the block goes with it, so only `chunked` is left in its place.
    let without_wait = BASE.replacen(
        "  wait:\n    op: GET apis/assets/v1/operations/{operationId}\n    operation: /operationId\n    param: operationId\n    done: /done\n    failed: /error/message\n  id: /response/assetId\n",
        "  id: /response/assetId\n",
        1,
    );
    assert_ne!(without_wait, BASE);
    let (at, message) = parse_err(&without_wait);
    assert_eq!(at, "create.chunked");
    assert!(message.contains("needs `wait`"), "{message}");
    // On a removal.
    let mut value: Value = serde_yaml_ng::from_str(BASE).unwrap();
    let chunked = value["create"]["chunked"].clone();
    value["remove"] = json!({"op": "DELETE apis/assets/v1/assets/{assetId}", "params": {"assetId": "$id"}, "body": "none", "chunked": chunked});
    let (location, message) = parse_err(&serde_yaml_ng::to_string(&value).unwrap());
    assert_eq!(location, "remove.chunked");
    assert!(
        message.contains("only allowed on `create` and an update target"),
        "{message}"
    );
}

// ------------------------------------------------------------------- the contract

#[test]
fn the_contract_names_an_operation_the_spec_does_not_have() {
    let definition = changed(
        "op: POST apis/assets/v1/assets:multipartUpload",
        "op: POST apis/assets/v1/assets:nope",
    );
    assert!(problems(&definition).contains(&pair("unknown-operation", "create.chunked.start.op")));
    let definition = changed(
        "op: DELETE apis/assets/v1/operations/{operationId}:multipartUpload",
        "op: DELETE apis/assets/v1/operations/{operationId}:nope",
    );
    assert!(problems(&definition).contains(&pair("unknown-operation", "create.chunked.abort.op")));
}

#[test]
fn the_contract_checks_each_pointer_against_the_start_body_and_answer() {
    for (from, to, kind, location) in [
        (
            "asset: /asset",
            "asset: /nope",
            "unknown-write-pointer",
            "create.chunked.start.asset",
        ),
        (
            "content-type: /file/contentType",
            "content-type: /file/nope",
            "unknown-write-pointer",
            "create.chunked.start.content-type",
        ),
        (
            "size: /file/filesize",
            "size: /file/nope",
            "unknown-write-pointer",
            "create.chunked.start.size",
        ),
        (
            "md5: /file/md5Checksum",
            "md5: /file/nope",
            "unknown-write-pointer",
            "create.chunked.start.md5",
        ),
        (
            "chunk-plan: /file/chunkPlan",
            "chunk-plan: /file/nope",
            "unknown-write-pointer",
            "create.chunked.start.chunk-plan",
        ),
        (
            "operation: /operationPath",
            "operation: /nope",
            "unknown-pointer",
            "create.chunked.start.operation",
        ),
        (
            "urls: /uploadUrls",
            "urls: /nope",
            "unknown-pointer",
            "create.chunked.start.urls",
        ),
        (
            "verb: /httpVerb",
            "verb: /nope",
            "unknown-pointer",
            "create.chunked.url.verb",
        ),
        (
            "url: /url\n",
            "url: /nope\n",
            "unknown-pointer",
            "create.chunked.url.url",
        ),
        (
            "      chunk: /chunkNum\n      offset",
            "      chunk: /nope\n      offset",
            "unknown-pointer",
            "create.chunked.url.chunk",
        ),
        (
            "offset: /contentStart",
            "offset: /nope",
            "unknown-pointer",
            "create.chunked.url.offset",
        ),
        (
            "length: /contentLength",
            "length: /nope",
            "unknown-pointer",
            "create.chunked.url.length",
        ),
        (
            "expires: /expirationTimeMs",
            "expires: /nope",
            "unknown-pointer",
            "create.chunked.url.expires",
        ),
        (
            "etag: /eTag",
            "etag: /nope",
            "unknown-write-pointer",
            "create.chunked.chunk-done.etag",
        ),
    ] {
        let definition = changed(from, to);
        assert!(
            problems(&definition).contains(&pair(kind, location)),
            "{to}: {:?}",
            problems(&definition)
        );
    }
}

#[test]
fn the_contract_checks_the_methods_the_parameters_and_the_form_field() {
    // The record of a chunk and the completion are POSTs, the abort a DELETE.
    let definition = changed(
        "op: POST apis/assets/v1/operations/{operationId}:multipartUploadComplete",
        "op: DELETE apis/assets/v1/operations/{operationId}:multipartUpload",
    );
    assert!(problems(&definition).contains(&pair("bad-chunked", "create.chunked.done.op")));
    let definition = changed(
        "op: DELETE apis/assets/v1/operations/{operationId}:multipartUpload",
        "op: POST apis/assets/v1/operations/{operationId}:multipartUploadComplete",
    );
    assert!(problems(&definition).contains(&pair("bad-chunked", "create.chunked.abort.op")));
    let definition = changed(
        "op: POST apis/assets/v1/operations/{operationId}:multipartUploadChunkComplete",
        "op: DELETE apis/assets/v1/operations/{operationId}:multipartUpload",
    );
    assert!(problems(&definition).contains(&pair("bad-chunked", "create.chunked.chunk-done.op")));
    // A parameter the operation does not have.
    let definition = changed("param: operationId\n    abort", "param: nope\n    abort");
    let _ = definition;
    let text = changed_text(
        "      op: DELETE apis/assets/v1/operations/{operationId}:multipartUpload\n      param: operationId",
        "      op: DELETE apis/assets/v1/operations/{operationId}:multipartUpload\n      param: nope",
    );
    let definition = Definition::from_yaml_str(&text).unwrap();
    assert!(
        problems(&definition).contains(&pair("unknown-parameter", "create.chunked.abort.param"))
    );
    // A form field the target writes nothing to.
    let definition = changed("form-field: request", "form-field: elsewhere");
    assert!(
        problems(&definition).contains(&pair("bad-chunked", "create.chunked.start.form-field"))
    );
}

#[test]
fn the_contract_wants_the_completion_to_answer_with_the_operation_the_wait_reads() {
    let definition = changed(
        "    operation: /operationId\n    param: operationId\n    done: /done",
        "    operation: /nope\n    param: operationId\n    done: /done",
    );
    let found = problems(&definition);
    assert!(
        found.contains(&pair("bad-chunked", "create.chunked.done.op")),
        "{found:?}"
    );
}

#[test]
fn the_five_operations_are_asset_operations_with_the_base_scope_first() {
    let spec = Spec::embedded().unwrap();
    for (id, method) in [
        ("POST apis/assets/v1/assets:multipartUpload", Method::Post),
        (
            "PATCH apis/assets/v1/assets/{assetId}:multipartUpload",
            Method::Patch,
        ),
        (
            "POST apis/assets/v1/operations/{operationId}:multipartUploadChunkComplete",
            Method::Post,
        ),
        (
            "POST apis/assets/v1/operations/{operationId}:multipartUploadComplete",
            Method::Post,
        ),
        (
            "DELETE apis/assets/v1/operations/{operationId}:multipartUpload",
            Method::Delete,
        ),
    ] {
        let operation = spec.operation(id).unwrap_or_else(|| panic!("{id}"));
        assert_eq!(operation.method, method, "{id}");
        assert_eq!(operation.transports[0].scopes[0], "asset:write", "{id}");
        assert!(operation.transports[0].auth.api_key, "{id}");
    }
}

// ------------------------------------------------------------------- the chunk plan

#[test]
fn a_chunk_plan_is_full_chunks_and_what_is_left() {
    // One chunk exactly, and one byte more.
    assert_eq!(chunk_plan(8, 8).unwrap(), [8]);
    assert_eq!(chunk_plan(9, 8).unwrap(), [8, 1]);
    assert_eq!(chunk_plan(7, 8).unwrap(), [7]);
    assert_eq!(chunk_plan(1, 8).unwrap(), [1]);
    // Many chunks.
    assert_eq!(chunk_plan(16, 8).unwrap(), [8, 8]);
    assert_eq!(chunk_plan(41, 8).unwrap(), [8, 8, 8, 8, 8, 1]);
    // The default chunk size, 16 MiB.
    let size = 16_777_216;
    assert_eq!(chunk_plan(size, size).unwrap(), [size]);
    assert_eq!(chunk_plan(size + 1, size).unwrap(), [size, 1]);
    let plan = chunk_plan(20 * size + 5, size).unwrap();
    assert_eq!(plan.len(), 21);
    assert!(plan[..20].iter().all(|n| *n == size));
    assert_eq!(plan[20], 5);
    // A plan always adds up to the file.
    for total in [1_u64, 2, 7, 8, 9, 15, 16, 17, 1000, 12_345] {
        assert_eq!(chunk_plan(total, 8).unwrap().iter().sum::<u64>(), total);
    }
}

#[test]
fn a_chunk_plan_refuses_an_empty_file_a_zero_chunk_and_a_runaway_count() {
    assert!(chunk_plan(0, 8).unwrap_err().contains("no bytes"));
    assert!(chunk_plan(8, 0).unwrap_err().contains("zero"));
    let at_most = chunk_plan(MAX_CHUNKS, 1).unwrap();
    assert_eq!(at_most.len() as u64, MAX_CHUNKS);
    let error = chunk_plan(MAX_CHUNKS + 1, 1).unwrap_err();
    assert!(error.contains("would be 10001 chunks"), "{error}");
}

// ------------------------------------------------------------------- the bodies

fn call_of(definition: &Definition, asset: Value) -> ChunkedCall {
    ChunkedCall {
        def: *definition.create.as_ref().unwrap().chunked.clone().unwrap(),
        start_params: Map::new(),
        asset,
        content_only: false,
    }
}

#[test]
fn the_start_body_carries_the_asset_and_the_facts_of_the_file_where_the_definition_says() {
    let call = call_of(
        &builtin_asset(),
        json!({"assetType": "Decal", "displayName": "Logo"}),
    );
    let body = call
        .start_body(&StartFile {
            content_type: "image/png".to_owned(),
            size: 20,
            md5: Some("kAFQmDzST7DWlj99KOF/cg==".to_owned()),
            chunk_plan: vec![8, 8, 4],
        })
        .unwrap();
    assert_eq!(
        body,
        json!({
            "asset": {"assetType": "Decal", "displayName": "Logo"},
            "file": {
                "contentType": "image/png",
                "filesize": 20,
                "md5Checksum": "kAFQmDzST7DWlj99KOF/cg==",
                "chunkPlan": [8, 8, 4]
            }
        })
    );
    // A definition that sends no checksum sends none.
    let mut without = call.clone();
    without.def.start.md5 = None;
    let body = without
        .start_body(&StartFile {
            content_type: "image/png".to_owned(),
            size: 20,
            md5: Some("ignored".to_owned()),
            chunk_plan: vec![20],
        })
        .unwrap();
    assert!(body["file"].get("md5Checksum").is_none(), "{body}");
}

#[test]
fn the_body_that_records_a_chunk_has_a_number_and_the_etag_as_received() {
    let call = call_of(&builtin_asset(), json!({}));
    assert_eq!(
        call.chunk_done_body(3, "\"abc\"").unwrap(),
        json!({"chunkNum": 3, "eTag": "\"abc\""})
    );
    // The number is a number, not text.
    assert!(call.chunk_done_body(0, "x").unwrap()["chunkNum"].is_u64());
}

#[test]
fn a_definition_that_puts_two_things_in_one_place_cannot_build_a_body() {
    // Built by hand, past the loader, which refuses it: the net under the loader.
    let mut call = call_of(&builtin_asset(), json!({}));
    call.def.start.size = call.def.start.content_type.clone();
    let error = call
        .start_body(&StartFile {
            content_type: "x".to_owned(),
            size: 1,
            md5: None,
            chunk_plan: vec![1],
        })
        .unwrap_err();
    assert!(error.contains("is set twice"), "{error}");
}

#[test]
fn the_encodings_have_names() {
    assert_eq!(Md5Encoding::Base64.name(), "base64");
    assert_eq!(Md5Encoding::Hex.name(), "hex");
}

#[test]
fn omitted_when_zero_names_number_fields_of_the_url_and_may_be_left_out() {
    for names in [
        "[chunk]",
        "[offset, length]",
        "[chunk, offset, length]",
        "[]",
    ] {
        let definition = changed(
            "      omitted-when-zero: [offset]
",
            &format!(
                "      omitted-when-zero: {names}
"
            ),
        );
        let url = definition.create.unwrap().chunked.unwrap().url;
        let expected: Vec<&str> = names
            .trim_matches(|c| c == '[' || c == ']')
            .split(", ")
            .filter(|n| !n.is_empty())
            .collect();
        assert_eq!(url.omitted_when_zero, expected, "{names}");
    }
    let without = changed(
        "      omitted-when-zero: [offset]
",
        "",
    );
    assert!(
        without
            .create
            .unwrap()
            .chunked
            .unwrap()
            .url
            .omitted_when_zero
            .is_empty()
    );
}

#[test]
fn omitted_when_zero_refuses_a_name_that_is_not_a_number_field_and_a_value_that_is_not_a_list() {
    for (to, message) in [
        (
            "omitted-when-zero: [verb]",
            "expected `chunk`, `offset` or `length`, found",
        ),
        (
            "omitted-when-zero: [1]",
            "expected `chunk`, `offset` or `length`, found",
        ),
        (
            "omitted-when-zero: [offset, offset]",
            "`offset` is named twice",
        ),
        (
            "omitted-when-zero: offset",
            "expected a list of names, found",
        ),
        ("omitted-when-zero: true", "expected a list of names, found"),
        (
            "omitted-when-zero: { offset: 1 }",
            "expected a list of names, found",
        ),
    ] {
        let (at, found) = refused(
            "      omitted-when-zero: [offset]
",
            &format!(
                "      {to}
"
            ),
        );
        assert_eq!(at, "create.chunked.url.omitted-when-zero", "{to}");
        assert!(found.contains(message), "{to}: {found}");
    }
}
