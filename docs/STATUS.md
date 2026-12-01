# Status

Last updated: 2026-12-01 08:39

## Progress

**Overall: about 75%.**

Each milestone's weight is its share of the estimated work, taken from the token estimate in `docs/12-build-agents.md`. That estimate has not been tested against a finished milestone, so treat the overall figure as rough. Overall is the sum of weight × done.

| Milestone | Weight | Done | What "done" rests on |
|---|---|---|---|
| M0 Scaffold | 1% | 100% | Workspace, lints, pinned spec, CI file, `.env.example`. |
| M1 Spec and generic client | 9% | 100% | Five crates built and reviewed. The live check passed through the real binary. The forgiveness suite covers three response shapes. |
| M2 Spec watcher | 5% | 85% | The diff, the report and pin commands, the hourly workflow, and classification by what rollout uses are committed. The workflow has never run: it needs the repository pushed, with the workflow on the default branch. |
| M3 State | 5% | 92% | The format, storage trait, lock logic, two local backends, the data store backend, and every `rollout state` command: `show`, `history`, `rollback`, `mv`, `bind`, `unbind`, `unlock`, `push` and `pull`. A project can keep its state in a data store with `state: datastore`; it is off by default and warns, because the backend is written from the documentation and has never run against Roblox. Left: that live check, then making the data store the default. |
| M4 Read-only resources | 15% | 100% | Definitions, reader, `plan` and `import`, in the engine and the binary. Live on the sandbox: import, then a plan with no changes. |
| M5 Writes for the core resources | 15% | 65% | Everything is built and passes offline: the write model, multipart bodies, write keys for the five core definitions, `apply` in the engine, and `rollout apply` and `rollout outputs`. Every write test runs over a fake transport, and the contract check finds every written field in the pinned spec. An audit of every write against the spec found one update that could never carry a required field, now fixed, and that a create could be planned without one: rollout now reads what Roblox requires from the spec, skips such a create in the plan with the reason, and sends no call that lacks a required field. **No write has been made against Roblox.** Left: the sandbox round trips this milestone's definition of done rests on, and whatever they contradict. |
| M6 Cookie auth and legacy settings | 8% | 85% | Cookie auth, the cookie-only settings as reads, `auth: key-only`, skipping with a reason for reads and now for writes, and `rollout doctor` are done; the reads are checked live. The cookie-only settings have write keys, checked against the spec only. Left: the live check of those writes. |
| M7 Patching in projects | 5% | 100% | Overlays for the spec and for definitions, five built-in ones, `rollout patch check` and `rollout patch new`, the worked example in the user guide, and the plan labelling anything that rests on a field or operation Roblox does not document. Pass-through `extra` fields are dropped by decision and rejected with a pointer to patches. |
| M8 The rest of the coverage table | 28% | 47% | Thirteen kinds beyond the core five are built in: secrets, notification strings, events, matchmaking player attributes, server attributes and scoring configurations, analytics alerts, log attribute rules, thumbnails with their order and alt text, assets with upload, new versions, archive and restore, configs, written as a draft and published, and the experience's supported languages, each with its automatic translation settings, and its name and description in each. The experience has its source language and icon. The format gained what these needed (see `docs/13`). Every definition validates against the pinned spec. Each list call has run live, read-only, where the key's scopes allow; nothing else of theirs has. The README table is generated and checked in CI: 18 kinds, 163 properties, 30 probed live, none verified by a write; the hand-written tables of what Roblox allows were re-checked row by row. Left, from `docs/14`: the rest of localization, experiments, plugins, the Creator Store listing, homepage thumbnails, ad campaigns, and data that changes while a game runs. |
| M9 Hardening and release | 9% | 67% | A user guide of nine pages, written from the code or generated from the definitions: getting started, the project file, a reference of every kind and property, authentication, what to do when Roblox changes, state, continuous deployment, and moving from Mantle. `rollout check` and a nightly workflow for it. A release workflow for five targets. CI runs the contract, coverage and reference checks. Three rounds of fixes found by writing the guide and by reviewing unattended runs: a lock that lasts as long as an apply and is replaced in one step, a refusal to wait on an input nobody is typing into, exit 64 for a command used wrongly. A forgiveness sweep of 3,041 damaged responses over every definition. Importing a second environment into its own overrides. The guide, the README's hand-written tables and `docs/07` were reread against the code at 18 kinds and corrected. No workflow has run: the repository is not pushed. Left: a first real release. |

