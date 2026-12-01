# Status

Last updated: 2026-12-01

## Progress

**Overall: about 50%.**

Each milestone's weight is its share of the estimated work, taken from the token estimate in `docs/12-build-agents.md`. That estimate has not been tested against a finished milestone, so treat the overall figure as rough. Overall is the sum of weight × done.

| Milestone | Weight | Done | What "done" rests on |
|---|---|---|---|
| M0 Scaffold | 1% | 100% | Workspace, lints, pinned spec, CI file, `.env.example`. |
| M1 Spec and generic client | 9% | 100% | Five crates built and reviewed. The live check passed through the real binary. The forgiveness suite covers three response shapes. |
| M2 Spec watcher | 5% | 85% | The diff, the report and pin commands, the hourly workflow, and classification by what rollout uses are committed. The workflow has never run: it needs the repository pushed, with the workflow on the default branch. |
| M3 State | 5% | 75% | The format, storage trait, lock logic, two local backends, the data store backend, and `rollout state show`, `history` and `unlock` are committed. The data store backend is written from the documentation and is not used yet. Left: the live check of conditional writes, switching the binary to it, and `state rollback`. |
| M4 Read-only resources | 15% | 100% | Definitions, reader, `plan` and `import`, in the engine and the binary. Live on the sandbox: import, then a plan with no changes. |
| M5 Writes for the core resources | 15% | 55% | The write model, multipart bodies, write keys for all five definitions, and `apply` in the engine are committed and pass offline, with every write test over a fake transport. The contract check finds every written field in the pinned spec. **No write has been made against Roblox.** Left: `rollout apply` and `rollout outputs` (in progress), then the sandbox round trips this milestone's definition of done rests on. |
| M6 Cookie auth and legacy settings | 8% | 70% | Cookie auth, the cookie-only settings as reads, `auth: key-only`, skipping with a reason, and `rollout doctor` are done and checked live. The cookie-only settings have write keys, checked against the spec only. Left: the live check of those writes. |
| M7 Patching in projects | 5% | 70% | Overlays for the spec and for definitions, two built-in ones, and `rollout patch check` are done. Left: `rollout patch new`, and pass-through fields. |
| M8 The rest of the coverage table | 28% | 0% | |
| M9 Hardening and release | 9% | 0% | |

Work in progress counts as zero until the director has reviewed and committed it.

## Done

- Build plan (`docs/01` to `docs/13`), the README coverage table, and shared agent instructions in `AGENTS.md`.
- **M0.** Cargo workspace, lint rules, pinned spec with its checksum and attribution, CI file, `.env.example`.
- **M1.** `rollout-spec`, `rollout-lenient`, `rollout-http`, `rollout-client` and the `rollout` binary with `api list`, `api describe` and `api call`. Live check passed.
- **M2, so far.** `rollout_spec::diff`; `cargo xtask spec-diff`, `spec-report`, `spec-pin` and `contract`; `.github/workflows/spec-watch.yml`. A change is breaking only when it touches something a definition uses.
- **M3, so far.** `rollout-state`: the format, `StateStore`, the lock functions, and memory, file and data store backends. The binary uses the file backend.
- **M4.** `rollout-resources`; the five files under `resources/`; `rollout-engine` with `project`, `reader`, `plan` and `import`; `rollout plan` and `rollout import`. Live on the sandbox: import, then a plan with no changes.
- **M6, so far.** The cookie-only settings of the experience and the place, as reads. `auth: key-only`. The `doctor` module of `rollout-engine`.
- **M7, so far.** `rollout-overlay`; `overlays/public-reads.yml` and `overlays/place-list-items.yml`; `resources` patches applied to definitions; `rollout patch check`.
- **M5, so far, all offline.** The write format (`docs/13`, "Writes"). In `rollout-resources`: typed write keys, contract rules for them, `plan_create`, `plan_update` and `written_together`. Multipart form bodies in `rollout-client`. Write keys in the five definitions. In `rollout-engine`: `apply` and `apply_plan`.
- **M3 and M6 additions.** `rollout state show`, `history`, `unlock`. `rollout doctor`.

The live results are in `docs/09-verification.md`.

## In progress

| Work | Implementer | Milestone |
|---|---|---|
| `rollout apply` and `rollout outputs` in the binary | Codex | M5 |

## Next

1. Review and commit the two commands.
2. With the owner's go-ahead, the sandbox round trips, in this order: conditional writes to the state data store; one experience setting through the key and one through the cookie; a place setting; then a pass, a product and a badge, each created, updated and removed. Record each in `docs/09-verification.md`, and fix what the live API contradicts.
3. Switch the binary's state to the data store, and add `state rollback`.
4. Without waiting for the go-ahead: start M8 with read-only definitions for the next resources (secrets, notification strings, the experience icon), each checked live by reading.
5. `rollout patch new`, and pass-through fields (M7).

