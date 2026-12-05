# The project file

`rollout.yml` describes the experience you want. This page is the reference for what rollout reads from it today. [Getting started](getting-started.md) shows one in use.

A project folder looks like this. Only `rollout.yml` is required.

```
my-game/
├── rollout.yml       the project file
├── maps/forest/      fragments of the project, if you split it into files (optional), such as
│   ├── map.place.yml     a place's settings next to its map; see "Splitting the project into files"
│   └── forest.rbxl
├── assets/           files that rollout.yml points at (import puts them here)
├── patches/          your own fixes for Roblox API changes (optional)
├── .rollout/state/   local state, if `state: local` is set; one folder per environment
└── .env              credentials; never commit this
```

## The shape of the file

```yaml
environments:
  staging:
    universe: 6789012345
    branches: [dev, dev/*]
  production:
    universe: 5678901234
    branches: [main]
    overrides:
      experience:
        visibility: public

auth: key-only        # optional
state: datastore      # optional, and the default; local keeps state in .rollout/state/

experience:
  visibility: private
  devices: [desktop, mobile, tablet]

places:
  start:
    name: Harbor Run
    file: build/harbor-run.rbxl

passes:
  vip:
    name: VIP
    price: 499
    icon: passes/vip.png
```

The top-level keys are `environments`, `auth`, `state`, and one key for each **section** (`experience`, `places`, `passes` and so on). The file is read as YAML. `environments` is required.

A top-level key that is not `environments`, `auth`, `state` or a known section is an error when you run `plan` or `apply`: `unknown section; known sections: ...`.