Work in progress counts as zero until the director has reviewed and committed it.

How the figure has moved, by the time of the commit that changed it: 6% at 00:41, 25% at 01:15, 40% at 01:33, 50% at 02:09, 54% at 02:33, 56% at 03:20, 58% at 03:37, 62% at 04:09, 64% at 04:34, 67% at 05:10, 69% at 05:54, 71% at 06:43, 72% at 06:54, 74% at 07:49, 75% at 08:37. The pace fell after 02:30 for three reasons. About 8 points wait on the owner's go-ahead to write to the sandbox. M8 is 28 points spread over some 32 resources, most of which need a format extension first, and those extensions pass through one crate. And hardening found by review and by live reads (a missing field read as unset; import stopping at one failed list) moves no milestone.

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
- **M3 and M6 additions.** `rollout state show`, `history`, `unlock`. `rollout doctor`, and in the engine the scopes and cookie needs of writes.
- **M5 commands.** `rollout apply` (shows the plan, asks, applies exactly that plan; `--yes`, `--publish`, `--allow-purchases`, `--json`) and `rollout outputs` (IDs per label as JSON, YAML or a Luau module).
- **M8, so far.** `resources/secret.yml` and `resources/notification.yml`, registered. `fixed` values from context, `remove` as a call, definitions with no `read`. In the engine: reads from the list item in `plan` and after a write, removal by a call, and uploads on a singleton recorded in state. Import skips a kind it cannot list. The pager ends a list whose cursor never ends.

- **Reading, hardened.** A field missing from a response is unknown, not unset, unless its definition says `omitted-when-unset`; a null is still unset. 17 experience properties are marked, from a read-only probe of the sandbox.
- **M7 and M3 additions.** `rollout patch new` (with `--read`, `--write`, `--omitted-when-unset`). `rollout_state::rollback`.

The live results are in `docs/09-verification.md`.

## In progress

| Work | Implementer | Milestone | Started |
|---|---|---|---|
| Four fixes for kinds named by the project, found by rereading the documentation against the code: the label is always the ID, whatever state holds; a bound item Roblox no longer has is planned like an unbound one; import reads what the project names; a create is confirmed by the list | Claude Sonnet | M8 | 08:38 |
| A `plugin` definition: the details of a Studio plugin that already exists, adopted by its ID. Not registered as a built-in kind until reviewed. | Codex | M8 | 08:38 |

## Next

1. With the owner's go-ahead, the sandbox round trips, in this order: conditional writes to the state data store; one experience setting through the key and one through the cookie; a place setting; then a pass, a product, a badge and a notification string, each created, updated and removed. Record each in `docs/09-verification.md`, and fix what the live API contradicts. Then probe which fields the pass, product and badge reads leave out when unset.
2. Plugins as a kind (known IDs, no list), and the Creator Store listing of an asset.
3. Make the data store the default for state, once step 1 has checked it.

## Waiting on the project owner

