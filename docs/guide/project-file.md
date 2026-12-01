# The project file

`rollout.yml` describes the experience you want. This page is the reference for what rollout reads from it today. [Getting started](getting-started.md) shows one in use.

A project folder looks like this. Only `rollout.yml` is required.

```
my-game/
├── rollout.yml       the project file
├── assets/           files that rollout.yml points at (import puts them here)
├── patches/          your own fixes for Roblox API changes (optional)
├── .rollout/state/   rollout's state, one folder per environment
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

The top-level keys are `environments`, `auth`, and one key for each **section** (`experience`, `places`, `passes` and so on). The file is read as YAML. `environments` is required.

A top-level key that is not `environments`, `auth` or a known section is an error when you run `plan` or `apply`: `unknown section; known sections: ...`. This catches typos before any call is made.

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

## `auth`

```yaml
auth: key-only
```

`allow-cookie` is the default. `key-only` stops rollout from ever sending a cookie, even if one is set. A property that needs a cookie is then noted in `plan` as one apply will skip, skipped in `apply` with the reason, and makes `rollout doctor` report that the project needs a cookie. See [Authentication](authentication.md).

## Sections and properties

Each section holds one kind of resource. The set of sections, and every property in each with its type and whether it can be imported, read and written, is the table in the [README](../../README.md#what-rollout-implements-today). It is generated from the definitions in `resources/`, so it is always what this build does. Those YAML files also list the allowed names for each enum (`values:`) and flag (`members:`).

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
- **Unknown properties are errors**, with a suggestion where one is close: `error: passes.vip.pric: unknown property; did you mean `price`?`. This is checked before any call to Roblox.
- **Properties with ❌ in the Write column cannot be set.** The experience's `name` and `description` are examples. Writing one is an error: `this property is read-only and cannot be set`.
- **Values have types.** `price: abc` is an error, with its location, before any call. Enums take the names in the definition (`visibility: public`), not Roblox's raw values. A `flags` property, such as `devices`, takes a list of the members that are on, and a member the list leaves out is off.
- **There are no pass-through fields.** A key named `extra` under a resource is an error, like any unknown property: `passes.vip.extra: rollout has no pass-through fields. To use a field rollout does not know, add it as a property in a patch file under patches/ (see docs/guide/when-roblox-changes.md).` See [When Roblox changes](when-roblox-changes.md).
- **A property with a 🍪** needs the cookie. See [Authentication](authentication.md).

## File properties and paths

A `file` property, such as a place's `file` or a pass's `icon`, is a path to a file on disk. Paths are relative to the project folder (the folder holding `rollout.yml`, or `--project`).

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

`rollout import` writes downloaded files to `assets/<section>/<label>/<property>.<extension>`, for example `assets/passes/vip/icon.png`. It does not overwrite a file already at that path unless you pass `--overwrite-files`, and `--no-files` skips downloads. Place files are only uploaded by `apply --publish`.

## Labels

A **label** is the key under a section: `vip` in `passes.vip`. The plan and the apply report call the resource `passes.vip`, and `rollout outputs` gives your game scripts the Roblox ID under that name.

Rollout does not find a resource by its name on Roblox. It finds it by state, which records the ID each label stands for. That has consequences:

- **A label in your file that state does not know is a create.** Even if a pass with that name already exists on Roblox, plan shows `+ passes.vip (create)`. To adopt an existing resource, run `rollout import`, which writes both the file and the state.
- **Renaming a label is a remove plus a create.** If you change `vip` to `vipPass`, plan shows `- passes.vip (remove)` and `+ passes.vipPass (create)`. Apply would take the old pass off sale and make a second one. To rename a label without that, run `rollout state mv passes.vip passes.vipPass --env <name>` and rename it in the file too; see [State](state.md).
- **Choose labels that are valid names in Luau**, such as `vip` or `fiftyCoins`. Import makes labels in lower camel case from the Roblox name. A label with other characters works, but is awkward in the module that `rollout outputs --format luau` writes.

## Removing a resource

When a label is in state but not in your file, plan shows `- address (remove)` and apply removes it. Deleting a whole section from the file removes every label in it. Leaving out the `experience` section removes nothing. It only means nothing is managed there.

What removal does depends on the kind. This is taken from the `remove` key of each file in `resources/`:

| Section | `remove` does |
|---|---|
| `experience` | Nothing. The experience is never removed. |
| `places` | Drops the label from state. The place stays on Roblox. |
| `passes` | Sets `forSale` to `false`. Roblox cannot delete a pass. |
| `products` | Sets `forSale` to `false`. Roblox cannot delete a product. |
| `badges` | Sets `enabled` to `false`. Roblox cannot delete a badge. |
| `notifications` | Calls Roblox to archive the notification, then drops it from state. |
| `secrets` | Calls Roblox to delete the secret, then drops it from state. |
| `events` | Calls Roblox to delete the event, then drops it from state. |
| `playerAttributes` | Calls Roblox to delete the attribute, then drops it from state. |
| `serverAttributes` | Calls Roblox to delete the attribute, then drops it from state. |
| `scoringConfigurations` | Calls Roblox to delete the configuration, then drops it from state. |
| `analyticsAlerts` | Calls Roblox to delete the alert, then drops it from state. |
| `logAttributeRules` | Calls Roblox to delete the rule, then drops it from state. |

Where it says delete, the item is gone from Roblox. Read the plan's `-` lines before you answer `yes`.

Once an item is dropped from state, a label with the same name in your file would be a create again.

## Which sections can create

Not every kind can be created through the API. `experience`, `places`, `secrets` and `logAttributeRules` cannot: create them on Roblox, then run `rollout import`. A label of these kinds that state does not know is planned as a create, but apply skips it with `rollout cannot create a <kind>; create it on Roblox, then run rollout import`.

## Patches

A `patches/` folder in the project holds your own fixes for Roblox API changes. It is covered in [When Roblox changes](when-roblox-changes.md). It is read by `plan`, `apply`, `import` and `doctor`.
