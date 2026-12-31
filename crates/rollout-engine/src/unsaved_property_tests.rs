//! The fifteenth reading's minor finding, through the engine: a call that a definition marks
//! `even-if-unsaved` is sent to a new item whose ID the run could not save, before the run stops, and
//! a `$property.<name>` in it must take the project's value, as `docs/13` says it does for an item the
//! run has just created ("A property's value in a parameter"). It was read afresh from Roblox's list
//! instead, which may not show the new item yet, or show it somewhere else.
//!
//! The definition is written inline over the pinned spec's per-language thumbnail calls, with the
//! alt-text call marked; no built-in kind is used. Every client is over a `RoutedTransport` with a
//! `FakeClock` and every store is a memory store or a wrapper of one: nothing here can open a
//! connection.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use rbx_web::http::testing::RoutedTransport;
use rbx_web::http::{Body, HttpRequest, Method};
use rollout_resources::Definition;
use rollout_state::{LockRecord, MemoryStore, Revision, State, StateStore, StoreError, Versioned};
use serde_json::{Map, Value, json};

use crate::apply::{ApplyInput, ApplyOptions, apply};
use crate::testing::{RoutedClient, routed_client};

const SOURCE: &str = "source-language/games/100";
const IMAGES: &str = "game-thumbnails/games/100/images";
const UPLOAD_ES: &str = "game-thumbnails/games/100/language-codes/es/image";
const ALT_ES: &str = "game-thumbnails/games/100/language-codes/es/alt-text";
const ALT_FR: &str = "game-thumbnails/games/100/language-codes/fr/alt-text";

/// Thumbnails of the experience's other languages, with the alt-text call marked `even-if-unsaved`:
/// the language is in its path, taken from the property.
const MEDIA: &str = "kind: media
section: medias
parent: experience
label:
  from: item:/mediaAssetAltText
list:
  op: GET gameinternationalization/v1/game-thumbnails/games/{gameId}/images
  params: { gameId: $experience.id }
  groups: /data
  items: /mediaAssets
  keep: { language: /languageCode }
  id: /mediaAssetId
  except: { /language: $context.language }
read:
  language:
    op: GET gameinternationalization/v1/source-language/games/{gameId}
    params: { gameId: $experience.id }
context:
  language: language:/languageCode
create:
  op: POST gameinternationalization/v1/game-thumbnails/games/{gameId}/language-codes/{languageCode}/image
  params: { gameId: $experience.id, languageCode: $property.language }
  body: multipart
  id: /mediaAssetId
update:
  alt:
    op: POST gameinternationalization/v1/game-thumbnails/games/{gameId}/language-codes/{languageCode}/alt-text
    params: { gameId: $experience.id, languageCode: $property.language }
    body: json
    even-if-unsaved: true
    fixed: { /thumbnailId: { value: $id, type: integer } }
remove:
  op: DELETE gameinternationalization/v1/game-thumbnails/games/{gameId}/language-codes/{languageCode}/images/{imageId}
  params: { gameId: $experience.id, languageCode: $property.language, imageId: $id }
  body: none
properties:
  language:
    type: string
    read: item:/language
    recreate: true
  image:
    type: file
    read: item:/mediaAssetId
    extension: png
    write: create:/Files
    recreate: true
  altText:
    type: string
    read: item:/mediaAssetAltText
    write: alt:/altText
    default: \"\"
";

fn media() -> [Definition; 1] {
    [Definition::from_yaml_str(MEDIA).unwrap()]
}

