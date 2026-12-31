# The spec watcher

**Decided:** when Roblox's API documentation changes, an issue is opened describing the desync.

Everything else in this file is **Proposed**.

## What it watches

The file `content/en-us/reference/cloud/openapi.json` in [`Roblox/creator-docs`](https://github.com/Roblox/creator-docs). Roblox renders its reference site from it. The folder it sits in received 15 commits between 2026-10-22 and 2026-11-25.

The prose guides under `content/en-us/cloud/` are watched too, at lower priority. They hold details the document does not, such as throttling rules for data stores.

## It has to poll

rollout cannot subscribe to pushes in a repository it does not own. The watcher is a scheduled GitHub Actions workflow in the rollout repository:

- It runs every hour, and can be started by hand.
- Each run asks the GitHub API for the newest commit that touched the file and compares it with the pin of the rbx-web release that `Cargo.lock` names.
- If they match, the run ends. That is the common case and costs one API request.

"Immediately" therefore means within about an hour. GitHub's scheduler can delay a run under load.

## When the document has changed

1. Download the pinned version and the new version.
2. Run `cargo xtask spec-diff <old> <new>`. It compares the two documents structurally, ignoring key order and whitespace.
3. Classify every change against rollout's resource definitions.
4. If the change is breaking, open or update one issue for it.

**Since rollout runs on the [rbx-web library](https://github.com/nightcycle/rbx-web-cli), there are two watchers.** The library's watcher opens the pull request that moves the snapshot and the pin. rollout's watcher opens an issue only when a change is **breaking** for rollout. It says so before a release of the library brings the change in. For any other class it opens nothing: rollout gets the change with the next library release it takes, and `cargo xtask contract` in CI checks it then.

### What the diff reports

- Operations added and removed.
- Parameters, request fields and response fields added, removed or retyped.
- Auth requirements that changed.
- Stability labels that changed.
- New deprecations, with their dates and recommended alternatives.
- Scopes and rate limits that changed.

Description-only edits are counted but not listed.

### Classification

| Class | Meaning | Result |
|---|---|---|
| **Breaking** | An operation or field that a resource definition binds to was removed, renamed or retyped. | Issue labelled `spec-desync` and `breaking`. |
| **Deprecation** | A bound operation gained a deprecation date. | Issue labelled `spec-desync` and `deprecation`, with the date in the title. |
| **Opportunity** | A new operation or field on a resource rollout covers, or a new resource. A cookie-only property gained an API key path. | Nothing here; the library's watcher opens an issue and the pin-bump pull request. |
| **Stale patch** | One of rollout's own overlays no longer changes anything. | Listed in the issue as a patch to delete. |
| **Unrelated** | A change to an operation no resource uses. | Nothing here; the library's watcher moves the pin. |

### The issue

One issue per upstream change, found again by a hidden marker holding the new commit hash, so a re-run updates it instead of opening a second one.

```
Title: Spec desync: 3 breaking, 12 new (creator-docs 47ec857 → a1b2c3d)

Upstream: <compare link>

## Breaking (3)
- badge.enabled: `enabled` removed from `GET badges/v1/badges/{badgeId}`.
  Bound by: resources/badge.yml → properties.enabled.read
  Likely rename: `isEnabled` (new boolean field in the same response)

## Deprecations (1)
…
## New on covered resources (12)
…
## Stale patches (1)
…
## Everything else
41 operations changed that no resource uses.
```

The "likely rename" hint is a simple heuristic: a field removed and a field of the same type added in the same response.

## AI drafting

**Decided on 2026-12-07: not built** (decision 34 in [11-decisions.md](11-decisions.md)). The owner dropped it.

It was proposed as an optional second job: after a breaking or opportunity issue was opened, an AI coding agent would have drafted the fix, an edit to a resource definition or a new overlay, as a draft pull request linked to the issue. It would have spent money on each run and needed a model API key as a repository secret.

The watcher stops at the issue. A person writes the fix; [the guide](guide/when-roblox-changes.md) says how.

## The other desync: the document against reality

The document can be wrong, so watching it is not enough. A second scheduled job runs the live probes described in [09-verification.md](09-verification.md) against a sandbox experience every night. A probe that starts failing opens an issue labelled `live-desync`. This job targets the failure that prompted rollout: Roblox changing a response's format and Mantle breaking on it.

## For projects

A project can check its own pin with `rollout spec status`. Nothing else is needed: an out-of-date pin is safe, because the forgiving client handles a changed response and reports it.

## Failure handling

- A failed download or diff fails the workflow run, and the next run tries again.
- A diff so large that classification is unreliable, for example a restructured document, opens a single `breaking` issue that says so.
