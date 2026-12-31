# Architecture

Everything in this file is **Proposed** unless marked otherwise.

## Layers

```
            rollout.yml            patches/*.yml
                 │                      │
                 ▼                      ▼
┌──────────┐  ┌───────────────┐  ┌──────────────┐
│   CLI    │─▶│    Engine     │─▶│  Resources   │   which operations read and
└──────────┘  │ plan / apply  │  │ definitions  │   write each property
              │    import     │  └──────┬───────┘
              └──────┬────────┘         │
                     │                  ▼
                     │           ┌──────────────┐
                     │           │    Client    │   calls any operation
                     │           └──────┬───────┘
                     ▼                  ▼
              ┌──────────────┐   ┌──────────────┐
              │    State     │   │     Spec     │   Roblox's document
              │ (data store) │   │  + overlays  │   plus patches
              └──────────────┘   └──────────────┘
```

Each layer only knows the one below it. The engine never builds a URL, and the client never knows what a badge is.

## Crates

One Cargo workspace, on top of a library with a repository of its own.

**[`rbx-web`](https://github.com/nightcycle/rbx-web-cli)** is everything about Roblox's web APIs that has nothing to do with projects. It was rollout's until 0.11.1. Its modules:

| Module | Job |
|---|---|
| `rbx_web::spec` | Loads the spec, indexes operations, and diffs two specs. |
| `rbx_web::overlay` | Applies patches to the spec, and holds the built-in ones. |
| `rbx_web::lenient` | Reads JSON one property at a time, with warnings instead of failures. Also decodes error bodies of unknown shape. |
| `rbx_web::http` | Sends one request: rate limits, retries, the CSRF handshake, and secret redaction. Knows nothing about the spec. |
| `rbx_web::client` | Calls an operation by ID with JSON parameters. Chooses the transport and the credential, builds the request, and hands it to `http`. |

`rbx-web-cli`, in the same repository, is the command `rbx-web`. `rollout api` is its `api` command, with rollout's credentials and patches.

rollout's own crates:

| Crate | Job |
|---|---|
| `rollout-web` | What is rollout's own about calling Roblox: the names of its credentials, and the form of its patch files. |
| `rollout-resources` | Loads resource definitions and turns a resource into reads and writes. |
| `rollout-state` | The state format and its backends: a Roblox data store, and a local file for tests. |
| `rollout-engine` | Loads a project, builds the plan, applies it, and imports. |
| `rollout` | The command-line binary. |
| `xtask` | Developer tools: the contract check, the generators of the coverage table, the reference and the schema, and the report the watcher uses. |

### Working on the library

`Cargo.toml` names a tag of the library's repository. To try a change to it before it is released, run cargo with the checkout in place of the tag:

```
cargo --config 'patch."https://github.com/nightcycle/rbx-web-cli".rbx-web.path="../rbx-web-cli/crates/rbx-web"' \
      --config 'patch."https://github.com/nightcycle/rbx-web-cli".rbx-web-cli.path="../rbx-web-cli/crates/rbx-web-cli"' test --workspace
```

This changes `Cargo.lock`; do not commit that. To take a release, change both tags in `Cargo.toml`, then run `cargo xtask contract` and the tests.

## Where the forgiveness lives

Mantle deserialized every response into a Rust struct. One missing field failed the whole call. rollout avoids that at three points:

1. **`rbx_web::client` returns `serde_json::Value`.** There are no response structs at the API boundary.
2. **`rollout-resources` extracts properties one at a time.** A missing or mistyped field makes that one property unknown and records a warning.
3. **`rollout-engine` treats unknown as "do not touch".** A property whose live value is unknown is left out of the plan and reported.

The detailed rules are in [04-api-client.md](04-api-client.md).

## Error policy

- Library crates return typed errors built with `thiserror`. Each error names the operation, the HTTP status and a short excerpt of the body.
- No `unwrap`, `expect` or `panic!` outside tests. Clippy lints enforce it in CI. Mantle's open issues #88 and #106 were both about string errors and panics.
- The binary turns errors into messages and exit codes. Exit code 0 means nothing failed, 1 means something failed, and 2 means the plan found changes, a create an earlier run started that a person must settle, or a change that commits money and could not be judged, when run with `--detailed-exitcode`. `rollout apply` exits 1 while such a create is unsettled, and when such a change could not be judged.

## How a command flows

### `rollout plan`

1. Load `rollout.yml` and pick the environment.
2. Load the spec and apply overlays.
3. Load resource definitions and apply their overlays.
4. Read the files that `rollout.yml` names with `$include` (project fragments), and build the project they make: the same project with each `$include` replaced by what it names. The file as written is kept apart from this one, because only `rollout import` writes it back, and every `$include` must come back as it was written. The environment's overrides are applied to the resolved project.
5. Read state from the experience's data store.
6. For each resource in the project, read its live values through the client.
7. Compare the project's values with the live values, property by property.
8. Print the differences. Mark each step that needs a cookie and each property that was skipped as unknown.

### `rollout apply`

Runs the plan, takes the state lock, executes the writes in dependency order, and saves state after every resource whose state changed: a new ID, an upload's identity, or a removal. A write that changes nothing in state saves nothing. A failed write stops that resource and everything that depends on it; unrelated resources continue.

### `rollout import`

Reads every resource of an existing experience, writes the values into `rollout.yml`, downloads files, and records the bindings in state. See [05-resources.md](05-resources.md).

## Dependencies

- `reqwest` for HTTP, `tokio` for async, `serde_json` and `serde_yaml` for data, `clap` for the CLI, `thiserror` for errors.
- No AWS crates. Mantle's remote state pulled in `rusoto`, which is no longer maintained.
- Versions are chosen at scaffold time, not here.
