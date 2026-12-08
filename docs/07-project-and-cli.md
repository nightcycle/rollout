# The project file and the commands

Everything in this file is **Proposed**. The file format in particular is **Open**; see [11-decisions.md](11-decisions.md).

## Project layout

```
my-game/
├── rollout.yml          the project file
├── maps/forest/         fragments of the project (optional), named <name>.<kind>.yml or <name>.<section>.yml
│   ├── map.place.yml        a place's settings next to its map
│   └── forest.rbxl
├── patches/             overlays for the spec or resource definitions (optional)
├── .rollout/            local state for each environment, with `state: local`; do not delete
└── .env                 credentials; never committed
```

## `rollout.yml`

This example is illustrative. The [resource reference](guide/reference.md) gives the properties and accepted values for all thirty-four built-in kinds; the root README tracks coverage.

```yaml
environments:
  staging:
    universe: 1234567890
    branches: [dev, dev/*]
  production:
    universe: 2345678901
    branches: [main]
    overrides:
      experience:
        voiceChat: true

auth: key-only            # or: allow-cookie
state: datastore          # the default; or: local

experience:
  devices: [desktop, mobile, tablet]
  voiceChat: false
  privateServers:
    price: 0
  socialLinks:
    discord:
      title: Join the Discord
      uri: https://discord.gg/example

places:
  start:
    file: build/lobby.rbxl
    name: Pirate Wars
    description: Duke it out on the high seas.
    maxPlayers: 30
  battle:
    file: build/battle.rbxl
    name: Pirate Wars (Battle)

passes:
  shipOfTheLine:
    name: Ship of the Line
    description: The best ship in the game.
    price: 499
    icon: passes/ship-of-the-line.png

products:
  fiftyGold:
    name: 50 Gold
    price: 25

badges:
  firstCapture:
    name: First Capture
    description: You captured your first ship.
    icon: badges/first-capture.png
```

Points to note:

