//! Tests for a file sent in chunks ("A file sent in chunks" in `docs/13`), through the engine: the built-in asset with
//! `above` and `chunk-size` lowered by a patch (which is how the first live test is meant to be made), over a routed
//! transport and a fake clock. Nothing here opens a connection or sleeps. Every request is checked in order: method,
//! path, body and headers. The storage URLs are answered by routes of their own, and what each of them was sent is read
//! from the transport's record.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use md5::{Digest, Md5};
use rbx_web::http::testing::{FakeClock, RoutedTransport};
use rbx_web::http::{Body, HttpRequest, Method, TransportError};
use rollout_resources::Definition;
use rollout_state::{FileBinding, MemoryStore, State, StateStore};
use serde_json::{Map, Value, json};

use crate::apply::{ApplyInput, ApplyOptions, ApplyReport, Outcome, ResourceResult, apply};
use crate::plan::{Plan, PlanInput};
use crate::testing::{
    COOKIE, KEY, RoutedClient, header, plan, routed_client_with_clock, routed_client_without_cookie,
};

const STORAGE: &str = "storage.example.test";
const READ_555: &str = "assets/v1/assets/555";
const START_CREATE: &str = "assets/v1/assets:multipartUpload";
const OPERATION: &str = "operations/op-9";
const OP_9_CHUNK_DONE: &str = "operations/op-9:multipartUploadChunkComplete";
const OP_9_DONE: &str = "operations/op-9:multipartUploadComplete";
const OP_9_ABORT: &str = "operations/op-9:multipartUpload";

/// Twenty bytes: in chunks of eight, 8 + 8 + 4.
const FILE: &[u8] = b"abcdefghijklmnopqrst";

/// The built-in asset with its chunked blocks lowered: a file of more than 10 bytes goes in chunks of 8.
fn asset() -> Definition {
    asset_with(10, 8)
}

fn asset_with(above: u64, chunk_size: u64) -> Definition {
    let block = json!({"chunked": {"above": above, "chunk-size": chunk_size}});
    let patch = json!({"create": block.clone(), "update": {"main": block}});
    rollout_resources::builtin_with_patches(&[("asset", &patch)])
        .unwrap()
        .into_iter()
        .find(|d| d.kind == "asset")
        .unwrap()
}

