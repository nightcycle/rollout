# The spec and overlays

## What Roblox publishes

Roblox's Open Cloud reference site is rendered from JSON files in [`Roblox/creator-docs`](https://github.com/Roblox/creator-docs/tree/main/content/en-us/reference/cloud). One of them, `openapi.json`, is the full document. As read on 2026-11-30:

| Fact | Value |
|---|---|
| Format | OpenAPI 3.0.4, 4.4 MB |
| Paths and operations | 882 paths, 1,029 operations |
| Distinct operations | 958, once the 71 endpoints listed on two hosts are merged |
| Schemas | 1,629 |
| Operations that accept an API key | 468 |
| Cookie-only operations | 488 |
| Operations with no auth | 73 |
| Operations with an `operationId` | 270 of 1,029 |
| Stability labels | 62 STABLE, 169 BETA, 459 EXPERIMENTAL, 339 unlabelled |
| Change rate | 15 commits to the reference folder between 2026-10-22 and 2026-11-25 |

The document also carries Roblox's own extensions on each operation: `x-roblox-stability`, `x-roblox-scopes`, `x-roblox-rate-limits`, `x-roblox-deprecated` and `x-roblox-recommended-alternatives`.

Three properties of the document shape the design:

- **It is generated from Roblox's internal sources.** Roblox does not accept pull requests on it, so errors cannot be fixed upstream.
- **It can disagree with the live API.** Several reads it labels cookie-only answered without credentials. Some read responses omit fields that Mantle read successfully.
- **It never says which read belongs to which write.** A path match pairs only 136 of 456 distinct writes with a read. The rest need a hand-written mapping; see [05-resources.md](05-resources.md).

## Pinning

**Proposed.**

- The [rbx-web library](https://github.com/nightcycle/rbx-web-cli) holds a snapshot and a pin file with the upstream commit and the date, in `crates/rbx-web/spec/`. rollout pins the document by pinning a release of the library.
- The binary embeds that snapshot, so it works offline.
- A project can pin its own copy with `rollout spec pull`, which writes `.rollout/spec/openapi.json` and a lock entry. A project-pinned spec replaces the embedded one.
- `rollout spec status` prints the pinned commit, the newest upstream commit, and how many operations differ.

The upstream repository is licensed CC-BY-4.0. Shipping the snapshot needs an attribution line in the repository and in the binary's `--version` output.

## Operation identity

Only 270 operations have an `operationId`, so rollout cannot rely on it.

**Proposed:** every operation gets a synthesized ID from its method, service and path, for example `GET apis/cloud/v2/universes/{universeId}`. Where Roblox supplies an `operationId` (here, `Cloud_GetUniverse`), it is accepted as an alias.

The same legacy endpoint often appears twice: once on `apis.roblox.com/legacy-<service>/...` with API key auth, and once on `<service>.roblox.com/...` with cookie auth. rollout treats these as one operation with two transports and prefers the API key transport.

## Overlays

An overlay is a patch file. It is how a project fixes an endpoint without a new release (requirement 2), and how rollout itself corrects the document.

### Layer order

Later layers win.

1. The embedded snapshot.
2. The project's pinned spec, if there is one.
3. The built-in overlays: corrections for known document errors. They are in the rbx-web library, in `crates/rbx-web/overlays/`.
4. The project's overlays, in `patches/*.yml`.

### Format

An overlay is a YAML file with a header and up to three sections. [The library's page on patch files](https://github.com/nightcycle/rbx-web-cli/blob/main/crates/rbx-web/overlays/README.md) has the rules for the first two. A project's file differs from the ones there in three things, which `rollout-web` sets: it starts with `rollout-patch`, a new operation carries `x-rollout-source`, and it can have a `resources` section.

```yaml
rollout-patch:
  reason: Roblox renamed `enabled` to `isEnabled` in the badge read response.
  verified: 2026-12-01
  issue: https://github.com/nightcycle/rollout/issues/123

operations:                 # patch an operation by ID
  "GET badges/v1/badges/{badgeId}":
    security: []

spec:                       # a raw merge patch for the whole document
  components:
    schemas:
      Example: { type: object }

resources:                  # merge patches for resource definitions, by kind
  badge:
    properties:
      enabled:
        read: main:/isEnabled
```

- Every section is a JSON Merge Patch (RFC 7386) written as YAML. A `null` removes a key. A list replaces the list it lands on.
- `operations` finds the operation by ID, so the author does not need to know where it sits in the document. Adding ` @ host` after the ID patches only the transport on that host.
- An operation that exists only because of an overlay must carry `x-rollout-source: undocumented`, or the overlay is rejected.
- A `resources` patch is usually the smaller fix: it points a property at a different field without touching the spec.

Merge Patch was chosen over the OpenAPI Overlay Specification because it needs no JSONPath engine and reads like the thing it patches. Its one limit is that it cannot edit a single array element.

### Things an overlay can do

- Correct a field name, type or auth label.
- Add a field Roblox returns but does not document.
- Add an operation that is not in the document at all. Such an operation must carry `x-rollout-source: undocumented`, and everything that depends on it is labelled as undocumented in the plan output and the docs.
- Point a property at a different operation.

### Stale patches

A patch that no longer changes anything means upstream has caught up. `rollout patch check` lists every overlay as active or stale and exits 1 if any is stale, so the stale ones can be deleted. The library's own checks do the same for the built-in ones.

### Source ranking

When a value could come from more than one place, prefer them in this order:

1. A documented operation.
2. An undocumented JSON endpoint, added by overlay.
3. An HTML page. Read-only, last resort, and never used to decide a write.

No current gap needs the third option.
