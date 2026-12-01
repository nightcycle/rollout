# Status

Last updated: 2026-12-01

## Progress

**Overall: about 40%.**

Each milestone's weight is its share of the estimated work, taken from the token estimate in `docs/12-build-agents.md`. That estimate has not been tested against a finished milestone, so treat the overall figure as rough. Overall is the sum of weight × done.

| Milestone | Weight | Done | What "done" rests on |
|---|---|---|---|
| M0 Scaffold | 1% | 100% | Workspace, lints, pinned spec, CI file, `.env.example`. |
| M1 Spec and generic client | 9% | 100% | Five crates built and reviewed. The live check passed through the real binary. The forgiveness suite covers three response shapes. |
| M2 Spec watcher | 5% | 85% | The diff, the report and pin commands, the hourly workflow, and classification by what rollout uses are committed. The workflow has never run: it needs the repository pushed, with the workflow on the default branch. |
| M3 State | 5% | 60% | The format, storage trait, lock logic, two local backends and the data store backend are committed. The data store backend is written from the documentation and is not used yet. Left: the live check of conditional writes, switching the binary to it, and the `rollout state` commands. |
| M4 Read-only resources | 15% | 100% | Definitions, reader, `plan` and `import`, in the engine and the binary. Live on the sandbox: import, then a plan with no changes. |
| M5 Writes for the core resources | 15% | 0% | |
| M6 Cookie auth and legacy settings | 8% | 50% | Cookie auth, the cookie-only settings as reads, `auth: key-only`, and skipping with a reason are done and checked live. `doctor` is in progress. Left: writing these settings, which needs M5. |
| M7 Patching in projects | 5% | 70% | Overlays for the spec and for definitions, two built-in ones, and `rollout patch check` are done. Left: `rollout patch new`, and pass-through fields. |
| M8 The rest of the coverage table | 28% | 0% | |
| M9 Hardening and release | 9% | 0% | |

Work in progress counts as zero until the director has reviewed and committed it.

## Done

- Build plan (`docs/01` to `docs/13`), the README coverage table, and shared agent instructions in `AGENTS.md`.
- **M0.** Cargo workspace, lint rules, pinned spec with its checksum and attribution, CI file, `.env.example`.
- **M1.** `rollout-spec`, `rollout-lenient`, `rollout-http`, `rollout-client` and the `rollout` binary with `api list`, `api describe` and `api call`. Live check passed; see `docs/09-verification.md`.
- **M2, so far.** `rollout_spec::diff`, `cargo xtask spec-diff`, `spec-report` and `spec-pin`, and `.github/workflows/spec-watch.yml`.
- **M3, so far.** `rollout-state`: the format, `StateStore`, the lock functions, memory and file backends.
- **M4, so far.** `rollout-resources`, the five files under `resources/`, and the `project` module of `rollout-engine`.
- **M7, so far.** `rollout-overlay`, `overlays/public-reads.yml`, and `rollout patch check`.

## In progress

| Work | Implementer | Milestone |
|---|---|---|
| The reader and `plan` in `rollout-engine` | Claude Sonnet | M4 |
| `cargo xtask contract`; definitions loaded through overlays; an overlay closing the place-list gap; watcher classification by what rollout uses | Codex | M2, M7 |
| The data store backend in `rollout-state` | Antigravity | M3 |

## Next

1. Review the three pieces above.
2. `import` in `rollout-engine`, then `rollout import` and `rollout plan` in the binary.
3. Live check of every read in the five definitions against the sandbox.
4. With the owner's go-ahead: the live check of conditional writes, then correct the data store backend's assumptions.
5. `rollout state` commands.
6. Design the write keys of the definition format for M5.

## Waiting on the project owner

| Question | Blocks | Where |
|---|---|---|
| May the director write to the sandbox experience? | The live check of state, then every write check in M5 | `AGENTS.md` says to ask first |
| Push `dev`, or merge it to `main`? | CI has never run, and the watcher cannot run until its workflow is on the default branch | |
| Add the `universe.localization:read` scope to the API key | Checking the localization reads | "Live check through the binary" in `docs/09-verification.md` |
| May Antigravity run with `--dangerously-skip-permissions`? | Nothing; it only affects how much the director re-runs | "Known problems" below |
| Does an identity-only read count as seamless? | M5 | `docs/11-decisions.md`, open question 1 |
| What happens to a removed pass, product or badge? | M5 | open question 5 |
| Where does the cookie come from? | M6 | open question 4 |

The project file is YAML, as recommended, unless the owner says otherwise.

The API key, the cookie and a sandbox experience are in `.env` as of 2026-12-01, and both credentials passed read-only checks.

## Where the work is

- Commits go to the `dev` branch. Nothing has been pushed, so CI has not run.
- Each implementer builds into its own `target/w-<name>` directory. A full workspace check uses the default `target/`.

## Known problems

- **Antigravity cannot run commands in one-shot mode.** `agy -p` denies every shell command, and a `command(cargo)` allow rule passed with `--settings` did not change that. It still writes code and tests, so the director runs them and feeds back failures. Its last three pieces compiled first time; two had one wrong test each, which the director fixed. `--dangerously-skip-permissions` would lift the limit; it has not been used, and needs the project owner's say-so.
- **Responses with no schema in the spec.** Asset delivery and the three thumbnail endpoints have no response schema, so the contract test cannot check the pointers the definitions use on them. Only a live call can.
- **The data store backend's conflict handling is assumed.** Which status Roblox returns for a failed conditional write has not been tried. The judgement is isolated in one function for that reason.

## Handoff log

Newest first. One line per handoff.

| Date | Agent | What changed | For the next agent |
|---|---|---|---|
| 2026-12-01 | Claude (director) | M1 closed. Watcher, overlays, definitions crate, five definitions and the project-file module reviewed and committed. Third wave issued. | The format reference `docs/13` is the specification for anything touching `resources/`. Keep it true when the parser changes. |
| 2026-12-01 | Claude (director) | First wave reviewed and committed. Second wave issued. Read-only live checks run with the owner's credentials. | Antigravity's HTTP crate arrived untested, because it could not run cargo; one of its tests was wrong and the director fixed it. Expect to run Antigravity's tests yourself. |
| 2026-12-01 | Claude (director) | M0 scaffold. Briefs issued for the three M1 crates. | The briefs were temporary files; the interfaces they specify are in each crate's own docs once built. |
| 2026-11-30 | Claude (Fable 5.2) | Wrote the plan, the README coverage table and the agent instructions. No code. | The scripts used to analyse the spec were temporary and are not in the repository. Their findings are in `docs/03`, `docs/09` and the README. |