/// A directory of its own for each call: tests run in parallel.
fn dir(name: &str) -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let unique = format!(
        "{name}-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    );
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/w-engine-unsaved-property-tests")
        .join(unique);
    // A process ID comes round again, so clear whatever an earlier run left here.
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A memory store that refuses every save after the first `allowed` as a data store that answered
/// 503 does: the outcome of the save is not known.
struct RefusingStore {
    inner: MemoryStore,
    allowed: usize,
    saves: AtomicUsize,
}

impl RefusingStore {
    fn new(allowed: usize) -> Self {
        Self {
            inner: MemoryStore::new(),
            allowed,
            saves: AtomicUsize::new(0),
        }
    }
}

impl StateStore for RefusingStore {
    async fn read(&self) -> Result<Option<Versioned<State>>, StoreError> {
        self.inner.read().await
    }
    async fn write(&self, state: &State, expected: Option<&str>) -> Result<String, StoreError> {
        let nth = self.saves.fetch_add(1, Ordering::SeqCst) + 1;
        if nth > self.allowed {
            return Err(StoreError::SaveUnknown {
                reason: "PATCH state: HTTP 503: service unavailable".to_owned(),
                another_state_stored: false,
            });
        }
        self.inner.write(state, expected).await
    }
    async fn read_lock(&self) -> Result<Option<LockRecord>, StoreError> {
        self.inner.read_lock().await
    }
    async fn create_lock(&self, lock: &LockRecord) -> Result<bool, StoreError> {
        self.inner.create_lock(lock).await
    }
    async fn replace_lock(
        &self,
        lock: &LockRecord,
        expected: &LockRecord,
    ) -> Result<bool, StoreError> {
        self.inner.replace_lock(lock, expected).await
    }
    async fn remove_lock(&self, expected: &LockRecord) -> Result<bool, StoreError> {
        self.inner.remove_lock(expected).await
    }
    async fn delete_lock(&self) -> Result<(), StoreError> {
        self.inner.delete_lock().await
    }
    async fn history(&self) -> Result<Vec<Revision>, StoreError> {
        self.inner.history().await
    }
    async fn read_version(&self, version: &str) -> Result<Option<State>, StoreError> {
        self.inner.read_version(version).await
    }
}

struct Env {
    client: RoutedClient,
    transport: RoutedTransport,
    dir: PathBuf,
}

impl Env {
    fn new(name: &str) -> Self {
        let (client, transport) = routed_client();
        let env = Self {
            client,
            transport,
            dir: dir(name),
        };
        std::fs::write(env.dir.join("hero.png"), b"PNG").unwrap();
        env.transport
            .route_json(Method::Get, SOURCE, 200, json!({"languageCode": "en"}));
        env
    }

    fn writes(&self) -> Vec<HttpRequest> {
        self.transport
            .requests()
            .into_iter()
            .filter(|r| r.method != Method::Get)
            .collect()
    }

    fn lines(&self) -> Vec<String> {
        self.writes()
            .iter()
            .map(|r| format!("{} {}", r.method, r.url))
            .collect()
    }
}

fn asset(id: &str, alt: &str) -> Value {
    json!({"mediaAssetId": id, "mediaAssetAltText": alt, "state": "Approved", "mediaAssetUrl": format!("https://t0.rbxcdn.com/{id}")})
}

fn listed(groups: Vec<(&str, Vec<Value>)>) -> Value {
    json!({"data": groups.into_iter().map(|(language, assets)| json!({"languageCode": language, "mediaAssets": assets})).collect::<Vec<_>>()})
}

fn json_body(request: &HttpRequest) -> &Value {
    match request.body.as_ref().unwrap() {
        Body::Json(body) => body,
        other => panic!("expected a JSON body, found {other:?}"),
    }
}

/// What a run that created `medias.hero` (in Spanish, with its alt text) and could not save the new
/// ID came to: the error it stopped with, and the requests that were not GETs.
struct Ran {
    error: String,
    writes: Vec<String>,
    alt_body: Option<Value>,
}

async fn apply_that_cannot_save_the_new_id(env: &Env) -> Ran {
    let definitions = media();
    let project =
        json!({"medias": {"hero": {"language": "es", "image": "hero.png", "altText": "Puerto"}}});
    let sections: Map<String, Value> = project.as_object().cloned().unwrap();
    // The first save records the create as started; the second is the new ID's, and is refused.
    let store = RefusingStore::new(1);
    let mut state = State::new();
    let result = apply(
        &env.client,
        &ApplyInput {
            definitions: &definitions,
            sections: &sections,
            universe: "100",
            project_dir: &env.dir,
            other_tables: &[],
            unknown_tables: &[],
            options: ApplyOptions {
                allow_purchases: false,
                allow_spending: false,
                publish: false,
                written_by: "test",
                written_at: "2026-12-02T15:00:00Z",
                lock_owner: "me",
                now: 1_000,
                lock_seconds: 600,
            },
        },
        &mut state,
        &mut None,
        &store,
    )
    .await;
    let error = match result {
        Err(error) => error.to_string(),
        Ok(report) => panic!("the run was not stopped by an error: {report:?}"),
    };
    let writes = env.writes();
    let alt_body = writes
        .iter()
        .find(|r| r.url.contains("alt-text"))
        .map(|r| json_body(r).clone());
    Ran {
        error,
        writes: env.lines(),
        alt_body,
    }
}

/// A run that created a thumbnail in Spanish and could not save its ID still sends the alt text, to
/// the language the project set, which is the one the thumbnail was created in: the item is new, and
/// Roblox's list may not show it yet.
#[tokio::test]
async fn the_marked_call_names_the_language_the_project_set_when_the_list_does_not_show_the_new_item()
 {
    let env = Env::new("list-lacks-the-item");
    env.transport
        .route_json(Method::Post, UPLOAD_ES, 200, json!({"mediaAssetId": "555"}));
    env.transport
        .route_json(Method::Post, ALT_ES, 200, json!("ok"));
    // The list does not have the new thumbnail yet.
    env.transport.route_json(
        Method::Get,
        IMAGES,
        200,
        listed(vec![("en", vec![asset("100", "Harbor")])]),
    );
    let ran = apply_that_cannot_save_the_new_id(&env).await;
    assert_eq!(
        ran.writes.len(),
        2,
        "the upload and the alt text were to be sent: {:?} (the run said: {})",
        ran.writes,
        ran.error
    );
    assert!(ran.writes[0].ends_with(UPLOAD_ES), "{:?}", ran.writes);
    assert!(ran.writes[1].ends_with(ALT_ES), "{:?}", ran.writes);
    assert_eq!(
        ran.alt_body,
        Some(json!({"thumbnailId": 555, "altText": "Puerto"}))
    );
    // The run stops as it did, and says what it sent.
    assert!(
        ran.error.contains("could not save the state"),
        "{}",
        ran.error
    );
    assert!(
        ran.error
            .contains("apply sent what the definition says cannot wait for the save of medias.hero (ID 555): altText Puerto"),
        "{}",
        ran.error
    );
    assert!(env.transport.unmatched().is_empty());
}

/// The same when the list shows the new item in another language: the call goes where the project
/// said the thumbnail was made, not where the list says it is.
#[tokio::test]
async fn the_marked_call_does_not_take_the_language_from_a_list_that_shows_the_item_elsewhere() {
    let env = Env::new("list-shows-it-elsewhere");
    env.transport
        .route_json(Method::Post, UPLOAD_ES, 200, json!({"mediaAssetId": "555"}));
    env.transport
        .route_json(Method::Post, ALT_ES, 200, json!("ok"));
    env.transport
        .route_json(Method::Post, ALT_FR, 200, json!("ok"));
    env.transport.route_json(
        Method::Get,
        IMAGES,
        200,
        listed(vec![
            ("en", vec![asset("100", "Harbor")]),
            ("fr", vec![asset("555", "Port")]),
        ]),
    );
    let ran = apply_that_cannot_save_the_new_id(&env).await;
    assert_eq!(ran.writes.len(), 2, "{:?}: {}", ran.writes, ran.error);
    assert!(ran.writes[1].ends_with(ALT_ES), "{:?}", ran.writes);
    assert!(
        !ran.writes.iter().any(|line| line.contains("/fr/")),
        "{:?}",
        ran.writes
    );
}