## Waiting on the project owner

| Question | Blocks | Where |
|---|---|---|
| May the director write to the sandbox experience? | The live check of state, then every write check in M5 | `AGENTS.md` says to ask first |
| Push `dev`, or merge it to `main`? | CI has never run, and the watcher cannot run until its workflow is on the default branch | |
| Add the `universe.localization:read` scope to the API key | Checking the localization reads | "Live check through the binary" in `docs/09-verification.md` |
| May Antigravity run with `--dangerously-skip-permissions`? | Nothing; it only affects how much the director re-runs | "Known problems" below |
| Does an identity-only read count as seamless? | M5. Built to the recommendation meanwhile: icons upload in `apply`; a place file is published only with `--publish`. | `docs/11-decisions.md`, open question 1 |
| What happens to a removed pass, product or badge? | M5. Built to the recommendation meanwhile: a pass or product is taken off sale, a badge is disabled, and each is dropped from state. One line per definition changes it. | open question 5 |
| Where does the cookie come from? | M6 | open question 4 |

The project file is YAML, as recommended, unless the owner says otherwise.

The API key, the cookie and a sandbox experience are in `.env` as of 2026-12-01, and both credentials passed read-only checks.

## Where the work is

- Commits go to the `dev` branch. Nothing has been pushed, so CI has not run.
- Each implementer builds into its own `target/w-<name>` directory. A full workspace check uses the default `target/`.

## Known problems

- **Antigravity cannot run commands in one-shot mode.** `agy -p` denies every shell command, and a `command(cargo)` allow rule passed with `--settings` did not change that. It still writes code and tests, so the director runs them and feeds back failures. Its last three pieces compiled first time; two had one wrong test each, which the director fixed. `--dangerously-skip-permissions` would lift the limit; it has not been used, and needs the project owner's say-so.
- **Responses with no schema in the spec.** Asset delivery and the three thumbnail endpoints have no response schema, so the contract test cannot check the pointers the definitions use on them. Only a live call can.
- **How a field mask treats nested fields is untested.** The spec says only that `updateMask` lists the fields to update. Apply therefore sends a social link's title and address together whenever either changes, and skips the change when the project sets only one. The first live write should settle whether Roblox would have cleared the other.
- **A file on a singleton cannot be bound in state.** Singletons have no state entry, so an upload on the experience itself (its icon, in M8) would be offered again on every plan. No built-in definition does this yet. It needs a state entry for singletons before the experience icon is written.
- **Confirming a write reads straight after it.** If Roblox serves a stale value for a moment, a good write is reported as unconfirmed. Not yet seen; the live checks will show whether a short wait is needed.
- **`doctor`'s request bound counts calls, not hops.** The real transport follows same-host redirects, so "at most two requests" is not enforced on the wire. It needs a no-redirect option in `rollout-http`.
- **The data store backend's conflict handling is assumed.** Which status Roblox returns for a failed conditional write has not been tried. The judgement is isolated in one function for that reason.

## Handoff log

Newest first. One line per handoff.

| Date | Agent | What changed | For the next agent |
|---|---|---|---|
| 2026-12-01 | Claude (director) | M5 built offline: write model, multipart, write keys for five definitions, `apply`. `doctor` and the `state` commands committed. Import tests no longer depend on call order. | Run the whole workspace before every commit: a definition change broke engine tests that only a workspace run showed. Write tests should use `RoutedTransport`, which answers by URL. The spec's operation IDs for `apis.roblox.com` services start with `apis/`. Codex marked four key-capable targets as cookie-only in comments; check `rollout api describe` before trusting a comment about credentials. |
| 2026-12-01 | Claude (director) | M1 closed. Watcher, overlays, definitions crate, five definitions and the project-file module reviewed and committed. Third wave issued. | The format reference `docs/13` is the specification for anything touching `resources/`. Keep it true when the parser changes. |
| 2026-12-01 | Claude (director) | First wave reviewed and committed. Second wave issued. Read-only live checks run with the owner's credentials. | Antigravity's HTTP crate arrived untested, because it could not run cargo; one of its tests was wrong and the director fixed it. Expect to run Antigravity's tests yourself. |
| 2026-12-01 | Claude (director) | M0 scaffold. Briefs issued for the three M1 crates. | The briefs were temporary files; the interfaces they specify are in each crate's own docs once built. |
| 2026-11-30 | Claude (Fable 5.2) | Wrote the plan, the README coverage table and the agent instructions. No code. | The scripts used to analyse the spec were temporary and are not in the repository. Their findings are in `docs/03`, `docs/09` and the README. |
