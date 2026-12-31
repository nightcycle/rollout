# The API client

The client is `rbx_web::client`, in the [rbx-web library](https://github.com/nightcycle/rbx-web-cli). It calls any operation in the spec. It has no knowledge of resources. Everything here is **Proposed** unless marked.

## Interface

```rust
client.call("GET apis/cloud/v2/universes/{universeId}", params, body).await
    -> Result<Response, ClientError>
```

- `params` is a JSON object. The client sorts each entry into the path, the query or a header by looking the name up in the spec.
- A path parameter whose value is exactly `.` or `..` is refused before anything is sent (`ClientError::DotSegment`, which names the parameter and the value), because a URL parser resolves such a segment and the request, with its credential, would go to another path.
- `body` is JSON, a file, or a multipart form described as JSON plus file paths.
- `Response` carries the status, the headers and the body as `serde_json::Value` or raw bytes.

The same call is exposed on the command line as `rollout api call`, which gives every operation in the document a working command on day one (requirement 4).

## Auth

| Credential | Source | Used for |
|---|---|---|
| API key | `ROLLOUT_API_KEY` | Any operation that accepts `x-api-key`. |
| Cookie | `ROBLOSECURITY` | Operations that only accept the cookie, and a read the key was refused for when the operation accepts the cookie. |
| None | | Operations with no auth requirement. |

Rules:

- **Prefer the key.** If an operation has an API key transport, use it, even when a cookie is available.
- **Never send the cookie where the key works.** The cookie goes to an operation that accepts nothing else, and to a read the key was refused for (next rule). A request carries the key or the cookie, never both.
- **A read the key is refused for is tried again.** For a GET made with automatic credentials, when the key was sent and Roblox answered 401 or 403, the client makes the call once more for each other way in the operation has, in this order: with no credential, if a transport of the operation is public; then with the cookie, if a transport accepts one, `ROBLOSECURITY` is set and the project is not `key-only`. The first that succeeds is the answer. If none does, the error is the key's, and its message says what else was tried and how it answered. Another status (404, 429, 5xx) is not tried again with another credential. A write (`POST`, `PUT`, `PATCH`, `DELETE`) is never tried again with another credential, so a write refused for a scope stays refused. An explicit override (`rollout api call --anonymous`) is never changed, and `--key-only` never sends the cookie, and `rollout doctor` turns the retry off, so that it shows the key's own answer.
- **Say so.** The result of a call records which credential answered and which was refused. The first time in a run that an operation's key is replaced, a warning is recorded, once for the operation and not once for each call: `the API key was refused for <operation> (<Roblox's message>); read with the cookie instead` (or `with no credential`). It is printed with the other warnings by `plan`, `import`, `apply` and `check`.
- **Fail early and say why.** If a plan needs a cookie and none is set, stop before any write and name the properties that need it.
- **Cookie auth needs a CSRF token.** On a 403 that carries an `x-csrf-token` header, store the token and retry once.
- **Do not trust the document's cookie labels.** Some reads labelled cookie-only work anonymously. Corrections live in rollout's overlays and are confirmed by the probes in [09-verification.md](09-verification.md).
- **Redact.** The key and the cookie never appear in logs, errors or debug dumps.

Both variables can come from a `.env` file. Whether rollout should also read the cookie from a local Roblox Studio login, as Mantle did, is **Open**; Mantle's issue #240 reports that it sometimes picked the wrong account.

## Scopes

The spec lists the scopes each operation needs in `x-roblox-scopes`. Before applying a plan, the client collects the scopes for every operation in it and prints them, so a missing scope is reported as a list to add to the key, not as a string of 403 errors.

An entry can carry `"firstPartyOAuthOnly": true`. The pin of creator-docs `1527460` sets it on 196 operations, 40 of them used by the resource definitions: 9 localization operations (8 reads and a write), 19 matchmaking, 5 notification and 6 thumbnail-personalization operations, and `POST universes/v1/{universeId}/places/{placeId}/versions`. The client ignores the flag: such a scope is still a scope of the transport, a test pins this, and a key is still asked for it. Whether an API key needs a flagged scope cannot be checked, because Open Cloud documents no way to read a key's scopes. Asking for one too many is harmless, and dropping one a key needs makes the read fail with 403. This is a Proposed, open question in `docs/11-decisions.md`: if Roblox stops offering a scope for API keys, a patch file would drop it. The same pin removed `roblox-oauth2` from `security` on the localization operations, reads and writes, so the client no longer lists OAuth 2 as a way in for them. The one flagged read the definitions used with a key, the target-language read, now takes the cookie (`overlays/target-languages-read-cookie.yml`), so doctor lists no `universe.localization` scope for a key. A scope entry whose description says it is "accepted instead of" another is still read as a requirement; `overlays/asset-scopes-are-alternatives.yml` cuts the two asset operations to their base scope.

## Rate limits and retries

- `x-roblox-rate-limits` gives a per-operation limit. The client keeps a token bucket per operation and waits instead of sending a request it expects to be refused.
- A 429 is retried after the `retry-after` delay, or with exponential backoff if there is none.
- A 5xx or a network error on a read is retried up to three times.
- A failed write is retried only if the operation is idempotent: `PUT`, `DELETE`, or a `PATCH` to a fixed path. A failed `POST` that creates something is never retried automatically, because it may have succeeded.
- A request that is sent again after a transport error or a 500, 502, 503 or 504 may have been carried out by the attempt that failed. The sender says so with the final answer (`Answer::earlier_attempt_may_have_been_carried_out`; `SendError::may_have_been_carried_out` for an error), the client passes it on (`ClientError::Http`, `ClientError::may_have_been_carried_out`), and a caller that reads a status as proof of what became of a write, such as the data store backend for a save of state, uses it. A 429 does not count.

Mantle had no retries (issue #158) and hit Roblox's throttling when creating many products (issue #126).

## Long-running operations

Some operations return an operation handle instead of a result; asset upload is the main one. The resource definition names the polling operation, and the client polls it with backoff until it finishes or a timeout passes.

## Pagination

The document uses at least two styles: `pageToken` and `nextPageToken` on Cloud v2, and `cursor` and `nextPageCursor` on legacy endpoints. The style and the field names are declared per binding in the resource definition, so a third style is a data change.

## Uploads

- Multipart forms are described in the spec. The client builds them from a JSON description plus file paths.
- The content type comes from the file extension: from the property's `content-types` where its definition gives them (the asset kind gives the table of Roblox's assets guide, so `.rbxm` and `.rbxmx` go as `model/x-rbxm`), and otherwise from rollout's own mapping.
- Place files are sent as `application/octet-stream` for `.rbxl` and `application/xml` for `.rbxlx`.

## Forgiving decode

These rules are the core of requirement 1.

1. **No response structs.** Bodies are `serde_json::Value`.
2. **Read by path.** A property is extracted with a JSON pointer from its binding. A missing path yields "unknown" plus a warning. It is not an error.
3. **Coerce the obvious.** A number where a string was expected, or the reverse, is converted. An ID is accepted as either. An enum is accepted by name or by number; several legacy endpoints use numbers.
4. **Keep what is not understood.** Fields with no binding stay in the raw value and can be printed with `--raw`.
5. **Validate, but only warn.** Requests and responses are checked against the spec's schemas. A mismatch is a warning by default and an error with `--strict`.
6. **Errors are decoded loosely too.** Roblox's error bodies vary: `message`, `title`, or an `errors` array. Take whichever is present, and fall back to the raw text.
7. **An unknown value blocks only its own property.** The engine leaves that property out of the plan and reports it.

## Warnings

Every warning carries the operation, the field path, what was expected and what arrived. At the end of a run, rollout groups them and prints one line per distinct problem with a suggested patch file. `rollout patch new` can write that file.
