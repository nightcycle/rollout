# The project file and the commands

Everything in this file is **Proposed**. The file format in particular is **Open**; see [11-decisions.md](11-decisions.md).

## Project layout

```
my-game/
├── rollout.yml          the project file
├── patches/             overlays for the spec or resource definitions (optional)
├── .rollout/            state for each environment, until state moves to a Roblox data store; do not delete
└── .env                 credentials; never committed
```

## `rollout.yml`

This example is illustrative. Property names follow the coverage table in the root README.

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
        visibility: public

auth: key-only            # or: allow-cookie

experience:
  visibility: private
  devices: [desktop, mobile, tablet]
  voiceChat: false
  privateServers:
    price: 0
  socialLinks:
    discord:
      title: Join the Discord
      uri: https://discord.gg/example
  icon: marketing/icon.png
  thumbnails:
    - file: marketing/thumbnail-1.png
      altText: Two ships exchanging cannon fire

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
- **The branch picks the environment** when `--env` is not given, as in Mantle. If no environment matches, rollout exits successfully without doing anything.
- **`overrides` is a deep merge** onto the base project for that environment.
- **Labels such as `start` and `shipOfTheLine` are the project's names.** State maps each one to a Roblox ID per environment.
- **Unknown keys are an error**, to catch typos. An unknown top-level key is taken for a section and rejected when the project is planned. Inside a resource, a property rollout does not know is rejected too; a field Roblox added yesterday is added as a property in a project patch, see [05-resources.md](05-resources.md).
- **`auth: key-only`** turns any property that needs a cookie into a plan-time error.

## Commands

| Command | What it does |
|---|---|
| `rollout init` | Writes a starter `rollout.yml`. |
| `rollout import --universe <id> --env <name>` | Builds a project from a live experience: values into the file, files onto disk, bindings into state. |
| `rollout plan` | Reads live values, compares them with the project, and prints the changes. Writes nothing. |
| `rollout apply` | Runs the plan and executes it. |
| `rollout publish [place]` | Publishes place files. Whether `apply` also does this is open. |
| `rollout outputs` | Prints the Roblox IDs for each label, as JSON, YAML or a Luau module. |
| `rollout api call <operation>` | Calls any operation in the spec. `rollout api list` and `rollout api describe` browse them. Built. |
| `rollout spec status`, `pull`, `diff` | Shows, updates or compares the pinned spec. |
| `rollout patch new`, `check` | Scaffolds an overlay from a warning, or lists overlays that no longer change anything. |
| `rollout state show`, `history`, `rollback`, `unlock` | Inspects and repairs state. |
| `rollout doctor` | Checks that the credentials work, lists the key scopes the project needs for reading and for applying (Roblox offers no way to ask which scopes a key has), lists what needs a cookie, and reports stale patches. |

Flags shared by `plan` and `apply`:

| Flag | Meaning |
|---|---|
| `--env <name>` | Chooses the environment. |
| `--json` | Machine-readable output on stdout. Human output goes to stderr. |
| `--strict` | Turns schema warnings into errors. Not built yet. |
| `--allow-purchases` | Permits creates that cost Robux. |
| `--detailed-exitcode` | Exits 2 when the plan has changes. Exit 2 means nothing else: a command used wrongly (an unknown flag, a missing value, a bad argument) exits 64 for every command. |

## What the plan prints

For each resource, one of: create, update, no change, remove, or skipped. For each changed property, the old and new value. Then three summaries:

- properties skipped because their live value was unknown, with the warning that caused it;
- properties that need a cookie;
- creates that will cost Robux, with the price.

## Outputs for game code

Game scripts need the IDs of passes, products and badges. `rollout outputs --format luau` writes a module mapping each label to its ID for the chosen environment. Mantle users asked for a better outputs format (issue #132) and for generated code (issue #178).

## Differences from Mantle's commands

| Mantle | rollout |
|---|---|
| `deploy` | `apply`, with `plan` as the dry run. |
| `diff` | `plan`. It compares against live values, not against a state file. |
| `destroy` | Not planned. Roblox cannot delete most resources, and rollout does not create the experience. |
| `import` | `import`, which also writes the project file. Mantle's wrote only state. |
| `state download`, `upload` | `state show` and `rollback`. There is no remote file to move. |
