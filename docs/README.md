# rollout build plan

This folder is the plan for building rollout. Nothing in it is implemented yet.

## Reading order

| File | What it covers |
|---|---|
| [01-goals.md](01-goals.md) | What rollout must do, the principles behind it, and the terms used everywhere else. |
| [02-architecture.md](02-architecture.md) | The components, the crate layout, and how a command flows through them. |
| [03-spec-and-overlays.md](03-spec-and-overlays.md) | How rollout uses Roblox's API document, and how a project patches it. |
| [04-api-client.md](04-api-client.md) | The generic client: auth, limits, retries, uploads, and the rules that make it forgiving. |
| [05-resources.md](05-resources.md) | Resource definitions, the three grades of read, and the read-before-write rule. |
| [06-state.md](06-state.md) | State stored in a Roblox data store. |
| [07-project-and-cli.md](07-project-and-cli.md) | The project file and the commands. |
| [08-spec-watcher.md](08-spec-watcher.md) | The job that detects when Roblox's document changes in a way that breaks rollout, and opens an issue. |
| [09-verification.md](09-verification.md) | How the README coverage table is produced, checked and tested. |
| [10-roadmap.md](10-roadmap.md) | Milestones, tasks and acceptance criteria, in build order. |
| [11-decisions.md](11-decisions.md) | What has been decided, what is only proposed, and what is still open. |
| [12-build-agents.md](12-build-agents.md) | Which coding agent builds what, and how work passes between them. |
| [13-resource-definitions.md](13-resource-definitions.md) | The exact format of the files under `resources/`. |
| [14-remaining-resources.md](14-remaining-resources.md) | A survey, from the pinned spec, of every resource rollout does not cover yet: its operations, its fields, whether the definition format fits it, and the format extensions that would. Research for M8; its judgements are marked as inferences. |
| [15-first-live-writes.md](15-first-live-writes.md) | Exactly what will be run against the sandbox experience once the owner allows writes: each step, what it changes, how it is undone, and what is left behind. |
| [16-rollback-and-restore.md](16-rollback-and-restore.md) | The design of explicit asset rollback and config revision restore: what the spec leaves unsaid, the ways weighed, and the decisions (restore not built; asset rollback waiting on the owner's answer about a probe). |
| [STATUS.md](STATUS.md) | What is done, in progress and next. Updated at every handoff. |

## How to read the labels

Three labels appear throughout:

- **Decided**: the project owner said so. The date and the source are in [11-decisions.md](11-decisions.md).
- **Proposed**: a design choice made while writing this plan. It has not been confirmed.
- **Open**: a question that needs an answer before the related milestone starts.

## Facts this plan relies on

Everything about Roblox's API in these files was first read from Roblox's OpenAPI document on 2026-11-30 (commit `47ec857d6a` of `Roblox/creator-docs`), and a handful of read endpoints were called without credentials the same day. Since 2026-12-01, rollout's reads and writes have also been run against one sandbox experience, with an API key and with a cookie: [verification](09-verification.md) records each run. Where a statement has not been tested, the text says so.
