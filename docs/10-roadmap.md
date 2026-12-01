# Roadmap

Milestones are in build order. Each one ends with something that can be run. The order is **Proposed**.

Two rules shape the order:

- **Reads ship before writes.** Each resource gets `import` and `plan` first, and `apply` only after its reads are verified. This is requirement 6 applied to the schedule.
- **The watcher ships early.** It depends only on the spec crate, and every week without it is a week of unnoticed drift.

## M0: Scaffold

Tasks:

- Turn the existing `rollout` package into a Cargo workspace with the crates from [02-architecture.md](02-architecture.md).
- Add `.env` and `.rollout/` to `.gitignore`.
- CI: format, Clippy with `unwrap`, `expect` and `panic` denied outside tests, and tests on Windows, macOS and Linux.
- `spec/openapi.json` and `spec/pin.json` committed, with the CC-BY-4.0 attribution.

Done when: `cargo test` passes on all three systems and the CI checks are required on the main branch.

## M1: Spec and generic client

Tasks:

- `rollout-spec`: load the document, index operations, synthesize operation IDs, merge the endpoints listed on two hosts.
- `rollout-client`: call an operation with an API key or no credentials. Parameter placement, JSON bodies, retries on reads, rate-limit buckets.
- Forgiving decode and structured warnings.
- `rollout api list`, `describe` and `call`.

Done when:

- `rollout api list` prints 958 operations for the pinned spec.
- `rollout api call "GET apis/cloud/v2/universes/{universeId}" -p universeId=<id>` returns a real experience.
- The forgiveness tests pass for at least three recorded responses.

## M2: Spec watcher

Tasks:

- `cargo xtask spec-diff`, with the report from [08-spec-watcher.md](08-spec-watcher.md). Classification is limited to added, removed and changed operations until resource definitions exist.
- The hourly workflow, issue creation with de-duplication, and the pin-bump pull request.

Done when:

- Running the diff on two historical versions of the document produces a correct report, checked by hand.
- Moving the pin back one commit makes the workflow open exactly one issue, and a second run updates that issue instead of opening another.

## M3: State

Tasks:

- Spike: confirm how Cloud v2 expects the etag on update, and that creating an existing entry fails. Fall back to the v1 parameters if not.
- `rollout-state` with the data store backend and the local file backend.
- The lock, with expiry and takeover.
- `rollout state show`, `history`, `rollback` and `unlock`.

Done when:

- Two simultaneous saves result in one success and one clear conflict error.
- A second `apply` started during a first one is refused, and succeeds after the lock expires.
- `rollout state history` lists real revisions.

## M4: Read-only resources

Tasks:

- `rollout-resources`: the definition format, property extraction, pagination, read grades.
- Definitions for the five core resources, reads only: experience and place through Cloud v2, game pass, developer product, badge.
- `rollout import`: values into the project file, files onto disk, bindings into state.
- `rollout plan`: compare the project with live values.
- Contract tests for every definition.

Done when:

- `rollout import` on a real experience produces a project file, and `rollout plan` on that fresh project reports no changes.
- Editing one value in the file makes `plan` report exactly that change.
- Damaging a recorded response makes exactly one property unknown, and `plan` skips it with a warning.

## M5: Writes for the core resources

Tasks:

- Create and update for the five core resources.
- File properties: hashing, upload, and the identity binding in state.
- Dependency ordering, partial failure, and state saved after each write.
- The purchase guard and `--allow-purchases`.
- Removal behaviour for resources Roblox cannot delete.
- `rollout apply` and `rollout outputs`.

Done when:

- A round trip in the sandbox passes for every property marked ✅ for write on the five resources, and each of those marks moves to `verified`.
- `apply` followed by `plan` reports no changes.
- Changing an icon on the Roblox website is reported as drift on the next `plan`.
- A badge create past the free quota is skipped without `--allow-purchases`.

## M6: Cookie auth and the legacy settings

Tasks:

- Cookie transport and the CSRF retry.
- Auth selection: prefer the key, send the cookie only where required, fail early.
- Legacy experience and place configuration: genre, avatar settings, paid access, server fill and the other 🍪 rows.
- Cookie reporting in `plan` and `doctor`, and the `auth: key-only` project setting.

Done when:

- Every 🍪 row for experience and place is `verified`, or corrected to ✅ or ❌.
- A project with `auth: key-only` and a cookie-only property fails at plan time and names the property.
- A debug log of a full run contains neither the key nor the cookie.

## M7: Patching in projects

Tasks:

- Overlay loading in every layer, with the header and the two targets.
- `rollout patch new`, which writes an overlay from a warning.
- `rollout patch check` and the stale-patch report in `doctor`.
- A field rollout does not know is added as a property in a project patch. This replaces pass-through fields under `extra`, which are dropped; see [05-resources.md](05-resources.md).
- Documentation: a worked example of fixing a renamed field in a project.

Done when:

- Given a recorded response with a renamed field, `rollout patch new` produces an overlay that makes `plan` clean again, with no rebuild.
- An overlay that adds an undocumented operation is labelled as undocumented in the plan output.
- Removing the damage makes `patch check` report the overlay as stale.

## M8: The rest of the coverage table

Tasks, roughly in this order:

1. Place publishing and `rollout publish`.
2. Icon, thumbnails, alt text and thumbnail order.
3. Assets: upload, versions, archive, permissions.
4. Localization.
5. Secrets, notification strings, configs.
6. Matchmaking, game events, user restrictions, data store seeding.
7. `cargo xtask coverage`, the generated README table, and the CI check that keeps it current.
8. Full classification in the spec watcher, now that definitions exist.

Done when: every row in the README table has a resource definition or an entry in `resources/unsupported.yml`, and the table is generated.

## M9: Hardening and release

Tasks:

- The nightly live test job and `live-desync` issues.
- The optional AI drafting job for the watcher.
- Release builds, including Linux aarch64, and installation through the Roblox toolchain managers.
- User documentation: getting started, authentication, continuous deployment, migrating from Mantle.

Done when: a new user can install rollout, import an existing experience and run a clean `plan` by following the documentation alone.

## What is deliberately late

- **Cookie support** comes after the API key path works end to end, because the STABLE endpoints are all on the key path.
- **The generated coverage table** waits until the definition format has settled.
- **The AI drafting job** waits until there are definitions and contract tests for it to work against.