fn dir(name: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let unique = format!(
        "{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/w-engine-chunked-tests")
        .join(unique);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

struct Env {
    client: RoutedClient,
    transport: RoutedTransport,
    dir: PathBuf,
}

impl Env {
    fn new(name: &str) -> Self {
        let (client, transport, _clock): (_, _, FakeClock) = routed_client_with_clock();
        Self {
            client,
            transport,
            dir: dir(name),
        }
    }

    /// With a key and no cookie (`false`), or a key and a cookie the project's policy forbids (`true`).
    fn without_cookie(name: &str, forbidden: bool) -> Self {
        let (client, transport) = routed_client_without_cookie(forbidden);
        Self {
            client,
            transport,
            dir: dir(name),
        }
    }

    fn file(&self, name: &str, bytes: &[u8]) {
        std::fs::write(self.dir.join(name), bytes).unwrap();
    }

    fn requests(&self) -> Vec<HttpRequest> {
        self.transport.requests()
    }

    /// Every request but the reads, as `METHOD what`: the path of a Roblox call (without its host), and `storage N` for a
    /// chunk's storage URL.
    fn writes(&self) -> Vec<String> {
        self.requests()
            .iter()
            .filter(|r| r.method != Method::Get)
            .map(label)
            .collect()
    }

    /// Every request, in order, as `METHOD what`.
    fn sequence(&self) -> Vec<String> {
        self.requests().iter().map(label).collect()
    }

    fn of(&self, method: Method, fragment: &str) -> Vec<HttpRequest> {
        self.requests()
            .into_iter()
            .filter(|r| r.method == method && r.url.contains(fragment))
            .collect()
    }

    /// The requests to the storage, in order.
    fn storage(&self) -> Vec<HttpRequest> {
        self.requests()
            .into_iter()
            .filter(|r| r.url.contains(STORAGE))
            .collect()
    }

    fn json_body(request: &HttpRequest) -> Value {
        match request.body.as_ref().unwrap() {
            Body::Json(value) => value.clone(),
            other => panic!("expected a JSON body, found {other:?}"),
        }
    }

    fn form(request: &HttpRequest) -> String {
        match request.body.as_ref().unwrap() {
            Body::Bytes { data, .. } => String::from_utf8_lossy(data).into_owned(),
            other => panic!("expected a form, found {other:?}"),
        }
    }

    fn route_start(&self, method: Method, fragment: &str, answer: Value) {
        self.transport.route_json(method, fragment, 200, answer);
    }

    /// A storage URL that keeps the chunk and answers with this ETag.
    fn route_chunk(&self, n: u64, status: u16, etag: Option<&str>) {
        let headers = etag
            .map(|e| vec![("ETag".to_owned(), e.to_owned())])
            .unwrap_or_default();
        self.transport.route_bytes(
            Method::Put,
            &format!("{STORAGE}/chunk/{n}?"),
            status,
            headers,
            Vec::new(),
        );
    }

    /// Everything that goes right: the three chunks of `FILE`, their records, the completion, the operation and the
    /// read-back. The numbering of the chunks is the answer's: from 1 here.
    fn route_create(&self) {
        self.route_start(
            Method::Post,
            START_CREATE,
            start_answer(&[(1, 0, 8), (2, 8, 8), (3, 16, 4)]),
        );
        for n in 1..=3 {
            self.route_chunk(n, 200, Some(&format!("\"etag-{n}\"")));
        }
        self.transport
            .route_json(Method::Post, OP_9_CHUNK_DONE, 200, json!({}));
        self.transport
            .route_json(Method::Post, OP_9_DONE, 200, pending("op-9"));
        self.transport
            .route_json(Method::Get, OPERATION, 200, finished("op-9", "555", "1"));
        self.transport
            .route_json(Method::Get, READ_555, 200, asset_read("1"));
        self.transport
            .route_json(Method::Delete, OP_9_ABORT, 200, json!({}));
    }
}

/// What a request is, without its host or its signature.
fn label(request: &HttpRequest) -> String {
    let url = &request.url;
    if url.contains(STORAGE) {
        let n = url
            .split("/chunk/")
            .nth(1)
            .and_then(|rest| rest.split('?').next())
            .unwrap_or("?");
        return format!("{} storage {n}", request.method);
    }
    let path = url
        .split_once("roblox.com/")
        .map_or(url.as_str(), |(_, p)| p);
    format!("{} {path}", request.method)
}

fn pending(id: &str) -> Value {
    json!({"path": format!("operations/{id}"), "operationId": id, "done": false})
}

fn finished(id: &str, asset: &str, revision: &str) -> Value {
    json!({
        "path": format!("operations/{id}"),
        "operationId": id,
        "done": true,
        "error": null,
        "response": {"assetId": asset, "revisionId": revision, "displayName": "Logo"}
    })
}

fn asset_read(revision: &str) -> Value {
    json!({
        "assetId": "555",
        "displayName": "Logo",
        "description": "",
        "assetType": "Decal",
        "revisionId": revision,
        "state": "Active",
        "isPublished": true,
        "creationContext": {"creator": {"userId": "1"}}
    })
}

/// The start call's answer: chunk number, first byte and length of each chunk, as text, as the document types them.
fn start_answer(chunks: &[(u64, u64, u64)]) -> Value {
    json!({
        "operationPath": "operations/op-9",
        "uploadUrls": chunks.iter().map(|(n, start, length)| upload_url(*n, *start, *length)).collect::<Vec<_>>()
    })
}

fn upload_url(n: u64, start: u64, length: u64) -> Value {
    json!({
        "httpVerb": "PUT",
        "url": format!("https://{STORAGE}/chunk/{n}?X-Sig=SIGNATURE{n}"),
        "expirationTimeMs": "1790000000000",
        "chunkNum": n.to_string(),
        "contentStart": start.to_string(),
        "contentLength": length.to_string()
    })
}

fn project() -> Value {
    json!({"assets": {"logo": {"type": "decal", "name": "Logo", "creator": {"user": "1"}, "file": "logo.png"}}})
}

/// 32 lowercase hex digits: the encoding Roblox accepted live (base64 was refused as an invalid checksum).
fn md5_hex(bytes: &[u8]) -> String {
    Md5::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn sha(bytes: &[u8]) -> String {
    use sha2::Sha256;
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

struct Applied {
    report: ApplyReport,
    state: State,
}

async fn run_apply(env: &Env, definition: Definition, project: Value, state: State) -> Applied {
    let sections: Map<String, Value> = project.as_object().cloned().unwrap();
    let definitions = [definition];
    let input = ApplyInput {
        definitions: &definitions,
        sections: &sections,
        universe: "100",
        project_dir: &env.dir,
        other_tables: &[],
        unknown_tables: &[],
        options: ApplyOptions {
            allow_purchases: true,
            allow_spending: false,
            publish: false,
            written_by: "test",
            written_at: "2026-12-01T00:00:00Z",
            lock_owner: "me",
            now: 1_000,
            lock_seconds: 600,
        },
    };
    let store = MemoryStore::new();
    let mut state = state;
    let mut version = None;
    let report = apply(&env.client, &input, &mut state, &mut version, &store)
        .await
        .unwrap();
    assert_eq!(store.read_lock().await.unwrap(), None);
    Applied { report, state }
}

async fn run_plan(env: &Env, definition: Definition, project: Value, state: &State) -> Plan {
    let sections: Map<String, Value> = project.as_object().cloned().unwrap();
    plan(
        &env.client,
        &PlanInput {
            definitions: &[definition],
            sections: &sections,
            state,
            universe: "100",
            project_dir: &env.dir,
            other_tables: &[],
            unknown_tables: &[],
        },
    )
    .await
    .unwrap()
}

fn result<'a>(applied: &'a Applied, address: &str) -> &'a ResourceResult {
    applied
        .report
        .resources
        .iter()
        .find(|r| r.address == address)
        .unwrap()
}

/// The `request` document of an ordinary create's form.
fn request_part(form: &str) -> Value {
    let at = form.find("name=\"request\"").unwrap();
    let rest = &form[at..];
    let start = rest.find("\r\n\r\n").unwrap() + 4;
    let rest = &rest[start..];
    let end = rest.find("\r\n--").unwrap();
    serde_json::from_str(&rest[..end]).unwrap()
}

// ------------------------------------------------------------------- a whole chunked create

#[tokio::test]
async fn a_whole_chunked_create_sends_every_request_in_order_with_the_bytes_the_plan_says() {
    let env = Env::new("create");
    env.file("logo.png", FILE);
    env.route_create();

    let applied = run_apply(&env, asset(), project(), State::new()).await;

    let logo = result(&applied, "assets.logo");
    assert_eq!(logo.outcome, Outcome::Created, "{:?}", logo.error);
    assert_eq!(logo.id.as_deref(), Some("555"));
    assert!(logo.unconfirmed.is_empty(), "{:?}", logo.unconfirmed);

    // The request sequence, to the last one.
    assert_eq!(
        env.sequence(),
        [
            "POST assets/v1/assets:multipartUpload",
            "PUT storage 1",
            "POST assets/v1/operations/op-9:multipartUploadChunkComplete",
            "PUT storage 2",
            "POST assets/v1/operations/op-9:multipartUploadChunkComplete",
            "PUT storage 3",
            "POST assets/v1/operations/op-9:multipartUploadChunkComplete",
            "POST assets/v1/operations/op-9:multipartUploadComplete",
            "GET assets/v1/operations/op-9",
            "GET assets/v1/assets/555",
        ]
    );
    // The ordinary create is not made.
    assert!(
        env.of(Method::Post, "assets/v1/assets")
            .iter()
            .all(|r| r.url.contains(":multipartUpload"))
    );

    // The start call: JSON, with the key, and the asset and the file's facts where the definition puts them.
    let start = &env.of(Method::Post, START_CREATE)[0];
    assert_eq!(
        start
            .headers
            .iter()
            .find(|(k, _)| k == "x-api-key")
            .map(|(_, v)| v.as_str()),
        Some(KEY)
    );
    let body = Env::json_body(start);
    assert_eq!(
        body["asset"],
        json!({
            "assetType": "Decal",
            "displayName": "Logo",
            "creationContext": {"creator": {"userId": "1"}, "expectedPrice": 0}
        })
    );
    assert_eq!(
        body["file"],
        json!({
            "contentType": "image/png",
            "filesize": 20,
            "md5Checksum": md5_hex(FILE),
            "chunkPlan": [8, 8, 4]
        })
    );
    assert_eq!(body.as_object().unwrap().len(), 2, "{body}");

    // Each chunk is exactly its bytes, with no header and no redirect.
    let chunks = env.storage();
    let sent: Vec<Vec<u8>> = chunks
        .iter()
        .map(|r| match r.body.as_ref().unwrap() {
            Body::Bytes { data, .. } => data.clone(),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(
        sent,
        [b"abcdefgh".to_vec(), b"ijklmnop".to_vec(), b"qrst".to_vec()]
    );
    for request in &chunks {
        assert_eq!(request.method, Method::Put);
        assert!(request.url.starts_with("https://"), "{}", request.url);
        assert!(request.headers.is_empty(), "{:?}", request.headers);
        assert!(request.no_redirects);
    }

    // Each record carries the chunk's own number as a number, and the ETag as received, quotes and all.
    let records = env.of(Method::Post, OP_9_CHUNK_DONE);
    assert_eq!(records.len(), 3);
    for (n, record) in (1..=3).zip(&records) {
        assert_eq!(
            Env::json_body(record),
            json!({"chunkNum": n, "eTag": format!("\"etag-{n}\"")})
        );
        assert!(record.headers.iter().any(|(k, _)| k == "x-api-key"));
    }

    // The completion has no body, and is followed by the poll the ordinary upload makes.
    let done = &env.of(Method::Post, OP_9_DONE)[0];
    assert!(done.body.is_none(), "{:?}", done.body);

    // State records what an ordinary upload records: the ID, and the file with the hash of its bytes and the revision
    // the asset reads back as.
    let bound = applied.state.resource("assets.logo").unwrap();
    assert_eq!(bound.id, "555");
    let file = bound.files.get("file").unwrap();
    assert_eq!(file.sha256, sha(FILE));
    assert_eq!(file.remote_id, "1");
    // No abort, and nothing the engine could not read.
    assert!(env.of(Method::Delete, "operations").is_empty());
    assert!(
        applied.report.warnings.is_empty(),
        "{:?}",
        applied.report.warnings
    );
}

#[tokio::test]
async fn the_start_bodys_asset_is_the_request_the_ordinary_call_would_send_for_the_same_project() {
    // The same project with a small file goes in the one call.
    let small = Env::new("ordinary");
    small.file("logo.png", b"tiny");
    small.transport.route_json(
        Method::Post,
        "assets/v1/assets",
        200,
        finished("op-1", "555", "1"),
    );
    small
        .transport
        .route_json(Method::Get, READ_555, 200, asset_read("1"));
    let applied = run_apply(&small, asset(), project(), State::new()).await;
    assert_eq!(result(&applied, "assets.logo").outcome, Outcome::Created);
    let post = &small.of(Method::Post, "assets/v1/assets")[0];
    let ordinary = request_part(&Env::form(post));

    let chunked = Env::new("chunked");
    chunked.file("logo.png", FILE);
    chunked.route_create();
    run_apply(&chunked, asset(), project(), State::new()).await;
    let start = Env::json_body(&chunked.of(Method::Post, START_CREATE)[0]);

    // Every property written to it, every `fixed` (the price guard included): the same document.
    assert_eq!(start["asset"], ordinary);
    assert_eq!(ordinary["creationContext"]["expectedPrice"], json!(0));
}

#[tokio::test]
async fn the_start_bodys_checksum_is_the_md5_of_the_whole_file_as_the_definition_encodes_it() {
    // MD5("abc") is 900150983cd24fb0d6963f7d28e17f72.
    let env = Env::new("md5");
    env.file("logo.png", b"abc");
    env.route_start(
        Method::Post,
        START_CREATE,
        start_answer(&[(1, 0, 2), (2, 2, 1)]),
    );
    env.route_chunk(1, 200, Some("\"a\""));
    env.route_chunk(2, 200, Some("\"b\""));
    env.transport
        .route_json(Method::Post, OP_9_CHUNK_DONE, 200, json!({}));
    env.transport
        .route_json(Method::Post, OP_9_DONE, 200, finished("op-9", "555", "1"));
    env.transport
        .route_json(Method::Get, READ_555, 200, asset_read("1"));
    let patch = json!({"create": {"chunked": {"above": 1, "chunk-size": 2}}});
    let definition = rollout_resources::builtin_with_patches(&[("asset", &patch)])
        .unwrap()
        .into_iter()
        .find(|d| d.kind == "asset")
        .unwrap();

    let applied = run_apply(&env, definition, project(), State::new()).await;

    assert_eq!(result(&applied, "assets.logo").outcome, Outcome::Created);
    let body = Env::json_body(&env.of(Method::Post, START_CREATE)[0]);
    assert_eq!(
        body["file"]["md5Checksum"],
        json!("900150983cd24fb0d6963f7d28e17f72")
    );
    assert_eq!(body["file"]["chunkPlan"], json!([2, 1]));
    assert_eq!(body["file"]["filesize"], json!(3));

    // The other encoding is a change to the definition, and to nothing else.
    let hex = json!({"create": {"chunked": {"above": 1, "chunk-size": 2, "start": {"md5-encoding": "base64"}}}});
    let definition = rollout_resources::builtin_with_patches(&[("asset", &hex)])
        .unwrap()
        .into_iter()
        .find(|d| d.kind == "asset")
        .unwrap();
    let env = Env::new("md5-hex");
    env.file("logo.png", b"abc");
    env.route_start(
        Method::Post,
        START_CREATE,
        start_answer(&[(1, 0, 2), (2, 2, 1)]),
    );
    env.route_chunk(1, 200, Some("\"a\""));
    env.route_chunk(2, 200, Some("\"b\""));
    env.transport
        .route_json(Method::Post, OP_9_CHUNK_DONE, 200, json!({}));
    env.transport
        .route_json(Method::Post, OP_9_DONE, 200, finished("op-9", "555", "1"));
    env.transport
        .route_json(Method::Get, READ_555, 200, asset_read("1"));
    run_apply(&env, definition, project(), State::new()).await;
    let body = Env::json_body(&env.of(Method::Post, START_CREATE)[0]);
    assert_eq!(
        body["file"]["md5Checksum"],
        json!("kAFQmDzST7DWlj99KOF/cg==")
    );
}

#[tokio::test]
async fn the_chunk_numbers_are_the_answers_own_whether_text_or_numbers_and_from_zero_or_one() {
    let env = Env::new("numbering");
    env.file("logo.png", FILE);
    // From zero, as numbers and not text, out of order, with an operation that has no prefix.
    let urls: Vec<Value> = [(2_u64, 16_u64, 4_u64), (0, 0, 8), (1, 8, 8)]
        .iter()
        .map(|(n, start, length)| {
            json!({
                "httpVerb": "PUT",
                "url": format!("https://{STORAGE}/chunk/{n}?X-Sig=S"),
                "expirationTimeMs": 1790000000000_u64,
                "chunkNum": n,
                "contentStart": start,
                "contentLength": length,
                "somethingNew": {"nested": true}
            })
        })
        .collect();
    env.route_start(
        Method::Post,
        START_CREATE,
        json!({"operationPath": "op-9", "uploadUrls": urls, "extra": 1}),
    );
    for n in 0..3 {
        env.route_chunk(n, 200, Some(&format!("\"e{n}\"")));
    }
    env.transport
        .route_json(Method::Post, OP_9_CHUNK_DONE, 200, json!({}));
    env.transport
        .route_json(Method::Post, OP_9_DONE, 200, finished("op-9", "555", "1"));
    env.transport
        .route_json(Method::Get, READ_555, 200, asset_read("1"));

    let applied = run_apply(&env, asset(), project(), State::new()).await;

    assert_eq!(result(&applied, "assets.logo").outcome, Outcome::Created);
    // Sent in the order of the file, each with its own number.
    let records: Vec<Value> = env
        .of(Method::Post, OP_9_CHUNK_DONE)
        .iter()
        .map(Env::json_body)
        .collect();
    assert_eq!(
        records,
        [
            json!({"chunkNum": 0, "eTag": "\"e0\""}),
            json!({"chunkNum": 1, "eTag": "\"e1\""}),
            json!({"chunkNum": 2, "eTag": "\"e2\""}),
        ]
    );
    let parts: Vec<Vec<u8>> = env
        .storage()
        .iter()
        .map(|r| match r.body.as_ref().unwrap() {
            Body::Bytes { data, .. } => data.clone(),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(parts.concat(), FILE);
}

#[tokio::test]
async fn an_operation_path_with_the_prefix_and_one_without_name_the_same_operation() {
    for path in ["operations/op-9", "op-9"] {
        let env = Env::new("prefix");
        env.file("logo.png", FILE);
        let mut answer = start_answer(&[(1, 0, 8), (2, 8, 8), (3, 16, 4)]);
        answer["operationPath"] = json!(path);
        env.route_start(Method::Post, START_CREATE, answer);
        for n in 1..=3 {
            env.route_chunk(n, 200, Some("\"x\""));
        }
        env.transport
            .route_json(Method::Post, OP_9_CHUNK_DONE, 200, json!({}));
        env.transport
            .route_json(Method::Post, OP_9_DONE, 200, finished("op-9", "555", "1"));
        env.transport
            .route_json(Method::Get, READ_555, 200, asset_read("1"));
        let applied = run_apply(&env, asset(), project(), State::new()).await;
        assert_eq!(
            result(&applied, "assets.logo").outcome,
            Outcome::Created,
            "{path}"
        );
        assert_eq!(env.of(Method::Post, OP_9_CHUNK_DONE).len(), 3, "{path}");
    }
}

#[tokio::test]
async fn the_hash_the_plan_saw_is_the_hash_of_the_file_sent() {
    // A file that changed since the plan is not sent in chunks any more than in one call.
    let env = Env::new("changed");
    env.file("logo.png", FILE);
    env.route_create();
    let sections: Map<String, Value> = project().as_object().cloned().unwrap();
    let definitions = [asset()];
    let planned = plan(
        &env.client,
        &PlanInput {
            definitions: &definitions,
            sections: &sections,
            state: &State::new(),
            universe: "100",
            project_dir: &env.dir,
            other_tables: &[],
            unknown_tables: &[],
        },
    )
    .await
    .unwrap();
    env.file("logo.png", b"ABCDEFGHIJKLMNOPQRST");
    let input = ApplyInput {
        definitions: &definitions,
        sections: &sections,
        universe: "100",
        project_dir: &env.dir,
        other_tables: &[],
        unknown_tables: &[],
        options: ApplyOptions {
            allow_purchases: true,
            allow_spending: false,
            publish: false,
            written_by: "test",
            written_at: "2026-12-01T00:00:00Z",
            lock_owner: "me",
            now: 1_000,
            lock_seconds: 600,
        },
    };
    let store = MemoryStore::new();
    let mut state = State::new();
    let mut version = None;
    let report = crate::apply::apply_plan(
        &env.client,
        &input,
        &planned,
        &mut state,
        &mut version,
        &store,
    )
    .await
    .unwrap();
    let logo = report
        .resources
        .iter()
        .find(|r| r.address == "assets.logo")
        .unwrap();
    assert_eq!(logo.outcome, Outcome::Failed);
    assert!(
        logo.error
            .as_deref()
            .unwrap()
            .contains("changed after the plan was made"),
        "{:?}",
        logo.error
    );
    // Nothing was sent: not the start, and so nothing to abort.
    assert!(env.writes().is_empty(), "{:?}", env.writes());
}

// ------------------------------------------------------------------- the threshold and the plan

#[tokio::test]
async fn a_file_at_above_goes_in_one_call_and_one_byte_more_goes_in_chunks() {
    // `above` is 10 and the chunk size 8.
    let at = Env::new("at-above");
    at.file("logo.png", b"0123456789");
    at.transport.route_json(
        Method::Post,
        "assets/v1/assets",
        200,
        finished("op-1", "555", "1"),
    );
    at.transport
        .route_json(Method::Get, READ_555, 200, asset_read("1"));
    let applied = run_apply(&at, asset(), project(), State::new()).await;
    assert_eq!(result(&applied, "assets.logo").outcome, Outcome::Created);
    assert_eq!(at.writes(), ["POST assets/v1/assets"]);
    assert!(at.storage().is_empty());

    let over = Env::new("over-above");
    over.file("logo.png", b"0123456789A");
    over.route_start(
        Method::Post,
        START_CREATE,
        start_answer(&[(1, 0, 8), (2, 8, 3)]),
    );
    over.route_chunk(1, 200, Some("\"a\""));
    over.route_chunk(2, 200, Some("\"b\""));
    over.transport
        .route_json(Method::Post, OP_9_CHUNK_DONE, 200, json!({}));
    over.transport
        .route_json(Method::Post, OP_9_DONE, 200, finished("op-9", "555", "1"));
    over.transport
        .route_json(Method::Get, READ_555, 200, asset_read("1"));
    let applied = run_apply(&over, asset(), project(), State::new()).await;
    assert_eq!(result(&applied, "assets.logo").outcome, Outcome::Created);
    assert_eq!(
        over.writes(),
        [
            "POST assets/v1/assets:multipartUpload",
            "PUT storage 1",
            "POST assets/v1/operations/op-9:multipartUploadChunkComplete",
            "PUT storage 2",
            "POST assets/v1/operations/op-9:multipartUploadComplete"
                .replace("Complete", "ChunkComplete")
                .as_str(),
            "POST assets/v1/operations/op-9:multipartUploadComplete",
        ]
    );
    let body = Env::json_body(&over.of(Method::Post, START_CREATE)[0]);
    assert_eq!(body["file"]["chunkPlan"], json!([8, 3]));
}

#[tokio::test]
async fn the_chunk_plan_sent_follows_the_chunk_size_around_its_boundaries() {
    // Exactly one chunk, one byte more, and many.
    for (size, plan) in [
        (11_usize, vec![8_u64, 3]),
        (16, vec![8, 8]),
        (17, vec![8, 8, 1]),
        (64, vec![8; 8]),
        (65, [vec![8; 8], vec![1]].concat()),
    ] {
        let env = Env::new("plan-sizes");
        let bytes: Vec<u8> = (0..size).map(|i| u8::try_from(i % 251).unwrap()).collect();
        env.file("logo.png", &bytes);
        let mut at = 0_u64;
        let chunks: Vec<(u64, u64, u64)> = plan
            .iter()
            .enumerate()
            .map(|(i, length)| {
                let chunk = (u64::try_from(i).unwrap() + 1, at, *length);
                at += length;
                chunk
            })
            .collect();
        env.route_start(Method::Post, START_CREATE, start_answer(&chunks));
        for (n, ..) in &chunks {
            env.route_chunk(*n, 200, Some("\"x\""));
        }
        env.transport
            .route_json(Method::Post, OP_9_CHUNK_DONE, 200, json!({}));
        env.transport
            .route_json(Method::Post, OP_9_DONE, 200, finished("op-9", "555", "1"));
        env.transport
            .route_json(Method::Get, READ_555, 200, asset_read("1"));

        let applied = run_apply(&env, asset(), project(), State::new()).await;

        assert_eq!(
            result(&applied, "assets.logo").outcome,
            Outcome::Created,
            "{size}"
        );
        let body = Env::json_body(&env.of(Method::Post, START_CREATE)[0]);
        assert_eq!(body["file"]["chunkPlan"], json!(plan), "{size}");
        let sent: Vec<u8> = env
            .storage()
            .iter()
            .flat_map(|r| match r.body.as_ref().unwrap() {
                Body::Bytes { data, .. } => data.clone(),
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(sent, bytes, "{size}");
    }
}

#[tokio::test]
async fn the_plan_says_when_a_file_will_go_in_chunks_and_that_the_calls_are_experimental() {
    let env = Env::new("plan-note");
    let state = State::new();
    env.file("logo.png", FILE);
    let planned = run_plan(&env, asset(), project(), &state).await;
    let found = planned
        .resources
        .iter()
        .find(|r| r.address == "assets.logo")
        .unwrap();
    let change = found.changes.iter().find(|c| c.name == "file").unwrap();
    let note = change.note.as_deref().unwrap();
    // The note says what apply will do; it is not a skip (seen live: it once read "apply will skip this: sent in ...").
    assert!(!note.contains("skip"), "{note}");
    assert!(
        note.ends_with(
            "sent in 3 chunks of up to 8 bytes (Roblox's multipart upload, EXPERIMENTAL)"
        ),
        "{note}"
    );
    // The same in the plan's JSON, in the change's `note`.
    let json = planned.to_json();
    let notes: Vec<&str> = json["resources"][0]["changes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| c["name"] == "file")
        .map(|c| c["note"].as_str().unwrap())
        .collect();
    assert!(notes[0].contains("EXPERIMENTAL"), "{notes:?}");
    assert!(!notes[0].contains("skip"), "{notes:?}");

    // A file at `above` has no such note.
    let env = Env::new("plan-no-note");
    env.file("logo.png", b"0123456789");
    let planned = run_plan(&env, asset(), project(), &state).await;
    let found = planned
        .resources
        .iter()
        .find(|r| r.address == "assets.logo")
        .unwrap();
    let change = found.changes.iter().find(|c| c.name == "file").unwrap();
    assert!(
        !change.note.as_deref().unwrap_or("").contains("chunks"),
        "{:?}",
        change.note
    );
    // And the plan made no request that is not a read.
    assert!(env.writes().is_empty());
}

// ------------------------------------------------------------------- credentials

#[tokio::test]
async fn no_request_to_the_storage_carries_a_credential_with_the_key_alone_or_with_the_cookie() {
    for env in [
        Env::new("creds-both"),
        Env::without_cookie("creds-key", false),
        Env::without_cookie("creds-key-cookie-forbidden", true),
    ] {
        env.file("logo.png", FILE);
        env.route_create();
        let applied = run_apply(&env, asset(), project(), State::new()).await;
        assert_eq!(result(&applied, "assets.logo").outcome, Outcome::Created);
        let storage = env.storage();
        assert_eq!(storage.len(), 3);
        for request in &storage {
            for name in ["x-api-key", "cookie", "x-csrf-token", "authorization"] {
                assert!(header(request, name).is_none(), "{name}");
            }
            // No header at all, in fact: nor a content type, nor a token.
            assert!(request.headers.is_empty(), "{:?}", request.headers);
            // Nor does a secret turn up in the URL or the body.
            assert!(!request.url.contains(KEY) && !request.url.contains(COOKIE));
            if let Some(Body::Bytes { data, .. }) = &request.body {
                let text = String::from_utf8_lossy(data);
                assert!(!text.contains(KEY) && !text.contains(COOKIE));
            }
            assert!(request.no_redirects);
        }
        // The calls to Roblox did carry the key: the check above is not an empty one.
        let roblox: Vec<HttpRequest> = env
            .requests()
            .into_iter()
            .filter(|r| !r.url.contains(STORAGE))
            .collect();
        assert!(roblox.len() >= 7);
        assert!(
            roblox
                .iter()
                .all(|r| r.headers.iter().any(|(k, v)| k == "x-api-key" && v == KEY)),
            "{:?}",
            roblox.iter().map(label).collect::<Vec<_>>()
        );
        // And the cookie went to none of them.
        assert!(
            env.requests()
                .iter()
                .all(|r| r.headers.iter().all(|(_, v)| !v.contains(COOKIE)))
        );
    }
}

// ------------------------------------------------------------------- refusals

/// What a failed upload leaves: the resource failed with the reason, nothing recorded in state, and the upload aborted
/// once when the start call had named it.
async fn assert_refused(env: &Env, reason: &str, aborts: usize) -> Applied {
    let applied = run_apply(env, asset(), project(), State::new()).await;
    let logo = result(&applied, "assets.logo");
    assert_eq!(logo.outcome, Outcome::Failed, "{:?}", logo.error);
    let error = logo.error.as_deref().unwrap();
    assert!(error.contains(reason), "expected `{reason}` in `{error}`");
    assert!(
        applied.state.resource("assets.logo").is_none(),
        "{:?}",
        applied.state
    );
    assert_eq!(
        env.of(Method::Delete, OP_9_ABORT).len(),
        aborts,
        "{:?}",
        env.sequence()
    );
    // Whatever was sent matched a route: nothing was asked that the test did not expect.
    assert!(
        env.transport.unmatched().is_empty(),
        "{:?}",
        env.transport
            .unmatched()
            .iter()
            .map(label)
            .collect::<Vec<_>>()
    );
    applied
}

fn refusal_env(name: &str, answer: Value) -> Env {
    let fresh = Env::new(name);
    fresh.file("logo.png", FILE);
    fresh.route_start(Method::Post, START_CREATE, answer);
    for n in 1..=3 {
        fresh.route_chunk(n, 200, Some(&format!("\"etag-{n}\"")));
    }
    fresh
        .transport
        .route_json(Method::Post, OP_9_CHUNK_DONE, 200, json!({}));
    fresh
        .transport
        .route_json(Method::Post, OP_9_DONE, 200, pending("op-9"));
    fresh
        .transport
        .route_json(Method::Get, OPERATION, 200, finished("op-9", "555", "1"));
    fresh
        .transport
        .route_json(Method::Get, READ_555, 200, asset_read("1"));
    fresh
        .transport
        .route_json(Method::Delete, OP_9_ABORT, 200, json!({}));
    fresh
}

fn answer_with(mutate: impl FnOnce(&mut Vec<Value>)) -> Value {
    let mut answer = start_answer(&[(1, 0, 8), (2, 8, 8), (3, 16, 4)]);
    let mut urls = answer["uploadUrls"].as_array().cloned().unwrap();
    mutate(&mut urls);
    answer["uploadUrls"] = Value::Array(urls);
    answer
}

#[tokio::test]
async fn an_http_url_is_refused_before_any_chunk_is_sent_and_the_upload_is_aborted() {
    let env = refusal_env(
        "http-url",
        answer_with(|urls| {
            urls[1]["url"] = json!(format!("http://{STORAGE}/chunk/2?X-Sig=S"));
        }),
    );
    assert_refused(
        &env,
        "the upload URL for chunk 2 is refused: only https:// URLs are accepted",
        1,
    )
    .await;
    // Not even the first chunk went out: every URL is judged before the first is used.
    assert!(env.storage().is_empty());
}

#[tokio::test]
async fn a_post_verb_and_a_missing_verb_are_refused_the_same_way() {
    let env = refusal_env(
        "post-verb",
        answer_with(|urls| urls[0]["httpVerb"] = json!("POST")),
    );
    assert_refused(
        &env,
        "the upload URL for chunk 1 names the verb POST, and rollout sends a chunk only with PUT",
        1,
    )
    .await;
    assert!(env.storage().is_empty());

    let env = refusal_env(
        "missing-verb",
        answer_with(|urls| {
            urls[2].as_object_mut().unwrap().remove("httpVerb");
        }),
    );
    assert_refused(
        &env,
        "the upload URL for chunk 3 names no verb, and rollout sends a chunk only with PUT",
        1,
    )
    .await;
    assert!(env.storage().is_empty());
}

#[tokio::test]
async fn missing_or_empty_upload_urls_are_refused() {
    let mut missing = start_answer(&[]);
    missing.as_object_mut().unwrap().remove("uploadUrls");
    let env = refusal_env("no-urls", missing);
    assert_refused(&env, "the answer gave no upload URLs", 1).await;

    let env = refusal_env("empty-urls", start_answer(&[]));
    assert_refused(&env, "the answer gave no upload URLs", 1).await;

    let mut not_a_list = start_answer(&[]);
    not_a_list["uploadUrls"] = json!({"a": 1});
    let env = refusal_env("urls-not-a-list", not_a_list);
    assert_refused(&env, "the answer gave no upload URLs", 1).await;
}

#[tokio::test]
async fn an_answer_with_no_operation_cannot_be_continued_and_so_cannot_be_aborted() {
    let mut answer = start_answer(&[(1, 0, 8), (2, 8, 8), (3, 16, 4)]);
    answer.as_object_mut().unwrap().remove("operationPath");
    let env = refusal_env("no-operation", answer);
    assert_refused(
        &env,
        "the answer named no operation at `/operationPath`, so the upload cannot be continued",
        0,
    )
    .await;
    assert!(env.storage().is_empty());
}

#[tokio::test]
async fn urls_that_do_not_tile_the_file_are_refused() {
    // A gap.
    let env = refusal_env(
        "gap",
        answer_with(|urls| urls[1]["contentStart"] = json!("9")),
    );
    assert_refused(
        &env,
        "the upload URLs do not tile the file: chunk 2 starts at byte 9 where byte 8 should start",
        1,
    )
    .await;
    assert!(env.storage().is_empty());

    // An overlap.
    let env = refusal_env(
        "overlap",
        answer_with(|urls| urls[1]["contentStart"] = json!("7")),
    );
    assert_refused(
        &env,
        "the upload URLs do not tile the file: chunk 2 starts at byte 7 where byte 8 should start",
        1,
    )
    .await;

    // A length that is not the plan's.
    let env = refusal_env(
        "length",
        answer_with(|urls| urls[0]["contentLength"] = json!("7")),
    );
    assert_refused(
        &env,
        "the upload URLs do not match the chunk plan: chunk 1 is 7 bytes where the plan sent has 8",
        1,
    )
    .await;

    // Too few, and too many.
    let env = refusal_env(
        "fewer",
        answer_with(|urls| {
            urls.pop();
        }),
    );
    assert_refused(
        &env,
        "the answer gave 2 upload URLs for a file sent as 3 chunks",
        1,
    )
    .await;
    let env = refusal_env(
        "more",
        answer_with(|urls| {
            urls.push(upload_url(4, 20, 4));
        }),
    );
    assert_refused(
        &env,
        "the answer gave 4 upload URLs for a file sent as 3 chunks",
        1,
    )
    .await;
    assert!(env.storage().is_empty());

    // A URL that lacks a field it needs.
    let env = refusal_env(
        "lacks",
        answer_with(|urls| {
            urls[1].as_object_mut().unwrap().remove("contentLength");
        }),
    );
    assert_refused(
        &env,
        "upload URL 2 of the answer has no usable length (`/contentLength`)",
        1,
    )
    .await;
}

#[tokio::test]
async fn a_repeated_chunk_number_is_refused() {
    let env = refusal_env(
        "repeat",
        answer_with(|urls| urls[2]["chunkNum"] = json!("2")),
    );
    assert_refused(&env, "the answer gave two upload URLs for chunk 2", 1).await;
    assert!(env.storage().is_empty());
}

#[tokio::test]
async fn a_chunk_answered_without_an_etag_is_refused_and_the_upload_aborted() {
    let env = Env::new("no-etag");
    env.file("logo.png", FILE);
    env.route_start(
        Method::Post,
        START_CREATE,
        start_answer(&[(1, 0, 8), (2, 8, 8), (3, 16, 4)]),
    );
    env.route_chunk(1, 200, Some("\"etag-1\""));
    env.route_chunk(2, 200, None);
    env.route_chunk(3, 200, Some("\"etag-3\""));
    env.transport
        .route_json(Method::Post, OP_9_CHUNK_DONE, 200, json!({}));
    env.transport
        .route_json(Method::Delete, OP_9_ABORT, 200, json!({}));
    assert_refused(
        &env,
        "chunk 2 of 3: the storage answered without an ETag header, which the call that records the chunk needs",
        1,
    )
    .await;
    // The first chunk was recorded, the second was not, and the third was never sent.
    assert_eq!(env.of(Method::Post, OP_9_CHUNK_DONE).len(), 1);
    assert_eq!(env.storage().len(), 2);
    assert!(env.of(Method::Post, OP_9_DONE).is_empty());
}

#[tokio::test]
async fn a_chunk_the_storage_refuses_gives_its_status_and_the_urls_expiry() {
    let env = Env::new("refused-chunk");
    env.file("logo.png", FILE);
    env.route_start(
        Method::Post,
        START_CREATE,
        start_answer(&[(1, 0, 8), (2, 8, 8), (3, 16, 4)]),
    );
    env.route_chunk(1, 200, Some("\"etag-1\""));
    env.route_chunk(2, 403, None);
    env.transport
        .route_json(Method::Post, OP_9_CHUNK_DONE, 200, json!({}));
    env.transport
        .route_json(Method::Delete, OP_9_ABORT, 200, json!({}));
    assert_refused(
        &env,
        "chunk 2 of 3 was refused by the storage: HTTP 403 (the upload URL's `/expirationTimeMs` was 1790000000000)",
        1,
    )
    .await;
    assert_eq!(env.of(Method::Post, OP_9_CHUNK_DONE).len(), 1);
    // The refusal is not retried with another credential, nor sent again: one request for the chunk.
    assert_eq!(env.of(Method::Put, "chunk/2").len(), 1);
}

#[tokio::test]
async fn a_record_of_a_chunk_that_roblox_refuses_aborts_the_upload() {
    let env = Env::new("refused-record");
    env.file("logo.png", FILE);
    env.route_start(
        Method::Post,
        START_CREATE,
        start_answer(&[(1, 0, 8), (2, 8, 8), (3, 16, 4)]),
    );
    for n in 1..=3 {
        env.route_chunk(n, 200, Some("\"x\""));
    }
    env.transport.route_json(
        Method::Post,
        OP_9_CHUNK_DONE,
        400,
        json!({"code": "INVALID_ARGUMENT", "message": "bad etag"}),
    );
    env.transport
        .route_json(Method::Delete, OP_9_ABORT, 200, json!({}));
    assert_refused(&env, "HTTP 400", 1).await;
    // Nothing after the refused record.
    assert_eq!(env.storage().len(), 1);
}

#[tokio::test]
async fn a_completion_that_roblox_refuses_aborts_the_upload() {
    let env = Env::new("refused-done");
    env.file("logo.png", FILE);
    env.route_start(
        Method::Post,
        START_CREATE,
        start_answer(&[(1, 0, 8), (2, 8, 8), (3, 16, 4)]),
    );
    for n in 1..=3 {
        env.route_chunk(n, 200, Some("\"x\""));
    }
    env.transport
        .route_json(Method::Post, OP_9_CHUNK_DONE, 200, json!({}));
    env.transport.route_json(
        Method::Post,
        OP_9_DONE,
        400,
        json!({"code": "INVALID_ARGUMENT", "message": "checksum mismatch"}),
    );
    env.transport
        .route_json(Method::Delete, OP_9_ABORT, 200, json!({}));
    assert_refused(&env, "checksum mismatch", 1).await;
    assert_eq!(env.of(Method::Post, OP_9_CHUNK_DONE).len(), 3);
}

/// A chunked create whose completion was accepted, and whose operation then answers `poll` (status, body).
async fn after_an_accepted_done(name: &str, status: u16, poll: Value) -> (Env, Applied) {
    let env = Env::new(name);
    env.file("logo.png", FILE);
    env.route_start(
        Method::Post,
        START_CREATE,
        start_answer(&[(1, 0, 8), (2, 8, 8), (3, 16, 4)]),
    );
    for n in 1..=3 {
        env.route_chunk(n, 200, Some("\"x\""));
    }
    env.transport
        .route_json(Method::Post, OP_9_CHUNK_DONE, 200, json!({}));
    env.transport
        .route_json(Method::Post, OP_9_DONE, 200, pending("op-9"));
    env.transport
        .route_json(Method::Get, OPERATION, status, poll);
    // A route for the abort exists so that a stray abort would be seen as a request, not as a missing route.
    env.transport
        .route_json(Method::Delete, OP_9_ABORT, 200, json!({}));
    let applied = run_apply(&env, asset(), project(), State::new()).await;
    (env, applied)
}

/// The ordinary create (one call) whose operation answers the same.
async fn ordinary_create_polling(name: &str, status: u16, poll: Value) -> Applied {
    let env = Env::new(name);
    env.file("logo.png", b"tiny");
    env.transport
        .route_json(Method::Post, "assets/v1/assets", 200, pending("op-9"));
    env.transport
        .route_json(Method::Get, OPERATION, status, poll);
    run_apply(&env, asset(), project(), State::new()).await
}

#[tokio::test]
async fn an_operation_that_fails_after_an_accepted_done_is_the_ordinary_uploads_failure_with_no_abort()
 {
    let poll = json!({"operationId": "op-9", "done": true, "error": {"code": 3, "message": "the file is not an image"}});
    let (env, applied) = after_an_accepted_done("failed-operation", 200, poll.clone()).await;
    let ordinary = ordinary_create_polling("failed-operation-ordinary", 200, poll).await;

    let logo = result(&applied, "assets.logo");
    assert_eq!(logo.outcome, Outcome::Failed);
    assert!(
        logo.error
            .as_deref()
            .unwrap()
            .contains("operation op-9 failed: the file is not an image"),
        "{:?}",
        logo.error
    );
    // The same reason as the ordinary upload's, to the word.
    assert_eq!(logo.error, result(&ordinary, "assets.logo").error);
    // No abort: the upload was complete.
    assert!(
        env.of(Method::Delete, "operations").is_empty(),
        "{:?}",
        env.sequence()
    );
    // Nothing recorded, and pending as the ordinary create leaves it.
    assert!(applied.state.resource("assets.logo").is_none());
    assert_eq!(
        applied.state.is_pending("assets.logo"),
        ordinary.state.is_pending("assets.logo")
    );
    assert!(
        applied.report.warnings.is_empty(),
        "{:?}",
        applied.report.warnings
    );
}

#[tokio::test]
async fn a_poll_that_fails_after_an_accepted_done_is_a_started_create_as_the_ordinary_one_is() {
    let poll = json!({"message": "no such operation"});
    let (env, applied) = after_an_accepted_done("failed-poll", 404, poll.clone()).await;
    let ordinary = ordinary_create_polling("failed-poll-ordinary", 404, poll).await;

    let logo = result(&applied, "assets.logo");
    assert_eq!(logo.outcome, Outcome::Failed);
    let error = logo.error.as_deref().unwrap();
    assert!(
        error.contains("waiting for operation op-9 failed"),
        "{error}"
    );
    assert!(error.contains("404"), "{error}");
    // Same reason, same fate: whatever the ordinary create adds (an adoption hint) is added here.
    assert_eq!(logo.error, result(&ordinary, "assets.logo").error);
    // The create may have been made: nothing is bound, and the address is left pending exactly as the ordinary
    // create leaves it, for the next plan to say so.
    assert!(applied.state.resource("assets.logo").is_none());
    assert_eq!(
        applied.state.is_pending("assets.logo"),
        ordinary.state.is_pending("assets.logo")
    );
    // No abort was sent, and the poll was made once.
    assert!(
        env.of(Method::Delete, "operations").is_empty(),
        "{:?}",
        env.sequence()
    );
    assert_eq!(env.of(Method::Get, OPERATION).len(), 1);
    assert!(
        applied.report.warnings.is_empty(),
        "{:?}",
        applied.report.warnings
    );
}

#[tokio::test]
async fn a_poll_that_fails_after_an_accepted_done_of_an_update_is_left_for_the_next_plan_to_read() {
    let env = Env::new("update-failed-poll");
    let state = bound(&env, b"old bytes");
    env.transport
        .route_json(Method::Get, READ_555, 200, model_read("Logo", "1", "Model"));
    env.transport.route_json(
        Method::Patch,
        START_UPDATE,
        200,
        start_answer(&[(1, 0, 8), (2, 8, 8), (3, 16, 4)]),
    );
    for n in 1..=3 {
        env.route_chunk(n, 200, Some("\"x\""));
    }
    env.transport
        .route_json(Method::Post, OP_9_CHUNK_DONE, 200, json!({}));
    env.transport
        .route_json(Method::Post, OP_9_DONE, 200, pending("op-9"));
    env.transport
        .route_json(Method::Get, OPERATION, 404, json!({"message": "gone"}));
    env.transport
        .route_json(Method::Delete, OP_9_ABORT, 200, json!({}));

    let applied = run_apply(&env, asset(), model_project("Logo", "model"), state).await;

    let logo = result(&applied, "assets.logo");
    assert_eq!(logo.outcome, Outcome::Failed);
    assert!(
        logo.error
            .as_deref()
            .unwrap()
            .contains("waiting for operation op-9 failed")
    );
    assert!(
        env.of(Method::Delete, "operations").is_empty(),
        "{:?}",
        env.sequence()
    );
    // The old file binding stays: the next plan reads what Roblox now has.
    let file = applied
        .state
        .resource("assets.logo")
        .unwrap()
        .files
        .get("file")
        .unwrap()
        .clone();
    assert_eq!(file.remote_id, "1");
    assert_eq!(file.sha256, sha(b"old bytes"));
}

#[tokio::test]
async fn a_start_call_roblox_refuses_has_nothing_to_abort() {
    let env = Env::new("refused-start");
    env.file("logo.png", FILE);
    env.transport.route_json(
        Method::Post,
        START_CREATE,
        400,
        json!({"code": "INVALID_ARGUMENT", "message": "no such type"}),
    );
    assert_refused(&env, "no such type", 0).await;
    assert!(env.storage().is_empty());
    assert_eq!(env.writes(), ["POST assets/v1/assets:multipartUpload"]);
}

#[tokio::test]
async fn an_abort_that_fails_is_a_warning_and_the_resource_fails_with_the_first_reason() {
    for status in [404, 500] {
        let env = Env::new("abort-fails");
        env.file("logo.png", FILE);
        env.route_start(
            Method::Post,
            START_CREATE,
            start_answer(&[(1, 0, 8), (2, 8, 8), (3, 16, 4)]),
        );
        env.route_chunk(1, 200, Some("\"etag-1\""));
        env.route_chunk(2, 403, None);
        env.transport
            .route_json(Method::Post, OP_9_CHUNK_DONE, 200, json!({}));
        env.transport.route_json(
            Method::Delete,
            OP_9_ABORT,
            status,
            json!({"message": "no such upload"}),
        );

        let applied =
            assert_refused(&env, "chunk 2 of 3 was refused by the storage: HTTP 403", 1).await;

        // The reason is the chunk's, and not the abort's.
        let error = result(&applied, "assets.logo").error.clone().unwrap();
        assert!(!error.contains("no such upload"), "{error}");
        let warnings: Vec<String> = applied
            .report
            .warnings
            .iter()
            .map(|w| w.to_string())
            .collect();
        assert!(
            warnings
                .iter()
                .any(|w| w.contains("the abort of the upload to be accepted")
                    && w.contains(&format!("HTTP {status}"))),
            "{warnings:?}"
        );
    }
}

// ------------------------------------------------------------------- an update

/// An asset bound with a file uploaded at revision 1, and the same name on Roblox.
fn bound(env: &Env, old: &[u8]) -> State {
    env.file("logo.png", FILE);
    let mut state = State::new();
    state.bind("assets.logo", "555");
    assert!(state.bind_file(
        "assets.logo",
        "file",
        FileBinding::new(&sha(old), "1", false)
    ));
    state
}

fn model_read(name: &str, revision: &str, asset_type: &str) -> Value {
    json!({
        "assetId": "555",
        "displayName": name,
        "description": "",
        "assetType": asset_type,
        "revisionId": revision,
        "state": "Active",
        "isPublished": true,
        "creationContext": {"creator": {"userId": "1"}}
    })
}

fn model_project(name: &str, asset_type: &str) -> Value {
    json!({"assets": {"logo": {"type": asset_type, "name": name, "creator": {"user": "1"}, "file": "logo.png"}}})
}

const START_UPDATE: &str = "assets/v1/assets/555:multipartUpload";

fn route_update(env: &Env, asset_type: &str, reads_before: Value, after: Value) {
    env.transport
        .route_json_times(Method::Get, READ_555, 200, reads_before, 1);
    env.transport.route_json(Method::Get, READ_555, 200, after);
    env.transport.route_json(
        Method::Patch,
        START_UPDATE,
        200,
        start_answer(&[(1, 0, 8), (2, 8, 8), (3, 16, 4)]),
    );
    for n in 1..=3 {
        env.route_chunk(n, 200, Some(&format!("\"etag-{n}\"")));
    }
    env.transport
        .route_json(Method::Post, OP_9_CHUNK_DONE, 200, json!({}));
    env.transport
        .route_json(Method::Post, OP_9_DONE, 200, pending("op-9"));
    env.transport.route_json(
        Method::Get,
        OPERATION,
        200,
        json!({
            "operationId": "op-9", "done": true, "error": null,
            "response": {"assetId": "555", "revisionId": "3"}
        }),
    );
    env.transport
        .route_json(Method::Delete, OP_9_ABORT, 200, json!({}));
    let _ = asset_type;
}

#[tokio::test]
async fn a_chunked_update_of_a_model_sends_the_asset_id_and_the_file_and_nothing_else() {
    let env = Env::new("update-only-file");
    let state = bound(&env, b"old bytes");
    route_update(
        &env,
        "Model",
        model_read("Logo", "1", "Model"),
        model_read("Logo", "3", "Model"),
    );

    let applied = run_apply(&env, asset(), model_project("Logo", "model"), state).await;

    let logo = result(&applied, "assets.logo");
    assert_eq!(
        logo.outcome,
        Outcome::Updated,
        "{:?} {:?}",
        logo.error,
        logo.skipped
    );
    // No ordinary update: nothing but the file changed, and the start call has no mask.
    assert_eq!(
        env.writes(),
        [
            "PATCH assets/v1/assets/555:multipartUpload",
            "PUT storage 1",
            "POST assets/v1/operations/op-9:multipartUploadChunkComplete",
            "PUT storage 2",
            "POST assets/v1/operations/op-9:multipartUploadChunkComplete",
            "PUT storage 3",
            "POST assets/v1/operations/op-9:multipartUploadChunkComplete",
            "POST assets/v1/operations/op-9:multipartUploadComplete",
        ]
    );
    let start = &env.of(Method::Patch, START_UPDATE)[0];
    assert!(!start.url.contains("updateMask"), "{}", start.url);
    let body = Env::json_body(start);
    // What names the asset, and the file's facts: no name, no description, no type.
    assert_eq!(body["asset"], json!({"assetId": "555"}));
    assert_eq!(body["file"]["chunkPlan"], json!([8, 8, 4]));
    assert_eq!(body["file"]["contentType"], json!("image/png"));
    assert_eq!(body.as_object().unwrap().len(), 2, "{body}");
    // The identity moved to the revision the finished operation named, with the new file's hash.
    let file = applied
        .state
        .resource("assets.logo")
        .unwrap()
        .files
        .get("file")
        .unwrap()
        .clone();
    assert_eq!(file.remote_id, "3");
    assert_eq!(file.sha256, sha(FILE));
}

#[tokio::test]
async fn a_metadata_change_and_a_chunked_file_make_the_ordinary_update_first_without_the_file() {
    let env = Env::new("update-both");
    let state = bound(&env, b"old bytes");
    env.transport.route_json_times(
        Method::Get,
        READ_555,
        200,
        model_read("Old name", "1", "Model"),
        1,
    );
    env.transport.route_json(
        Method::Get,
        READ_555,
        200,
        model_read("New name", "3", "Model"),
    );
    // The ordinary update answers at once, done.
    env.transport.route_json(
        Method::Patch,
        "assets/v1/assets/555?",
        200,
        json!({"operationId": "op-2", "done": true, "error": null, "response": {"assetId": "555", "revisionId": "2"}}),
    );
    env.transport.route_json(
        Method::Patch,
        START_UPDATE,
        200,
        start_answer(&[(1, 0, 8), (2, 8, 8), (3, 16, 4)]),
    );
    for n in 1..=3 {
        env.route_chunk(n, 200, Some(&format!("\"etag-{n}\"")));
    }
    env.transport
        .route_json(Method::Post, OP_9_CHUNK_DONE, 200, json!({}));
    env.transport
        .route_json(Method::Post, OP_9_DONE, 200, pending("op-9"));
    env.transport.route_json(
        Method::Get,
        OPERATION,
        200,
        json!({"operationId": "op-9", "done": true, "error": null, "response": {"assetId": "555", "revisionId": "3"}}),
    );

    let applied = run_apply(&env, asset(), model_project("New name", "model"), state).await;

    let logo = result(&applied, "assets.logo");
    assert_eq!(
        logo.outcome,
        Outcome::Updated,
        "{:?} {:?}",
        logo.error,
        logo.skipped
    );
    let writes = env.writes();
    // The ordinary update, then the chunked one: in that order.
    assert_eq!(
        writes[0],
        "PATCH assets/v1/assets/555?updateMask=displayName"
    );
    assert_eq!(writes[1], "PATCH assets/v1/assets/555:multipartUpload");
    assert_eq!(writes.len(), 2 + 3 + 3 + 1, "{writes:?}");
    // The ordinary update carries the name, the mask and no file.
    let ordinary = &env.of(Method::Patch, "updateMask=displayName")[0];
    let form = Env::form(ordinary);
    assert!(form.contains(r#""displayName":"New name""#), "{form}");
    assert!(form.contains(r#""assetId":"555""#), "{form}");
    assert!(!form.contains("fileContent"), "{form}");
    assert!(!form.contains("abcdefgh"), "{form}");
    // The chunked update carries the asset's ID and the file, and not the name.
    let body = Env::json_body(&env.of(Method::Patch, START_UPDATE)[0]);
    assert_eq!(body["asset"], json!({"assetId": "555"}));
    assert!(!body.to_string().contains("New name"), "{body}");
    assert_eq!(
        applied
            .state
            .resource("assets.logo")
            .unwrap()
            .files
            .get("file")
            .unwrap()
            .remote_id,
        "3"
    );
}

#[tokio::test]
async fn a_chunked_file_on_a_type_that_is_not_a_model_or_a_place_is_refused_as_before() {
    let env = Env::new("update-decal");
    let state = bound(&env, b"old bytes");
    env.transport
        .route_json(Method::Get, READ_555, 200, model_read("Logo", "1", "Decal"));

    let sections: Map<String, Value> = model_project("Logo", "decal").as_object().cloned().unwrap();
    let error = plan(
        &env.client,
        &PlanInput {
            definitions: &[asset()],
            sections: &sections,
            state: &state,
            universe: "100",
            project_dir: &env.dir,
            other_tables: &[],
            unknown_tables: &[],
        },
    )
    .await
    .unwrap_err()
    .to_string();
    assert!(
        error.contains(
            "Roblox does not change the file of an asset in place unless it is a Model or a Place"
        ),
        "{error}"
    );
    // No request but the read: no ordinary update, no start call, no chunk.
    assert!(env.writes().is_empty(), "{:?}", env.writes());
    assert!(env.storage().is_empty());
}

#[tokio::test]
async fn a_failed_chunked_update_records_nothing_and_keeps_the_old_file_binding() {
    let env = Env::new("update-fails");
    let state = bound(&env, b"old bytes");
    env.transport
        .route_json(Method::Get, READ_555, 200, model_read("Logo", "1", "Model"));
    env.transport.route_json(
        Method::Patch,
        START_UPDATE,
        200,
        start_answer(&[(1, 0, 8), (2, 8, 8), (3, 16, 4)]),
    );
    env.route_chunk(1, 500, None);
    env.transport
        .route_json(Method::Delete, OP_9_ABORT, 200, json!({}));

    let applied = run_apply(&env, asset(), model_project("Logo", "model"), state).await;

    let logo = result(&applied, "assets.logo");
    assert_eq!(logo.outcome, Outcome::Failed);
    assert!(
        logo.error
            .as_deref()
            .unwrap()
            .contains("chunk 1 of 3 was refused by the storage: HTTP 500")
    );
    assert_eq!(env.of(Method::Delete, OP_9_ABORT).len(), 1);
    let file = applied
        .state
        .resource("assets.logo")
        .unwrap()
        .files
        .get("file")
        .unwrap()
        .clone();
    assert_eq!(file.remote_id, "1");
    assert_eq!(file.sha256, sha(b"old bytes"));
}

// ------------------------------------------------------------------- the scopes

#[test]
fn the_five_calls_are_not_among_the_calls_doctor_lists_and_ask_for_the_base_scope_asset_projects_already_need()
 {
    let spec = rbx_web::spec::Spec::embedded().unwrap();
    let definitions = rollout_resources::builtin().unwrap();
    let asset = definitions.iter().find(|d| d.kind == "asset").unwrap();
    let chunked = asset.create.as_ref().unwrap().chunked.as_ref().unwrap();
    for op in [
        &chunked.start.op,
        &chunked.chunk_done.op,
        &chunked.done.op,
        &chunked.abort.op,
    ] {
        let scopes = &spec.operation(op).unwrap().transports[0].scopes;
        // `asset:write` first, and the places' scopes only as alternatives to it.
        assert_eq!(scopes[0], "asset:write", "{op}");
    }
    // The ops of an asset project are the same as before: the five are not added to what doctor asks for.
    let ordinary: Vec<&str> = vec![
        asset.create.as_ref().unwrap().op.as_str(),
        "PATCH apis/assets/v1/assets/{assetId}",
        "GET apis/assets/v1/operations/{operationId}",
    ];
    let write_scopes: std::collections::BTreeSet<String> = ordinary
        .iter()
        .flat_map(|op| {
            spec.operation(op).unwrap().transports[0]
                .scopes
                .first()
                .cloned()
        })
        .collect();
    assert_eq!(
        write_scopes.into_iter().collect::<Vec<_>>(),
        ["asset:write"]
    );
}

// ------------------------------------------------------------------- the start answer seen live

/// The 6,005,299-byte file of the live run, patched to go in chunks of 5,242,880 bytes above 1,000,000.
fn live_asset() -> Definition {
    asset_with(1_000_000, 5_242_880)
}

fn live_bytes() -> Vec<u8> {
    (0..6_005_299_u32)
        .map(|i| u8::try_from(i % 251).unwrap_or(0))
        .collect()
}

/// The start answer as Roblox gave it (the storage addresses are made up): numbers as text, chunks from 1, the operation
/// path with its prefix, and NO `contentStart` on the first URL, because proto3 JSON leaves out a zero.
fn live_answer() -> Value {
    json!({
        "operationPath": "operations/op-9",
        "uploadUrls": [
            {
                "httpVerb": "PUT",
                "url": format!("https://{STORAGE}/chunk/1?X-Sig=SIGNATURE1"),
                "expirationTimeMs": "1797937794721",
                "chunkNum": "1",
                "contentLength": "5242880"
            },
            {
                "httpVerb": "PUT",
                "url": format!("https://{STORAGE}/chunk/2?X-Sig=SIGNATURE2"),
                "expirationTimeMs": "1797937794721",
                "chunkNum": "2",
                "contentStart": "5242880",
                "contentLength": "762419"
            }
        ]
    })
}

fn live_env(name: &str, answer: Value) -> (Env, State, Vec<u8>) {
    let env = Env::new(name);
    let bytes = live_bytes();
    let mut state = State::new();
    state.bind("assets.logo", "555");
    assert!(state.bind_file(
        "assets.logo",
        "file",
        FileBinding::new(&sha(b"old bytes"), "1", false)
    ));
    env.file("logo.png", &bytes);
    env.transport
        .route_json(Method::Get, READ_555, 200, model_read("Logo", "1", "Model"));
    env.transport
        .route_json(Method::Patch, START_UPDATE, 200, answer);
    env.route_chunk(1, 200, Some("\"etag-1\""));
    env.route_chunk(2, 200, Some("\"etag-2\""));
    env.transport
        .route_json(Method::Post, OP_9_CHUNK_DONE, 200, json!({}));
    env.transport
        .route_json(Method::Post, OP_9_DONE, 200, pending("op-9"));
    env.transport.route_json(
        Method::Get,
        OPERATION,
        200,
        json!({"operationId": "op-9", "done": true, "error": null, "response": {"assetId": "555", "revisionId": "3"}}),
    );
    env.transport
        .route_json(Method::Delete, OP_9_ABORT, 200, json!({}));
    (env, state, bytes)
}

#[tokio::test]
async fn the_start_answer_seen_live_is_a_whole_chunked_update() {
    let (env, state, bytes) = live_env("live-answer", live_answer());

    let applied = run_apply(&env, live_asset(), model_project("Logo", "model"), state).await;

    let logo = result(&applied, "assets.logo");
    assert_eq!(logo.outcome, Outcome::Updated, "{:?}", logo.error);
    assert_eq!(
        env.sequence(),
        [
            "GET assets/v1/assets/555",
            "PATCH assets/v1/assets/555:multipartUpload",
            "PUT storage 1",
            "POST assets/v1/operations/op-9:multipartUploadChunkComplete",
            "PUT storage 2",
            "POST assets/v1/operations/op-9:multipartUploadChunkComplete",
            "POST assets/v1/operations/op-9:multipartUploadComplete",
            "GET assets/v1/operations/op-9",
        ]
    );
    // The start: the asset's ID and the facts of the file, with the checksum as 32 lowercase hex digits.
    let body = Env::json_body(&env.of(Method::Patch, START_UPDATE)[0]);
    assert_eq!(body["asset"], json!({"assetId": "555"}));
    assert_eq!(body["file"]["filesize"], json!(6_005_299));
    assert_eq!(body["file"]["chunkPlan"], json!([5_242_880, 762_419]));
    assert_eq!(body["file"]["md5Checksum"], json!(md5_hex(&bytes)));
    assert_eq!(body["file"]["md5Checksum"].as_str().unwrap().len(), 32);
    // The first chunk starts at the byte the answer left out (0), the second where it says.
    let chunks = env.storage();
    let sent: Vec<&Vec<u8>> = chunks
        .iter()
        .map(|r| match r.body.as_ref().unwrap() {
            Body::Bytes { data, .. } => data,
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(sent[0][..], bytes[..5_242_880]);
    assert_eq!(sent[1][..], bytes[5_242_880..]);
    // Each record has the number the URL named, as a number, and its ETag as received.
    let records: Vec<Value> = env
        .of(Method::Post, OP_9_CHUNK_DONE)
        .iter()
        .map(Env::json_body)
        .collect();
    assert_eq!(
        records,
        [
            json!({"chunkNum": 1, "eTag": "\"etag-1\""}),
            json!({"chunkNum": 2, "eTag": "\"etag-2\""}),
        ]
    );
    assert!(env.of(Method::Post, OP_9_DONE)[0].body.is_none());
    assert!(env.of(Method::Delete, "operations").is_empty());
    let file = applied
        .state
        .resource("assets.logo")
        .unwrap()
        .files
        .get("file")
        .unwrap()
        .clone();
    assert_eq!(file.remote_id, "3");
    assert_eq!(file.sha256, sha(&bytes));
}

#[tokio::test]
async fn a_missing_start_position_is_refused_unless_the_definition_says_the_answer_omits_a_zero() {
    // The same answer, with the definition's `omitted-when-zero` taken out by a patch: refused as it was before.
    let block = json!({"chunked": {"above": 1_000_000, "chunk-size": 5_242_880, "url": {"omitted-when-zero": null}}});
    let patch = json!({"create": block.clone(), "update": {"main": block}});
    let definition = rollout_resources::builtin_with_patches(&[("asset", &patch)])
        .unwrap()
        .into_iter()
        .find(|d| d.kind == "asset")
        .unwrap();
    let (env, state, _) = live_env("missing-offset", live_answer());

    let applied = run_apply(&env, definition, model_project("Logo", "model"), state).await;

    let logo = result(&applied, "assets.logo");
    assert_eq!(logo.outcome, Outcome::Failed);
    assert!(
        logo.error
            .as_deref()
            .unwrap()
            .contains("upload URL 1 of the answer has no usable start position (`/contentStart`)"),
        "{:?}",
        logo.error
    );
    assert_eq!(env.of(Method::Delete, OP_9_ABORT).len(), 1);
    assert!(env.storage().is_empty());
}

#[tokio::test]
async fn a_null_or_mistyped_start_position_is_refused_even_when_the_zero_may_be_omitted() {
    for (value, name) in [
        (Value::Null, "null"),
        (json!("soon"), "text"),
        (json!(-5), "negative"),
        (json!([0]), "list"),
    ] {
        let mut answer = live_answer();
        answer["uploadUrls"][0]["contentStart"] = value;
        let (env, state, _) = live_env(&format!("bad-offset-{name}"), answer);

        let applied = run_apply(&env, live_asset(), model_project("Logo", "model"), state).await;

        let logo = result(&applied, "assets.logo");
        assert_eq!(logo.outcome, Outcome::Failed, "{name}");
        assert!(
            logo.error.as_deref().unwrap().contains(
                "upload URL 1 of the answer has no usable start position (`/contentStart`)"
            ),
            "{name}: {:?}",
            logo.error
        );
        assert_eq!(env.of(Method::Delete, OP_9_ABORT).len(), 1, "{name}");
        assert!(env.storage().is_empty(), "{name}");
    }
}

#[tokio::test]
async fn a_zero_that_is_present_and_a_length_that_is_absent_are_read_as_each_field_is_named() {
    // A present zero is a zero.
    let mut answer = live_answer();
    answer["uploadUrls"][0]["contentStart"] = json!("0");
    let (env, state, _) = live_env("present-zero", answer);
    let applied = run_apply(&env, live_asset(), model_project("Logo", "model"), state).await;
    assert_eq!(result(&applied, "assets.logo").outcome, Outcome::Updated);

    // `length` is not named, so an answer that leaves it out is refused.
    let mut answer = live_answer();
    answer["uploadUrls"][1]
        .as_object_mut()
        .unwrap()
        .remove("contentLength");
    let (env, state, _) = live_env("no-length", answer);
    let applied = run_apply(&env, live_asset(), model_project("Logo", "model"), state).await;
    let logo = result(&applied, "assets.logo");
    assert_eq!(logo.outcome, Outcome::Failed);
    assert!(
        logo.error
            .as_deref()
            .unwrap()
            .contains("upload URL 2 of the answer has no usable length (`/contentLength`)"),
        "{:?}",
        logo.error
    );
}

// ------------------------------------------------------------------- round 76: the fifty-sixth reading's findings

/// Every place a run's result can be read by someone: the resource's error and the report's JSON, and the warnings.
fn everything_said(applied: &Applied) -> String {
    let mut said = applied.report.to_json().to_string();
    for warning in applied.report.warnings.iter() {
        said.push('\n');
        said.push_str(&warning.to_string());
    }
    for resource in &applied.report.resources {
        said.push('\n');
        said.push_str(resource.error.as_deref().unwrap_or(""));
    }
    said
}

/// A chunked update of the model, ready: the state, and the routes of `route_update`. `before` adds routes that must
/// answer first (the first route that matches answers).
fn update_env(name: &str, before: &dyn Fn(&Env)) -> (Env, State) {
    let env = Env::new(name);
    before(&env);
    let state = bound(&env, b"old bytes");
    route_update(
        &env,
        "Model",
        model_read("Logo", "1", "Model"),
        model_read("Logo", "3", "Model"),
    );
    (env, state)
}

/// A chunked create, ready: the routes of `route_create`.
fn create_env(name: &str, before: &dyn Fn(&Env)) -> (Env, State) {
    let env = Env::new(name);
    env.file("logo.png", FILE);
    before(&env);
    env.route_create();
    (env, State::new())
}

async fn run_either(env: &Env, state: State, update: bool) -> Applied {
    if update {
        run_apply(env, asset(), model_project("Logo", "model"), state).await
    } else {
        run_apply(env, asset(), project(), state).await
    }
}

/// An apply that uses a plan made before the file changed.
async fn run_apply_stale(
    env: &Env,
    definition: Definition,
    project: Value,
    planned: &Plan,
    state: State,
) -> Applied {
    let sections: Map<String, Value> = project.as_object().cloned().unwrap();
    let definitions = [definition];
    let input = ApplyInput {
        definitions: &definitions,
        sections: &sections,
        universe: "100",
        project_dir: &env.dir,
        other_tables: &[],
        unknown_tables: &[],
        options: ApplyOptions {
            allow_purchases: true,
            allow_spending: false,
            publish: false,
            written_by: "test",
            written_at: "2026-12-01T00:00:00Z",
            lock_owner: "me",
            now: 1_000,
            lock_seconds: 600,
        },
    };
    let store = MemoryStore::new();
    let mut state = state;
    let mut version = None;
    let report = crate::apply::apply_plan(
        &env.client,
        &input,
        planned,
        &mut state,
        &mut version,
        &store,
    )
    .await
    .unwrap();
    Applied { report, state }
}

// ---- item 1: a file that changes while it is sent

#[tokio::test]
async fn t56_file_changes_between_hash_and_read() {
    for update in [false, true] {
        let (env, state) = if update {
            update_env("race-update", &|_| {})
        } else {
            create_env("race-create", &|_| {})
        };
        // The file is rewritten, with the same size, as soon as the first chunk has gone.
        let path = env.dir.join("logo.png");
        env.transport
            .after_request(Method::Put, "chunk/1?", move || {
                std::fs::write(&path, b"ABCDEFGHIJKLMNOPQRST").unwrap();
            });

        let applied = run_either(&env, state, update).await;

        let logo = result(&applied, "assets.logo");
        assert_eq!(logo.outcome, Outcome::Failed, "{update}");
        assert_eq!(
            logo.error.as_deref(),
            Some(
                "logo.png: the file changed while it was being sent, so the upload was abandoned and nothing was made"
            ),
            "{update}"
        );
        // The completion is never sent, and the upload is aborted once.
        assert!(env.of(Method::Post, OP_9_DONE).is_empty(), "{update}");
        assert_eq!(env.of(Method::Delete, OP_9_ABORT).len(), 1, "{update}");
        // Nothing recorded, nothing pending.
        if update {
            let file = applied
                .state
                .resource("assets.logo")
                .unwrap()
                .files
                .get("file")
                .unwrap()
                .clone();
            assert_eq!(file.remote_id, "1");
            assert_eq!(file.sha256, sha(b"old bytes"));
        } else {
            assert!(applied.state.resource("assets.logo").is_none());
        }
        assert!(!applied.state.is_pending("assets.logo"), "{update}");
    }
}

#[tokio::test]
async fn a_file_that_does_not_change_while_it_is_sent_is_completed_as_before() {
    // The hook runs, and writes the bytes that are already there.
    let (env, state) = create_env("race-none", &|_| {});
    let path = env.dir.join("logo.png");
    env.transport
        .after_request(Method::Put, "chunk/1?", move || {
            std::fs::write(&path, FILE).unwrap();
        });
    let applied = run_either(&env, state, false).await;
    assert_eq!(result(&applied, "assets.logo").outcome, Outcome::Created);
    assert_eq!(env.of(Method::Post, OP_9_DONE).len(), 1);
}

// ---- item 2: no part of a signed URL in any output

#[tokio::test]
async fn t56_signed_url_in_a_failed_put() {
    for tail in [
        "",
        "&note=(x)",
        "&list=a,b",
        "&v=1)",
        "&q='x'",
        "&q=\"x\"",
        "&gt=>",
    ] {
        for update in [false, true] {
            // The first route for the chunk's URL answers: this one is an error that quotes the URL.
            let quoting = |env: &Env| {
                env.transport.route_error(
                    Method::Put,
                    "chunk/1?",
                    TransportError::Other(format!(
                        "error sending request for url (https://{STORAGE}/chunk/1?X-Sig=SIGNATURE1{tail}): connection reset SIGNATURE2"
                    )),
                );
            };
            let (env, state) = if update {
                update_env("leak-update", &quoting)
            } else {
                create_env("leak-create", &quoting)
            };
            let applied = run_either(&env, state, update).await;
            let logo = result(&applied, "assets.logo");
            assert_eq!(logo.outcome, Outcome::Failed);
            let error = logo.error.as_deref().unwrap();
            assert!(error.contains("chunk 1 of 3 could not be sent"), "{error}");
            assert!(error.contains(STORAGE), "{error}");
            // The text report prints this error as it is; `--json` prints the report's JSON.
            for said in [error.to_owned(), everything_said(&applied)] {
                for secret in [
                    "SIGNATURE",
                    "X-Sig",
                    "/chunk/1",
                    "note=",
                    "list=",
                    "q=",
                    "gt=",
                ] {
                    assert!(!said.contains(secret), "{tail:?}: {secret} in {said}");
                }
                assert!(!said.contains("://"), "{tail:?}: {said}");
            }
        }
    }
}

#[tokio::test]
async fn t56_a_url_in_the_wrong_field() {
    let url = "https://storage.example.test/chunk/9?X-Sig=SIGSECRET";
    // Each field of the answer's URL list, holding a URL where it should not.
    for (field, in_message) in [
        ("httpVerb", "an unusable verb"),
        ("chunkNum", "has no usable chunk number"),
        ("contentStart", "has no usable start position"),
        ("contentLength", "has no usable length"),
    ] {
        let env = refusal_env(
            "wrong-field",
            answer_with(|urls| urls[1][field] = json!(url)),
        );
        let applied = assert_refused(&env, in_message, 1).await;
        let said = everything_said(&applied);
        assert!(!said.contains("SIGSECRET"), "{field}: {said}");
        assert!(!said.contains("X-Sig"), "{field}: {said}");
        assert!(env.storage().is_empty(), "{field}");
        if field != "httpVerb" {
            // The warning names the place and the kind of value found.
            let warning = applied
                .report
                .warnings
                .iter()
                .find(|w| w.pointer.starts_with("/uploadUrls/1/"))
                .unwrap_or_else(|| panic!("{field}: no warning in {:?}", applied.report.warnings));
            assert_eq!(warning.found, "text", "{field}");
        }
    }

    // The URL list itself is the URL.
    let mut answer = start_answer(&[]);
    answer["uploadUrls"] = json!(url);
    let env = refusal_env("url-for-the-list", answer);
    let applied = assert_refused(&env, "the answer gave no upload URLs", 1).await;
    assert!(!everything_said(&applied).contains("SIGSECRET"));

    // The expiry is where the URL is: a refused chunk does not quote it.
    let env = Env::new("url-for-the-expiry");
    env.file("logo.png", FILE);
    let mut answer = start_answer(&[(1, 0, 8), (2, 8, 8), (3, 16, 4)]);
    answer["uploadUrls"][0]["expirationTimeMs"] = json!(url);
    env.route_start(Method::Post, START_CREATE, answer);
    env.route_chunk(1, 403, None);
    env.transport
        .route_json(Method::Delete, OP_9_ABORT, 200, json!({}));
    let applied =
        assert_refused(&env, "chunk 1 of 3 was refused by the storage: HTTP 403", 1).await;
    let said = everything_said(&applied);
    assert!(
        !said.contains("SIGSECRET") && !said.contains("expirationTimeMs"),
        "{said}"
    );

    // A verb of letters is named; one that is long, or holds anything else, is not.
    for (verb, named) in [
        ("POST", true),
        ("DELETE", true),
        ("P-U-T", false),
        ("ABCDEFGHIJK", false),
    ] {
        let env = refusal_env(
            "verbs",
            answer_with(|urls| urls[0]["httpVerb"] = json!(verb)),
        );
        let expected = if named {
            format!("names the verb {verb}, and rollout sends a chunk only with PUT")
        } else {
            "names an unusable verb, and rollout sends a chunk only with PUT".to_owned()
        };
        assert_refused(&env, &expected, 1).await;
    }

    // An expiry of digits is quoted, as before.
    let env = Env::new("digits-expiry");
    env.file("logo.png", FILE);
    env.route_start(
        Method::Post,
        START_CREATE,
        start_answer(&[(1, 0, 8), (2, 8, 8), (3, 16, 4)]),
    );
    env.route_chunk(1, 403, None);
    env.transport
        .route_json(Method::Delete, OP_9_ABORT, 200, json!({}));
    assert_refused(
        &env,
        "chunk 1 of 3 was refused by the storage: HTTP 403 (the upload URL's `/expirationTimeMs` was 1790000000000)",
        1,
    )
    .await;
}

// ---- item 3: the file is examined before the ordinary update is sent

/// An update that changes the name and the file, planned, and then the file changed.
async fn stale_plan_with_a_metadata_change(name: &str, changed: &[u8]) -> (Env, Applied) {
    let env = Env::new(name);
    let state = bound(&env, b"old bytes");
    env.transport.route_json(
        Method::Get,
        READ_555,
        200,
        model_read("Old name", "1", "Model"),
    );
    env.transport.route_json(
        Method::Patch,
        "assets/v1/assets/555?",
        200,
        json!({"operationId": "op-2", "done": true, "error": null, "response": {"assetId": "555", "revisionId": "2"}}),
    );
    let project = model_project("New name", "model");
    let planned = run_plan(&env, asset(), project.clone(), &state).await;
    env.file("logo.png", changed);
    let applied = run_apply_stale(&env, asset(), project, &planned, state).await;
    (env, applied)
}

#[tokio::test]
async fn t56_stale_plan_with_a_metadata_change() {
    let (env, applied) =
        stale_plan_with_a_metadata_change("stale-meta", b"ABCDEFGHIJKLMNOPQRST").await;
    let logo = result(&applied, "assets.logo");
    assert_eq!(logo.outcome, Outcome::Failed);
    assert!(
        logo.error
            .as_deref()
            .unwrap()
            .contains("changed after the plan was made"),
        "{:?}",
        logo.error
    );
    // The name is not written, and the error does not say it was.
    assert!(env.writes().is_empty(), "{:?}", env.writes());
    assert!(
        !logo.error.as_deref().unwrap().contains("already written"),
        "{:?}",
        logo.error
    );
}

#[tokio::test]
async fn a_file_that_cannot_be_read_sends_nothing_with_a_metadata_change() {
    let (env, applied) = {
        let env = Env::new("unreadable");
        let state = bound(&env, b"old bytes");
        env.transport.route_json(
            Method::Get,
            READ_555,
            200,
            model_read("Old name", "1", "Model"),
        );
        let project = model_project("New name", "model");
        let planned = run_plan(&env, asset(), project.clone(), &state).await;
        std::fs::remove_file(env.dir.join("logo.png")).unwrap();
        let applied = run_apply_stale(&env, asset(), project, &planned, state).await;
        (env, applied)
    };
    let logo = result(&applied, "assets.logo");
    assert_eq!(logo.outcome, Outcome::Failed);
    assert!(env.writes().is_empty(), "{:?}", env.writes());
}

#[tokio::test]
async fn t56_plan_note_and_size_edges() {
    // A file that needs 10,001 chunks and a new name: nothing is written.
    let env = Env::new("too-many");
    let state = bound(&env, b"old bytes");
    env.file("logo.png", &vec![b'x'; 80_001]);
    env.transport.route_json(
        Method::Get,
        READ_555,
        200,
        model_read("Old name", "1", "Model"),
    );
    let applied = run_apply(&env, asset(), model_project("New name", "model"), state).await;
    let logo = result(&applied, "assets.logo");
    assert_eq!(logo.outcome, Outcome::Failed);
    assert_eq!(
        logo.error.as_deref(),
        Some(
            "not sent: logo.png cannot be sent in chunks, because a file of 80001 bytes in chunks of 8 would be 10001 chunks, and rollout plans for at most 10000"
        )
    );
    assert!(env.writes().is_empty(), "{:?}", env.writes());

    // One chunk is `1 chunk`, and 2 or more are `chunks`.
    for (size, chunk_size, expected) in [
        (
            11_usize,
            20_u64,
            "sent in 1 chunk of up to 20 bytes (Roblox's multipart upload, EXPERIMENTAL)",
        ),
        (
            11,
            8,
            "sent in 2 chunks of up to 8 bytes (Roblox's multipart upload, EXPERIMENTAL)",
        ),
    ] {
        let env = Env::new("note");
        env.file("logo.png", &vec![b'x'; size]);
        let planned = run_plan(&env, asset_with(10, chunk_size), project(), &State::new()).await;
        let found = planned
            .resources
            .iter()
            .find(|r| r.address == "assets.logo")
            .unwrap();
        let note = found
            .changes
            .iter()
            .find(|c| c.name == "file")
            .unwrap()
            .note
            .clone()
            .unwrap();
        assert!(note.ends_with(expected), "{note}");
    }
}

#[tokio::test]
async fn a_failure_after_the_ordinary_update_says_what_it_wrote_and_that_the_file_was_not_uploaded()
{
    let env = Env::new("after-ordinary");
    let state = bound(&env, b"old bytes");
    env.transport.route_json_times(
        Method::Get,
        READ_555,
        200,
        model_read("Old name", "1", "Model"),
        1,
    );
    env.transport.route_json(
        Method::Get,
        READ_555,
        200,
        model_read("New name", "2", "Model"),
    );
    env.transport.route_json(
        Method::Patch,
        "assets/v1/assets/555?",
        200,
        json!({"operationId": "op-2", "done": true, "error": null, "response": {"assetId": "555", "revisionId": "2"}}),
    );
    env.transport.route_json(
        Method::Patch,
        START_UPDATE,
        200,
        start_answer(&[(1, 0, 8), (2, 8, 8), (3, 16, 4)]),
    );
    env.route_chunk(1, 500, None);
    env.transport
        .route_json(Method::Delete, OP_9_ABORT, 200, json!({}));

    let applied = run_apply(&env, asset(), model_project("New name", "model"), state).await;

    let logo = result(&applied, "assets.logo");
    assert_eq!(logo.outcome, Outcome::Failed);
    assert_eq!(
        logo.error.as_deref(),
        Some(
            "chunk 1 of 3 was refused by the storage: HTTP 500 (the upload URL's `/expirationTimeMs` was 1790000000000); the ordinary update had already written name, and the file was not uploaded"
        )
    );
    // The ordinary update was sent, and then the failed chunk's upload was aborted.
    assert_eq!(
        env.writes()[0],
        "PATCH assets/v1/assets/555?updateMask=displayName"
    );
    assert_eq!(env.of(Method::Delete, OP_9_ABORT).len(), 1);
}

/// After the ordinary update, a completion that answers a 5xx may have been applied: the message does not say the file
/// was not uploaded, and no abort is sent.
#[tokio::test]
async fn a_completion_of_unknown_outcome_after_the_ordinary_update_does_not_say_the_file_was_not_uploaded()
 {
    let env = Env::new("after-ordinary-unknown");
    let state = bound(&env, b"old bytes");
    env.transport.route_json_times(
        Method::Get,
        READ_555,
        200,
        model_read("Old name", "1", "Model"),
        1,
    );
    env.transport.route_json(
        Method::Get,
        READ_555,
        200,
        model_read("New name", "2", "Model"),
    );
    env.transport.route_json(
        Method::Patch,
        "assets/v1/assets/555?",
        200,
        json!({"operationId": "op-2", "done": true, "error": null, "response": {"assetId": "555", "revisionId": "2"}}),
    );
    env.transport.route_json(
        Method::Patch,
        START_UPDATE,
        200,
        start_answer(&[(1, 0, 8), (2, 8, 8), (3, 16, 4)]),
    );
    for n in 1..=3 {
        env.route_chunk(n, 200, Some(&format!("\"etag-{n}\"")));
    }
    env.transport
        .route_json(Method::Post, OP_9_CHUNK_DONE, 200, json!({}));
    env.transport
        .route_json(Method::Post, OP_9_DONE, 500, json!({"message": "internal"}));
    env.transport
        .route_json(Method::Delete, OP_9_ABORT, 200, json!({}));

    let applied = run_apply(&env, asset(), model_project("New name", "model"), state).await;

    let logo = result(&applied, "assets.logo");
    assert_eq!(logo.outcome, Outcome::Failed);
    let error = logo.error.as_deref().unwrap_or_default();
    assert!(
        error.ends_with(
            "; the ordinary update had already written name, and whether the file was uploaded is not known"
        ),
        "{error}"
    );
    assert!(!error.contains("was not uploaded"), "{error}");
    assert_eq!(
        env.writes()[0],
        "PATCH assets/v1/assets/555?updateMask=displayName"
    );
    assert_eq!(env.of(Method::Post, OP_9_DONE).len(), 1);
    assert!(env.of(Method::Delete, OP_9_ABORT).is_empty());
}

/// After the ordinary update, an upload whose operation reports a failure: the message gives that as Roblox's word,
/// and does not say on its own that the file was not uploaded.
#[tokio::test]
async fn an_operation_that_fails_after_the_ordinary_update_is_given_as_what_roblox_reported() {
    let env = Env::new("after-ordinary-failed");
    let state = bound(&env, b"old bytes");
    env.transport.route_json_times(
        Method::Get,
        READ_555,
        200,
        model_read("Old name", "1", "Model"),
        1,
    );
    env.transport.route_json(
        Method::Get,
        READ_555,
        200,
        model_read("New name", "2", "Model"),
    );
    env.transport.route_json(
        Method::Patch,
        "assets/v1/assets/555?",
        200,
        json!({"operationId": "op-2", "done": true, "error": null, "response": {"assetId": "555", "revisionId": "2"}}),
    );
    env.transport.route_json(
        Method::Patch,
        START_UPDATE,
        200,
        start_answer(&[(1, 0, 8), (2, 8, 8), (3, 16, 4)]),
    );
    for n in 1..=3 {
        env.route_chunk(n, 200, Some(&format!("\"etag-{n}\"")));
    }
    env.transport
        .route_json(Method::Post, OP_9_CHUNK_DONE, 200, json!({}));
    env.transport
        .route_json(Method::Post, OP_9_DONE, 200, pending("op-9"));
    env.transport.route_json(
        Method::Get,
        OPERATION,
        200,
        json!({"operationId": "op-9", "done": true, "error": {"code": 3, "message": "the file is not a model"}}),
    );
    env.transport
        .route_json(Method::Delete, OP_9_ABORT, 200, json!({}));

    let applied = run_apply(&env, asset(), model_project("New name", "model"), state).await;

    let logo = result(&applied, "assets.logo");
    assert_eq!(logo.outcome, Outcome::Failed);
    let error = logo.error.as_deref().unwrap_or_default();
    assert!(
        error.contains("operation op-9 failed: the file is not a model"),
        "{error}"
    );
    assert!(
        error.ends_with(
            "; the ordinary update had already written name, and Roblox reported that the upload of the file failed"
        ),
        "{error}"
    );
    assert!(!error.contains("was not uploaded"), "{error}");
    assert!(!error.contains("is not known"), "{error}");
    // The completion was accepted, so no abort is sent.
    assert!(env.of(Method::Delete, OP_9_ABORT).is_empty());
}

/// A reader that is interrupted before every read it answers, and gives a few bytes at a time.
struct Stutter<'a> {
    left: &'a [u8],
    interrupt: bool,
    interrupted: usize,
}

impl std::io::Read for Stutter<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        self.interrupt = !self.interrupt;
        if self.interrupt {
            self.interrupted += 1;
            return Err(std::io::ErrorKind::Interrupted.into());
        }
        let n = self.left.len().min(buffer.len()).min(3);
        buffer[..n].copy_from_slice(&self.left[..n]);
        self.left = &self.left[n..];
        Ok(n)
    }
}

/// A reader that fails once it has given some bytes.
struct Broken(bool);

impl std::io::Read for Broken {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        if self.0 {
            return Err(std::io::Error::other("the disk went away"));
        }
        self.0 = true;
        buffer[0] = b'a';
        Ok(1)
    }
}

#[test]
fn an_interrupted_read_is_made_again_and_another_failure_is_the_failure() {
    let mut reader = Stutter {
        left: FILE,
        interrupt: false,
        interrupted: 0,
    };
    let mut seen = Vec::new();
    let size =
        crate::plan::read_blocks(&mut reader, |block| seen.extend_from_slice(block)).unwrap();
    assert_eq!(seen, FILE);
    assert_eq!(size, 20);
    // Every read that answered was interrupted first, the last one (the end of the file) included.
    assert_eq!(reader.interrupted, 8);

    let mut seen = Vec::new();
    let error = crate::plan::read_blocks(&mut Broken(false), |block| seen.extend_from_slice(block))
        .unwrap_err();
    assert_eq!(error.to_string(), "the disk went away");
    assert_eq!(seen, b"a");
}

/// The host of a URL that is not `https` is not named in the refusal: it can be any text.
#[tokio::test]
async fn a_url_of_another_scheme_is_refused_without_its_host() {
    let env = refusal_env(
        "other-scheme",
        answer_with(|urls| urls[1]["url"] = json!("foo://sig=SIGSECRET/chunk/2")),
    );
    let applied = assert_refused(
        &env,
        "the upload URL for chunk 2 is refused: only https:// URLs are accepted",
        1,
    )
    .await;
    let said = everything_said(&applied);
    assert!(!said.contains("SIGSECRET"), "{said}");
    assert!(!said.contains("the host read from it"), "{said}");
    assert!(env.storage().is_empty());
}

// ---- item 4: an upload URL is judged with a URL parser, before any chunk goes

#[tokio::test]
async fn an_upload_url_the_judge_refuses_is_refused_before_any_chunk_with_one_abort() {
    for (mutate_url, reason) in [
        (
            format!("https://evil.example\\@{STORAGE}/chunk/2?X-Sig=SIGSECRET"),
            "the upload URL for chunk 2 is refused: the URL holds a backslash, whitespace or a control character (the host read from it is evil.example)",
        ),
        (
            format!("https://user:PASSWD@{STORAGE}/chunk/2?X-Sig=SIGSECRET"),
            "the upload URL for chunk 2 is refused: the URL carries a user name or a password (the host read from it is storage.example.test)",
        ),
        (
            format!("https://{STORAGE}/chunk/2?X-Sig=SIG SECRET"),
            "the upload URL for chunk 2 is refused: the URL holds a backslash, whitespace or a control character (the host read from it is storage.example.test)",
        ),
        (
            format!("https://{STORAGE}/chunk/2\n?X-Sig=SIGSECRET"),
            "the upload URL for chunk 2 is refused: the URL holds a backslash, whitespace or a control character",
        ),
        (
            "https://:443/chunk/2?X-Sig=SIGSECRET".to_owned(),
            "the upload URL for chunk 2 is refused: the URL cannot be read",
        ),
        (
            format!("ftp://{STORAGE}/chunk/2?X-Sig=SIGSECRET"),
            "the upload URL for chunk 2 is refused: only https:// URLs are accepted",
        ),
        (
            format!("{STORAGE}/chunk/2?X-Sig=SIGSECRET"),
            "the upload URL for chunk 2 is refused: only https:// URLs are accepted",
        ),
    ] {
        let env = refusal_env(
            "judge",
            answer_with(|urls| urls[1]["url"] = json!(mutate_url)),
        );
        let applied = assert_refused(&env, reason, 1).await;
        let said = everything_said(&applied);
        for secret in ["SIGSECRET", "PASSWD", "X-Sig", "SIG SECRET"] {
            assert!(!said.contains(secret), "{secret} in {said}");
        }
        // No chunk went, not even the first.
        assert!(env.storage().is_empty(), "{mutate_url}");
    }
}

#[tokio::test]
async fn a_bad_url_as_the_last_of_three_sends_no_chunk_at_all() {
    let env = refusal_env(
        "last-bad",
        answer_with(|urls| {
            urls[2]["url"] = json!(format!("https://user:PASSWD@{STORAGE}/chunk/3?X"))
        }),
    );
    assert_refused(&env, "the upload URL for chunk 3 is refused", 1).await;
    assert!(env.storage().is_empty());
    assert!(env.of(Method::Post, OP_9_CHUNK_DONE).is_empty());
}

#[tokio::test]
async fn a_chunk_number_given_twice_is_refused_wherever_it_is_in_the_list() {
    // Not next to each other once sorted by position: 1 at 0, 2 at 8, 1 at 16.
    let env = refusal_env(
        "repeat-apart",
        start_answer(&[(1, 0, 8), (2, 8, 8), (1, 16, 4)]),
    );
    assert_refused(&env, "the answer gave two upload URLs for chunk 1", 1).await;
    assert!(env.storage().is_empty());
}

#[tokio::test]
async fn one_url_given_for_two_chunks_is_refused() {
    let env = refusal_env(
        "same-url",
        answer_with(|urls| {
            let first = urls[0]["url"].clone();
            urls[1]["url"] = first.clone();
            urls[2]["url"] = first;
        }),
    );
    assert_refused(
        &env,
        "the answer gave one upload URL for both chunk 1 and chunk 2",
        1,
    )
    .await;
    assert!(env.storage().is_empty());
}

// ---- item 5: no abort after a completion whose outcome is unknown

#[tokio::test]
async fn a_completion_that_may_have_been_applied_is_not_aborted() {
    for update in [false, true] {
        for dropped in [false, true] {
            // The first route for the completion answers.
            let failing = |env: &Env| {
                if dropped {
                    env.transport.route_error(
                        Method::Post,
                        OP_9_DONE,
                        TransportError::Connect("connection reset".to_owned()),
                    );
                } else {
                    env.transport.route_json(
                        Method::Post,
                        OP_9_DONE,
                        500,
                        json!({"message": "internal"}),
                    );
                }
            };
            let (env, state) = if update {
                update_env("unknown-done-update", &failing)
            } else {
                create_env("unknown-done-create", &failing)
            };

            let applied = run_either(&env, state, update).await;

            let logo = result(&applied, "assets.logo");
            assert_eq!(logo.outcome, Outcome::Failed, "{update} {dropped}");
            assert_eq!(env.of(Method::Post, OP_9_DONE).len(), 1);
            // No abort, to an upload that may be complete.
            assert!(
                env.of(Method::Delete, OP_9_ABORT).is_empty(),
                "{update} {dropped}: {:?}",
                env.sequence()
            );
            if update {
                // State is as it was: the next plan offers the file again.
                let file = applied
                    .state
                    .resource("assets.logo")
                    .unwrap()
                    .files
                    .get("file")
                    .unwrap()
                    .clone();
                assert_eq!(file.remote_id, "1");
                assert_eq!(file.sha256, sha(b"old bytes"));
            } else {
                // A create stays pending, as the ordinary create does after an answer it cannot trust.
                assert!(applied.state.resource("assets.logo").is_none());
                assert!(applied.state.is_pending("assets.logo"), "{dropped}");
            }
        }
    }
}

#[tokio::test]
async fn a_completion_roblox_refuses_with_a_404_is_still_aborted() {
    for update in [false, true] {
        let refusing = |env: &Env| {
            env.transport.route_json(
                Method::Post,
                OP_9_DONE,
                404,
                json!({"message": "no such upload"}),
            );
        };
        let (env, state) = if update {
            update_env("refused-done-update", &refusing)
        } else {
            create_env("refused-done-create", &refusing)
        };
        let applied = run_either(&env, state, update).await;
        assert_eq!(
            result(&applied, "assets.logo").outcome,
            Outcome::Failed,
            "{update}"
        );
        assert_eq!(env.of(Method::Delete, OP_9_ABORT).len(), 1, "{update}");
    }
}

// ---- item 6: the plan's hash does not hold the file in memory

/// A file of `size` bytes: byte `i` is `i % 251`.
fn patterned(size: usize) -> Vec<u8> {
    (0..size)
        .map(|i| u8::try_from(i % 251).unwrap_or(0))
        .collect()
}

#[test]
fn the_hash_of_a_file_is_the_same_whatever_the_block_it_is_read_in() {
    let dir = dir("hash");
    let block = 1_usize << 20;
    // Hashes taken with another SHA-256 (Python's hashlib).
    for (size, expected) in [
        (
            0,
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
        ),
        (
            block,
            "631b84027d6b9e52b539c4e8373622d23032dfadc64d60af87339c9037e4f769",
        ),
        (
            block + 5,
            "b5c324a19845fd0e5fd3bb9471d9ced2215154672c50aca851fc0ca780f761da",
        ),
        (
            3 * block + 1,
            "fc66cb381d8de4396b685896bfef3b1811ca920b052873bea5227a354fd64f37",
        ),
    ] {
        let path = dir.join(format!("f{size}.bin"));
        std::fs::write(&path, patterned(size)).unwrap();
        assert_eq!(crate::plan::file_sha256(&path).unwrap(), expected, "{size}");
    }
    // The same error as before for a file that is not there.
    let error = crate::plan::file_sha256(&dir.join("missing.bin")).unwrap_err();
    assert!(error.to_string().contains("missing.bin"), "{error}");
}