| Question | Blocks | Where |
|---|---|---|
| May the director write to the sandbox experience? | The live check of state, then every write check in M5, and the reads of twelve kinds the sandbox has nothing of. `docs/15-first-live-writes.md` lists every step, what it changes and what is left behind. | `AGENTS.md` says to ask first |
| Push `dev`, or merge it to `main`? | CI has never run, and the watcher cannot run until its workflow is on the default branch | |
| Add the `universe.localization:read` scope to the API key | Checking the localization reads, and now the experience's source language and icon, which are skipped with that reason until then | "Live check through the binary" in `docs/09-verification.md` |
| May Antigravity run with `--dangerously-skip-permissions`? | Nothing; it only affects how much the director re-runs | "Known problems" below |
| Does an identity-only read count as seamless? | M5. Built to the recommendation meanwhile: icons upload in `apply`; a place file is published only with `--publish`. | `docs/11-decisions.md`, open question 1 |
| What happens to a removed pass, product or badge? | M5. Built to the recommendation meanwhile: a pass or product is taken off sale, a badge is disabled, and each is dropped from state. One line per definition changes it. | open question 5 |
| Where does the cookie come from? | M6 | open question 4 |
| May rollout add a cryptography dependency, to encrypt a secret's value? | Writing a secret's value, and so creating a secret at all. The spec says the value is sealed with LibSodium's sealed box under the experience's public key. | `docs/14-remaining-resources.md`, section 20 |
| How far should rollout manage data that changes while a game runs: data store entries, memory stores, bans, ad campaigns? | Those rows of M8. The survey's advice: explicit commands for seeding and one-off actions, not reconciliation on every apply. | open question 6, and the survey's "Suggested order" |

The project file is YAML, as recommended, unless the owner says otherwise.

The API key, the cookie and a sandbox experience are in `.env` as of 2026-12-01, and both credentials passed read-only checks.

## Where the work is

- Commits go to the `dev` branch. Nothing has been pushed, so CI has not run.
- Each implementer builds into its own `target/w-<name>` directory. A full workspace check uses the default `target/`.

## Known problems

- **Antigravity cannot run commands in one-shot mode.** `agy -p` denies every shell command, and a `command(cargo)` allow rule passed with `--settings` did not change that. It still writes code and tests, so the director runs them and feeds back failures. Its last three pieces compiled first time; two had one wrong test each, which the director fixed. `--dangerously-skip-permissions` would lift the limit; it has not been used, and needs the project owner's say-so.
- **Responses with no schema in the spec.** Asset delivery and the three thumbnail endpoints have no response schema, so the contract test cannot check the pointers the definitions use on them. Only a live call can.
- **How a field mask treats nested fields is untested.** The spec says only that `updateMask` lists the fields to update. Apply therefore sends a social link's title and address together whenever either changes, and skips the change when the project sets only one. The first live write should settle whether Roblox would have cleared the other.
- **Confirming a write reads straight after it.** If Roblox serves a stale value for a moment, a good write is reported as unconfirmed. Not yet seen; the live checks will show whether a short wait is needed.
- **State is a local folder for now.** `.rollout/state/<env>/` holds which Roblox ID each label stands for. It is not shared between machines or CI runs until state moves to the data store, and deleting it loses the bindings (import again to rebuild them).
- **Renaming a label in the project file alone is a remove and a create.** For a pass that takes the old one off sale and makes a second. Run `rollout state mv` first.
- **Thumbnails, the icon and the source language need a scope the test key lacks.** With an API key they go through the localization operations, which need `universe.localization:read`. Without it they are skipped with that reason. None of them has been read live.
- **Three things about thumbnails the spec does not say.** Whether a thumbnail's ID is an asset ID (the import download assumes it is), whether the order call must list every image (rollout sends them all), and whether the list's order is the display order.
- **An explicit `null` in the project is sent as null.** It means "not set on Roblox", and it is sent even where the document does not mark the field nullable. Nothing checks that yet.
- **The legacy experience settings are written as names.** The document says integers, for the read and the write. The read returns text live, so the document is wrong there; the write has not been tried.
- **Roblox's document marks two fields required on updates that never send them:** `templateRootPlace` on the experience and `templatePlace` on the place. The same document calls them inputs to creation. A masked update is taken to name only what it changes.
- **A file can be updated only for a Model or a Place, by the document.** For an asset of another type rollout sends a changed file the same way, and Roblox is expected to refuse it. Replacing such an asset with a new one is not built.
- **The spec does not say which asset types an upload accepts.** The definition lists all ninety, and Roblox will refuse some.
- **Roblox lists the source language as a supported language, with the experience's own name as its translation.** Seen live. The two localization kinds leave it out of their lists. A project that names the source language under `languages` or `translations` anyway will be planned as a create on every run.
- **A config repository with nothing published answers 404.** Seen live. Its first publish is planned as a create, with the same two calls as an update; whether Roblox accepts that, and whether the sandbox needs some enrolment for configs, is untested.
- **A secret's value cannot be written.** Roblox wants it encrypted with the experience's public key, and rollout has no encryption yet. The definition leaves the value out, so rollout cannot create a secret, only change the domain of one that exists and delete one. Adding the encryption means a new dependency, which is the owner's call.
- **A failed write may be sent up to four times.** The client treats PATCH, PUT and DELETE as safe to repeat and retries them on a 5xx. That is right for the writes defined so far, which set values rather than add to them. A POST is never retried.
- **Matchmaking updates have no field mask.** The spec does not say whether a PATCH that omits nested defaults or weights keeps them or clears them. rollout sends only what changed. Check live before relying on it.
- **The data store backend's conflict handling is assumed.** Which status Roblox returns for a failed conditional write has not been tried. The judgement is isolated in one function for that reason.

