# rollout: instructions for coding agents

rollout is infrastructure-as-code for Roblox experiences, written in Rust. It is at the design stage. Several coding agents work on it in turn, so everything an agent needs to know lives in this repository.

## Read first

| File | Why |
|---|---|
| `docs/STATUS.md` | What is done, in progress and next. Start here. |
| `docs/README.md` | The build plan and its reading order. |
| `docs/11-decisions.md` | What is decided, what is only proposed, and what is open. |
| `README.md` | The coverage table: every property and whether it can be imported, read and written. |

## Rules

These come from the project's requirements. Do not trade them away for convenience.

1. **No response structs at the API boundary.** Roblox responses are handled as `serde_json::Value` and read one property at a time. A missing or mistyped field makes that one property unknown and logs a warning. See `docs/04-api-client.md`.
2. **Never panic.** No `unwrap`, `expect` or `panic!` outside tests. Return typed errors.
3. **API knowledge is data.** Endpoints, field names and auth requirements live in the spec, the resource definitions and patch files. Do not hard-code them in Rust.
4. **Read before write.** A property is written automatically only if it has a read binding. See `docs/05-resources.md`.
5. **Label cookies.** Anything that needs a `.ROBLOSECURITY` cookie is marked as such in its resource definition, so the plan output and the docs show it.
6. **Protect credentials.** No API key or cookie in code, tests, fixtures, logs or commit messages.
7. **Say what is untested.** A coverage mark is `verified` only after a real round trip. Do not upgrade a mark on the strength of the documentation.

## How to work

- **One unit at a time.** Take one milestone from `docs/10-roadmap.md`, or one resource. Do not start a later milestone early.
- **Decisions.** Do not reopen an item marked Decided. If you change something marked Proposed, record the change in `docs/11-decisions.md` in the same piece of work. If you need an answer to something marked Open, stop and ask the project owner.
- **Keep the plan true.** If the code and a doc disagree, fix the doc in the same change.
- **Unit tests are required.** Every piece of behaviour ships with tests that run offline. A change without tests is not done.
- **No live calls from a worker.** Only the directing agent calls Roblox, using the credentials in `.env`, and it does not call an endpoint that changes anything without the project owner's go-ahead. If you were given a task brief, never read `.env` and never call Roblox.
- **Check before you finish.** Run `cargo fmt`, `cargo clippy` and `cargo test`.
- **Hand off.** When you finish or stop, update `docs/STATUS.md` and add a line to its handoff log: what changed, what is unfinished, and anything the next agent would otherwise have to rediscover. If a directing agent gave you a task brief, report back to it instead and leave `docs/STATUS.md` alone; the director records the handoff.

## Facts about Roblox's API

Take them from the pinned spec, not from memory: `rollout api describe <operation>` shows any part of it. The spec, its corrections and the client are in the [rbx-web library](https://github.com/nightcycle/rbx-web-cli), not here. The document is wrong in places; known corrections are recorded there as patch files with a reason. If you find a new disagreement between the document and the live API, record it there as a patch file and note it in the handoff log.

To change the library and rollout together, point rollout at a checkout of it, and do not commit that: see "Working on the library" in `docs/02-architecture.md`.