- **Environments name an experience by ID.** rollout does not create experiences.
- **The branch picks the environment for `plan` and `apply`** when `--env` is not given, as in Mantle. If a known branch matches no environment, rollout exits successfully without doing anything. Outside a git repository or on a detached HEAD, it exits 1 and asks for `--env`.
- **`overrides` is a deep merge** onto the base project for that environment. A `null` removes a key, and a key with nothing under it is a `null`. An `overrides:` with nothing under it (a `null` for the whole key) is no overrides, as if the key were left out; any other value that is not a map is refused. One that takes away a whole section the project has is said in a `warning:` line on standard error by `plan`, `apply` and `import`, and changes nothing else. An error about a value an override set names the overrides after the address (`experience.genre (under environments.staging.overrides): ...`).
- **Labels such as `start` and `shipOfTheLine` are the project's names.** State maps each one to a Roblox ID per environment.
- **Config repositories, languages and translations use their Roblox names as labels.** `configs.InExperienceConfig` names that repository; `languages.es` and `translations.es` name the language code; `translators.156` names a user by ID. The source language is `experience.sourceLanguage`, not an item under `languages` or `translations`.
- **Unknown keys are an error**, to catch typos. An unknown top-level key is taken for a section and rejected when the project is planned. Inside a resource, a property rollout does not know is rejected too; a field Roblox added yesterday is added as a property in a project patch, see [05-resources.md](05-resources.md).
- **`auth: key-only`** disables cookie requests. A cookie-only read is skipped with a reason; a change needing a cookie only to write stays in the plan with an `apply will skip this` note. Doctor exits 1 when the project needs a disabled cookie.
- **A project can be split into files, as Rojo's are.** A section, or a label under one, takes what it holds from other files with `$include`: `places.start: { $include: "maps/${MAP}/map.place.yml" }`, `badges: { $include: "badges/*/*.badge.yml" }`, `experience: { $include: "game.experience.yml" }`. A fragment's name says what it holds: `<name>.<kind>.yml` is one resource (`vip.pass.yml`, whose label is `vip` under a section), `<name>.<section>.yml` is several (`shop.passes.yml`). A path is relative to the folder that holds `rollout.yml`, in `/` form, and may name environment variables, `${NAME}` and `${NAME:-text}`, and `*` and `?` within one name. A path that finds no file is an error, so that a fragment that goes missing does not read as its resources being taken out; `optional: true` allows an include under a section to find nothing, unless a name or a pattern of the path would have found something had case been ignored (that is an error with the guess, as it is for any include), and the plan then prints a note every time. A variable's value with white space at an end, or a control character or a format character (Unicode's category Cf: a zero-width space, a byte order mark) in it, is an error that names the variable and never shows the value. A `file` property in a fragment is relative to the fragment's folder. A label is defined in one file. `overrides` apply on top of the resolved project, by address. Every command reads the project resolved, except the `state` commands that take no label (`show`, `history`, `unlock`, `rollback`, `push`, `pull`): they need only the environments and where state is kept, so a project whose fragments do not resolve can still be unlocked. An entry in a folder that a path walks that cannot be examined stops the plan only where its name could be the one the path is looking for. `rollout import` writes only `rollout.yml`, with every `$include` as it was written, and leaves a resource that came from a fragment as it is, with a note; it warns of each label it adds, and of each override it writes for a resource of a fragment, where a path that names a variable may find other files under the values of whoever runs the plan. The rules are in "Splitting the project into files" in [the project file page of the user guide](guide/project-file.md#splitting-the-project-into-files).
- **A `json` property can take its whole value from a file** (round 63): `document: { $json: dashboards/overview.json }`, `entries: { $json: "configs/${SET:-main}/entries.json" }`. `$json` counts only as the only key of the map that is a property's whole value (anywhere inside a value it is data, and beside another key it is an error that names the property), and only for a property of type `json` (any other type is an error that names the property and its type). It may be written in `rollout.yml`, in a fragment and in an environment's `overrides`. The path is an `$include` path, read by the same code: relative to the file that names it (the fragment's own folder in a fragment), in `/` form, with `${NAME}` and `${NAME:-text}`, each name matched exactly; an absolute path, a `\`, `**` and a pattern (`*`, `?`) are errors, since one value comes from one file. The file must hold one JSON document in UTF-8 (a leading byte order mark is skipped), of any kind, with no key written twice in one object (that is an error that names the key, the line and the column); a `$json` key inside it is data. An environment's override that names a file counts: every command that plans, applies, checks, reports or compares merges the file's value (round 65). It is read when the project is loaded, with the fragments, by every command that reads them, so a file that is missing, not UTF-8 or not JSON is an error that names the property and the file before anything is read from Roblox. Everything after sees the value as if it were written inline. `rollout import` never writes into the file or the value in place of the map; where Roblox differs it does what it does for a fragment's resource (a second environment's difference goes into its `overrides` as a value; an override that names a file is left as written). An inline map whose only key is literally `$json` cannot be written; put such a value in a file. See "A JSON value in a file of its own" in [the project file page of the user guide](guide/project-file.md#a-json-value-in-a-file-of-its-own).
- **`state` selects the backend for every environment.** The data store is the default, and what leaving the key out means: state is kept in the environment's experience, and every command that reads it needs the API key. `state: local` keeps it in the project folder. The data store backend ran against Roblox on 2026-12-01 (`docs/09-verification.md`). `state push` and `pull` move an existing snapshot; changing the setting does not, and a project that has local state and none in its data store is stopped with instructions rather than switched.

## Commands

| Command | What it does |
|---|---|
| `rollout init` | Writes a starter `rollout.yml`, whose first line links the JSON Schema of this version of rollout, so VS Code can check the file. Ends with `Next: set ROLLOUT_API_KEY, then run: rollout doctor --env <name>` for the environment it wrote (nothing follows the command, so it can be pasted as printed), with `--project <dir>` after it when init was given a project folder, so the command works where init was run. |
| `rollout schema [--project <dir>] [--out <path>]` | Writes the JSON Schema of `rollout.yml` to standard output or `--out`, with the properties the project's own patch files add. Offline: no credentials, no state. Proposed; see "Editor support" in the project-file guide. |
| `rollout import --universe <id> --env <name>` | Builds a project from a live experience: values into the file, files onto disk, bindings into state. |
| `rollout plan` | Reads live values, compares them with the project, and prints the changes. Writes nothing. |
| `rollout apply` | Prints a plan, asks for lower-case `yes` at a terminal, and applies that same plan. Use `--yes` without a terminal. No write has been checked against Roblox. |
| `rollout apply --publish` | Includes changed place files. There is no separate `publish` command. |
| `rollout outputs --env <name>` | Prints the Roblox IDs for each label, as JSON, YAML or a Luau module, from the selected state backend. |
| `rollout api call <operation>` | Calls any operation in the spec. `rollout api list` and `rollout api describe` browse them. Built. |
| `rollout spec status` | Shows the pinned spec and overlay counts. `pull` and `diff` are not CLI subcommands. |
| `rollout patch new`, `check` | Writes a property patch from `--read`, `--write` or `--omitted-when-unset`, or lists every loaded patch as active or stale. Eight patch files are built in. |
| `rollout state show`, `history`, `rollback`, `mv`, `bind`, `unbind`, `unlock`, `push`, `pull` | Inspects, repairs or copies state; all require `--env <name>`. `bind` adopts a known ID, and refuses an address bound to another ID unless given `--force`, since the item it was bound to then stays on Roblox, unmanaged, and refuses an ID that another address of the same section is bound to, since two labels would then stand for one item; `unbind` forgets an ID without changing the managed resource. |
| `rollout doctor` | Checks that the credentials work, lists the key scopes the project needs for reading and for applying (Roblox offers no way to ask which scopes a key has), lists what needs a cookie, and reports stale patches. For a project it also judges the values of **every** environment, with no request (so with `--offline` too), by the same check `plan` runs before its first read (`check_project` in the engine: `plan` calls it first, and doctor calls it through `check_sections`; it judges the values, not the files they name or the state): an environment `plan` would refuse is a failed check, listed with the words `plan` prints, and the exit code is 1, as for any failed check. A whole section an environment's overrides take away is a `warning:` that does not change the exit code. `--json` carries `projectValues` (`status`, `message`, `refused`) and `warnings`, for a project only. Chooses its environment as `check` does: outside git or on a detached HEAD, without `--env` or `--universe`, it stops with the error `plan` gives and exits 1. Unless `--offline`, a run with no universe to check (a branch no environment names, or no project and no `--universe`) checks nothing against Roblox: the result says so, and it exits 1. Unless `--offline`, it also exits 1 when `ROLLOUT_API_KEY` is not set (every Open Cloud call needs it; a set cookie is still checked). With `--env` and no `rollout.yml` it stops with `--env requires a project with that environment`, as `check` does, and exits 1, with `--offline` too. |
| `rollout check --project <dir> --env <name>` | Reads definitions with GET requests only, without comparing desired values or writing anything. Includes unlistable kinds from state and project-named kinds without a list from the resolved project. Kinds with a list use it. |

Flags for `plan` and `apply`:

| Flag | Command | Meaning |
|---|---|---|
| `--env <name>` | Both | Chooses the environment. |
| `--project <dir>` | Both | Chooses the project folder. |
| `--json` | Both | Machine-readable output on stdout. Apply also prints readable output on stderr and requires `--yes`. |
| `--yes` | Apply | Applies without asking; required without a terminal. |
| `--publish` | Apply | Includes changed place files as live versions. |
| `--universe <id>` | Apply | Refuses a selected environment with a different universe ID. |
| `--allow-purchases` | Apply | Permits creates marked as potentially costing Robux: badges and assets. Both definitions request a cost of zero. |
| `--allow-spending` | Apply | Permits writes that commit real money: creating an ad campaign, resuming one (setting its status to `active`), and changing its budget, its automatic reload of credit, its schedule or its creatives. The name, the video setting, a pause and a removal (which cancels) need no flag. Independent of `--allow-purchases`. |
| `--detailed-exitcode` | Plan | Exits 2 when the plan has changes, when a create an earlier run started is still unsettled, or when a property that commits money could not be judged: the project sets it and its live value could not be read, so nothing is sent for it and `apply` fails that resource, which the plan marks with a `!` line (and `unjudged` in `--json`). Exit 2 means nothing else: a command used wrongly (an unknown flag, a missing value, a bad argument) exits 64 for every command. |

`--strict` is not built and is rejected as an unknown flag.

## What the plan prints

For each resource with a change or skip: create, replace, update or remove, with each changed property's old and new value and each skip's reason, in the order `apply` makes them: every create, update and replacement first, then every removal, children first ("The order apply works in" in [13-resource-definitions.md](13-resource-definitions.md)). Unchanged resources with no skips are left out. An ordered kind also has an order entry. The final line counts actions and skipped properties; warnings go to standard error. Missing write credentials appear as notes on changes, not a separate cookie summary. The plan does not quote purchase prices.

A label of a kind rollout cannot create (a place, a log attribute rule, a plugin) is a skip in the plan, not a create, so `--detailed-exitcode` does not count it: the reason is `rollout cannot create a <kind>: create it on Roblox, then run rollout import`, or, for a kind that cannot be listed, `adopt an existing one with rollout state bind <address> <id>`. For a kind whose label is its ID, a label that cannot be an ID is skipped with the builder's reason. A create that lacks a required request field is skipped with a reason such as `Roblox requires name: set passes.vip.name`. Apply checks the built body again and does not send a call that lacks required fields (`not sent: Roblox requires ...`). A write that answers HTTP 200 but reports a failure at the definition's `failed` pointer is failed too. All writes are untested against Roblox.

## Outputs for game code

Game scripts need the IDs of passes, products and badges. `rollout outputs --env <name> --format luau` prints a module mapping each label to its ID for the chosen environment. Mantle users asked for a better outputs format (issue #132) and for generated code (issue #178).

## Differences from Mantle's commands

| Mantle | rollout |
|---|---|
| `deploy` | `apply`, with `plan` as the dry run. |
| `diff` | `plan`. It compares against live values, not against a state file. |
| `destroy` | Not planned. Roblox cannot delete most resources, and rollout does not create the experience. |
| `import` | `import`, which also writes the project file. Mantle's wrote only state. |
| `state download`, `upload` | `state pull` and `push` copy rollout snapshots between the local folder and the Roblox data store. They do not convert Mantle state. |
