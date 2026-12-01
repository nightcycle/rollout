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

- The repository holds a snapshot at `spec/openapi.json` and a pin file at `spec/pin.json` with the upstream commit and the date.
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
3. Overlays that ship with rollout: corrections for known document errors.
4. The project's overlays, in `patches/*.yml`.

### Format

**Proposed:** JSON Merge Patch (RFC 7386) written as YAML. The file is deep-merged onto its target. A `null` removes a key. An array replaces the array it lands on.

This was chosen over the OpenAPI Overlay Specification because it needs no JSONPath engine and reads like the thing it patches. Its one limit is that it cannot edit a single array element.

Every overlay starts with a header:

```yaml
# patches/badge-enabled-rename.yml
rollout-patch:
  reason: Roblox renamed `enabled` to `isEnabled` in the badge read response.
  issue: https://github.com/<owner>/rollout/issues/123
  target: spec            # or: resources
spec:
  paths:
    /v1/badges/{badgeId}:
      get:
        responses:
          "200":
            content:
              application/json:
                schema:
                  properties:
                    isEnabled: { type: boolean }
```

An overlay with `target: resources` patches a resource definition instead, for example to point a property at a different field. That is usually the smaller fix.

### Things an overlay can do

- Correct a field name, type or auth label.
- Add a field Roblox returns but does not document.
- Add an operation that is not in the document at all. Such an operation must carry `x-rollout-source: undocumented`, and everything that depends on it is labelled as undocumented in the plan output and the docs.
- Point a property at a different operation.

### Stale patches

A patch that no longer changes anything means upstream has caught up. `rollout doctor` lists those patches so they can be deleted. The spec watcher does the same for the overlays that ship with rollout.

### Source ranking

When a value could come from more than one place, prefer them in this order:

1. A documented operation.
2. An undocumented JSON endpoint, added by overlay.
3. An HTML page. Read-only, last resort, and never used to decide a write.

No current gap needs the third option.