## Handoff log

Newest first. One line per handoff.

| Date | Agent | What changed | For the next agent |
|---|---|---|---|
| 2026-12-01 08:18 | Claude (director) | What Roblox requires is checked before a call is sent. Two more built-in patch files. The reference page names a removal call by its whole operation ID. | A patch that replaces a property's `write` must keep its `create` entry, or the contract check now reports `missing-required`. A patch file that changes a shared model through `spec:` reports no changed operations; that is expected. Before a definition is written, read the spec's prose as well as its schema: the asset update's need for `assetId` is only in a description. |
| 2026-12-01 07:56 | Claude (director) | Supported languages and translated names as kinds 17 and 18. `rollout check --project`. Lists in a body, a failure inside a success, `list.except`, list elements sent only with a value. An audit of every write against the spec, and its first fix. | For a kind named by the project that has a list, the list decides whether an item exists, not the first read source. An empty field mask is left out of the call. The engine's test helpers must clear their scratch directory: process IDs repeat, and a stale directory made two import tests fail once. Read-only checks with the cookie go through `probe/l10n.py` in the director's scratch folder, since `rollout api call` prefers the API key. |
| 2026-12-01 07:09 | Claude (director) | Configs as the sixteenth kind, with targets that replace everything they write. Exit 64 for a usage error; the lock replaced in one step. A generated reference page of every kind. | `StateStore` has a required `replace_lock`: a new store, or a test double, must implement it. A usage error exits 64, never 2. `docs/guide/reference.md` and the README's coverage block are generated: change the definitions and run `cargo xtask reference` and `cargo xtask coverage`. |
| 2026-12-01 06:43 | Claude (director) | Importing a second environment; the continuous-deployment page; lock renewal and three other fixes for CI; the forgiveness sweep and the reader fix it led to; a follow-up call, a fresh value in a write, and items named by the project. `docs/15` lists the first live writes. | The reader now has three answers for a pointer that reaches nothing: missing, null, and the wrong shape. Only the first two may mean "not set". A test fixture that builds a response from a definition must build arrays where the definition selects from one. |
| 2026-12-01 05:54 | Claude (director) | Assets as a kind, with waiting for an operation, a JSON document in a form field, and kinds that cannot be listed. `state: datastore`, `state push`, `pull`, `bind`, `unbind`. The README's hand-written tables re-checked. | A kind with no `list` and an import entry with only a `url` each name no operation: anything that walks a definition's operations (doctor, the contract tool, `rollout check`) must skip them. When two workers' changes meet in the same files, gate them together and commit them together. |
| 2026-12-01 05:10 | Claude (director) | The `json` type, ordered kinds, replacing an item, filtered lists; thumbnails as a kind; event and alert list fields; the Mantle page. | A kind that uses a new format feature breaks the tests that say "no built-in kind uses it": update those when registering. `rollout check` and `rollout import` against the sandbox are the two read-only live checks to run after registering a kind. |
| 2026-12-01 04:34 | Claude (director) | `rollout check` with its nightly workflow, six fixes from the guide, `state mv`, a no-redirect transport, `rollout init` and `spec status`. | Commit only through a whole-workspace gate that checks the test result, not just formatting: one commit went in behind a failing run before that was in place. Tests that share a helper must not share a scratch directory. `rollout check --universe <id>` is the quickest read-only health check of every definition. |
| 2026-12-01 04:09 | Claude (director) | Context values, array selection and a value in a parameter; the experience's source language and icon; the generated README table; `state rollback`; the user guide; the release workflow. | The guide's author listed fourteen places where behaviour surprised them; the ones worth fixing are item 2 under Next. A context value is read only when a read, list, import or write uses it: keep it that way, or every plan pays for it. Antigravity's headless mode sometimes refuses a file read and exits with no output; rerun it, and check the log's size before trusting a zero exit. |
| 2026-12-01 03:37 | Claude (director) | Six more kinds registered (thirteen in all), each list run live read-only. A third built-in overlay, for the log-rule list's required `status`. | Adding a built-in overlay or kind no longer breaks counting tests: they take counts from `builtin()`. In a Python edit script, do not match text containing a backslash through a shell heredoc; build it with `chr(92)`. The owner wants timestamps on every report, taken from `date` or `git log`. |
| 2026-12-01 | Claude (director) | `patch new`, `doctor` for writes, state rollback, and the missing-field rule committed. The survey of the remaining resources is `docs/14`. | A fake response body in a test must now contain every field the test reads, as a value or as null; a field left out reads as unknown. Routes in `RoutedTransport` match by substring, so a short URL can answer a longer one: put the longer route first. Workers found the last two real design holes (import stopping at one failed list; a renamed field reading as unset), so read their "deviations" closely. |
| 2026-12-01 | Claude (director) | `rollout apply` and `outputs` committed. Seven built-in kinds. Three format extensions. Import and the pager fixed after a read-only live run. | Registering a kind changes what `import` lists, so run the whole workspace afterwards; tests now take the kind count from `builtin()`. The binary reads `.env` at startup, so a worker must not run it from the repository root. The secrets list returns the cursor `"n"` forever when empty. |
| 2026-12-01 | Claude (director) | M5 built offline: write model, multipart, write keys for five definitions, `apply`. `doctor` and the `state` commands committed. Import tests no longer depend on call order. | Run the whole workspace before every commit: a definition change broke engine tests that only a workspace run showed. Write tests should use `RoutedTransport`, which answers by URL. The spec's operation IDs for `apis.roblox.com` services start with `apis/`. Codex marked four key-capable targets as cookie-only in comments; check `rollout api describe` before trusting a comment about credentials. |
| 2026-12-01 | Claude (director) | M1 closed. Watcher, overlays, definitions crate, five definitions and the project-file module reviewed and committed. Third wave issued. | The format reference `docs/13` is the specification for anything touching `resources/`. Keep it true when the parser changes. |
| 2026-12-01 | Claude (director) | First wave reviewed and committed. Second wave issued. Read-only live checks run with the owner's credentials. | Antigravity's HTTP crate arrived untested, because it could not run cargo; one of its tests was wrong and the director fixed it. Expect to run Antigravity's tests yourself. |
| 2026-12-01 | Claude (director) | M0 scaffold. Briefs issued for the three M1 crates. | The briefs were temporary files; the interfaces they specify are in each crate's own docs once built. |
| 2026-11-30 | Claude (Fable 5.2) | Wrote the plan, the README coverage table and the agent instructions. No code. | The scripts used to analyse the spec were temporary and are not in the repository. Their findings are in `docs/03`, `docs/09` and the README. |
