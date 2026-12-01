# Status

Last updated: 2026-12-01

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

## In progress

**M1: Spec and generic client.** Three crates are being built in parallel, one implementer each:

| Crate | Implementer | Brief |
|---|---|---|
| `rollout-spec` | Codex | Load and index the document, operation identity, twin merging, merge patch. |
| `rollout-http` | Antigravity | Transport, retries, rate limiter, CSRF handshake, secret redaction, test doubles. |
| `rollout-lenient` | Claude Sonnet | Forgiving property reads, warnings, error-body decoding, the forgiveness test suite. |

## Next

1. Review the three crates and run the whole workspace's checks.
2. `rollout-client`: compose the three into "call an operation by ID".
3. The `rollout` binary with `rollout api list`, `describe` and `call`.
4. The spec diff for M2.
5. Live check of M1 with an API key.

## Waiting on the project owner

| Question | Blocks | Where |
|---|---|---|
| Project file format | M4 | `docs/11-decisions.md`, open question 3 |
| Does an identity-only read count as seamless? | M5 | open question 1 |
| What happens to a removed pass, product or badge? | M5 | open question 5 |
| Where does the cookie come from? | M6 | open question 4 |

The API key, the cookie and a sandbox experience are in `.env` as of 2026-12-01, and both credentials passed read-only checks. See "Live reads on 2026-12-01" in `docs/09-verification.md`.

## Not yet in the repository

- Any commit beyond the initial one. Nothing has been committed or pushed.
- The crates for resources, state, the engine and the command-line binary. Each is created with its milestone.

## Handoff log

Newest first. One line per handoff.

| Date | Agent | What changed | For the next agent |
|---|---|---|---|
| 2026-12-01 | Claude (director) | M0 scaffold. Briefs issued for the three M1 crates. | The briefs were temporary files; the interfaces they specify are in each crate's own docs once built. |
| 2026-11-30 | Claude (Fable 5.2) | Wrote the plan, the README coverage table and the agent instructions. No code. | The scripts used to analyse the spec were temporary and are not in the repository. Their findings are in `docs/03`, `docs/09` and the README. |
