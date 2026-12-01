# Status

Last updated: 2026-12-01

## Progress

**Overall: about 15%.**

Each milestone's weight is its share of the estimated work, taken from the token estimate in `docs/12-build-agents.md`. That estimate has not been tested against a finished milestone, so treat the overall figure as rough. Overall is the sum of weight × done.

| Milestone | Weight | Done | What "done" rests on |
|---|---|---|---|
| M0 Scaffold | 1% | 100% | Workspace, lints, pinned spec, CI file, `.env.example`. |
| M1 Spec and generic client | 9% | 100% | All five crates built and reviewed. The live check passed through the real binary. The forgiveness suite covers three response shapes. |
| M2 Spec watcher | 5% | 50% | The diff and `cargo xtask spec-diff` are done. The workflow is in progress, and cannot be proven until the repository is pushed. |
| M3 State | 5% | 40% | The format, storage trait, lock logic and two local backends are done. Left: the live spike on conditional writes, the data store backend, and the `rollout state` commands. |
| M4 Read-only resources | 15% | 0% | The definition format is specified in `docs/13`. The definitions crate and the project-file module are in progress. |
| M5 Writes for the core resources | 15% | 0% | |
| M6 Cookie auth and legacy settings | 8% | 0% | |
| M7 Patching in projects | 5% | 0% | |
| M8 The rest of the coverage table | 28% | 0% | |
| M9 Hardening and release | 9% | 0% | |

Work in progress counts as zero until the director has reviewed and committed it.

## Done

- Build plan written (`docs/01` to `docs/12`).
- Coverage table written by hand in the root `README.md`, from Roblox's API document. Every mark is unverified against live calls except the anonymous reads listed in `docs/09-verification.md`.
- Shared agent instructions in `AGENTS.md`, imported by `CLAUDE.md`.
- **M0: Scaffold.**
  - Cargo workspace at the root, with crates under `crates/`.
  - Workspace lints deny `unwrap`, `expect`, `panic!`, `todo!` and `unsafe` outside tests (`Cargo.toml`, `clippy.toml`).
  - Roblox's document pinned at `spec/openapi.json` with `spec/pin.json` and its attribution.
  - CI workflow for format, lint and tests on Linux, Windows and macOS (`.github/workflows/ci.yml`). It has not run yet, because nothing has been pushed.
  - `.env.example`, and `.env` ignored by git.

- **M1, first wave.** Three crates, each reviewed by the director, with 116 tests passing across the workspace:

  | Crate | Implementer | What it does |
  |---|---|---|
  | `rollout-spec` | Codex | Loads and indexes the document, operation identity, twin merging, merge patch. |
  | `rollout-http` | Antigravity | Transport, retries, rate limiter, CSRF handshake, secret redaction, test doubles. |
  | `rollout-lenient` | Claude Sonnet | Forgiving property reads, warnings, error-body decoding, the forgiveness suite. |

- **M1, second wave, and the start of M2 and M3.** Reviewed by the director, with 241 tests passing across the workspace:

  | Work | Implementer |
  |---|---|
  | `rollout-client`: call an operation by ID | Claude Sonnet |
  | The `rollout` binary: `api list`, `api describe`, `api call` | Claude Sonnet |
  | Spec diff in `rollout-spec`, and `cargo xtask spec-diff` | Codex |
  | `rollout-state`: the format, the storage trait, the lock, memory and file backends | Antigravity |

- **M1 live check.** Real read operations called through the built binary with the owner's credentials. See "Live check through the binary" in `docs/09-verification.md`.

## In progress

| Work | Implementer | Milestone |
|---|---|---|
| `cargo xtask spec-report` and `spec-pin`, and the hourly watcher workflow | Codex | M2 |
| `rollout-resources`: parse definitions, check them against the spec, read properties | Claude Sonnet | M4 |
| `rollout-engine`, project file module: load `rollout.yml`, pick the environment, apply overrides | Antigravity | M4 |

## Next

1. Review the watcher, the definitions crate and the project-file module.
2. The five definition files under `resources/`, checked by the contract test.
3. The reader that runs a definition's calls through the client, then `rollout import` and `rollout plan`.
4. The M3 spike on conditional writes. It writes to the sandbox's data store, so it waits for the owner's go-ahead.
5. The data store backend for state, and the `rollout state` commands.

## Waiting on the project owner

| Question | Blocks | Where |
|---|---|---|
| May the director write to the sandbox experience? | The M3 spike, then every write check in M5 | `AGENTS.md` says to ask first |
| Add the `universe.localization:read` scope to the API key | Checking the localization reads | "Live check through the binary" in `docs/09-verification.md` |
| May Antigravity run with `--dangerously-skip-permissions`? | Nothing; it only affects how much the director re-runs | "Known problems" below |
| Project file format | M4 uses YAML, the recommendation, unless told otherwise | `docs/11-decisions.md`, open question 3 |
| Does an identity-only read count as seamless? | M5 | open question 1 |
| What happens to a removed pass, product or badge? | M5 | open question 5 |
| Where does the cookie come from? | M6 | open question 4 |

The API key, the cookie and a sandbox experience are in `.env` as of 2026-12-01, and both credentials passed read-only checks. See "Live reads on 2026-12-01" in `docs/09-verification.md`.

## Where the work is

- Commits go to the `dev` branch. Nothing has been pushed, so CI has not run yet.
- The crates for resources, the engine and the command-line binary do not exist yet. Each is created with its milestone.

## Known problems

- **Antigravity cannot run commands in one-shot mode.** `agy -p` denies every shell command, and a `command(cargo)` allow rule passed with `--settings` did not change that. It still writes code and tests, so the director runs them and feeds back failures. `--dangerously-skip-permissions` would lift the limit; it has not been used, and needs the project owner's say-so.

## Handoff log

Newest first. One line per handoff.

| Date | Agent | What changed | For the next agent |
|---|---|---|---|
| 2026-12-01 | Claude (director) | First wave reviewed and committed. Second wave issued. Read-only live checks run with the owner's credentials. | Antigravity's HTTP crate arrived untested, because it could not run cargo; one of its tests was wrong and the director fixed it. Expect to run Antigravity's tests yourself. |
| 2026-12-01 | Claude (director) | M0 scaffold. Briefs issued for the three M1 crates. | The briefs were temporary files; the interfaces they specify are in each crate's own docs once built. |
| 2026-11-30 | Claude (Fable 5.2) | Wrote the plan, the README coverage table and the agent instructions. No code. | The scripts used to analyse the spec were temporary and are not in the repository. Their findings are in `docs/03`, `docs/09` and the README. |