A section, or a label under it, can take what it holds from another file with `$include`: see [Splitting the project into files](#splitting-the-project-into-files).

## Environments

An **environment** is one target experience. Each has a name you choose and:

| Key | Meaning |
|---|---|
| `universe` | Required. The experience's universe ID, as a number or a string of digits. |
| `branches` | Optional. A list of git branch patterns. |
| `overrides` | Optional. Values that replace the base project's for this environment. |

Any other key inside an environment is an error.

rollout does not create experiences. Create the experience on Roblox, then name its universe ID here. The staging and production environments above are two separate experiences managed from one file.

### How an environment is chosen

| Command | How it picks |
|---|---|
| `plan`, `apply`, `doctor` | `--env <name>` if given. Otherwise the first environment, in file order, with a `branches` pattern that matches the current git branch. |
| `import`, `outputs`, `state ...` | `--env <name>` is required. These never use the branch. |

A branch pattern matches the whole branch name. `*` matches any run of characters, including `/` and nothing. `?` matches exactly one character. Everything else matches itself. So `dev/*` matches `dev/login/fix`, and `main` does not match `main2`.

When the branch is known and no environment matches it, `plan` and `apply` print ``No environment deploys from branch `x` (environments: production, staging). Nothing to do. Pass --env to choose one.`` and exit 0. When the branch cannot be known, they exit 1 with an error that says to pass `--env`: the folder is not in a git repository (or git cannot be run), or git is on a detached HEAD, as in many CI checkouts. In scripts, always pass `--env`.

Branch detection runs git in the project folder. `--env` naming an environment that is not in the file is an error that lists the known ones.

### Overrides

`overrides` has the same shape as the sections. It is merged into the base project for that environment only:

- Where both sides are maps, they merge key by key.
- A value in `overrides` replaces the base value.
- Lists are replaced, not joined.
- `null` removes the key from that environment.
- A label that exists only in `overrides` is added in that environment.

```yaml
overrides:
  experience:
    visibility: public
    socialLinks:
      discord: null
```

Removing a label with `null` has the same effect as deleting it from the file: if it is in state, the plan shows a removal (see below).

#### Importing a second environment

`rollout import --env <name>` into a project that already describes another environment does not change the shared sections. It works out what the project already says for that environment (the shared sections with its overrides applied, as `plan` sees them), compares each property it read, and writes only what differs into `environments.<name>.overrides`, at the same section, label and property. Equal values, including a map with its keys in another order or `1` and `1.0`, write nothing. A resource that exists on that experience and not in the shared sections is written into the overrides whole. A resource the shared sections have and the experience lacks is left alone: the next plan for that environment offers to create it. A value already in the overrides that no longer matches Roblox is replaced with the live one. Afterwards `rollout plan --env <name>` reports no changes for what was imported, and the plan for every other environment is what it was. A shared label stands for each environment's own item: a custom signal found in this environment's scoring configuration (`cfg-stage/skill`) is the shared label `skill` of the project (`cfg-prod/skill`), and the import writes `customSignals.skill.scoringConfiguration` into the overrides, so the plan for this environment has nothing to do. **An import never guesses which label an item is.** A found item takes the label whose values make its ID exactly, in project order, first. A label takes it by substitution (only the signal's configuration, or an entry's table, may differ) only when the label's own place is not one this environment has (a table it lists, a scoring configuration Roblox returned, even one with no signal in it) and no other label could be the item and no other item that label; when more than one could, none is taken, the item gets a new label (`skill2`) and a note says which labels it could have been. So two signals of one name in two configurations are never crossed, a re-import of the first environment (every import is an additional one in a project with two environments) never moves a label still to be made to another configuration, and a signal of another name gets a new label. **Each environment needs a table of its own for localization entries.** A table that two environments' projects resolve (the same `table` after overrides) is held in every one of them, whatever their order in `environments`: an import lists none of it and binds none of its entries, and a plan holds every entry in it (`a table that is named by the environments production and staging ... Each environment needs a table of its own`), so that no environment changes or deletes what another manages. Give each environment its table as an override (`environments.staging.overrides.localizationEntries.<label>.table`) for each entry, then import. The first import into an empty folder, or into a project with one environment, writes the shared sections as before. When a value is written for a resource whose fragment was found by a path that names a variable, import warns of it: see [Import](#import) under splitting the project into files. **When an import gives an item a label of its own because more than one label could take it, its `(label)` note says what the next plan does with the labels that stay unbound**: for a custom signal, that it holds the create of each (a configuration this environment does not list is not called into), and says to give the label its own configuration as an override; for another kind, that it creates each from the project's values in the place the project names for it. **Another environment's table is not worked out from this run's fragments.** A fragment whose include path names an environment variable (`l10n/${SET}/*.localizationEntry.yml`) holds, in this run, the files this run's value finds, and another environment's own run finds others, so rollout cannot tell which table that environment gives such an entry: it works another environment's tables out only from its overrides, from labels written in `rollout.yml` and from fragments whose path names no variable, and says so in a note when it leaves an entry out (`the tables of other environments are not worked out for localizationEntries.play: ...`). Give each environment its table as an override, which does not depend on a variable, and it is checked; until then an entry that comes from a fragment chosen by a variable is not held for sharing a table with another environment, whatever the other environment names.

## `auth`

```yaml
auth: key-only
```

`allow-cookie` is the default. `key-only` stops rollout from ever sending a cookie, even if one is set. A property that needs a cookie to read is skipped in `plan`; a change that needs one only to write stays in the plan with an `apply will skip this` note. Apply skips that call with the reason, and `rollout doctor` reports that the project needs a cookie. See [Authentication](authentication.md).

## `state`

```yaml
state: local
```

`datastore` is the default, and leaving out `state` means it. It keeps each environment's state in its `universe`, in the data store named `rollout`, under the entries `state` and `lock`, and does not read or write the local state folder. `local` keeps state in `.rollout/state/<env>/` instead. No other setting is accepted. This is a top-level setting for all environments, not a resource section or an environment override. `rollout init` writes `state: datastore`, with a comment that names `state: local`. The project `rollout import` makes in an empty folder has no `state` key, so it keeps its state in the data store too; to keep it in the folder from the start, make `rollout.yml` first with `state: local` in it (`rollout init` writes one to edit), then import.

**The data store backend was checked against Roblox on 2026-12-01.** More than a hundred saves, applies started at the same moment, a dead run's lock, a rollback and a restore; see [State](state.md#where-it-is-kept). No command warns about it. Two and three applies started at the same moment were tried: one applied each time and the others were refused before sending anything. Roblox keeps about one entry revision per hour, so `state history` and `rollback` reach back by the hour, not by each save. Each machine or CI run needs `ROLLOUT_API_KEY` with read and write on the experience's data stores, including for `outputs` and the `state` commands; with no key, or when Roblox refuses it for the data store, the error says to grant the key that access or to add `state: local`. `rollout doctor` lists the required data store scopes from the spec and reads the state entry with the key. With `state: local`, the state commands continue to work without credentials or requests.

**A project that has state in its folder is not moved.** Local state used to be the default. When `state` is left out, `.rollout/state/<env>/` holds state for the environment in use, and the data store holds none, a command that reads state stops before it reads any of Roblox's resources, exits 1, and says to add `state: local` to keep the state where it is, or to run `rollout state push --env <env>` to move it. See [State](state.md#a-project-that-has-state-in-its-folder).

Changing the setting does not move existing state. Run `rollout state push --env production` to copy the local snapshot to the data store, then leave out `state` or select `datastore`. Run `rollout state pull --env production` to copy back, then select `local`: leaving it out would mean the data store. Both commands accept `--project <dir>`, always need the API key, and use those directions whatever the setting says. They refuse an empty source or an occupied destination. `--force` allows replacing the destination as a new revision, still under its lock and version check. The source is kept. See [State](state.md) for the workflow and limits.

## Sections and properties

Each section holds one kind of resource. There are thirty-four built-in kinds. The [resource reference](reference.md) lists every built-in section and property, its type, allowed values, default, cookie requirements and lifecycle, with YAML examples. It is generated from the definitions in `resources/`. The [README coverage table](../../README.md#what-rollout-implements-today) marks the properties that completed a write/read-back round trip in the sandbox on 2026-12-01 as `verified`; the rest remain `documented` or `probed`.

There are two shapes of section.

**`experience`** is one experience, with no labels. Its properties go straight under the key:

```yaml
experience:
  visibility: public
  privateServers:
    price: 0
  socialLinks:
    discord:
      title: Join the Discord
      uri: https://discord.gg/example
```

A property written in the tables as `socialLinks.discord.title` is nested maps in the file, as above.

**Every other section** is a map from label to properties:

```yaml
passes:
  vip:
    name: VIP
    price: 499
```

Rules that apply everywhere:

- **What you do not write is not managed.** A property missing from the file is left as it is on Roblox. Plan does not compare it and apply does not change it.
- **Unknown properties are errors**, with a suggestion where one is close: `error: passes.vip.pric: unknown property; did you mean `price`?`. This is checked before reading the managed resources; data store state may already have been read.
- **Properties with ❌ in the Write column cannot be set.** The experience's `name` and `description` are examples. Setting one is an error that says so, with its location: `rollout cannot write this property: it is read-only (Roblox only reports it, or is known to refuse a write to it); remove it from rollout.yml`.
- **Values have types.** `price: abc` is an error, with its location, before reading the managed resources. Enums take the names in the definition (`visibility: public`), not Roblox's raw values. A `flags` property, such as `devices`, takes a list of the members that are on, and a member the list leaves out is off. A `json` property takes a whole, non-null YAML value, such as an event's categories or a config's entries; nested nulls are allowed. A change sends the whole value, and its field names are Roblox's own. See the [resource reference](reference.md) for what each property accepts.
- **There are no pass-through fields.** A key named `extra` under a resource is an error, like any unknown property: `passes.vip.extra: rollout has no pass-through fields. To use a field rollout does not know, add it as a property in a patch file under patches/ (see docs/guide/when-roblox-changes.md).` See [When Roblox changes](when-roblox-changes.md).
- **A property with a 🍪** needs the cookie. See [Authentication](authentication.md).

## File properties and paths

A `file` property, such as a place's `file` or a pass's `icon`, is a path to a file on disk. Paths are relative to the project folder (the folder holding `rollout.yml`, or `--project`). In a fragment, they are relative to the fragment's own folder instead: see [Splitting the project into files](#splitting-the-project-into-files).

```yaml
places:
  start:
    file: build/harbor-run.rbxl
passes:
  vip:
    icon: passes/vip.png
```

rollout keeps a hash of each file it has uploaded or imported, in state. In a plan, a file shows as a change when:

- it has never been uploaded by rollout (`not uploaded by rollout yet`);
- its contents changed since (`the local file changed`);
- Roblox now holds a different upload from the one rollout recorded (`changed on Roblox since the last apply`).

A file that does not exist on disk stops the whole plan with an error that names the resource and property.

`rollout import` writes downloaded files to `assets/<section>/<label>/<property>.<extension>`, for example `assets/passes/vip/icon.png`. It does not overwrite a file already at that path unless you pass `--overwrite-files` (a file there that has the bytes Roblox serves is kept and recorded, where state has no record of it), and `--no-files` skips downloads. **Import never records a download over the file record of a label state binds** when your project names that property's file at another path: it makes no download for it, says so in its output (`state already holds a file record for this property (the hash of the file that was uploaded or imported for it and the identity Roblox gave, not a path), and the project names art/vip.png, which that record may not be for, so the record is left as it is`), and the next plan has no change for it; with `--overwrite-files` the download is written to the path above and still recorded as nothing. Place files are only uploaded by `apply --publish`.

When the project already describes another environment, `rollout import` keeps each environment's files apart: it writes them to `assets/<environment>/<section>/<label>/<property>.<extension>`, for example `assets/staging/passes/vip/icon.png`, and the environment's `overrides` point at them. A downloaded file that is byte for byte the one the project already names for that property is not kept twice: there is no copy and no override, and the environment's state records the existing path. See [Importing a second environment](#importing-a-second-environment).

## Splitting the project into files

A project can be built from several files, as Rojo's `*.project.json`, `*.model.json` and `*.meta.json` are. A place's name and description can sit in a file next to its map, each badge can have a file of its own, and a folder of passes that only some environments want can be left out of the others. `rollout.yml` joins the files with `$include`:

```yaml
# rollout.yml
places:
  start:
    $include: "maps/${MAP}/map.place.yml"
badges:
  $include: "badges/*/*.badge.yml"
passes:
  $include:
    - "shop.passes.yml"
    - { path: "seasonal/${SEASON:-none}/*.pass.yml", optional: true }
experience:
  $include: "game.experience.yml"
```

```yaml
# maps/forest/map.place.yml, next to forest.rbxl
name: Forest Run
file: forest.rbxl        # relative to this file's folder
```

With `MAP=forest`, `places.start` is the place that `maps/forest/map.place.yml` describes. Each `*.badge.yml` one folder down under `badges/` is a badge. `shop.passes.yml` holds several passes, and each `seasonal/<SEASON>/*.pass.yml` one. The experience's settings are in `game.experience.yml`. A file that holds part of the project is a **fragment**.

Everything else works as it does for a project in one file, and a project with no `$include` is read exactly as before.

### What a fragment is called

The name says what the file holds, as a Rojo file's does:

| File | Holds |
|---|---|
| `<name>.<kind>.yml` | One resource of that kind: its properties, as they are written under a label in `rollout.yml`. `kind` is the name of the section in the singular: `place`, `pass`, `badge`, `customSignal`, and `experience` for the experience. It is the `kind` of the kind's file under `resources/`, and what `rollout plan --json` calls each resource's `kind`. |
| `<name>.<section>.yml` | Several resources: a map from label to properties, as it is written under the section in `rollout.yml`. `section` is the key of the section, as the [resource reference](reference.md) names it: `places`, `passes`, `badges`, `customSignals`. |

```yaml
# vip.pass.yml                  # shop.passes.yml
name: VIP                       vip:
price: 499                        name: VIP
icon: vip.png                     price: 499
                                gold:
                                  name: Gold
                                  price: 999
```

`.yaml` works as `.yml` does. The kind and the section are written in the case the reference gives them. An empty file is a resource with no properties, or a section with no labels. A file whose name says neither is an error, even when a pattern finds it: no file is skipped quietly.

### Where `$include` goes

- **Under a label.** The label's resource is the file's, and the label is the one written in `rollout.yml`, whatever the file is called. `$include` is then the only key under the label. The file must be `<name>.<kind>.yml`, of the kind of that section.
- **Under a section, beside its labels or alone.** Each file adds labels. A `<name>.<section>.yml` file adds the labels it holds. A `<name>.<kind>.yml` file adds one label, the part of its name before `.<kind>.yml`: `vip.pass.yml` is `passes.vip`. That part must be a label with no dot.
- **Under `experience`** (or any section that is one resource and has no labels): a `<name>.experience.yml` file holds its properties, and `$include` is the only key.

Nowhere else. An `$include` at the top of the file, under `environments`, in `overrides` (as a key of a section, or of one of its labels, which is where an include would go), at the top of a fragment, or under a label of a file of several resources, is an error that says where: an environment is written in `rollout.yml`, an override changes a value by its address, and a fragment cannot include another. A key named `$include` deeper in than that is not an include. Inside a property's value (a config's `entries`, or any `json` value, whose keys are yours) it is data, as it was before fragments; under a property that takes no such key it is an unknown property, which the checks of properties name (`passes.vip.socialLinks.$include: unknown property`). In `overrides` the file is read before its sections are known, so a key one level under any section is read as under a label, `experience` too.

Beside labels, the labels of an included file come where `$include` is written, so the section keeps the order of the file.

### The value and the path

The value of `$include` is a path, a map `{ path: <path>, optional: <true or false> }`, or a list of those. Under a label or under `experience` it names one file, so it cannot be a list.

A path is:

- **Relative to the folder that holds `rollout.yml`**, or `--project`, and written with `/` on every system. An absolute path, a `\`, an empty path and `**` are errors. A `..` goes up a folder, so a project can include a folder beside its own.
- **Filled in from the environment.** `${NAME}` is the environment variable `NAME`, from the shell or from `.env`, which are read as [Authentication](authentication.md) says. `${NAME:-text}` is `text` when `NAME` is not set or is empty. A name is letters, digits and underscores, and does not start with a digit, and it is matched exactly, with its case, on every system: `${Map}` is not `MAP`, though Windows, which ignores the case of a variable's name, would give a program that asked it the value of `MAP`. That holds between the shell and `.env` too: a variable set in the shell wins over `.env` by its exact name, so a `season` in the shell is not `SEASON`, and neither hides the other's value. A variable that is not set and has no default is an error that names the variable and the include, found before any file is read. An empty variable counts as not set for `${NAME}` too, so a stray `MAP=` cannot quietly turn `maps/${MAP}/map.place.yml` into `maps/map.place.yml`; write `${NAME:-}` for a value that may be nothing. A value with a space, a tab or a line break at its start or its end, or with any control character or format character in it, is an error that names the variable and the include and says what kind of character is wrong, with its code point, and where (`the environment variable `SEASON` has a line break at its end`, `has a format character (U+200B) at its end`). A format character is one that Unicode lists in its category `Cf`, and most show nothing: a zero-width space (U+200B, which chat and web pages put in pasted text), a byte order mark (U+FEFF, which a file saved by a Windows editor starts with), a soft hyphen (U+00AD), a word joiner (U+2060), a direction mark (U+200E). It is not trimmed, and not used as it is: a path with a character nobody can see in it finds nothing, and an `optional` include would then plan to remove what its fragments hold. A newline pasted with a CI secret is the usual cause. The message never shows the value, so a variable that holds a secret is not printed by it. Nothing else is refused: letters of other scripts, combining marks and emoji are part of a name as they are. A name that needs a format character (a zero-width non-joiner in Persian text) is written in the path itself, whose own text is not checked, and not set in a variable. What a variable holds is part of the path: a `/` in it makes folders, and a `*` in it is a star.
- **A pattern, when it has a `*` or a `?`.** `*` matches any run of characters within one name and `?` matches one character; neither crosses a `/`, and there is no `**`. So `badges/*/*.badge.yml` finds the badges one folder down, and `badges/*/*/*.badge.yml` those two folders down. As in a shell, a `*` does not match a name that starts with a dot (`.git`, an editor's leftovers) unless the pattern starts with one too. `[abc]` and `{a,b}` are not patterns: they are those characters.
- **Every name is matched exactly, with its case, on every system.** Rollout finds each name of a path in the listing of the folder above it, a folder's name with no `*` or `?` in it too, and does not hand it to the file system, which ignores case on Windows and macOS and honours it on Linux. So `Seasonal/*.pass.yml` finds nothing where the folder is `seasonal/`, on every system, and a path finds the same files on a person's machine and in CI. Left to the file system, the path would find the fragment on one and nothing on the other, and with `optional` the plan in CI would take what the person's machine made out of the project. A name that differs from one that is there only in case is not a match, and nor is a pattern that matches only when case is ignored (`seasonal/${SEASON}*/*.pass.yml` with `SEASON=Winter`, where the folder is `winter`). When that leaves the include with nothing, the error says what it would have found: `Seasonal/snowball.pass.yml: no such file; did you mean seasonal/snowball.pass.yml?`, and, for a pattern, the folder or the file as it is there with the rest of the path as written (`did you mean seasonal/winter/*.pass.yml?`). An `optional` include that finds nothing for that reason is an error too, not a note: see [When a path finds nothing](#when-a-path-finds-nothing).
- **A folder that a path walks is read whole, and an entry in it that cannot be examined stops the plan where its name could be the one the path is looking for.** Each folder on the way to the files is listed. An entry that cannot be examined is a link (a symlink, or a junction on Windows) whose target is gone, as in a sparse checkout, an entry the system will not describe, or a name that is not valid text. What it is does not matter to a path that cannot be looking for it, so the walk looks at its name against the name or the pattern the path has at that level: if the entry is called the name written there, or its name matches the pattern written there (a name that starts with a dot only by a pattern that starts with one), whatever lies behind it could be a fragment, and the plan stops with an error that names the entry and says why. It is never left out in that case, since what lies behind it would then read as taken out of the project, and the plan would offer to remove it. Any other entry is passed over, since nothing the path could find is behind it: an editor's lock file (`.#rollout.yml`, which Emacs makes a link that never resolves), a `result` or `bazel-*` link, a link into a submodule that is not checked out, in a folder that a path of other names goes through. A name that is not valid text is decided on its lossy form, in which each part of it that is not text counts as the one character U+FFFD (`�`): a `*` or a `?` matches it, and a name written in a path does not, so it stops a path whose pattern matches that form and no other. A folder that cannot be listed at all (one nobody may read) stops the plan wherever it is, since the path goes through it. A link that works is followed as the folder or the file it points to. Only files and folders are looked at: a socket, a pipe or a device is neither, and is passed over.
- **Taken in the order of the paths.** The files a pattern finds come in the order of their paths, name by name, so the labels are in a fixed order whatever order the system lists a folder in.

### When a path finds nothing

A path with no pattern that names no file, a path that names a folder, and a pattern that finds no file are errors:

```
error: <project>/rollout.yml: invalid project: badges.$include: badges/*/*.badge.yml matched no files; if that is all right, write it as { path: ..., optional: true }
```

A fragment that goes missing must not read as its resources being taken out, which the plan would offer to remove. That holds for a folder that was renamed, for a name written in another case and for a variable that is wrong.

`optional: true` lets an include under a section find nothing, when nothing is near what it names. It adds no labels then, and the plan prints a note every time it does, so that nobody takes the files that are missing for a project that is complete:

```
rollout plan: production (universe 100)

note: badges/*/*.badge.yml (optional) matched no files

Plan: no changes.
```

The note names the path as it was searched, with its variables filled in (`seasonal/none/*.pass.yml (optional) matched no files`), and `--json` has the same notes under `notes`. A path with no pattern may be optional too: it names at most one file. An include that finds files says nothing. A label or `experience` needs its properties, so `optional: true` under one is an error.

`optional` is for an absence, and a name or a pattern that finds something only when case is ignored is not that. With `SEASON=Winter` where the folder is `winter`, whether the path names the folder plainly (`seasonal/${SEASON}/*.pass.yml`) or by a pattern (`seasonal/${SEASON}*/*.pass.yml`, `seasonal/${SEASON}-*.pass.yml`), the include finds nothing and knows why; it is a mistake in the path or in a variable, and a plan that went on would read what the folder holds as taken out of the project, and `apply` would remove it. So an `optional` include that finds nothing but has such a near match is an error, as the miss of an include that is not optional is, with the guess:

```
error: <project>/rollout.yml: invalid project: passes.$include: seasonal/${SEASON:-none}/*.pass.yml (as seasonal/Winter/*.pass.yml) matched no files; did you mean seasonal/winter/*.pass.yml? `optional` allows an include to find nothing, not to miss a name that is there in another case: that is a mistake in the path or in a variable, and what the files hold would read as taken out of the project. Write the name as it is there
```

The guess is made from the listings the walk has already read, so it costs no further read, and it is for an include that finds nothing: one that finds some files says nothing of a name that differs from them only in case. It names an entry of the kind the path wants at that level (a folder where a folder is wanted), and, as in a shell, a name that starts with a dot only for a pattern that starts with one. An entry that cannot be examined gives no guess, since nothing can be seen of it: a link whose target is gone, whose name matches the name or the pattern only when case is ignored, is passed over, and the include finds nothing as it did.

### Paths inside a fragment

A `file` property in a fragment, such as a place's `file` or a pass's `icon`, is relative to the fragment's own folder, so a place's settings can sit beside its map and move with it. Paths written in `rollout.yml` stay relative to the project folder. The plan shows a fragment's file as the project folder sees it (`maps/forest/forest.rbxl`). An absolute path is left as it is, and no other property is a path.

### One file for each label

A label is defined in one file. A label defined in two places, in `rollout.yml` and a fragment or in two fragments, is an error that names both files, and so is a file that is included twice:

```
error: <project>/rollout.yml: invalid project: passes.vip: this label is defined in rollout.yml and in shop.passes.yml; a label is defined in one file
```

Two files of one name in two folders (`a/vip.pass.yml` and `b/vip.pass.yml`) are both `passes.vip`, so name a file for its label. One fragment may be the resource of two labels. A fragment of the wrong type for where it is included, such as a place file under `passes` or a file of several passes under a label, is an error that says what that place takes.

### Environments and overrides

Environments are written in `rollout.yml`, and so are their `overrides`. An override is applied on top of the project once its fragments are in, by address (`places.start.name`), whichever file the resource came from, by the rules in [Overrides](#overrides). So production can change a place's name without a copy of its file.

### Errors name the file

An error about a value that came from a fragment (an unknown property, a value of the wrong type, a read-only property that is set) gives the address, then the fragment:

```
error: passes.vip.pric (from shop.passes.yml): unknown property; did you mean `price`?
```

A value that an override set came from `rollout.yml`, so its error names no fragment. A problem with a file itself (it is not YAML, it is not a map, a label has a dot in it) names the file and the `$include` that found it.

### Import

`rollout import` writes only `rollout.yml`. It writes every `$include` back as it was written. It never writes into a fragment and never copies a fragment's resource into `rollout.yml`. A resource that came from a fragment, and that import would have added something to, is left as it is, and import says so:

```
Notes: 1
  places.start comes from maps/forest/map.place.yml; import left it as it is
```

A resource that is new, or that `rollout.yml` holds itself, is merged as it always was. [Importing a second environment](#importing-a-second-environment) writes that environment's differences into its `overrides` in `rollout.yml`, for a resource of a fragment too.

**Run import with the values of the variables the plan and apply use** (CI's), since it reads the project with the variables of whoever runs it. A path that names a variable finds other files under other values: with `SEASON=summer` for the person and `SEASON=winter` in CI, `seasonal/${SEASON}/*.pass.yml` finds summer's fragments and not winter's, whether or not it found any, and a resource that a winter fragment defines then looks new to import. An `optional` include that finds nothing hides what it finds under CI's in the same way. Import writes the resource into `rollout.yml`, where a plan run with CI's values stops (`passes.gold: this label is defined in seasonal/winter/gold.pass.yml and in rollout.yml`); or, for a second environment, whole into that environment's `overrides`, where it lies over the fragment by its address, so that the fragment's edits no longer reach that environment. Import does not refuse, and does not leave the label out, since a label that is left out while its item is bound is planned as a removal. A resource that the folders of both values define is not new to import: it compares what Roblox has with the file it found, and for a second environment writes what differs into that environment's `overrides`, at the property (`passes.gold.price`), which holds that environment to that value from then on. The same happens for a label whose file the path names by a variable (`gold: { $include: "shop/${TIER}/gold.pass.yml" }`) when the person's `TIER` is not CI's. It says what has happened:

- It prints each note that reading the project made, as the plan does, under its heading: `note: seasonal/none/*.pass.yml (optional) matched no files`.
- For each label it adds to a section (or to an environment's overrides of a section) that has an include whose path names a variable, whether or not that include found files in this run, it prints a warning that names the label and the include, as written and as it was searched, and says that under other values of the variables the path names the label may be a fragment's, and to run import with the values the plan uses:

```
warning: passes.gold was added to rollout.yml, and `passes` has an include whose path names a variable: seasonal/${SEASON:-none}/*.pass.yml (as seasonal/summer/*.pass.yml). Under other values of `SEASON`, passes.gold may be a fragment's, and a plan run with those values would then stop, since a label is defined in one file. Run rollout import with the values the plan uses.
```

- An include whose path names no variable is warned of only when it is `optional` and found nothing, since what it finds does not change with who runs import: the warning says that a plan run where its folder holds files may find the label in a fragment.
- For each resource of a fragment that a second environment's import writes values for into that environment's `overrides`, when the include that found the fragment's file has a path that names a variable (whether that include is under a label, under a section or under `experience`), it prints a warning. It names the resource, the fragment it read and the include, as written and as it was searched, and the values it wrote; says that they would hold the environment to these values, so that edits to the fragment would no longer reach it for them, and that under other values of the variables the path may find other files; and says to run import with the values the plan uses:

```
warning: passes.gold comes from shop/silver/gold.pass.yml, which an include whose path names a variable found: shop/${TIER}/gold.pass.yml (as shop/silver/gold.pass.yml). Import wrote the values of `price` into environments.staging.overrides. That would hold staging to these values: edits to the fragment would no longer reach staging for `price`. Under other values of `TIER` the path may find other files, and a plan run with them would read those. Run rollout import with the values the plan uses.
```

The override is written all the same. This is said for every override written for such a resource, including one written under the values the plan uses, since import cannot tell them apart: there the override is the environment's own, and the warning is a reminder that it now holds the environment to the value. A resource found by a path that names no variable is not warned of.

After a warning about a label, take the label out of `rollout.yml` (or out of the environment's `overrides`) and run import again with the values the plan uses. After one about values, take those values out of the environment's `overrides` and run import again with the values the plan uses: it then writes only what the environment differs in from the fragment the plan reads.

### What changing the files changes

A split project is read from the file system, so editing the files edits the project. Three things look like tidying and are not, and a job that applies unattended should be set up knowing them.

- **Renaming or moving a fragment that a glob labels by its name renames the label.** With `passes: { $include: "shop/*.pass.yml" }`, `shop/vip.pass.yml` is `passes.vip`. Renamed to `shop/vip-pass.pass.yml` it is `passes.vip-pass`: a new label, and `passes.vip` is gone from the project. The plan shows a create and a removal (`- passes.vip (remove)`, which takes the pass off sale), and nothing in it says that a file was renamed. That is the rule for any label ([Labels](#labels)), so the answer is the same: run `rollout state mv passes.vip passes.vip-pass --env <name>` first, then rename the file. A fragment under a label (`vip: { $include: "shop/vip.pass.yml" }`) can be renamed or moved freely, since its label is the one written in `rollout.yml`.
- **A `<name>.<section>.yml` file that has been emptied of its labels removes them all.** An empty file, or one with only comments, is a section with no labels, which is a valid project; so a file that was truncated, or that a bad merge emptied, reads as taking its resources out, and the plan offers to remove each. A file that is missing is not the same case: it stops the plan, as a path that finds nothing does (unless its include is `optional`, which says so in a note). A job that applies with `--yes` has nobody to read the `-` lines, so run `rollout plan` on a pull request, where a change to a fragment is read.
- **Keep links out of the folders a pattern walks, and run import with the values the job uses.** A link is followed as what it points to, so what a path finds depends on where the link points on that machine: the same checkout can find other files, or, where the target is not checked out, stop the plan, on a person's machine and in CI. A link whose target is gone stops the plan when its name could be one that the path is looking for at that level (it is the name written there, or the pattern written there matches it), and the error names it, which is the safe outcome; but a job that stops on it needs somebody. A link that no name or pattern of an include could reach stops nothing and is passed over: an editor's lock file (`.#rollout.yml`), a `result` or `bazel-*` link, a link into a submodule that is not checked out, in a folder that a path of other names goes through. For import, see above.

A job that applies unattended should also **stop on a plan that has a note.** An `optional` include that finds nothing is not an error: the plan goes on with the project as it was read, which has none of what the include would have found, and says so in a note (`note: seasonal/none/*.pass.yml (optional) matched no files`). With nobody to read it, `apply --yes` would apply that plan, and a resource that only the missing files held would be planned for removal. The note is the plan's only word about it, so let the job read it. `rollout plan --json` has the notes under `notes`, a list that is there only when the plan has a note (`rollout apply --json` has it as `plan.notes`), so a job stops when the key is there:

```
rollout plan --env production --json | jq -e 'has("notes") | not'
```

`jq -e` exits 1 when that prints `false`, which a plan with a note does. The worked deploy job in [Continuous deployment](continuous-deployment.md#example-github-actions) has a step that does this before `apply`.

### Every command

`plan`, `apply`, `import`, `doctor`, `check --project` and `outputs` read the project with its fragments in, with the same variables, so a project that does not resolve is an error from each of them. So are the `state` commands that take a label as an argument (`bind`, `unbind` and `mv`): a label that a fragment holds is a label of the project. The other `state` commands (`show`, `history`, `unlock`, `rollback`, `push` and `pull`) need only the environments and where state is kept, which `rollout.yml` itself says, so they read the project without resolving its fragments, and a project whose fragments do not resolve can still be unlocked, looked at and rolled back. `outputs` and `state` do not use the sections, and load the resource definitions only when the project has an `$include` (and `state` only for the commands that take a label).

## Labels

A **label** is the key under a section: `vip` in `passes.vip`. The plan and the apply report call the resource `passes.vip`, and `rollout outputs` gives your game scripts the Roblox ID under that name.

For most kinds, rollout finds a resource by state, which records the ID each label stands for, rather than by its name on Roblox. That has consequences:

- **A label in your file that state does not know is planned as a create**, unless required fields are missing or rollout cannot create that kind (see below). Even if a pass with that name already exists on Roblox, rollout does not adopt it by name. To adopt an existing resource, run `rollout import`, which writes both the file and the state, or `rollout state bind passes.vip <id> --env <name>` for a known ID. Assets cannot be listed: bind an existing asset explicitly.
- **Renaming a label is a remove plus a create.** If you change `vip` to `vipPass`, plan shows `+ passes.vipPass (create)` and, after it (removals come last), `- passes.vip (remove)`. Apply would make a second pass and take the old one off sale. To rename a label without that, run `rollout state mv passes.vip passes.vipPass --env <name>` and rename it in the file too; see [State](state.md).
- **Choose labels that are valid names in Luau**, such as `vip` or `fiftyCoins`. Import makes labels in lower camel case from the Roblox name. A label with other characters works, but is awkward in the module that `rollout outputs --format luau` writes.
- **A label cannot hold `~`.** rollout keeps what a replacement left half done in state under the label with `~old` after it (`localizationEntries.play~old=...`), so a label that holds `~` is refused, with its location, where the file is loaded (a section, an override, the name of a fragment or a key in a section file) and by the plan. A label that held `~` before this rule is bound in state: renaming it only in the file would make the next plan remove its item and create another, so the message gives the command that moves the binding, `rollout state mv <section>.<label> <section>.<renamed> --env <name>` (`rollout state mv passes.vip~gold passes.vip-gold --env <name>`), to be run for each environment.

Some kinds use the label itself as the Roblox ID (`id: label` in their definitions): a config repository under `configs`, a language under `languages`, a translation under `translations`, the users, groups and group roles who may translate, under `translators`, `translatorGroups` and `translatorGroupRoles`, and a homepage personalization configuration, under `homepagePersonalizations`. Use the repository's exact name, such as `InExperienceConfig`, the language code, such as `es`, the numeric ID of the user, group or role, such as `156`, or the ID Roblox gives the configuration, as written. These are Roblox names, not labels you can freely rename. rollout finds them by that name, whatever state holds: a language, a locale, a translation or a translator is looked up in its filtered list, and a config is read by its repository name, with a 404 planning its first publish. `rollout import` reads a config repository you have named in the file. `rollout state bind` accepts only the label itself as the ID for these kinds, and `rollout state mv` refuses them. Because the label is the ID, a label that cannot be one (`alice` under `translators`, which takes a numeric ID) is shown in the plan as a skip with the reason, and nothing is planned for it.

```yaml
languages:
  es: {}
translations:
  es:
    name: Carrera del Puerto
    description: Corre por el puerto.
```

The translation's code must be a language the experience supports. The source language belongs to the experience itself: set `experience.sourceLanguage`, and use the start place's `name` and `description` for its text. Do not put the source language under `languages` or `translations`. Both lists exclude it, so naming it there would plan a create on every run. A language brings its locales with it: adding Spanish made Roblox list `es_es` and `es_mx` as its locales, and Roblox refused to add a locale on its own (seen live on 2026-12-01), so rollout manages languages and not locales. Import preserves language codes exactly. State still records these items when imported, created or first updated, so removing a recorded item from the file is noticed.

## Configs and thumbnails

A config change overwrites a draft and then publishes it immediately. For an update, set all three writable values: `entries`, `conditionalRules.rules` and `conditionalRules.rulesOrder`. They are written together even when only one changes. A value you leave out of the project (a config managed for its rules only leaves out `entries`) is not cleared and is not taken from the plan's read: the call carries it as Roblox has it just before the call (apply reads it then; the plan says so in a note), so a value Roblox changed since the plan (a completion in the same run publishes the winner's into `entries`) is the one sent; if it cannot be read, apply skips the change so the overwrite cannot clear an unmanaged value. First publish, an entry change and its removal were seen live in the sandbox on 2026-12-01. **While an in-game config experiment runs (round 43),** Roblox refuses a whole overwrite of `InExperienceConfig`, even when the only change is a key the experiment does not use (seen live on 2026-12-04: `HTTP 400: Configuration is used by active experiment <id>.`), and accepts a partial update of the other keys. So when an experiment Roblox lists as running (whether or not `experiments` names it) has a variant that uses a key of the repository, rollout updates it in part: only the entries that change, an entry you took out as removed, then the publish. A change to a key the running experiment uses is held, with a note naming the experiment and the key, until the experiment ends; the other entries of the same change go. A change to `conditionalRules` is held while one runs (not tried). A partial update merges into the draft, and the publish publishes all of it, so rollout first reads the draft (round 44, from what Roblox did on 2026-12-04). **With nothing pending there is no draft: its read answers 404**, the normal state after every publish, and that means nothing is pending: the update goes, with no draft hash. **A draft made by an overwrite holds the whole config, and one made by a PATCH only the entries patched**, so rollout compares the draft's entries and rules with the published ones: the whole published config means nothing is pending and the update goes with the draft's hash; any other draft (including one that holds fewer entries, even when they equal the published values, since an overwrite that dropped an entry cannot be told from a PATCH that left it alone) is held with a note (publish or reset it in the Creator Hub first). Any other failure to read the draft holds it too. After the update and before the publish, rollout reads the draft again and publishes only if it is exactly what the update makes of the draft before it (with no draft before, only the entries rollout sent, one it took away with a null value; with the whole published config before, that config with rollout's changes) and nothing else: if someone started a draft in between, the item fails with a message saying the draft now holds their changes as well as rollout's, that nothing was published, and to publish or reset the draft in the Creator Hub and run again. **Nothing to publish is not a failure:** just before the config's call, rollout reads the published config again, and when it already is what the project asks (as after a completion that rolled out the winner in the same run) it sends nothing and says `already as the project asks`; and when Roblox refuses a publish as an empty draft (`HTTP 400`, code `EmptyDraft`) after rollout's own write, the published config is what rollout wrote, so the item succeeds, says so, and resets the draft that is left (`DELETE .../draft`, quoting the hash of the draft the write made so that a draft someone made since is not deleted; a warning, and the draft left, if that is refused or fails). **A draft that holds exactly rollout's change is rollout's own** (round 46): when the draft's entries are exactly the ones rollout is about to send, each with its value (an entry it takes away as null), and it has no rules, it is perhaps what an earlier run left when its publish failed, so it is published with the update (the plan says `a draft holding exactly this change is pending`), and any other draft still holds the update. The draft checks compare values only, so a pending edit of an entry's description is published with rollout's change. **An entry you name as null is the same as one Roblox does not have**, so an entry that was taken away is not offered again every run. **A draft is rollout's own only in the shape a PATCH leaves** (round 47): its rules are `null` or absent, so a draft an overwrite made (rules `{}` and `[]`) is held even when its entries are what rollout is about to send. **A change that would undo the winner of an experiment that was completed is held** (see "After a completion" under Experiments); the other entries go as the whole call, with that key as Roblox has it, and so does a change to the rules beside it: **a held key is never sent with your value**, by the whole call or by anything sent with it, and a change that cannot be sent with the kept map holds the item with nothing sent. **A whole call leaves out an entry you name as null** (round 47: an overwrite takes an entry away by lacking it); a partial update sends it as the removal. **If the plan held part of a config item and Roblox has changed since** (the experiment ended, a draft appeared or went, a completion published the winner), apply sends nothing for it and the item fails with `changed on Roblox since the plan (...); run plan again`: apply never sends what the plan you approved held. **One last check before every config write** (round 48): whatever the paths before it did, the last thing apply does before a call that carries `entries` (the overwrite, the partial update, a create) is read the config again and the experiments again, and compare: no key a running experiment uses, no key that holds a kept winner's value, and no key a completion made in this run published may go with any value but the one Roblox has (an entry taken away counts as a value). A completion made in this run must already show on Roblox: if the read does not yet show the winner's value, nothing is sent for the config this run, and the item says `the completion of experiments.greeting is not yet seen on Roblox ...; run again`. A body that would break this is not sent, and the item fails with `the write to InExperienceConfig would have sent rolloutTest as "1" where Roblox has "2" ...; nothing was sent`. If the config cannot be read for the check, nothing is sent and the item is held. With no experiment running, the update is the overwrite, as before. The plan says which it will make. Roblox returned null for no conditional rules; rollout treats that as empty rules and order.

Roblox keeps a history of what was published to each config. rollout reports it and never writes it: see [A config's history](#a-configs-history). Restoring an earlier revision is not built.

**Roblox refused the per-language upload, alt text, order and delete calls for thumbnails live on 2026-12-01,** and the documented upload with no language returned an ID the thumbnail list does not use. So rollout does not offer these writes: thumbnails are read and imported only. A label under `thumbnails` that is not bound is a skip that says `rollout cannot create a thumbnail`, not a create that would fail; setting `image` or `altText` is an error that says rollout cannot write the property; and removing a bound label forgets it and says Roblox still has the thumbnail. Roblox also refused the source-language upload for `experience.icon`, and no other documented call sets it, so the icon is read and imported only too. A project can put a write back with a patch file. Icons under `icons` were not tried. Thumbnails in the other languages are `localizedThumbnails` (below), and passed live on 2026-12-02. Whether Roblox's list order is the display order remains untested.

## Thumbnails in other languages

**Nothing in this section has been run against Roblox.** It needs the cookie to read the list of thumbnails, since no API key can; the writes take an API key with `legacy-universe:manage`, or the cookie.

`localizedThumbnails` are the experience's thumbnails in every supported language except its source language, whose thumbnails are the read-only `thumbnails` above. Each has a `language`, an `image` and an `altText`; its moderation state is reported and never written.

```yaml
localizedThumbnails:
  hero:
    language: es
    image: assets/hero-es.png
    altText: Un puerto al amanecer
```

- **The label is your choice.** `rollout import` derives it from the alt text, and names a second thumbnail with the same text `hero2`. It writes each `language` and downloads each `image`. Nothing about the label says which language: read the `language` beside it.
- **The language is set when a thumbnail is made.** It is in the path of every call about the thumbnail, and Roblox has no call that moves a thumbnail to another language, or changes its image, so changing either replaces the thumbnail: rollout uploads the new one, then deletes the old one from the language it has. Roblox's document does not say whether a deleted thumbnail can be recovered, and the plan says so under a removal. The language must be one the experience already supports (`languages`): the document lists error 53, Language is not supported for the game, and the plan says so too. A language and its thumbnails can be added in one apply, since languages are made first, and taken away in one apply too: removals run with the last kind first (see [Removing a resource](#removing-a-resource)), so a localized thumbnail is removed before its language, while the language is still supported. That order was seen live for custom signals and the configurations and attributes they use, not for languages and thumbnails.
- **The source language is refused.** Setting `language` to it is a skip with the reason, and nothing is sent: Roblox's list leaves its thumbnails out, rollout would never find the new one, and every run would create another. `thumbnails` has the source language's, which Roblox refused every write for (seen live on 2026-12-01).
- **The alt text is a call of its own,** made after an upload for a new thumbnail. The document lists errors 19 (an empty or too long text) and 20 (a moderated one) for it and does not say what an empty text does, so a change is in doubt, as are the image and the language.
- **The order is not managed.** Roblox orders each language's thumbnails with one call for each language, which a definition cannot say yet: a new thumbnail is shown where Roblox puts it. Order them in Creator Hub.
- **Removing a label from the file deletes the thumbnail.** The language is read from Roblox for the call, and a thumbnail that is no longer listed is forgotten.

## Localization table entries

**Run live on the sandbox on 2026-12-03, twice:** an entry was made, read back, changed (its example and a translation) and removed through rollout, with an API key and no cookie; and, on the second run, a translation was made, changed and taken away, and a create whose translation Roblox refuses left the entry bound with the translation reported not written (both below). All its properties, `translations` included, are marked `verified`. One thing did not work on the second run and is fixed since but has not run again: an update that took a translation away did not write the entry's example sent with it, so the translations to take away now go in a call of their own, after the call that carries the other changes (below). The calls take an API key with the scope `legacy-universe:manage`, or a cookie, and none here needs the cookie. Roblox's document does not say which tables a key can reach: it lists the errors 3 (the table ID is invalid), 4 (the table does not exist) and 14 (the game ID is invalid), and a refusal for a caller without permission, so what a key can reach is known only when a call is made.

`localizationEntries` are the entries of the localization tables an experience uses: a piece of text the game shows, with its translations. An entry names its table by the table's ID, and itself by three parts, as Roblox does:

```yaml
localizationEntries:
  playButton:                                    # the label is your choice
    table: "3f2c0a52-5b0f-4d6a-9c1e-7a5b8e2d4f10"
    key: Menu.Play
    context: Main menu
    source: Play
    example: The button that starts a round
    translations:
      es: Jugar
      fr: Jouer
      de: null                                   # taken away, when Roblox has it
```

- **The table is yours to name.** Roblox's document has no call that reads which tables an experience uses, and none that reads one entry, so rollout cannot find the table for you: you write its ID (a UUID) under each entry's `table`, and rollout lists the tables the project names, one at a time, and finds an entry in what it lists. A table is kept in one form, lower case, wherever it is written (in the project too, for `rollout import`, `rollout check` and the plan): `3F2C...` and `3f2c...` are one table, listed once, and a `table` that is not a UUID is an error that names where it is written (`localizationEntries.playButton.table: expected a UUID, like 3f2c0a52-...; found "my table"`), before anything is read. The document has a call that makes a table (`POST localizationtables/v1/localization-table/tables`; it answers with the table's ID and its asset's ID, and says it does not give any experience access to the table), but **seen live on 2026-12-03 it answered `503 Feature is disabled`, so a table cannot be made with Roblox's documented calls today**; a call that gives an experience access (a cookie); and a call that reads a table by its asset's ID (`rollout api call "GET localizationtables/v1/localization-table/tables/{assetId}" --param assetId=<the asset's ID>`); none lists tables.
  - **Finding the experience's table.** Seen live on 2026-12-03, one documented call answers an experience's automatic table, with the API key: `rollout api call "POST localizationtables/v1/autolocalization/games/{gameId}/autolocalizationtable" -p gameId=<universe>`. It answers the table's `autoLocalizationTableId`, its `assetId` and the automatic-localization settings; write that ID under `table`. **It makes the table when the experience has none**, so run it only when you want the table to exist: it is a POST, and rollout never sends it by itself. It is the one documented way found to learn an experience's table.
  - Whether an experience may use a table is known only when a call is made, so the plan marks `table` in doubt. The sandbox's automatic table took every call of the run.
- **Importing.** `rollout import` reads the tables the project names, and the tables of the entries state already holds. For a first import, name one table through an entry, `localizationEntries: { seed: { table: "<the table's ID>" } }`, run `rollout import`, and take `seed` out of the file: import adds an entry for each one in the table, labelled from its key, and leaves `seed` as it is. An entry found whose key would give it the label `seed` is labelled `seed2` instead, and so is one whose label is another of yours that names an entry still to be made: import gives an entry a label of yours only when that label's values make the entry's ID, so taking `seed` out removes nothing that exists, and no entry is bound to a label that the next plan would replace. A `seed` with no key, context or source names no entry, and the plan skips its create (`a localizationEntry with none of key, context or source set has no identifier, so nothing is created for it: set at least one of ...`), sending nothing. A project that names no table says so: `localizationEntries: none named (Roblox lists these a table at a time; name a table in rollout.yml)`.
- **Each environment needs a table of its own.** The table is a property of each entry, so a table named in a shared section is every environment's, and an environment would then bind, change and delete entries of a table that another environment manages. rollout holds an entry of a table that more than one environment names, in every one of those environments and whatever their order in `environments` (no environment owns a table by being first in the file: with `staging` above `production`, both are held), with a message that says which environments share the table and how to give the environment its own table as an override; `rollout import` for that environment lists no such table. A table only another environment names is listed for this one too, so that an entry this environment's state still binds in it is never changed or deleted from there. Name each environment's table in its `overrides` (`environments.staging.overrides.localizationEntries.<label>.table`), and take an entry that state already binds to the other table out of state with `rollout state unbind`. When another environment's table cannot be told (a localization include whose path names a variable, so this run does not know which file another environment's run finds), rollout says so in a note, binds no entry on import, and holds a removal and a replacement's deletion in that section until each environment gives its table as an override; creates and updates in the environment's own table go on. Whether a table of one experience may be listed or changed for another's `gameId` has not been run.
- **A key that differs only in case is held.** If the table lists `Play`, a create of `play` is not sent: nothing says whether Roblox matches keys without case, and if it does the create would be written into `Play`. The plan skips it and names the listed entry (`... differs from ... only in case ... held until it is known how Roblox compares keys`); the same holds for the create a replacement makes (a key changed only in case), whose old entry stays, and for two new entries of one plan whose keys differ only in case (`Play` and `play`): both are held, each naming the other (`... would make the localizationEntry ..., which differs from ... only in case`). Not run.
- **An entry is its table, its key, its context and its source.** Any of the last three may be empty, and an entry that has none is left out of the file (`key: ""` is the same as leaving `key` out): an entry the game scraped has no key, and most have no context. Roblox's identifier also has a format (Legacy or Icu), which rollout does not manage: every call says Legacy (the identifier of a create, an update and a removal, and the list, whose own default it is), because the document gives the identifier's format no default and its first value is `Invalid`. Seen live on 2026-12-03: the list gives `entryFormat` as `null` in an entry's identifier and in its metadata, while every call sends `Legacy`, and the calls named the entry all the same. Whether an entry in another format is listed, or is named by a call that says Legacy, is not known.
- **The ID is those four.** `<table>/<key>/<context>/<source>`, with each of the last three written with `%` as `%25` and `/` as `%2F`, so that a key that holds a `/` is one part and two entries are never taken for one: `3f2c.../Menu.Play/Main menu/Play`, and `3f2c.../menu%2Fplay//Play` for the key `menu/play` and no context. `rollout outputs` and `rollout state show` give it so, and `rollout state bind localizationEntries.playButton <the ID>` takes it so.
- **An entry that is in the table already is not made again.** A label that state does not know is a create only when the table does not list the ID its values make. When the table has it, because it was made in Creator Hub or by another project, the plan skips the create and gives the command that adopts it (`rollout state bind localizationEntries.playButton <the ID>`, or `rollout import`), and the next plan compares it with the file. A label whose parts make the ID another label holds, or two labels that make one ID, is skipped too, as for a custom signal.
- **Translations are a map from locale to text.** A locale the file leaves out is left as Roblox has it: a translation made in Creator Hub, or by the automatic translation, stays, so adding a translation to the file never removes another, and the plan says once how many translations Roblox holds that the file does not set. A translation is taken away only when the file says so with `null`; a `null` for a locale Roblox does not have is no change. Seen live on 2026-12-03: Roblox answered `HTTP 500: An unknown error occurred` to a deletion that sent only the delete flag, and kept the translation, while the same deletion with the translation's text took it away. So rollout sends the text Roblox has beside the flag, taken from the read the plan made; this ran live on 2026-12-03 (a translation was made, changed and taken away through rollout). (In an environment's `overrides`, `null` removes the key from that environment, as everywhere there, so a translation to take away is written in the shared section.) `rollout import` writes every translation Roblox lists, the automatic ones too: delete the lines you do not want managed. The `example` is the text the translator is shown.
- **What each change sends** goes through the one call Roblox has, the table's update, `PATCH .../localization-table/tables/{tableId}?gameId=<the experience>`, one call for each entry, with one entry in its body:
  - **a new entry:** `{"entries": [{"identifier": {"key": ..., "context": ..., "source": ..., "entryFormat": "Legacy"}, "metadata": {"example": ...}, "translations": [{"locale": "es", "translationText": "Jugar"}]}]}`. The identifier has all three parts, and a part the file leaves out is `""`, as an update and a removal send it, so the three calls name an entry alike; the rest is only what the file sets. A translation set to `null` is left out of it.
  - **a change:** the identifier, which is the ID's three parts taken apart again (a part that is empty is sent as empty text, and the plan marks `key` in doubt for that), with the format, the example if it changed, and only the translations that differ and set a text: `{"locale": "es", "translationText": "Juega"}`. **A translation taken away goes in a call of its own, sent after that one:** the same identifier and only `{"locale": "fr", "translationText": "Jouer", "delete": true}`, with the text Roblox has for it (a translation Roblox does not have is not sent at all). Seen live on 2026-12-03: an update that took a translation away and set the entry's example in one call did not write the example, so the call that carries the example and the translations to set is sent first and the deletions after it (an update that only takes translations away is the one deletion call, and one that sets and changes nothing else is the one call; the deletion is not sent when the call before it was refused). A translation the file leaves out is not sent.
  - **a removal:** `{"entries": [{"identifier": {..., "entryFormat": "Legacy"}, "delete": true}]}`, sent after the table is read and shows the entry (see below).
  After each write rollout lists the tables again to confirm it. A table of many entries with many changes makes many requests, and Roblox's document gives these calls 100 a minute.
- **A failure in the answer is judged by reading the entry back.** Roblox answers 200 and lists the entries and translations that failed, each with an error code and a message. Seen live on 2026-12-03: a create of an entry with `es: Hola`, while Spanish was not one of the experience's languages, was answered 200 with the entry listed as failed (`errorCode 0`, `LocalizationTargetNotSupported`), and the entry was made with no translations. So rollout does not take the list as the whole call failing. It lists the table again: an entry the list shows is bound (for a create), each property the read shows written is confirmed, and each it does not show is reported as not written, with Roblox's error code and message (cut to 200 characters); the resource is reported as failed while any is not written, and the next plan offers the translation again. Only an entry the list does not show is a failed create, which binds nothing. **A translation's locale must be one of the experience's languages**: add the language under `languages` first. A failure the read does not bear out (everything is shown written) is only a note.
- **Changing the table, the key, the context or the source replaces the entry.** Roblox has no call that changes them. rollout makes the entry under the new ones, with the translations the file lists and only those, then deletes the old entry with everything it had, as the plan shows `-/+`: list the translations in the file before you change a key, or the ones Roblox has and the file leaves out are lost with the old entry. The old entry is deleted only once the table lists the new one and the old one as two entries: Roblox's document does not say that making an entry that exists is refused, so a create may overwrite, and if Roblox matched keys more loosely than rollout does, a key changed only in its case, for one, the create would write the entry and the deletion would then take it away. When the list does not show both, **or when the answer to the create listed a failure** (a translation Roblox refused: the entry was made without it, and the old entry may be the only place it is kept), the old entry is kept whatever the list shows, the replacement is reported as not finished (`the replacement is not finished: the new entry (ID ...) is recorded and localizationEntries.play is bound to it, and the old entry (ID ...) was kept and not removed, because ...`, with the answer's list when that was the reason), the label stays bound to the new one, and the old entry is recorded in state as `localizationEntries.play~old=<the ID of the new entry>` (`~old2=` when that is taken), or, when the reason was a failure the answer listed, as `localizationEntries.play~refused=<the ID of the new entry>`. The record says which entry replaced it, so it does not depend on the label: you may rename the label with `rollout state mv` or take it out of the project, and the old entry still waits for that entry. The next plan removes it once the table lists the new entry (the table is read first, as for every removal), and until then says which entry is left and why. **A `~refused` record waits for more: the new entry must also hold what the project sets** (the plan for the label that state binds has no change and no skip; a skipped label has not been judged, and a label that names the old entry again is told to bind the old entry and forget the record, not to wait), so a run whose update is refused again, the new entry still lacking the translation Roblox refused, keeps the old entry, with its translations, instead of deleting it; once the entry holds them the record goes. Ways out: wait; `rollout state unbind <the record>` leaves it on Roblox, unmanaged; or, to have it removed sooner, `rollout state unbind <the record>` and then `rollout state bind localizationEntries.<a label the project does not have> <the old entry's ID>`, whose entry the next plan removes at once. If the new entry was never made, the hold says to bind the old entry back to a label with `rollout state bind <the label state binds to the new entry> <the old entry's ID> --force` and to forget the record: that label is the one the replacement was made for unless you renamed it with `rollout state mv` since, and then it is the new name; when no label of the project is bound to the new entry, the message says to write the label back in `rollout.yml` first, since a label the project does not have is removed by the next plan, with its entry. rollout reserves `~` in labels, so a label of yours can never be taken for a record: a label that holds `~` is refused, with its location, and how to rename it (`rollout state mv passes.vip~gold passes.vip-gold --env <name>`, once for each environment, after renaming it in the file). (A record from before it carried the new entry's ID, `localizationEntries.play~old`, waits for the entry its label is bound to, and is held with the same ways out when its label is gone.) A key changed only in case is held by the plan, see above; it has not been run.
- **Removing a label deletes the entry,** from the table its ID names, with its translations. Seen live on 2026-12-03: the removal read its table first, was sent, and the table was empty after. Roblox's document does not say that a deleted entry can be recovered, and the plan says so under the removal. The removal is built from the ID's pieces, so the table is read first (its whole list, every page of it) and the deletion is sent only when the list shows the ID. The apply keeps a complete listing of a table for the next removal in it, so a run that removes many entries of one table lists it once, and reads it again after any other write: an entry the complete list does not show is forgotten, as for other kinds, and a table that cannot be read, or not in full, holds the removal with the command that forgets it. An ID with another number of pieces than four (a `/` left unescaped in a part when it was bound by hand) is refused by `rollout state bind` and held by the plan, since `$id.1` to `$id.3` would then name another entry. Roblox's answer is read as for any call, and a failed entry leaves the label in state, so the next run asks again (`rollout state unbind localizationEntries.<label>` forgets it without touching Roblox). A table is read for as long as the file or state names it: taking out the last entry of a table removes it, and then nothing names the table.
- **A table that cannot be read stops only its own entries.** Each table is judged on its own. When one cannot be listed (a table deleted in Creator Hub, or access lost), the entries of the others are planned and changed as usual; an entry of the one that cannot is skipped, with the table and Roblox's reason; and the removal of an entry of it is held, not sent: ``table `9a8b...` could not be listed: HTTP 400: Table does not exist., so localizationEntries.old (9a8b.../Old//Old) is not removed. If the table is gone for good, forget the entry with rollout state unbind localizationEntries.old.`` `rollout import` still stops at a table it cannot read, and says which.
- **Not built, and why.** Making a table (seen live on 2026-12-03: Roblox's call answered `503 Feature is disabled`), and giving an experience access to one (Roblox's document says that is another step, and the call needs a cookie); the experience's automatic table (the call that answers it is a POST that makes the table when there is none, so a person runs it by hand, see above); where in the game an entry is used, who made a translation and when (reports, not settings); entries of images (the document has a read for them and no write); the number of entries and the limits; and the order of entries.
- **In doubt, and why.** The plan marks `table`, `key`, `example` and `translations` in doubt, with Roblox's own words: what an update does to a translation it leaves out, what the deletion flag does to one the entry does not have, whether a translation's text may be empty, whether an entry may have an empty key, context or source, whether an entry whose context is empty is the one that has none (rollout sends `""` in all three calls; an entry with a context and a source has run live, one with either empty has not), and whether the list shows entries of every format, or a call that says Legacy names one of another.

## Homepage thumbnails

**Run on the sandbox on 2026-12-03:** an upload, a replacement and a removal of a thumbnail ([verification](../09-verification.md)). **Not run:** adopting a thumbnail with `--file-is-current` after an import, a replacement whose new image is still in review or rejected, a removal Roblox answers `false` or answers with no flag, a thumbnail the active configuration shows, and the personalization update. It needs an API key with the scopes `universe.thumbnail:read` and `universe.thumbnail:write`, or a cookie; `rollout import` also downloads each image through asset delivery, which needs `legacy-asset:manage`. The spec marks the two thumbnail scopes `firstPartyOAuthOnly`. Scopes with that mark (notification strings, matchmaking) were used with a key live, so it does not by itself keep a key out, but whether a key can have these two is untested.

`homepageThumbnails` are the homepage thumbnails of the experience, images Roblox can show on its homepage, and `homepagePersonalizations` are its thumbnail personalization configurations, each naming up to five of those thumbnails. A thumbnail is yours: the label is your choice, `image` is a file in the project, and Roblox gives the thumbnail an ID when the upload finishes, which state records. A configuration is named by the ID Roblox gives, as written:

```yaml
homepageThumbnails:
  hero:
    image: art/hero.png
  summer:
    image: art/summer.png

homepagePersonalizations:
  "7c9e6679-7425-40de-944b-e07fc1f90ae7":
    thumbnails:
      - "0f8fad5b-d9cb-469f-a165-70867728950e"   # a thumbnail's ID: rollout outputs gives it
      - "8c1d4e3a-5f7b-4e8a-9d2c-1b3a5c7e9f01"
```

**What each change sends.**

| In your project | Roblox is sent |
|---|---|
| A new label with an `image` | One upload (`POST .../thumbnails/uploads`): a form with one part, `files`, which has the file's own name and a content type from its extension, and nothing else. The answer names an operation, and rollout asks `GET .../thumbnails/uploads/status?operationIds=<operation>` after 1 second, then 2, 4 and 8, then every 15, for at most five minutes. The thumbnail is made when the operation is in the list of finished ones; its `homepageThumbnailId` is the ID state records, and its `assetId` is recorded with the file's hash, both from the poll, whether or not the list shows the thumbnail yet. |
| A changed `image` (rollout keeps a hash of the file it uploaded, in state) | A replacement: the same upload, then a read of the list, and only if the list shows the new thumbnail and Roblox has `Approved` it, one delete (`DELETE .../thumbnails?homepageThumbnailIds=<old ID>`). Roblox has no call that changes a thumbnail's image, so the thumbnail has a new ID. While the new one is in review (`Reviewing`), or the list does not show it, the old one is kept and state records it as `homepageThumbnails.<label>~old=<new ID>`: the apply says so (a note for a review, a failure for a list that does not show it), and the next plan removes the old one once the new one is approved, and says which thumbnail is left until then. A new one Roblox `Rejected` keeps the old one for good, fails the apply, and says to change the image: the next replacement removes both once it is approved. A delete of the old one that fails (Roblox answers `false` for it, or no flag, or an error) is kept the same way, as `~old=<new ID>`: the apply fails and says so, and the next plan removes the old one. If Roblox answers the upload with the ID the label is already bound to, nothing was replaced: the label stays bound, the new file is recorded, and the apply says so in a note (nothing is recorded or deleted). |
| A label taken out of the file | One delete, `DELETE .../thumbnails?homepageThumbnailIds=<ID>`, with no body. Roblox answers with a map from each ID to whether it was removed. |
| Nothing changed | Nothing. Moderation, availability and whether the active configuration shows the thumbnail are reported (`moderation`, `status`, `personalizationStatus`) and are never a change. |

- **Every upload is moderated.** Roblox reviews the image, so a new thumbnail may be listed as `reviewing` for a while and may end `rejected`. rollout does not wait for the review, and plans no change for any of it: read `moderation` in the reference, or in the plan of a project that imports it. A rejected thumbnail stays listed, and deleting it, or replacing it with another image, is your choice. **A replacement keeps the old thumbnail until the new one is approved**: the old one is removed in a later plan (see the table), so the experience is never left with only a thumbnail Roblox rejected or has not reviewed. A first upload that is rejected is not a failure, and is not replaced for you.
- **A thumbnail made in Creator Hub is not told from one rollout made.** Roblox's list does not say who made a thumbnail, so both are the same kind: `rollout import` binds every thumbnail the experience has, writes its image under `assets/homepageThumbnails/<label>/`, and names each `homepageThumbnail`, `homepageThumbnail2` and so on (nothing Roblox says is a name; the asset ID is a number). **Roblox re-encodes the image it is given.** On the sandbox (2026-12-04) asset delivery served a 1024 by 576 palette PNG for a 1920 by 1080 RGB PNG that had been uploaded, so the file `rollout import` downloads is not the file you uploaded, and the bytes Roblox serves for a thumbnail never equal the bytes of a file you uploaded. rollout therefore cannot tell which thumbnail holds which file you supplied, and it does not guess. (Import does bind a found thumbnail to an unbound label of your project whose file holds exactly the bytes Roblox serves, which for a thumbnail is only a file an earlier import downloaded, for example after state was lost or in a second environment.) a thumbnail is adopted for a label when you say so, with `--file-is-current` (the next bullet). Rename an imported label with `rollout state mv` first, as for any label ([State](state.md)): renamed in the file alone, a label is a removal and an upload. **Taking an imported label out of the file deletes that thumbnail on Roblox**, whoever made it, so read the `-` lines of the plan.
- **Adopt a thumbnail you already have, without a second upload: `rollout state bind <label> <ID> --file-is-current`.** `rollout state bind homepageThumbnails.hero <ID> --file-is-current` says that the thumbnail `<ID>` is the one `hero` stands for and that the file `hero` names in `rollout.yml` now (`image: art/hero.png`) is its image. It records that file as the thumbnail's own, so the next plan has no change for `hero` and nothing is uploaded. It refuses a label that is not in the file, a label whose kind has no file property, and a file it cannot read, saves nothing then, and says what it recorded when it does. The bind reads nothing from Roblox: the choice is yours, and the file is recorded as that thumbnail's image whatever the thumbnail holds (find the ID with `rollout state show` after an import, in Creator Hub, or with `rollout api`). It works for a label that is bound to that ID already (an imported one that you moved with `state mv`), and then only replaces its file record. The record has no identity yet (the asset ID Roblox shows for the thumbnail was not read): until the first apply after the bind, the plan takes the file as the thumbnail's own and says so in a note under the label, and that apply (even one with nothing else to do: it asks nothing and changes nothing on Roblox) reads the thumbnail and records its asset ID, so a change made to the thumbnail in Creator Hub later is seen as it is for any file.
  **After state is lost**, or for a thumbnail made in Creator Hub that you want under a label and an image of yours: run `rollout import` in the project, which binds each thumbnail under a label of its own (`homepageThumbnail`, `homepageThumbnail2`) and, for each label of yours that names a file and has no thumbnail, says that the next plan **uploads** the file and gives the commands that adopt a thumbnail for it. Then, one after the other and with no apply between them: `rollout state mv homepageThumbnails.homepageThumbnail homepageThumbnails.hero`, then `rollout state bind homepageThumbnails.hero <ID> --file-is-current`, and take the label import added (`homepageThumbnail`) out of `rollout.yml` before the next plan, since a label that state does not bind is an upload. Read the plan: `hero` has no change and no `+` line. **Import does not match a thumbnail to a label by its image**, for the reason above, and a label that names a file and is bound to nothing is an upload (which Roblox then reviews, and a replacement deletes nothing until it is approved). Import still compares what it downloads with a file already at the path it would write, which is the file of its own earlier import, and still gives an item the label of the project whose file it downloads the same bytes for, for the kinds whose service serves the bytes that were uploaded; Roblox does not do that for a thumbnail. A label bound by hand without the flag has no record of a file, so the first plan sees a file rollout has not uploaded and plans a replacement: an upload and, once it is approved, the deletion of the thumbnail the label was bound to.
- **A thumbnail's ID changes when its image does.** A replacement makes a new thumbnail, and deletes the old one. `homepagePersonalizations.<id>.thumbnails` lists IDs, since a label of yours is not something Roblox knows: after a replacement, read the new ID with `rollout outputs` and put it in the list, and apply again. A configuration that showed the old thumbnail loses it when the old one is deleted, and does not show the new one until then. A reference by label would remove that step; the format has no such reference yet (`docs/14`, "References to other project resources").
- **Removing a thumbnail the active configuration shows is warned of, and not held.** The plan and the apply say under such a removal (the list's `personalizedConfigStatus` is `Active`) that Roblox's document does not say whether it is refused or what it does to the configuration, and rollout goes on: the document does not say Roblox refuses, and a hold would need a guard on removal that the format does not have. **A replacement deletes the old thumbnail, so it says the same**: under the replacement in the plan and in the apply (`the old item <ID> is removed by this replacement: this thumbnail belongs to the active personalization configuration, ...`), and under the removal of a `~old` record when the old thumbnail is the one the configuration shows then. If Roblox answers `false` for the ID, the removal fails, the label stays bound, and the next run asks again (`rollout state unbind homepageThumbnails.<label>` forgets it without touching Roblox). A removal is made after every update in the same apply, so one apply can take the thumbnail out of the configuration's list and delete it.
- **A removal Roblox answers `false`** for an ID its list does not have (it was deleted in Creator Hub) is forgotten with a warning. An answer with no flag for the ID (or no body), and an answer of 404, are warned of and read the same way: the list is read, and the label is forgotten only if the list, read in full, does not show the thumbnail; otherwise the removal fails and the label stays bound. (A 404 is not taken as "gone": the call's path names the experience only, and Roblox's document lists no 404 for it.)
- **A record is held while its label is in the project, and removed when the label is out of it.** The old thumbnail of a replacement that waits for approval is recorded as `homepageThumbnails.<label>~old=<new ID>`, with the file record the label had for it, and the plan removes it once the list shows the thumbnail the label is bound to approved. When the label is taken out of the file while the replacement waits, nothing is left to wait for: the next plan removes the old thumbnail like any thumbnail the project no longer has, and says so under the removal (`... the label it was left from is not in the project ...`). To keep it on Roblox, run `rollout state unbind <the record's address>` first. A label moved with `rollout state mv` still stands for the new thumbnail, and the record waits for it as before. **A label that is in the file and bound to nothing holds the record too** (you forgot it with `rollout state unbind`, or its create is not settled): the old thumbnail is the only one the experience has for the label until the label's new thumbnail is bound and approved, so it is not removed in the apply that uploads that one, nor in one whose upload is refused; the record is judged through the label once the label is bound again. **A record is held, and never removed, while a label of the project is bound to the old thumbnail** (another label of the section is bound to it, or the label was bound back to it by hand without the way below). The plan says which label and what to do. **Any record (`~old`, `~refused`, `~dropped`) is held while a label of the project is bound to its ID**: removing it would remove the thumbnail the label stands for, so the plan holds it with a `(held record)` note and says how to settle it (`rollout state unbind <the record's address>` keeps the thumbnail on the label). `rollout state bind <label> <ID>` for the ID a `~dropped` record holds forgets that record and says so. `rollout import` skips every record and never writes one into `rollout.yml`. **A record that waits for a person is a note of the plan**: a label bound to nothing, and a label bound to the old thumbnail, are in `notes` of `rollout plan --json` (and `note:` lines of its text), which the deploy job of [Continuous deployment](continuous-deployment.md) stops on; a record that only waits for Roblox's review is not, since a later plan removes it by itself.
  **The ways out of a held record** upload no image again and delete no thumbnail you mean to keep:
  - *Keep the new thumbnail and forget the record:* `rollout state unbind <the record's address>`. The old thumbnail stays on Roblox, unmanaged, and nothing else changes.
  - *Keep the old thumbnail on the label:* point `image` back at the file the old thumbnail was made from, then `rollout state bind homepageThumbnails.<label> <old ID> --force`. The label gets the old thumbnail back with the file record it had (the record kept it), the record is settled, and the new thumbnail is recorded as `homepageThumbnails.<label>~dropped=<new ID>`: the next plan removes it, like any thumbnail the project does not have, and says so under the removal (`rollout state unbind` of that address keeps it on Roblox, unmanaged). If `image` still names the new file, the next plan replaces the old thumbnail again, as the project says. This works the same when you settled a started replacement with `rollout state bind <label> <new ID> --force` first: the old thumbnail's record kept the file record the label had for it, so binding back puts it back and uploads nothing. If you change your mind again and bind the label to `<new ID>`, the `~dropped` record is forgotten, so nothing deletes the thumbnail the label is bound to.
  - *Go on with the replacement when a label is bound to the old thumbnail:* `rollout state bind homepageThumbnails.<label> <new ID> --force --file-is-current`. The project's file is recorded as the new thumbnail's, and the record waits for the new one to be approved and then removes the old one.
  - *Remove the old thumbnail now:* forget the record, then bind the old thumbnail to a label the project does not have (`rollout state bind homepageThumbnails.<a label the project does not have> <old ID>`): the next plan removes it.
- **An upload whose answer was lost, or that never finishes.** The upload may have made a thumbnail, so state records the create as started before it is sent, and the label is held until you settle it: when the answer does not name an operation, when the operation is not finished after five minutes (the message names the operation), when the finished operation has no thumbnail ID (the message gives what Roblox said), or when the request's outcome is not known. The plan says `rollout state bind homepageThumbnails.<label> <id>` if the thumbnail exists (find its ID in Creator Hub, or with `rollout api`: `GET .../thumbnails/uploads/status?operationIds=<operation>`, or the list), or `rollout state unbind homepageThumbnails.<label>` if it does not. Nothing uploads the file a second time until you do, **and doing it does not make a second upload**: state keeps, with the started create, the hash of the file it sent, and `rollout state bind` of the thumbnail records that file as the thumbnail's (with no asset ID, since bind reads nothing from Roblox: the plan takes the file as the thumbnail's, whatever asset the list shows), so the next plan has no change. For a replacement that was started, state also keeps the ID of the thumbnail it would replace: `rollout state bind homepageThumbnails.<label> <new id> --force` records that old thumbnail as `~old=<new ID>`, and the next plan removes it once the new one is approved (`rollout state unbind` of that record keeps it on Roblox instead). Binding the old ID again (`rollout state bind homepageThumbnails.<label> <old id>`) clears the entry and changes nothing else. The hash is the one the plan read before the create: a file you edit after the bind is a change, and is replaced. `--file-is-current` records the file the project names now instead (the same file, unless you edited it since), and says so; the file record has no identity until the next apply reads the thumbnail, as for any bind with that flag. The bind is yours to get right: it records the file as the image of the thumbnail you name, whatever that thumbnail holds. A started create from before this change has no hash and no old ID in state, and is settled as it was: the next plan replaces the thumbnail you bound.
- **Several environments.** Each environment has its own state and its own list, so a label in a shared project is uploaded to each experience separately, with its own ID and file record. A label that state binds to an ID the experience's list does not have is skipped (`Roblox's list no longer has it`), and nothing is sent for it.
- **One file in each upload.** Roblox's upload takes a list of files; rollout sends one, so each upload makes one thumbnail and has one operation to wait for. `files` is the form field's name in the spec, and the answer's map is keyed by the file's name, which rollout does not depend on.
- **Only the active configuration is listed.** Roblox's list takes one status at a time, and its document describes the update for the active configuration. `thumbnails` is the list of thumbnail IDs the configuration shows, at most five by the document, and the update replaces the whole list, in the order written. The update keeps the configuration's ID and its statistics. The change is in doubt, and the plan says why: the document does not say whether a thumbnail must be approved, whether an empty list is accepted, whether the order is kept, or whether a thumbnail the update takes out stays listed as Inactive, which would show in the next read.
- **A configuration is not created.** Roblox assigns its ID, which here is the label, and the document says a create deactivates the active configuration and starts new statistics. Make one in Creator Hub and run `rollout import`. If another configuration becomes active, the label in the file is no longer an item: the plan says `<id> does not exist on Roblox, and rollout cannot create a homepagePersonalization`, and `rollout import` finds the new one.
- **In doubt, and why.** The plan marks `image` in doubt: the document does not say which image types or sizes an upload accepts, what makes an upload fail, or whether a thumbnail whose image moderation rejects is still made. The upload's status has no failed state (the ID of a finished operation is nullable, which rollout reads as a failure), its aggregate status is a number the document does not explain (rollout never reads it), and the poll lists the finished operations only, so an operation that fails and is never listed is waited for until the five minutes end. The upload's rate is 50 a minute.
- **What has not been run.** The personalization update and a configuration the sandbox does not have. `rollout state bind --file-is-current`, a label bound back to the old thumbnail of a replacement, a held record that waits for a person, and the first apply that records the identity of an `unread` file have not been run against Roblox (round 31). The upload, the poll, the list, the replacement and the delete ran on the sandbox on 2026-12-03, with images Roblox approved at once; a review that takes time or ends in a rejection was not seen.

## An asset's history

Status: **Proposed**, built 2026-12-04. Nothing here has been run against Roblox.

Roblox keeps every version of an asset. rollout reports them and **never writes one**: there is no `assetVersions` section to write in `rollout.yml`, and a project that has one is refused before anything is read (`assetVersions is what Roblox reports of each asset rollout manages, and rollout never writes it: remove the section from rollout.yml`). Nothing in a project leads to a call that changes a version. A new version is made by changing an asset's `file`, as before.

- **What the plan shows.** For each asset that state binds under `assets`, the newest five versions (newest first by the time each was made, since Roblox's document does not say what order it lists them in) and how many there are in all. It is a report, not a change: the summary line does not count it, and `--detailed-exitcode` is not affected by it.

  ```text
  Observed (rollout reads these and never writes them):
    asset 123: 7 in all, the newest 5 shown
      assets123Versions7 (assets/123/versions/7): published: true, createTime: 2026-12-01T10:07:00Z, moderation: approved, creator.user: 42
      assets123Versions6 (assets/123/versions/6): published: false, createTime: 2026-12-01T10:06:00Z, moderation: approved, creator.user: 42
  ```

- **What import does.** `rollout import` binds the versions the plan shows (the newest five of each bound asset) in state, as `assetVersions.<label>`, and writes none to `rollout.yml`. The label is the version's path in camel case (`assets/123/versions/5` is `assets123Versions5`, since the document gives the number only in the path); the ID is the path. `rollout outputs` then lists what the plan shows. **State keeps only those five for each asset**: when an asset's history was read in full, every other version bound for it is let go (the import says how many), and so is every version of an asset state no longer binds, once every asset was read in full. A history that was not read in full (a page that failed, a row with no `/path`, a page with no list, more than the pages rollout reads) changes nothing for its asset: nothing is bound or let go for it. (The order of asset versions is not documented and was not probed, so a history cut at the page bound is not known to hold the newest.) `rollout outputs` lists what the last import bound, which can be older than what the plan shows when a history was not read in full. Import does **not** download a past version's file.
- **Only assets state binds.** Roblox lists an asset's versions and has no list of assets: bind an existing asset first (`rollout state bind assets.logo <id>`), or let `rollout apply` create it. With none bound, import says so and makes no call.
- **How much is read.** Roblox answers at most 50 versions a page, and rollout reads at most three pages (150 versions) for each asset, so a plan makes at most three calls for it. When more remain, a row has no usable `/path`, or a page has no list of versions at all (a missing or null field proves nothing, and is never shown as "none"), the count is not given as the whole: `asset 123: at least 150 in all (only the first 3 pages were read, so there may be more than these), the newest 5 of those read shown`. Roblox's document does not say in which order it lists versions, so with more than 150 the five shown are the newest of those read, which may not be the newest there are.
- **A history that fails.** If one page fails, that asset's history is shown as `could not be listed: <why>`, with nothing of it, and the other assets are read as usual. It never fails the plan or the import.
- **A damaged value.** A field of a version that is not the type the document says is shown as `unknown` for that version and property alone, with a warning.
- **Rollback is not built.** The documented call that makes an older version current (`POST .../versions:rollback`, which takes the version's path) is not sent by anything. A later rollback would name one of these versions by the ID import bound.

## A config's history

Status: **Proposed**, built 2026-12-04 and read live on the sandbox the same day (reads only; a probe of the list changed it to one page).

Roblox keeps every revision published to a config repository. rollout reports them and **never writes one**: there is no `configRevisions` section to write in `rollout.yml`, and a project that has one is refused before anything is read (`configRevisions is what Roblox reports of each config rollout manages, and rollout never writes it: remove the section from rollout.yml`). A revision is made by publishing, which `configs` does as before.

- **What the plan shows.** For each config that state binds under `configs`, the newest five revisions (newest first by the time each was made) and how many there are in all. It is a report, not a change: the summary line does not count it, and `--detailed-exitcode` is not affected by it. Each revision shows its revision ID, its version number, when it was made, who published it (a user ID), the message it was published with, how its deployment went, and the version it restores to by itself (`-1` when it does not). The entries it changed (`changes`) are not shown: they can be large.

  ```text
  Observed (rollout reads these and never writes them):
    repository InExperienceConfig: 7 in all, the newest 5 shown
      inExperienceConfig7 (InExperienceConfig/rev-7): revisionId: rev-7, version: 7, time: 2026-12-01T10:07:00Z, publishedBy: 42, message: Published by rollout, deploymentResult: Success, autoRestoreToVersion: -1
      inExperienceConfig6 (InExperienceConfig/rev-6): revisionId: rev-6, version: 6, time: 2026-12-01T10:06:00Z, publishedBy: 42, message: Published by rollout, deploymentResult: Success, autoRestoreToVersion: -1
  ```

  `rollout plan --json` has the same under `observed`, and `rollout outputs` lists the revisions import bound.
- **What import does.** `rollout import` binds the revisions the plan shows in state, as `configRevisions.<label>`, and writes none to `rollout.yml`. The ID is the repository's name and the revision ID, `InExperienceConfig/rev-7`: what a restore would need, and unique across repositories. The label is the repository and the version in lower camel case (`inExperienceConfig7`), which names one revision however many are published later; the revision ID is not in it, since Roblox gives it as text made only of digits. Two revisions that share a version are numbered (`inExperienceConfig72`). **State keeps only the five shown for each config**, as it does for an asset's versions: when a config's history was read in full, every other revision bound for it is let go (the import says how many), and so is every revision of a config state no longer binds. A history that was not read in full and not known to hold the newest revisions (a page that failed, a row with no `revisionId`, a response with no list of revisions) changes nothing for its config. A config with 100 revisions or more is not read in full, but Roblox answers the newest first (the probe of 2026-12-04), so the 100 read hold the newest there are: import binds the five shown and lets go of the others, as it does for a history read whole, and of every revision of a config state no longer binds. The count says "at least", and `rollout outputs`, which lists what the last import bound, can be older than what the plan shows when a history was neither read in full nor known to hold the newest.
- **Only configs state binds.** Roblox lists a repository's revisions and has no list of repositories, so name a repository in `configs` (which publishes it) or bind an existing one (`rollout state bind configs.InExperienceConfig InExperienceConfig`). With none bound, import says so and makes no call.
- **How much is read.** One call for each config, asking for the newest 100 revisions. A live probe on 2026-12-04 showed that Roblox's `Skip` does not page (it skips within the newest page, so a second page is always empty), so there is no way to read the revisions after the newest 100, and `SortOrder` orders only the page, so rollout sends neither; the plan sorts by time itself. A config with fewer than 100 revisions is counted whole. A config with 100 or more is not: `repository InExperienceConfig: at least 100 in all (the list is read as one page of 100 and this page was full (100 rows), so there may be more that one call cannot reach), the newest 5 of those read shown`. The five shown are the newest, since Roblox answers the newest first; only the count is "at least". Import still binds the five shown for a config told "at least" (see above), and a response that has no list of revisions at all is shown as `none read (the response had no `/revisions` list, so what it holds could not be read in full)`, never as "none". A config nothing was published to answered 404 in the probe, which is shown as `could not be listed`.
- **A history that fails.** If the call fails, that config's history is shown as `could not be listed: <why>`, with nothing of it, and the other configs are read as usual. It never fails the plan or the import.
- **A damaged value.** A field of a revision that is not the type the document says is shown as `unknown` for that revision and property alone, with a warning.
- **Restore and reset are not built.** The documented call that stages an earlier revision (`POST .../revisions/{revisionId}/restore`, which still needs a publish afterwards) and the one that discards a draft are not sent by anything. A later restore would name one of these revisions by the ID import bound.
- **Doubts.** The largest page size is not known (1000 was accepted with three revisions, so a cap below that could not be seen). If Roblox capped a page below the 100 asked for, a longer history would look whole at the cap. Nothing has shown one.

## Creator Store products

**Nothing in this section has been run against Roblox, and it cannot be tried on the sandbox experience**: a Creator Store product is not part of an experience. It needs an API key with the scopes `creator-store-product:read` and `creator-store-product:write`; no cookie is involved.

A product is adopted by its ID, as a plugin is. The label is your choice:

```
rollout state bind creatorStoreProducts.terrainPlugin 123456789 --env production
```

```yaml
creatorStoreProducts:
  terrainPlugin:
    published: true
    basePrice:
      currencyCode: USD
      quantity:
        significand: 4990000000
        exponent: -9
```

- **A product is not created.** Roblox answers a create with a resource path (`creator-store-products/<id>`), and rollout cannot take the ID out of it. A label that is not bound shows `rollout cannot create a creatorStoreProduct: adopt an existing one with rollout state bind creatorStoreProducts.<label> <id>`.
- **The base price is one field to Roblox**, so `basePrice.currencyCode`, `basePrice.quantity.significand` and `basePrice.quantity.exponent` are written together, and all three are set in the file. Setting one alone is a skip: ``set `basePrice.currencyCode` in the project too: the two are written together, and writing this alone could clear it``. The significand and the exponent are whole numbers, never fractions. Roblox's document says the exponent must be -9, with the significand written to match (4990000000 for $4.99), but its example of a free product uses an exponent of 0, and it supports only a fixed set of prices for each type of product, listing them for a plugin alone. The plan says so under a price change, since none of this has been tried.
- **Publishing may count against a quota.** Roblox's document lists a rate limit on distributing an asset on the Creator Store and does not say whether publishing a product uses it. A published product can still be unavailable: `purchasable` and `restrictions` say whether it can be bought and what restricts it.
- **Read-only.** `assetId` (the asset the product sells, from whichever typed field Roblox sets), `purchasable`, `seller.user`, `seller.group` and `restrictions` are reported and never written. The price a buyer sees, `purchasePrice`, is left out: Roblox derives it from the base price for each buyer's locale.
- **Removing a product from the file unpublishes it.** Roblox has no call that deletes a product, so removal sets `published` to `false`, as a pass is taken off sale, and drops the label from state. Setting `published: true` again publishes it.

## Matchmaking: a place's configuration and custom signals

**Run against Roblox on the sandbox on 2026-12-02, in part.** It needs an API key with the scopes `universe.matchmaking-configuration:read` and `universe.matchmaking-configuration:write`, or a cookie. The scoring configurations themselves (`scoringConfigurations`) and the attributes (`playerAttributes`, `serverAttributes`) passed a round trip on 2026-12-01; this is what was added to them. On 2026-12-02 a place's configuration was assigned and taken away, and a player-numerical signal was made, given its weight through its configuration, changed and deleted. A signal is the signal of its configuration and its name together, and the name is a property you write (below): that identity, a signal of one name in two configurations, a signal that is renamed, and the weights compared as a merge ran on the sandbox the same evening ([Verification](../09-verification.md#custom-signals-by-configuration-and-name-on-2026-12-02)). **Not run against Roblox:** removals in one apply, children first, and the plan's look-up of a new signal's ID (both below), the fields of the other three types of signal, and an entry in `customSignalWeights` for a signal that does not exist yet.

A scoring configuration says how Roblox scores servers for players. Which configuration a place uses, and the custom signals a configuration has, are set by calls of their own, so each is written where it belongs: a place's `scoringConfiguration`, and the section `customSignals`. A signal's weight is set under its configuration, in `customSignalWeights`.

```yaml
places:
  start:
    scoringConfiguration: "<the configuration's ID>"

scoringConfigurations:
  casual:
    name: Casual
    customSignalWeights:
      skill: 8

customSignals:
  casualSkill:                                 # the label is your choice
    name: skill                                # the signal's name on Roblox
    scoringConfiguration: "<the configuration's ID>"
    type: ServerNumerical
    serverNumerical:
      serverAttribute: "<the server attribute's ID>"
      playerAttribute: "<the player attribute's ID>"
      comparison: AbsoluteDifferentToPlayer
      maxRelevantDifference: 10
```

- **The configuration a place uses** is the configuration's ID, as text. `rollout import` writes it for each place that has one, and `rollout outputs` gives the ID of a configuration under `scoringConfigurations.<label>`. Setting it makes one call, `POST .../scoring-configuration/place`, with the place's ID as a number and the configuration's ID as text. Naming another configuration makes the same call: Roblox's document does not say that it replaces the one the place has, and the plan says so under the change. `scoringConfiguration: null` takes the configuration away, with `DELETE .../scoring-configuration/place/<place ID>`. rollout never sends the first call a null, which the document marks as allowed without saying what it does. Both calls passed live on 2026-12-02; what the first does to a configuration the place already has was not tried, which is why the plan says so.
- **A place with no configuration has none.** Roblox gives the configuration of every place as one map, keyed by place ID, and leaves out a place that has none (seen live on 2026-12-02: the map was empty while no place had one). So a place with no member reads as not set: the plan offers an assignment when the project names one, `null` for a place with none is no change, and taking a configuration away is confirmed by the place's member being gone. A map that is missing, or a member that is there without its `id`, is still read as unknown, and is skipped with the reason.
- **A signal is the signal of its configuration.** Roblox addresses a signal by its configuration's ID and its name, and its document does not say that a name is unique across configurations, so a signal is both: its ID is `<the configuration's ID>/<its name>` (`rollout outputs` gives it under `customSignals.<label>`). The label is your choice, as a pass's is. `rollout import` suggests the signal's name for it and numbers a second signal of the same name (`skill`, `skill2`), and two configurations may each have a signal called `skill`, under two labels, each managed on its own. In a second environment's import the shared label is the signal's: see [Importing a second environment](#importing-a-second-environment). The configuration (`scoringConfiguration`, its ID) and the signal's name (`name`) are properties, and every call on a signal that exists takes both from the signal the label is bound to, as Roblox lists it for the call, never from what the project says: an update or a removal reaches only the signal that label was made for. A signal of the same name in another configuration, which the project does not name, is not touched.
- **To make a signal, set both.** `scoringConfiguration` is in the path of the create and in its body, and `name` is in its body and makes the new signal's ID: a signal without either is a skip, `a customSignal cannot be created without it: Roblox's call takes it in a parameter; set customSignals.skill.scoringConfiguration`, or `...: the new item's ID is made of it; set customSignals.skill.name`. A configuration made in the same apply has no ID to name yet: apply, then name it. **The plan looks the new signal's ID up** (`<configuration ID>/<name>`) before it plans a create, and plans none for an ID that is not free. If Roblox lists a signal of that name in the configuration and no label stands for it (made by hand, or a state that was lost), the plan skips the create and says so: `Roblox has the customSignal cfg-0/skill already and no label stands for it, so nothing is created: adopt it with rollout state bind customSignals.casualSkill cfg-0/skill, ...`. rollout never adopts a signal on its own: run that command, or `rollout import`, and the next plan compares the signal with your values. If another label holds the ID in state, the skip names that label: a label renamed in the file without `rollout state mv` holds it still (the plan also removes the old label, so move the binding first, as the skip says), and two labels that both stand for one signal need one of them out of the file. If two labels in the file make one ID, neither is created. If the list cannot say (it failed, or a configuration came back without its map of signals), the plan says it could not tell, and makes no create. Roblox itself refuses a create under a name the configuration already has and changes nothing (`HTTP 400: Key already exists in map`, seen live on 2026-12-02); the plan says so first, and a refusal at apply still reports the failure with the `rollout state bind` command that adopts the signal.
- **Neither changes on a signal that exists.** Naming another configuration for a signal that exists, and nothing else, is a skip, `scoringConfiguration can only be set when the item is created`, and nothing is sent that would move it: to move a signal, take it out of the file and apply, then add it back under the other configuration and apply again. Changed together with `name`, it is part of the replacement below: the new signal is made in the configuration named, the old one is deleted from its own, and the plan shows both changes under `-/+`. Roblox has no call that renames a signal, so a changed `name` replaces it: the new signal is made, then the old one is deleted from its configuration by the name it has, and the plan shows `-/+` and says a deleted signal may not be recoverable. A rename also changes its entry in `customSignalWeights`, which you edit as well (take the old name's entry out; see the weights, below).
- **A binding from before this change matches nothing.** A project that applied custom signals before a signal's ID became its configuration's and its name together (round 18, 2026-12-02) has each bound by the name alone (`customSignals.skill → skill`). That is no signal's ID now: the plan skips such a label (`Roblox's list no longer has it`), and sends nothing for it, and taking the label out of the file forgets it without a call. Clear it with `rollout state unbind customSignals.skill`, and bind the signal again by its ID, or run `rollout import`.
- **`type` says which configuration the signal uses:** `PlayerCategorical`, `ServerCategorical`, `ServerNumerical` or `PlayerNumerical`, with the properties of that name (`serverNumerical.serverAttribute`, `serverNumerical.comparison` and so on); the attributes are named by their IDs. The properties of the types the signal does not use are left out. Roblox's document gives these calls a summary and no description, lists no error for them, and does not say whether a type can be changed or what an update does to a field it leaves out, so the plan marks `type` in doubt and says why. A `PlayerNumerical` signal was made and read back live on 2026-12-02, with its configuration, its type and the five fields of that type; a change of type and the fields of the other three types have not been written. Roblox lists the configurations of the types a signal does not use as `null`, which is not set, and its description as an empty text when it has none.
- **The weight is the configuration's.** A signal's weight is set under its scoring configuration, in `customSignalWeights`: a map from each signal's name to its weight (`skill: 8` above), and nowhere else. Roblox ignores a weight sent to a signal's own calls (seen live on 2026-12-02: a signal made with weight 1 was listed at 0.0, and an accepted update that sent weight 1 left it there) and takes it from the configuration's update (`customSignalWeights: {skill: 1}` was accepted, sent by hand, and the signal was then listed at 1.0). So a signal's own `weight` is read-only: rollout reports it, `rollout import` leaves it out of the file, and a project that sets it is refused before anything is read, with its location and where to set it: `customSignals.skill.weight: rollout cannot write this property: it is read-only (...); remove it from rollout.yml. A signal's weight is set under its scoring configuration, in customSignalWeights, by the signal's name: Roblox ignores the weight in the signal's own calls.` `rollout import` writes the map under the configuration, with the weights Roblox lists. **The map is compared as a merge.** Roblox sets the weight of each signal the map names and leaves the others as they were (seen live on 2026-12-02: a map that left a signal out did not change its weight), so a map is the same when the live map has every entry it sets, at that weight, whatever else it holds: a signal the map leaves out is no change, run after run, and the plan says once how many entries Roblox holds that the map does not set (`1 on Roblox not in the project; Roblox keeps them`). An update sends the entries that differ and no others, and is confirmed when the read afterwards has each of them (seen live on 2026-12-02: `{"a": 5}`, sent to a configuration with signals `a` and `b`, set `a`'s weight and left `b`'s). Leaving a signal out of the map does not take its weight away, and neither does an empty map; take a signal's entry out of the map when you take the signal out of the project, since an entry for a signal Roblox does not list is a change on every plan (the live map never has it). A project that does not set the map still sends one: Roblox refuses a configuration's update without it (`CustomSignalWeights cannot be null`, seen live on 2026-12-01), so the update carries the weights Roblox has.
- **A weight for a signal made in the same apply is set by the next apply.** Kinds run in order, a configuration before its signals, so the configuration is updated before a new signal is made, when there is no signal yet to give a weight to; the signal is then made, and Roblox lists it at weight 0.0 whatever its create is sent. The next `rollout plan` shows the change from the weight the signal has, `customSignalWeights: {skill: 0} → {skill: 1}` on the configuration and nothing on the signal, and the next apply sets it. What Roblox does with a weight for a signal that does not exist yet was not tried: the first apply may report the configuration's change as not confirmed, or as refused, and the signal is made all the same.
- **A change to a signal sends the whole signal.** Roblox's document does not say what an update does to a field it leaves out, so a change to one property sends every property the signal has and its update can carry: the values the project sets, then the rest as Roblox has them, which the plan lists under the change as `sent with it:`, marked `(from Roblox)`. The weight is not among them, since the update ignores it; an update that leaves out a weight the configuration set was not tried. If Roblox's answer leaves out a field the call must send, the change is skipped with the reason, and nothing is sent that might clear what rollout could not see. Roblox lists the configurations of the types a signal does not use as `null` (seen live on 2026-12-02), which is not set, so the call leaves them out; a field Roblox does leave out while a value is not set is said so with a patch, as for any property: see [When Roblox changes](when-roblox-changes.md).
- **Removing a label deletes the signal,** from the configuration the label's binding names, which Roblox lists it in, read for the call. Roblox's document does not say that a deleted signal can be recovered, and the plan says so under the removal. A signal Roblox no longer lists is forgotten without a call, and the call never falls back to another configuration's signal of that name. **Removals run children first**, so taking a configuration out of the file together with its signals, or a player attribute together with the signals that use it, is one apply: each signal is deleted from its configuration, then the configuration, then the attribute (before this, the attribute's delete was refused while the signals used it, and the signals were found gone after their configuration's delete: seen live on 2026-12-02). A list that was not complete (a configuration with no map of signals in the response) says nothing of a signal it does not show: the plan skips a signal it is bound to with `could not tell whether customSignals.casualSkill exists`, and a removal is then not made and not forgotten, and fails with the reason.
- **A name that two configurations both hold is two signals.** Each is its own item, under its own label, and the list does not fail for the name they share.
- **A signal is never made in, changed in or removed from a configuration this experience does not have.** The configuration is in the path of every call, so a shared label that names production's `cfg-prod-casual` would, run for staging with staging's key, call into production's configuration. The plan holds a create, an update, a replacement or a removal whose `scoringConfiguration` is not one of the configurations Roblox returns for this experience (a configuration with no signal in it counts), compared without case, and sends nothing: ``customSignals.casual names scoringConfiguration `cfg-prod-casual`, which is not one of this experience's (this experience's list has cfg-stage-ranked, cfg-stage-casual), so nothing is sent to it from here ... This environment needs its own value for scoringConfiguration: give it as an override, with environments.<environment>.overrides.customSignals.casual.scoringConfiguration set to one of this experience's``. That is what the plan of a second environment says for every shared label its import could not decide (more than one label could take the item): the import binds none of them and says in its `(label)` note that the next plan holds each. Give each such label its configuration as an override, or bind it to the signal that is there (`rollout state bind customSignals.casual <configuration>/<name>`). A removal of a bound signal in a configuration the list lacks is held the same way, and so is an update of a signal bound to another environment's configuration: the hold says `rollout state unbind customSignals.<label>` (an override cannot help there), and the next plan holds a create into a configuration this experience lacks with the override advice. Not run against Roblox.

## Secrets

A secret's value is never written in `rollout.yml`. Name an environment variable instead, and rollout reads it when it makes the call:

```yaml
secrets:
  DISCORD_WEBHOOK:
    value: { env: DISCORD_WEBHOOK_URL }
    domain: discord.com
```

The label is the secret's ID on Roblox, as written: letters, digits and underscores, 1 to 64 characters, not starting with a digit. A local `.env` file in the project folder fills the variable, as it does for credentials.

- **Creating.** When the secret does not exist, rollout encrypts the value with the experience's public key (LibSodium's sealed box), and sends it with the key's ID. The plan shows `value: (sealed, from $DISCORD_WEBHOOK_URL)`, never the value. If the variable is not set, the create is skipped: `the environment variable DISCORD_WEBHOOK_URL is not set`.
- **After that.** Roblox never returns a secret's value, so rollout cannot tell whether the variable has changed, and it does not guess: an existing secret's value is not sent, and is never a change. To send it again, name it: `rollout apply --rewrite secrets.DISCORD_WEBHOOK.value` (the same flag works on `rollout plan`, and may be repeated). Naming something that does not exist, a property that is not a secret's value, or a secret not created yet is a usage error that says which.
- **Nothing derived from the value is kept.** State holds no hash of it. The public key and its ID are read when the apply builds the call, not when the plan is made. If Roblox refuses the key, the call fails with Roblox's message; run the plan again.
- **A literal value is refused** with its location, before anything is read: `a secret's value is not written in rollout.yml; name an environment variable: value: { env: NAME }`.
- **Import** brings each secret's `domain` and no value, and says so: `secrets: values cannot be read; add value: { env: NAME } to create or rewrite one`.
- **Changing the domain sends the value again.** Roblox refuses a change of domain without the value (seen live on 2026-12-01: `Secret content required`), so a change of `domain` carries `value` too, sealed from its variable and sent with the key's ID. The plan lists it under the change as `value: (sealed, from $DISCORD_WEBHOOK_URL)` with a caution. If the variable holds a different value than before, the secret changes with the domain; if the variable is not set, or the project does not set `value`, the change is skipped and says so.

## Ad campaigns

**An ad campaign spends real money**: a credit card, an invoice or ad credit, not Robux. Read this section before you put one in `rollout.yml`.

- **`rollout apply` starts a campaign, or makes one spend more or sooner, only when it is given `--allow-spending`.** That is: creating one, resuming one (setting `status` to `active`), and any change to its budget (`budget.amountMicros`), its schedule (`schedule.startTime`, `schedule.durationInDays`), its creatives (`creativeAssetIds`) or automatic reload of ad credit (`autoReloadAdCreditEnabled`). Without the flag the change is skipped and says so: `this spends money; pass --allow-spending`. Each is held whichever way it goes, and rollout does not judge which way is cheaper: a start moved earlier, a run made longer or made endless (Roblox's document says a duration of zero "means the campaign has no end date"), an ad added (a campaign has one ad for each creative), a budget raised or cut. **The only changes that need no flag are the name, the video setting, a pause and a removal (which cancels).** The flag is not `--allow-purchases`, which is for Robux: neither stands for the other. `rollout plan` takes no flag, and prints what would be committed: under each campaign, a line `spends money: <property> <value>` for each change that needs the flag, and as its last line how many resources would commit money.
- **Cancelling a campaign is permanent.** Taking a campaign out of `rollout.yml` cancels it on Roblox, and Roblox does not let a cancelled campaign be run again: any other change to it is refused. The plan prints that under the removal. Cancelling saves money, so it needs no flag.
- **A cancel that Roblox answers with 404 is not a cancel.** Roblox's document says a retried cancel succeeds, so a campaign that is already cancelled does not answer a cancel with 404, and Roblox has no call that deletes one: a 404 means Roblox did not find the campaign for this key, because it does not exist or the key's owner cannot manage it. The campaign was not cancelled and may still be spending. rollout does not take it for gone: the run exits 1, the report says what the 404 means and that the campaign was not cancelled, and the campaign stays in rollout's state, so the next run asks again. If it is really not there, `rollout state unbind adCampaigns.<label>` forgets it without touching Roblox.
- **A pause is sent on its own, and first. A resume is sent on its own, and last.** Setting `status` to `paused` is a call of its own, ahead of every other call of the campaign, so a pause goes out even when Roblox refuses another change to the same campaign (a schedule change after the start, say), or when another change is held for want of the flag. Setting it to `active` is a call of its own too, after every other call of the campaign, and it is made only when each of them was made. Roblox applies a budget cut on a running campaign at the next midnight, and refuses a schedule change once a campaign has started, so a campaign resumed together with a cut would have run on the old budget until then, and one resumed beside a change that Roblox refuses would have been left running on the old values, run after run. A resume beside a change that was refused, held for want of the flag or not made for any other reason is held, and the report says which change: `status: the change to budget.amountMicros was not made, and resuming first would spend on the old values`. A resume with nothing before it waits for the flag alone, and a rename or a change to the video setting beside it does not wait with it: it is sent first.
- **A resume waits for a budget cut to be in effect.** Roblox applies a cut of a running campaign's budget at the next midnight, and its document does not say what it does for a campaign that is paused. rollout sends the cut first, while the campaign is paused, and then reads the campaign again before the resume: if Roblox queued the cut instead of applying it, or the budget reads back as the old one, or the read fails, the resume is not sent, and the report says why: `status: the change to budget.amountMicros is queued until 2026-12-03T08:00:00Z, and resuming first would spend on the old values; a later run makes this call`. The run is not a failure (the cut was made, and the campaign stays paused). A run that comes later, with the cut still queued, holds the resume the same way, whoever made the cut: the plan already shows it (`scheduled: takes effect at <time>`, and no change for the budget, since the queued amount is the one the project asks for), and the resume is held for it with no further read. The next run after the cut has taken effect finds the resume alone to make, and makes it. Without this the resume went at once, and the campaign ran on the old budget until midnight. A resume with no budget change beside it, and no cut queued, reads nothing of its own before it.
- **A budget cut is sent next, on its own.** The budget and the automatic reload of ad credit are a call of their own, straight after the status, and the schedule and the creatives are another call, sent after the name and the video setting. Each of the two is held as a whole without the flag, as any call with a change that commits money is. A resume goes after both. A call goes to Roblox as a whole, and Roblox allows a schedule change only before a campaign starts, so a schedule change that it refuses refuses only the call that carries it: a budget cut in the same run has been sent already, and is confirmed as scheduled or made as above. The report gives the schedule's refusal as the error of the campaign, with the cut under `wrote`.
- **A campaign that cannot be judged fails the run.** rollout writes only what it can read. When the campaign cannot be read (the request fails), or Roblox's answer leaves out a field that the project sets and that commits money (its status, its budget, its schedule, its creatives or its automatic reload of credit), nothing is sent for it, as always; but a pause that was skipped that way used to leave the run green while the campaign the project says is paused kept spending. Now the plan marks it (`! status commits money and could not be judged`, and `unjudged` in `--json`), the campaign is reported as failed with the reason, and the run exits 1, even when there is nothing else to apply. A resume beside it is held, as it is beside a change that was not made, since it would take effect on values the run could not check: `status: budget.amountMicros could not be judged, and resuming first would spend on the old values`. A pause is sent as ever. Anything else that cannot be read, a name for instance, is skipped as before and does not fail the run.
- **A campaign whose `startTime` is in the future spends nothing until then.** Roblox queues it as not serving, with the reason `SCHEDULED`. A new campaign goes to review first. Roblox's document says a create must not have a `startTime` in the past, so give a campaign that is not made yet a start that is still ahead when `rollout apply` runs.
- **A campaign needs creatives when it is created.** They are image assets that already exist on Roblox, named in `creativeAssetIds` (from one to five). Register them first with `adCreatives`: Roblox's document calls registering a creative the step ahead of creating a campaign, and one `rollout apply` registers the `adCreatives` before it creates the `adCampaigns` that name them. Registering a creative commits no money.

Nothing in this section has been run against Roblox. It needs an API key with the scopes `ad.campaign:read` and `ad.campaign:write` (Roblox offers them to a key, but not to one owned by a group), or a cookie, and an ad account for the user: without one Roblox answers every call with `403`, `No ad account is associated with this user`.

```yaml
adCreatives:
  "1234567890": {}
  "1234567891": {}

adCampaigns:
  summer:
    name: Summer Sale
    objective: plays
    paymentType: creditCard
    budget:
      type: daily
      amountMicros: "5000000"       # micro-USD, as text: five dollars a day
    schedule:
      startTime: "2027-06-01T00:00:00Z"
      durationInDays: 14
    creativeAssetIds: ["1234567890", "1234567891"]
    targeting:
      audienceType: ALL_PLAYERS     # Roblox always reports this one, so write it
      devices: [PHONE, TABLET]
```

```
rollout plan --env production
rollout apply --env production --yes --allow-spending
```

- **A creative is named by its asset's ID**, as written: `"1234567890": {}` has nothing to set, since an asset's name, size and review state are Roblox's. Archiving is how one is removed, and Roblox refuses it while an enabled ad uses the asset.
- **The amount is text.** `amountMicros` is micro-USD in quotes: `"5000000"` is $5.00. Write the quotes: a bare number is refused with its location.
- **One create is one campaign, even if it is sent twice.** The create carries a key that rollout makes from the experience, the label and everything the create sends. A rerun after a lost answer, once you have cleared the started create (see [State](state.md)), sends the same key, and Roblox gives back the campaign it made, for 24 hours: after that it forgets the key. Change a value and the key changes with it, and a second campaign is made. If the campaign Roblox gives back is one that another label of `adCampaigns` is bound to already, rollout does not bind it a second time: that create fails, nothing is bound, the record stays, and the message names the other label and says the campaign is already managed under it. Two labels for one campaign would make taking either out of the file cancel the campaign the other still wants.
- **What a campaign fixes when it is made** is `objective`, `paymentType`, `billingAccountId`, `budget.type` and `targeting`. A different value in the file later is a skip that says `can only be set when the item is created`. It is never a replacement, since a second campaign would spend again: cancel the campaign and make a new one, by changing its label.
- **A budget cut is applied by Roblox at the next midnight** in the account's time zone, and until then Roblox still shows the old amount. After you apply a cut, the report says `note: budget.amountMicros - scheduled: takes effect at <time>`, and the next plan says the same instead of offering the cut again. A raise takes effect at once.
- **Creatives can only be added, and the IDs are text.** Roblox appends the IDs in `creativeAssetIds` and has no way to take one off, and it types each ID as text. Write each as text, in quotes, as Roblox returns it. An ID written as a whole number (`[1234567890]`, which YAML reads as a number) is turned into its digits (`["1234567890"]`) when the project is loaded, so the two settle and rollout sends text; a fraction, a map or anything else that is not text or a whole number is refused with its location. A campaign with more creatives on Roblox than the project lists is no change: the plan says `<n> on Roblox not in the project; Roblox cannot remove them`, once. Adding a creative needs the flag.
- **A schedule can be changed only before the campaign starts**, by Roblox's document. A change to `schedule.startTime` or `schedule.durationInDays` after that may be refused; the plan says so under the change. A change to either, in either direction, needs the flag.
- **`status` sets `active` or `paused`.** A new campaign cannot be created paused, as far as Roblox's document says, so `status: paused` on a new campaign is written by an update straight after the create. A run that stops between the two, because the save of the new campaign's ID failed (a 503 from the data store, a save whose outcome is not known), still sends the pause before it stops, as long as it holds the lock, and says so in its error (`Before it stopped, apply sent what the definition says cannot wait for the save of adCampaigns.summer (ID 555): status paused.`, or why it did not); the record of the started create stays, and you settle it as the message says. A run that loses the lock sends nothing, and a campaign made by a run that was killed, or whose lock was lost, is active until a run or a person pauses it, and the record that holds its address keeps every later run from pausing it: giving a new campaign a start that is still ahead keeps that from costing anything. A cancelled campaign reads as `cancelled`, which the project cannot set. **Setting `active` runs or resumes a campaign, which spends its budget, so resuming a campaign needs `--allow-spending`, and pausing one does not**: pausing saves money. A campaign that is created with `status: active` is covered by the flag the create needs. The plan prints `spends money: status active` under a resume, counts it in its last line, and prints a caution under a change to `status`; read it before you apply.
- **`rollout import` leaves out what a project cannot hold.** Roblox lists campaigns that were cancelled, and campaigns made in Ads Manager with an objective the API does not create (`awareness`, `reach`, `videoViews`, `highValueAction`). Their `status: cancelled` and those objectives are set by Roblox and cannot be written, and a project that held one would be refused by every command, with taking the campaign out of the file, which cancels it, the quick way out. Import leaves each value out, says so (`adCampaigns.<label>.<property>: <value> is set by Roblox and cannot be written; left out of rollout.yml`), and still binds the campaign. When Roblox has a budget cut queued, import writes the queued amount and says so (`Roblox has "5000000" now and "3000000" queued (from <time>); rollout.yml gets the queued value`), so that the plan after midnight does not offer to raise it back.
- **Ads inside a campaign** (pausing one ad, say) are not managed.

A CI job that may create a campaign, change its budget, schedule or creatives, or resume it must pass `--allow-spending` itself: see [Continuous deployment](continuous-deployment.md).

## Experiments

Status: **Proposed**, drafts built 2026-12-04 and run live on the sandbox the same day (two drafts created, updated and discarded); **starting, scheduling and completing built the same day and not run live**: nothing about them is marked verified.

An experiment is an A/B test of in-game configs (or of matchmaking). rollout makes, changes and discards **draft** experiments from `rollout.yml`, under `experiments`: a draft has not started, so it affects no player. It can also **start, schedule and complete** one, from `state` (below). Those moves act on players, so read the plan before you apply.

```yaml
configs:
  InExperienceConfig:              # the experiment's config key must be published first
    entries:
      rolloutTest: Hello

experiments:
  greeting:
    name: rolloutTestA             # a letter first; letters, digits, _ and . only; 100 characters at most
    description: Which greeting keeps players
    exposurePercent: 20            # the share of players in the experiment, 0 to 100
    durationSeconds: 1209600       # 14 to 60 days: fourteen days
    productType: inGameConfigs
    universeGoalMetric: day1Retention
    inGameConfigVariants:
      - variantMeta: { label: control, isBaseline: true, weight: 50 }
        configEntry: { key: rolloutTest }                       # the control has no entryValue
      - variantMeta: { label: friendly, isBaseline: false, weight: 50 }
        configEntry: { key: rolloutTest, entryValue: Hi there! }
    targetingRule:                 # reverse Polish notation: level >= 10
      - operand: { attributeReference: level }
      - operand: { literalValue: { integerValue: 10 } }
      - operator: OPERATOR_GTE
```

```
rollout plan --env production
```

```
rollout plan: production (universe 5678901234)

+ experiments.greeting (create)
    name: rolloutTestA
    description: Which greeting keeps players
    exposurePercent: 20
    ...

Plan: 1 to create.
```

- **What is written.** The name, description, exposure, duration, product type, goal metric, the variants of an in-game configs experiment (`inGameConfigVariants`: each variant's label, baseline flag, weight and config entry), the variants of a matchmaking experiment (`matchmakingVariants`, with the places of each) and the targeting rule. The variants and the rule are written as Roblox reads them, as one piece each, so a change to one variant sends the whole list. **`operationalStatus` is only reported** (it cannot be set; the project is refused if it sets either), and import leaves them out. `operationalStatus` is the status of an operation in flight on the experiment (a start, a schedule, an update, a delete): `ready`, `creating`, `updating`, `starting`, `stopping`, `scheduling`, `deleting`, `rampingUp`, `syncing` or `rollingOut`. A draft has no variant IDs (Roblox assigns them when the experiment runs), so a variant is told apart by its `label`, and you do not write `variantId`.
- **The lifecycle: `state`.** An experiment is a draft until you say otherwise, and one the project names with no `state` is left as it is. `state: running` starts it now, `state: scheduled` with `scheduledStartTime` (a UTC time) schedules it, and `state: completed` stops it. `completeWith` names, by its label, the variant to roll out; leave it out and the experiment is stopped with no winner. Each is a call of its own that rollout waits for:

  ```yaml
  experiments:
    greeting:
      name: rolloutTestA
      # ...the draft's properties, as above...
      state: running          # a draft started now: players are in the experiment from this apply on
  ```

  ```
  ~ experiments.greeting
      state: draft -> running
        in doubt: The spec does not say from which states a start, a schedule or a completion is allowed, ...
        caution: Roblox's document says starting an experiment starts it immediately, ... each acts on players.
  ```

  Later, to end it and keep the winner:

  ```yaml
      state: completed
      completeWith: friendly   # a label of the variants; rollout finds its ID in the running experiment
  ```

  ```
  ~ experiments.greeting
      state: running -> completed
        sent with it:
            completeWith: friendly (variant 9002)
                caution: Roblox's document says the completion 'rolls out the selected variant': the variant's value becomes the experience's, ...
        in doubt: The spec does not say from which states a start, a schedule or a completion is allowed, ...
        caution: Roblox's document says starting an experiment starts it immediately, ... and completing one stops it: each acts on players.
      note: state: completing with `friendly` (variant 9002) publishes welcome = "Hi there!" to InExperienceConfig; the project does not manage config InExperienceConfig, so nothing there puts another value back
  ```

- **Only the moves Roblox allows, and only from a state at rest.** A start or a schedule is made from a draft, and a completion from a running experiment, and only while `operationalStatus` is ready or not set (an operation still in flight is not interrupted). rollout reads the experiment again just before each call. Any other move is **held**, with a note, and nothing is sent: a scheduled experiment set to `running`, a scheduled or draft one set to `completed` (the spec says nothing of completing a scheduled experiment, so rollout does not), a schedule with no `scheduledStartTime`, a `completeWith` that is not a label of the variants, or one whose variant has no ID yet. An experiment already in the state the project says (a `completed` one with `state: completed`) is no change and no note, and so is one that has **moved past** it (below). When a guard holds a move, the hold reads as the move: `held: rollout starts an experiment only from a draft, and this one is scheduled: ...`. Every other property keeps the draft-only rule: a move is the only write to an experiment that is not a draft, so an edit beside it is held, and it holds the move beside it too.
- **What completing does to players and to config.** The spec says completing "rolls out the selected variant": players get that variant's config value from then on, and the experiment stops. **The completion publishes a config revision of its own** (seen live on 2026-12-04, in `InExperienceConfig`, with the message `RBLX_PUBLISHED_FROM_EXPERIMENT_VARIANT:{...}`): the winner's config key is set to the winner's value on Roblox. So the project's `configs` must say the same, or the next deploy puts the old value back and rolls the winner back for every player, which is what happened on the live run. The plan of a completion names the key and the value it publishes, and:
  - **when the project manages `configs.InExperienceConfig.entries` and its entry for the key is another value (or there is none), the completion is held**, with a note that says to put the winner's value in the project's configs **in the same change**;
  - **when the entry already holds the winner's value, the completion goes**, and the config change in the same run is an ordinary one;
  - **when the project does not manage that repository, the completion is not held**: the plan still names the key and the value, and says the project does not manage the repository.

  ```yaml
  configs:
    InExperienceConfig:
      entries:
        welcome: Hi there!      # the winner's value, in the same change as the completion

  experiments:
    greeting:
      # ...
      state: completed
      completeWith: friendly
  ```

  ```
  ~ experiments.greeting
      state: running -> completed
        sent with it:
            completeWith: friendly (variant 9002)
      note: state: completing with `friendly` (variant 9002) publishes welcome = "Hi there!" to InExperienceConfig; the project's configs.InExperienceConfig.entries already holds it
  ```

  With the config still saying `Hello`, the same plan shows `? state: skipped (held: completing with `friendly` (variant 9002) publishes welcome = "Hi there!" to InExperienceConfig, and the project's configs.InExperienceConfig.entries has "Hello" for it, so the next deploy puts that back and rolls the winner back for every player: put "Hi there!" at configs.InExperienceConfig.entries.welcome in the same change. ...)` and a `(held write)` note, and nothing is sent. (Which repository an experiment's entries belong to is not in the spec: `InExperienceConfig` is the one the live run used, and the definition says so as data.)
- **After a completion (round 46).** A completion with a winner publishes the winner's value at the variant's key in `InExperienceConfig` by itself, and that holds whoever completes the experiment: rollout's `state: completed`, or a person in the Creator Hub. From then on a project whose `configs` hold another value for that key would put the old one back with its next deploy, for every player, whatever the project says of the experiment (`running`, `completed`, or nothing, once the entry is taken out). So rollout does not: while rollout's state holds the experiment (the project names it, or the same plan forgets it), Roblox reports it completed, one of its variants that is not the baseline sets a key to a value, the published config holds that value at that key, and the project's configs would change the key, that change is a **held write** (a skip, with a `(held write)` note naming the experiment, the key and the value it rolled out, in the plan and again in apply, so the example deploy job stops), and the **forget** of the experiment is held too, so tidying up cannot carry the rollback through. The other entries of the same change go. **To keep the winner**, set the key to the winner's value in `configs`: nothing is held, and an experiment you no longer name is forgotten in the same run. **To change the key later**, take the experiment out of the project once the config agrees with the winner (it is forgotten, and rollout holds nothing more for it), then change the key. A completion with no winner publishes nothing, so nothing is held after one. **When Roblox cannot say** (round 47: the list of experiments cannot be read, or the variants of a completed experiment rollout's state holds cannot), rollout cannot tell whether a winner was rolled out, so a change to the entries is a held write (`held: entries is not changed, because rollout could not tell whether experiment exp-1 rolled out a winner: ...; nothing is sent; run again when Roblox answers.`), and so is the forget of the experiment; run again when Roblox answers. **A list that is not whole counts as unreadable** (round 48): more experiments than a page holds that the list does not page, a page without its list, or a row of an experiment rollout's state holds that gives no state, leaves a completed experiment unseen, so the entries are held the same way. **Only the entries are held for it**: a change to the rules that a running experiment blocks is still held with its own note, as it would be without the unjudged experiment. **Only a forget is held for an unjudged winner**: the removal of a draft (it never ran, so no winner) is not held. If the variants of a completed experiment stay unreadable, the note names the way out, which is deliberate: take the experiment out of the project and run `rollout state unbind experiments.<label>` (the exact address is in the note), which drops rollout's protection of its winner. A project whose state holds no experiment is not held for an unreadable list: that stays a warning. An experiment rollout's state does not hold (one you never managed, or one already forgotten) is not judged. Roblox's read of an experiment names no winner, so this is judged from the variants and the published value: if you set the same value by hand, it is held the same way.
- **Completing and changing the config in one apply (round 43).** A completion goes before the update of the config it would collide with, so `state: completed` with `completeWith: friendly` and `configs.InExperienceConfig.entries.welcome: Hi there!` is one apply with no failure: the completion, then the config written whole, as with no experiment running (Roblox refuses a config write that comes first, seen live on 2026-12-04). A start goes after the config update, as it always did.
- **A completion with no winner.** Leave `completeWith` out and the experiment is stopped and no variant is rolled out. The plan says so plainly under the change, `completeWith not set: stopped with no winner: no variant is rolled out`, and prints no caution about a variant being rolled out and no word of the config: a completion with no winner publishes nothing.
- **A state Roblox has moved past is information.** An experiment moves on by itself: a scheduled one starts, a running one ends. A project that still says `state: scheduled` for one that is running, or `state: running` for one that is completed or cancelled, asks for nothing that can be sent, and the plan says so as information, not as a held write: `note: state: Roblox has moved on to running; the project's `scheduled` asks for nothing`. It is in the plan's text and in the resource's `notes` in `--json`, and not in the top-level `notes` an unattended job stops on. The order is draft, scheduled, running, then completed or cancelled together. A `state` that is not later than Roblox's is still held: `completed` against a `cancelled` experiment, `running` against a scheduled one, a `completed` that no completion can write. **What an unattended job sees through an experiment's life:** a draft the project leaves alone, no note; `state: running` starts it, a change; the next run, no change; `state: scheduled` with a time, a change, and once the start time comes and Roblox starts it, a `note: state: Roblox has moved on to running ...` and exit 0 with nothing to change; `state: completed` with its `completeWith`, a change (held, with a note that stops the job, while the configs would undo it); afterwards, **while the project's configs hold the winner's value, no change and no note, and while they would put another value back, a held write with a note that stops the job** (see "After a completion", below); and the experiment taken out of the project, a removal that only forgets it (held, with the same kind of note, while the configs would undo the winner). A job stops only on the top-level `notes`, which are held writes.
- **A new start time for a scheduled experiment is held.** While Roblox says `scheduled` and the project says `scheduled`, a `scheduledStartTime` that differs from the one Roblox has (compared as times: `2027-01-15T14:00:00+02:00` and `2027-01-15T12:00:00Z` agree) is a held write with a note, `held: scheduledStartTime is "2027-01-15T12:00:00Z" on Roblox and the project says "2027-02-01T12:00:00Z": rollout does not move a scheduled experiment's start: ...`, and nothing is sent: the only call that sets a time is the schedule, which rollout makes only from a draft. Before Roblox has scheduled it (a draft) the time goes with the schedule, and once it has started the time is not compared.
- **Taking a finished experiment out of the project forgets it.** A completed or a cancelled experiment cannot be discarded and Roblox keeps it, so taking its entry out of `experiments` sends nothing: the plan says `note: (forget): Roblox keeps exp-1 (state is completed): applying this only forgets experiments.greeting, and rollout stops managing it; nothing is sent to Roblox for it, and exp-1 stays there`, and apply forgets the label. Nothing is discarded, so the plan prints no caution about a discarded record under it, and apply's line for it says `experiments.greeting: forgotten`, not `removed`; the summary counts it with the removals and says how many were only forgotten (`1 removed (1 only forgotten)`). It is no held write, so no deploy stops for it (on the live run, such a removal was held for ever until `rollout state unbind`). A **scheduled or running** experiment taken out of the project is still held, with a note, since rollout does not discard one that has started or is about to. **A completed experiment whose winner the project's configs would undo is held too** (round 46): the removal is not made and the experiment stays in state, with a `(held write)` note that says which key to set to which value ("After a completion", above).
- **Order within one apply.** An experiment that is created, edited and started in one apply is created first, then edited while it is still a draft, then started, each waited for. A start never goes before the edit of the draft it starts. **A move goes only if every other change of the experiment was made**: an edit that is held, refused, skipped or failed holds the start, the schedule or the completion too, and the experiment is reported as failed (the run does not succeed), because starting on the old values would be worse than not starting. The guard of each call is read just before that call, after the calls before it were waited for.
- **What a new experiment does with the lifecycle.** A new experiment is a draft. A `scheduledStartTime` or a `completeWith` alone is a value for a call and is never written by itself: with no `state` the draft is created and nothing else is sent. `state: draft` is a plain create. `state: running` creates it and starts it, `state: scheduled` with a time schedules it, and `state: completed` is held (a completion needs a running experiment) with a note, and only the create goes.
- **A label two variants share holds the completion.** `completeWith: friendly` with two variants labelled `friendly` is held, with a note naming the label and the lists the variants are in; give each variant a label of its own.
- **A start that Roblox says failed with a system error.** Roblox answered a start with `EXPERIMENT_API_ERROR_TYPE_SYSTEM_ERROR` and the experiment was running a minute later (2026-12-04), so rollout does not take that answer as proof that nothing happened. A create that gets it keeps its record as a create that was started and is not made again (bind or unbind it as the error says); an edit, a start or a completion is reported as of unknown outcome and the run still does not succeed: the next plan reads what happened, and offers the call again only if it did not take effect.
- **Import** writes `state` for a running, scheduled or completed experiment (and `scheduledStartTime` for a scheduled one) so the project says what Roblox has, and **leaves `state` out for a draft**: a draft is what an experiment is until it is moved, and a project that wrote `state: draft` would hold every deploy once the draft was started in the Creator Hub. A cancelled experiment's state is not written, since it cannot be set. `completeWith` is never imported: Roblox does not say which variant won.
- **Doubts.** The spec does not say whether an experience that is private or not active can run an experiment, from which states each call is allowed (these rules are rollout's, from the draft/running/completed states the spec names), or how to repeat a start safely. There is no flag on `apply` for these moves (a proposal in `docs/11-decisions.md`, open to the owner): the plan's caution and your review of the pull request are the check.
- **What Roblox refuses, and what rollout checks first.** Roblox refused four things on the live run (2026-12-04), each with a message of its own that the spec does not give. rollout checks two before it sends anything, and the other two are yours to know:
  - **A name** must start with a letter, may include letters, numbers, underscores (_) and periods (.), and be at most 100 characters (`rollout test A` was refused, `rolloutTestA` taken). **A duration** must be between 14 and 60 days, written in seconds (86,400 was refused, 1,209,600 taken). **The exposure** is 0 to 100 (the spec's words). A value that breaks one stops the plan with the property, what is wrong and the rule, and nothing is sent. **Only a value rollout would send is judged**: a value that equals what Roblox has (the name of a running experiment that the rule would refuse, say) is no change, nothing sends it, and it does not stop the plan. A value you change to one the rule refuses stops it. **Import** writes the name, duration or exposure Roblox has as Roblox has it, even when the rule refuses it, and says so in a note that names the experiment, the property and the rule; the value stays until you change it.
  - **The baseline variant's value is left unset.** "The control defers to the published config value": the control is `configEntry: { key: ... }` with no `entryValue`, and the other variants say theirs.
  - **A variant's config key must already be published** in the experience's config ("Publish the config before experimenting on it"): put the key in the project's `configs`, as in the example. One apply that adds the key and the experiment publishes the config first and then creates the experiment.
- **A refused create leaves nothing behind.** When Roblox finishes the create's operation with a failure, it has said that nothing was made: the resource fails with Roblox's reason, no "started, not recorded" mark is kept, and the next plan offers the create again. The mark stays only where the outcome is not known (no answer, a server error, an operation that never finishes). A refusal costs one call, so an unattended job can fix the value and run again.
- **Fields Roblox adds are not a change.** A draft's variants are read back with `variantId: ""` and `description: ""` on each and `entryValue: null` on the control. A field you left out that Roblox gives empty (`""` or `null`) is the same as not writing it; any other difference is still a change, and an update sends your value as written.
- **A started experiment rollout made is not a change.** Roblox gives each variant its `variantId` when the experiment starts running, and you never write it, so a variant you leave `variantId` out of is the same whatever ID Roblox gave it (`assigned`, for `variantMeta/variantId`). A draft that rollout made and a person then started reads as you wrote it: no change, no note, and the example deploy job does not stop. An edit of it (another weight, label or value) is still held, as a note, because it is no longer a draft.
- **The label is yours; the name is a property.** `experiments.greeting` is the address rollout keeps in state. Roblox gives the experiment its own ID when the create finishes. Renaming the experiment is a change to `name`, not a new experiment.
- **Create, update and discard each wait for Roblox.** All three answer with an operation, which rollout polls (after 1 second, then 2, 4, 8 and every 15, for up to 5 minutes) until it is done, and a failure Roblox reports is the resource's error (`operation <id> failed: ...`). The ID of a new experiment is taken from the finished operation, and the label is bound to it only then. An operation that never finishes fails the resource and binds nothing; the experiment may still appear, and `rollout state bind` adopts it. A discard that never finishes keeps the label bound, and the next run asks again: it reads the experiment, and a discard that finished after the wait leaves the record with the state `deleted`, so the next run forgets the label (see "An experiment Roblox no longer has", below); a discard still in flight is held, as a note, until it is done.
- **An update sends the whole experiment.** Roblox's document says the update is a full replacement of the mutable fields, so rollout sends every property above on each update: your value where `rollout.yml` has one, otherwise what Roblox has now. Nothing you leave out of `rollout.yml` is cleared. If Roblox cannot be read for a property you left out, the update is skipped (read before write). **The values it takes from Roblox are the ones read just before the call**, not the plan's: a field someone changed in the Creator Hub while `rollout apply` waited at its prompt is sent as it is then, and not put back. That includes a field that was not there at the plan: a description or a targeting rule someone set in the Creator Hub after the plan is sent as Roblox has it, and not cleared by the full replacement. A field that read cannot give is not guessed: the update is held.
- **Only a draft that is not being started or scheduled is ever written.** Before it changes or discards an experiment, rollout reads its `state` and its `operationalStatus`. A **scheduled, running, completed or cancelled** experiment is reported and never written: an edit or a discard of it is held, with the reason, in the plan and again by `rollout apply` (which reads them a second time just before the call, so an experiment started after the plan is not written either). So is a **draft whose status is not `ready`** (its start or schedule is in flight: the state reads `draft` until the operation is done, and a write then would act on an experiment that is being started), and any write when the state or the status **cannot be read** (the read failed, or the field is unknown); a status that is missing passes. A hold is not a failure; the next run holds it again until the experiment is a draft at rest. **A hold is a note** (below).

  ```
  ~ experiments.greeting
      ? name: skipped (held: state is running, and rollout writes only while it is draft: Roblox's document describes an experiment as a draft until it is started or scheduled, and rollout writes only drafts: a scheduled, running, completed or cancelled experiment is changed on Roblox, not from the project.)
  ```

  A removal is held the same way (`? (remove): skipped (held: ...)`) and the label stays bound; `rollout state unbind experiments.greeting` forgets it without touching Roblox.
- **What an unattended job sees of a hold.** An edit or a discard that is held is also a **note** of the plan, `experiments.greeting: held: state is running, and rollout writes only while it is draft: ...`, in the plan's text and in `rollout plan --json` under `notes`, the key the example deploy job in [Continuous deployment](continuous-deployment.md) stops on: the job stops before `apply`, because the project asks for a write that is not sent. `--detailed-exitcode` is not changed by it (a hold is no change; the code is 0 when nothing else changes), so a job that only checks that code does not see it: read `notes`. An experiment the project leaves as it is (no edit asked) that is running is only reported, with a note named after the property that is not one a job stops on, since it would otherwise stop every deploy of a project that holds a running experiment.
- **An experiment Roblox no longer has.** An experiment whose read answers 404, or whose record reads `deleted`, is gone. **A removal of it only forgets the label** (the plan says `Roblox no longer has <id> (...): applying this only forgets experiments.greeting`, and apply sends nothing): so a discard that finished after the wait ran out (the run said `operation <id> had not finished after 5 minutes`) is forgotten by the next run, and an experiment someone deleted in the Creator Hub, or one whose read says 404, does not stay bound. **A label the project still names** that is bound to such an experiment is said to be gone: each value is skipped with `Roblox no longer has <id> (...)`, nothing is sent, and a note tells you to take the label out of the project (the next plan forgets it) or to run `rollout state unbind experiments.greeting`, after which the next plan creates the experiment again from the project's values. rollout does not make it again by itself: a discarded experiment may have been discarded on purpose.
- **Removing a draft discards it.** Taking a label out of `rollout.yml` sends the discard, waits for it, and then forgets the label. **Roblox keeps a record of a discarded experiment with the state Deleted** (its document says so), so it is not erased: the plan prints a caution under the removal. The list leaves a Deleted record out, so `rollout import` does not bind it and a project is not asked to hold it.
- **What import does.** `rollout import` binds every experiment Roblox lists except a Deleted one, as `experiments.<label>` (the label comes from the name, in lower camel case), and writes it to `rollout.yml` like any other kind, a running or completed one included: it is yours to see, and every later change to it is held. The list is read by offset with the total Roblox gives (100 at a time); a read that does not reach the total is not taken as the whole list, and a bound experiment the list does not show is not taken as gone. Whether Roblox's `skip` pages on this list is to be probed.
- **Verified, and not.** The live run made a real round trip of the name, description, exposure (created and updated), duration, product type, goal metric, in-game variants and state. **Not tried:** matchmaking variants and the targeting rule. **Seen:** `skip` pages on the list (two experiments, `maxPageSize=1&skip=1` gave the second). `stateFilters=EXPERIMENT_STATE_DELETED` is refused by Roblox, and rollout does not send it (the patch file `experiment-state-filter-not-deleted`). The document says exactly one variant must be the baseline and weights need not total 100; rollout does not check that and passes on the error Roblox gives. The README lists each doubt.

## Removing a resource

When a label is in state but not in your file, plan shows `- address (remove)` and apply removes it. Deleting a whole section from the file removes every label in it. Leaving out the `experience` section removes nothing. It only means nothing is managed there.

What removal does depends on the kind. This is taken from the `remove` key of each file in `resources/`:

| Section | `remove` does |
|---|---|
| `experience` | Nothing. The experience is never removed. |
| `places` | Drops the label from state. The place stays on Roblox. |
| `passes` | Sets `forSale` to `false`. Roblox cannot delete a pass. |
| `products` | Sets `forSale` to `false`. Roblox cannot delete a product. |
| `badges` | Sets `enabled` to `false`. Roblox cannot delete a badge. A disabled badge is absent from Roblox's list, so import does not find it again; seen live on 2026-12-01. |
| `notifications` | Calls Roblox to archive the notification, then drops it from state. |
| `secrets` | Calls Roblox to delete the secret, then drops it from state. |
| `events` | Calls Roblox to delete the event, then drops it from state. |
| `groupEvents` | Calls Roblox to delete the event, then drops it from state. The event is gone for good, as with `events`. |
| `playerAttributes` | Calls Roblox to delete the attribute, then drops it from state. |
| `serverAttributes` | Calls Roblox to delete the attribute, then drops it from state. |
| `scoringConfigurations` | Calls Roblox to delete the configuration, then drops it from state. |
| `customSignals` | Calls Roblox to delete the signal from its configuration, then drops it from state. Roblox's document does not say a deleted signal can be recovered. |
| `analyticsAlerts` | Calls Roblox to delete the alert, then drops it from state. |
| `logAttributeRules` | Calls Roblox to delete the rule, then drops it from state. |
| `thumbnails` | Nothing on Roblox: rollout cannot remove a thumbnail (Roblox refused the delete for the source language live on 2026-12-01), so it forgets the label and says Roblox still has it. |
| `assets` | Drops the label from state. The asset stays on Roblox; set its `state: archived` to archive it explicitly. |
| `configs` | Drops the label from state. The published config and its draft stay on Roblox. |
| `languages` | Calls Roblox with the cookie to remove the supported language, then drops it from state; seen live for Spanish on 2026-12-01. Whether this also deletes translations is untested: the translation was removed first. |
| `translations` | Sets `name` and `description` to empty strings. Roblox removed the row live on 2026-12-01, but rollout kept its binding and offered removal again. `rollout state unbind translations.<code> --env <name>` clears the binding. |
| `adCreatives` | Calls Roblox to archive the creative, then drops it from state. Roblox refuses while an enabled ad uses the asset. Registering the same ID again unarchives it. |
| `adCampaigns` | Calls Roblox to cancel the campaign, then drops it from state. **Cancelling is permanent**: the campaign cannot be run again, and any other change to it is refused. |
| `homepageThumbnails` | Calls Roblox to delete the thumbnail, then drops it from state. Roblox's document does not say that a deleted thumbnail can be recovered, or what deleting one that the active personalization configuration shows does to the configuration; the plan says so under the removal. |
| `homepagePersonalizations` | Drops the label from state. The configuration stays on Roblox: the spec has no call that deletes one. |
| `creatorStoreProducts` | Sets `published` to `false`, then drops the label from state. Roblox has no call that deletes a product, and setting `published: true` again publishes it. |
| `localizationEntries` | Calls Roblox to delete the entry (the table's update, with the entry's deletion flag), then drops it from state. Roblox's document does not say that a deleted entry can be recovered, or that its translations stay. |

Where it says delete, the item is gone from Roblox. Read the plan's `-` lines before you answer `yes`.

**Removals run last, and children first.** An apply makes every create, update and replacement before it removes anything, and removes in the reverse of the order things are made in: the last section first and, within a section, the label planned last first. The plan lists the changes in that order, so its `-` lines come after every other line, and `--json` and apply's report say the same. It matters where Roblox will not let a parent go while something still uses it: a player attribute that a custom signal uses is refused (`HTTP 412: Component still referenced`, seen live on 2026-12-02), and a scoring configuration is deleted with its signals. Taking a scoring configuration out with its custom signals, or a player attribute out with the signals that use it, is one apply: the signals first, then the configuration, then the attribute. A signal that stops using an attribute and the removal of that attribute are one apply too, the update first. A replacement keeps its place: it makes the new item and removes the old one when its turn comes. The order is the order of the sections in the reference, not a search for what depends on what.

Once an item is dropped from state, a label with the same name in your file would be a create again for a kind whose ID comes from state. Configs, languages, translations and translators are looked up by their Roblox names or IDs instead.

## Which sections can create

rollout cannot create an experience, place or log attribute rule. Create them on Roblox, then run `rollout import`. A secret can be created, with its value from an environment variable (see "Secrets"). The experience is always selected by the environment's universe ID. An unbound label under `places` or `logAttributeRules` is shown in the plan as a skip, not a create, with `rollout cannot create a <kind>: create it on Roblox, then run rollout import`. A kind that cannot be listed, such as `plugins` or `creatorStoreProducts`, says `rollout cannot create a plugin: adopt an existing one with rollout state bind plugins.editor <id>` instead. A label named by its ID that is not in the list, under `homepagePersonalizations`, says `<id> does not exist on Roblox, and rollout cannot create a homepagePersonalization`. A skip is not a change: `rollout plan --detailed-exitcode` does not count it.

For a kind rollout can create, the plan checks the proposed body against the required fields in the patched spec. If one is missing, it skips the create with a reason such as `Roblox requires name: set passes.vip.name`. Apply checks every built body again, including required fields inside `json` values, and fails a call without sending it if one is missing: `not sent: Roblox requires ...`.

## Patches

A `patches/` folder in the project holds your own fixes for Roblox API changes. It is covered in [When Roblox changes](when-roblox-changes.md). It is read by `plan`, `apply`, `import` and `doctor`.
