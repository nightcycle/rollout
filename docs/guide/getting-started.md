# Getting started

This page takes you from nothing to a clean plan, then through one change. The examples use an invented experience called Harbor Run, with universe ID `5678901234`. Every ID and number below is made up.

Three terms first:

- A **plan** is a comparison of your project file with what Roblox holds now. It changes nothing.
- A **label** is the name your project file gives a resource, such as `vip` for a game pass. Roblox knows the pass by a number; the label is yours.
- **State** is rollout's record of which Roblox ID each label stands for. It is described in [State](state.md).

## 1. Install rollout

Everything below happens in one **project folder**. It holds `rokit.toml`, `rollout.yml`, `.env` and the downloaded `assets/`. It may be a git repository, but it need not be. Make it now if you have none.

With [Rokit](https://github.com/rojo-rbx/rokit), the toolchain manager for Roblox projects, add rollout to your project. In the project folder, run `rokit init` first if it has no `rokit.toml`:

```
rokit add nightcycle/rollout
```

Rokit asks once, at the terminal, whether you trust the tool; answer yes. It then installs the latest release, and adds `rollout = "nightcycle/rollout@<version>"` to `rokit.toml`, so that everyone who works on the project runs that version after `rokit install`. `rokit add --global nightcycle/rollout` installs it for every folder instead. To move the project to a newer release, run `rokit update nightcycle/rollout` and then `rokit install`: `rokit update` only changes `rokit.toml`, and `rokit install` downloads the release. Releases are built for Windows (x64), macOS (Intel and Apple silicon) and Linux (x64 and Arm64), and each release's `SHA256SUMS` lists the SHA-256 of its downloads.

Or build it from source with `cargo` (Rust 1.90 or later):

```
git clone https://github.com/nightcycle/rollout
cd rollout
cargo build --release -p rollout
```

The binary is `target/release/rollout` (`rollout.exe` on Windows). Put it on your `PATH`, or install it:

```
cargo install --path crates/rollout
```

Check it runs:

```
rollout --version
```

## 2. Create an API key and set credentials

Create an Open Cloud API key for your experience by following [Roblox's guide](https://create.roblox.com/docs/cloud/auth/api-keys). Add your experience to the key, then add the scopes below.

A first import and plan only read. Import reads every kind of resource rollout covers, so for a full first import give the key these read scopes. They are what `rollout doctor` lists for a test experience. Version 0.8.0 also lists `universe.localization:read`, which no key can be given, so leave it out:

```
ad.campaign:read
asset:read
creator-store-product:read
developer-product:read
game-pass:read
legacy-asset:manage
legacy-team-collaboration:manage
legacy-universe:manage
universe.analytics.alert:read
universe.analytics.dashboard:read
universe.analytics:read
universe.event:read
universe.matchmaking-configuration:read
universe.notification-string:read
universe.place:read
universe.secret:read
universe.thumbnail:read
universe:read
```

A kind whose scope the key lacks is skipped, with the reason, and the rest goes ahead. Applying changes also needs write scopes, for the kinds the project changes. For that test experience they were `developer-product:write`, `game-pass:write`, `universe-places:write`, `universe.place:write` and `universe:write`. Once you have a project, `rollout doctor` prints the exact lists for it, read and apply separately (step 4), so use it to check the key you made.

**Only with `state: datastore`** (the default; see [State](state.md#where-it-is-kept)), the key also needs read and write on the experience's data stores: `universe-datastores.objects:read`, `:create`, `:update` and `:delete`, `universe-datastores.versions:list` and `:read`, and `universe-datastores.control:create` for the first save, which makes the data store. With `state: local` it needs none of these.

Make a folder for your project, if you did not in step 1, and put the key in a file called `.env` inside it:

```
ROLLOUT_API_KEY=<your API key>
```

rollout reads `.env` from the folder you run it in, or a parent folder. A variable already set in your shell wins over `.env`. Add `.env` to your `.gitignore` now (`rollout init` does this for you; see step 3). The [authentication](authentication.md) page covers the optional cookie and what rollout prints.

**The cookie is not needed for a first import.** A few properties can only be read with a `.ROBLOSECURITY` cookie, such as an experience's `genre` and localization. Without one, import skips each of them, lists it under `Skipped:` with the reason (for example `this operation only accepts a cookie; set ROBLOSECURITY`) and leaves it out of `rollout.yml`. The rest of the import goes ahead and exits 0. A later plan skips a cookie-only property that your file sets, with the same reason, and counts it on its last line (step 5). Set the cookie only if you want those properties managed.

## 3. Import your experience

`rollout import` reads an existing experience and writes a project from it. It changes none of the experience's resources: the one thing it writes to Roblox is rollout's own state, in the experience's data store, and the lock it holds while it saves that state (more on that below). In your project folder:

```
rollout import --env production --universe 5678901234
```

`--env` names the environment, which is one target experience in your project file. You pick the name. `--universe` is needed the first time, while the environment is not in `rollout.yml` yet. If `rollout.yml` already names the environment's universe (as `rollout init --universe` writes it), leave `--universe` out; giving it is allowed when it is the same number, and a different number stops the import with an error.

Output:

```
rollout import: production (universe 5678901234)

experience: 3 properties
places: 1 (start)
passes: 1 (vip)
products: 1 (fiftyCoins)
badges: none
secrets: none
notifications: none
events: none
playerAttributes: none
serverAttributes: none
scoringConfigurations: none
analyticsAlerts: none
logAttributeRules: none
thumbnails: none
assets: none in state (Roblox cannot list these; adopt one with rollout state bind)
configs: none named (Roblox cannot list these; name one in rollout.yml)
languages: none
translations: none
translators: none
translatorGroups: none
translatorGroupRoles: none
plugins: none in state (Roblox cannot list these; adopt one with rollout state bind)
dashboards: none
icons: none
groupEvents: none
adCreatives: none
adCampaigns: none
homepageThumbnails: none
homepagePersonalizations: none
creatorStoreProducts: none in state (Roblox cannot list these; adopt one with rollout state bind)

Files: 2 downloaded
  places.start.file -> assets/places/start/file.rbxl
  passes.vip.icon -> assets/passes/vip/icon.png

Wrote rollout.yml (13 values added) and state for production.
```

Each line is a kind of resource and what was found. `skipped` in place of `none` means rollout could not list that kind, usually because the key lacks a scope; a `Skipped:` block after the files says why. The rest of the import still goes ahead, and the exit code is 0 even when kinds or properties were skipped. An import exits 1, and writes nothing, when it cannot read or lock state: with data store state, a wrong universe ID or a key without access stops it there. Any other read that fails prints a warning, and the import still exits 0, even when every read fails. That includes a first import with `state: local`, which then writes only state, so read its warnings.

`none in state` means Roblox has no list for that kind and rollout has no bindings to read: import reads the assets, plugins and Creator Store products already bound in state, and cannot discover others. A config repository is known by its name, so writing that name under `configs` in `rollout.yml` is enough: the next import reads it. One that has nothing published yet is left as you wrote it.

On standard error, rollout also prints a line such as `` state: data store `rollout` in universe 5678901234 ``. That is where state is kept: in a data store in your experience, so the import needs the key to be able to write there. If the key cannot, the error says to grant it read and write on the experience's data stores, or to add `state: local` to keep state in the project folder.

Import downloads files into a folder of its own, checks that state has not moved, then moves the files into the project, writes `rollout.yml` and saves state. If it stops after it has moved the files, it puts them back (and puts back a file it replaced, with `--overwrite-files`) and says `Nothing was written`, or names what it could not put back; if the save of state fails and nobody can tell whether it was made (no answer at all, a server error, or a refusal that came after an attempt that may have been carried out), it leaves what it wrote and says what to check, and which files to remove before it is run again. A save that Roblox carried out and answered with a failure, whose retry was then refused because the first attempt had moved the version, is found out to have been made, and import says so in a note. It writes `rollout.yml` only if the file is still what it read at the start, so two imports into one folder do not lose each other's labels: the second says so, and is run again. And it does not settle a create that an earlier run started and never recorded: while a section has one, import binds no new item in that section, under any label, and lists them once among the skips, until you settle the record as `rollout plan` says (see [State](state.md#rollout-state-bind-and-rollout-state-unbind)). Import is run by a person, not by a job: after one that was stopped or killed, run it again before any apply (see [State](state.md#if-state-is-lost)).

Import leaves three things behind:

**`rollout.yml`**, the project file:

```yaml
environments:
  production:
    universe: 5678901234
experience:
  active: true
  devices:
  - desktop
  - mobile
  voiceChat: false
places:
  start:
    name: Harbor Run
    maxPlayers: 24
    file: assets/places/start/file.rbxl
passes:
  vip:
    name: VIP
    forSale: true
    price: 499
    icon: assets/passes/vip/icon.png
products:
  fiftyCoins:
    name: 50 Coins
    forSale: true
    price: 25
```

On a first import, `vip` and `fiftyCoins` come from the names on Roblox, and the experience's root place is labelled `start`. Later imports preserve labels still bound in state; languages and translations always use their exact language codes. You can keep these labels. Import leaves out properties that sit at their default value. The file's every key is explained in [The project file](project-file.md).

**`assets/`**, the files import downloaded: the place file and any icons. A line ending `(thumbnail copy)` means Roblox would only give a re-rendered, size-capped image, not the file that was uploaded.

**The state for this environment**, in the data store `rollout` in the experience. It is not in the project folder, so there is nothing to commit and nothing here to delete. To keep state in the folder instead, put `state: local` in `rollout.yml` before the first import (see `rollout init`, below): the state is then `.rollout/state/production/`, and you must not delete it.

Import more environments the same way, with `--env staging --universe <id>`. Once the project describes one environment, importing another leaves the shared sections alone: only what differs from the project goes into `environments.staging.overrides`, and its downloaded files go under `assets/staging/` (a file identical to one the project already has is not kept twice). See [Importing a second environment](project-file.md#importing-a-second-environment).

Add a `branches` list to the environment so rollout can pick it from your git branch. This is optional; without it you pass `--env` each time.

```yaml
environments:
  production:
    universe: 5678901234
    branches: [main]
```

### `rollout init`, and local state

`rollout import` writes `rollout.yml` itself, so you can skip this. Use `rollout init` when you want a starter file and a `.gitignore` before you import, or when you start a project with no experience to import:

```
rollout init --env production --universe 5678901234
```

`--env` (default `production`) names the environment, `--universe` is the experience's universe ID (without it the file holds the placeholder `YOUR_UNIVERSE_ID`, and init says to replace it), `--project <dir>` is the folder (default the current one, made if missing), and `--force` replaces an existing `rollout.yml`; without it, init stops with `rollout.yml already exists; use --force to replace it`. It writes:

- `rollout.yml`: a schema line for your editor, the environment, `state: datastore` with a comment, `experience: {}` and commented examples;
- `.gitignore`: made if missing, otherwise `.env` and `.rollout/` are added to it unless they are already there.

To keep state in the folder instead of a data store, run `rollout init`, change `state: datastore` to `state: local` in `rollout.yml`, and then run `rollout import --env production`. With local state the key needs no data store scopes (step 2).

## 4. Check your setup

```
rollout doctor --env production
```

`rollout doctor` writes nothing. It makes one request with your API key to read the experience, with `state: datastore` one more with the key to read the state entry in the data store, and one with the cookie if you have set one. It then prints the API key scopes your project needs, the properties that need a cookie, whether any of your patches are stale (see [When Roblox changes](when-roblox-changes.md)), and, for a project, `Project values`: whether `rollout plan` would refuse the project's values in any environment (see below). Its last line is the result:

```
Result: ok
```

Doctor exits 0 when the result is `ok` (or `ok, with 1 stale overlay`), and 1 for any other result: a credential Roblox refused, a cookie the project needs and does not have, `ROLLOUT_API_KEY` not set (`Result: ROLLOUT_API_KEY is not set, so nothing that needs it was checked against Roblox: set it, or pass --offline.`, so a CI job whose secret is missing fails), or nothing checked against Roblox because no experience was chosen (when both of those are true, one line says both), or an environment whose values `rollout plan` would refuse. When more than one check failed, the result line names one of them and the sections above it show each. With `--offline` it makes no request, and its result is about the files alone.

For a project, doctor also judges the values of every environment, not only the one it chose, with no request and so also with `--offline`: it resolves each environment's sections as `plan` does and runs the check `plan` runs of the values before its first read. It does not open a file a property names or the state: a missing icon file, or state that cannot be read, is found by `plan`. An environment that `plan` would refuse is a failed check, listed with the words `plan` prints, and doctor exits 1:

```
Project values
  failed - 1 of 2 environments would be refused by `rollout plan`: staging
    staging: experience.visibility (under environments.staging.overrides): rollout cannot write this property: it is read-only ...
```

A whole section that an environment's overrides take away is said as a `warning:` line under it; a warning does not change the exit code. A folder with no `rollout.yml` has no such section.

With `state: local`, doctor prints no `state:` line under `Credentials` and no `state: data store` line under its heading, lists no data store scopes, and reads nothing from the data store.

It does not test which scopes your key has, apart from the state entry: if Roblox refuses the key for the data store, doctor fails and says to grant the key read and write on the experience's data stores, or to add `state: local`. For the rest it lists the scopes the project needs, so you can compare them with your key. If a read is refused for a missing scope, rollout retries with the cookie when the operation accepts it and the project allows it, and says so. Without a successful fallback, the property is skipped with the key's error, such as `HTTP 403: Scope not authorized.` Localization needs the cookie: no key can have the localization scopes Roblox's document asks for. See [Authentication](authentication.md).

## 5. Plan

```
rollout plan --env production
```

You can leave `--env` out once the folder is a git repository and the environment has `branches`: rollout then picks the environment whose `branches` match your current git branch (see [How an environment is chosen](project-file.md#how-an-environment-is-chosen)). In a folder that is not a git repository, or on a detached head, it cannot tell and exits 1; if no environment matches the branch, it says so, says there is nothing to do, and exits 0. `apply` chooses the environment the same way and takes `--env`; `import` always needs it. `doctor` chooses the same way and takes `--env` too (with no `rollout.yml` in the folder, `--env` is an error, as for `check`): in a folder that is not a git repository, or on a detached head, it stops with the same error and exits 1. If no environment matches the branch, it has no experience to check, so it prints `not run - no universe selected`, ends with `Result: nothing was checked against Roblox: no universe is selected. Pass --env to choose an environment.` and exits 1. So give it `--env`.

Right after an import the plan is clean:

```
rollout plan: production (universe 5678901234)

Plan: no changes.
```

That is the goal of this page: your file and Roblox agree. When a plan has no changes but skipped some properties (for example cookie-only ones, with no cookie set), the last line says so, and that is still a clean plan:

```
Plan: no changes. 1 property skipped.
```

With more than one it reads `Plan: no changes. 3 properties skipped.`

## 6. Change one value and plan again

Open `rollout.yml` and change the VIP pass price from `499` to `599`:

```yaml
passes:
  vip:
    price: 599
```

```
rollout plan --env production
```

```
rollout plan: production (universe 5678901234)

~ passes.vip
    price: 499 → 599

Plan: 1 to update.
```

### Reading a plan

| Mark | Meaning |
|---|---|
| `+ passes.x (create)` | The label is in your file and has no entry in state, so rollout plans a create. Kinds whose labels are Roblox names are checked live first; see [Labels](project-file.md#labels). |
| `~ passes.x` | The resource exists. The lines under it are the properties that differ, as `live → wanted`. |
| `-/+ thumbnails.hero (replace)` | The image changed: a new item is created and the old one removed. No built-in kind offers this now: Roblox refused the per-language thumbnail calls for the source language live on 2026-12-01, so thumbnails are read only. |
| `~ thumbnails (order)` | The order of the labels of a kind that has an order write changed. rollout does not offer one for thumbnails: Roblox refused the source-language order write live on 2026-12-01. |
| `- passes.x (remove)` | The label is in state but no longer in your file. What removal does depends on the kind; see [The project file](project-file.md#removing-a-resource). |
| `? price: skipped (reason)` | rollout could not read the live value, so it did not compare it. Nothing will be written for that property, unless the item is replaced: a replacement is a new item, and gets everything your file sets. |

The plan lists the changes in the order `rollout apply` makes them: every create, update and replacement first, and then every removal, the last section first (see [Removing a resource](project-file.md#removing-a-resource)).

A new file shows a note, such as `icon: passes/ship.png  (not uploaded by rollout yet)`. The other notes are `the local file changed` and `changed on Roblox since the last apply`.

A property is skipped when:

- the key lacks a scope and no fallback read succeeds: `? active: skipped (HTTP 403: Scope not authorized.)`;
- the property needs a cookie to be read and you have none: `? genre: skipped (this operation only accepts a cookie; set ROBLOSECURITY)`;
- the project says `auth: key-only` and the property needs a cookie to be read;
- Roblox did not return the field. This is the case [When Roblox changes](when-roblox-changes.md) is about.

Skips do not fail the plan, and everything else is still compared. The last line counts them: `Plan: no changes. 1 property skipped.`

A change may carry a line that begins `in doubt:`. It marks a write that Roblox's document or live calls give a reason to think will be refused, or will not do what it asks, and the line says the reason. Some remain untried. One was refused when it was tried, for a reason that is not known: the call that activates an experience, for a test experience on 2026-12-07, so a change to `experience.active` carries the line. A write that Roblox is known to refuse, or to accept and not apply, is not offered at all (the source-language icon and thumbnail calls, refused live on 2026-12-01; the experience's `visibility`, accepted and not applied on 2026-12-07). The README's table lists every property in doubt.

A change may also carry a line that begins `caution:`. It is a sentence from Roblox's document about what else the change does: changing a private server price cancels every subscription, deleting a secret is permanent. Nothing is in doubt there; rollout tells you before you apply.

A line that begins `sent with it:` is followed by one line for every other property the same call sends, with its value and where the value comes from: nothing after it for a value your file sets, `(from Roblox)` for one rollout read, `(default)` for the definition's default, and `(sealed, from $NAME)` for a secret's value, never its content. Turning paid access on sends the price too; a whole-item update such as a scoring configuration's sends every weight it has. A property in doubt says so under its line. `rollout plan --json` has the same list as `sentWith` on each change. If one of them could not be read, the change is skipped, and the reason says which.

Two more skips say that a change cannot happen at all: `<property> can only be set when the item is created`, and `rollout cannot write <property>`. Neither counts as a change.

A create is also skipped when it would lack a field Roblox requires. The reason names the property to set when rollout knows it, for example `Roblox requires name: set passes.vip.name`. The missing fields come from the pinned spec with patches applied.

Warnings print on standard error after the plan, one per line, starting `warning: `. They name the resource, the field and what was found. When there are warnings, the plan ends with a hint to run `rollout patch new`.

Useful flags: `--env <name>` chooses the environment, `--json` prints the plan as JSON on standard output, and `--detailed-exitcode` makes the exit code 2 when the plan has changes, when it holds back a create that an earlier run started and never recorded (see [State](state.md#rollout-state-bind-and-rollout-state-unbind)), or when a change that commits money could not be judged because its live value could not be read (the default is 0). `--project <dir>` points at a project folder other than the current one.

Exit 2 means only that `plan --detailed-exitcode` found changes, a create an earlier run started that is still to be settled, or a change that commits money and could not be judged. A command used wrongly, such as an unknown flag or a missing argument, exits 64. A command that runs and fails exits 1.

A mistake in your file, such as a misspelled property, stops the plan before it reads the managed resources. State is kept in a data store by default, so it may already have been read from Roblox:

```
error: passes.vip.pric: unknown property; did you mean `price`?
```

## 7. Apply

`rollout apply` makes Roblox match your file.

**What has been tested.** The first live writes ran under supervision in one sandbox experience on 2026-12-01. The [coverage table](../../README.md#what-rollout-implements-today) marks completed write/read-back round trips as `verified`; everything else remains `documented` or `probed`. Some writes were refused, including the source-language icon and thumbnail calls; see the [verification report](../09-verification.md#first-live-writes-on-2026-12-01). State in a data store ran for one job at a time, and with two and three applies started at the same moment, where the lock let exactly one through each time. Run one job at a time, try your changes on a sandbox experience before using a live game, and run `rollout plan` afterwards to check the result.

```
rollout apply --env production
```

Apply makes the same plan, prints it, and asks:

```
rollout plan: production (universe 5678901234)

~ passes.vip
    price: 499 → 599

Plan: 1 to update.
Apply these changes to production (universe 5678901234)? Type "yes" to continue: 
```

Only `yes`, in lower case, continues. Anything else, including an empty answer, prints `Cancelled. Nothing was changed.` and exits 1. Apply carries out the plan it printed, not a fresh one. The question is asked only when standard input is a terminal. In a script or a CI job without `--yes`, apply prints the plan and `Not applying: there is no terminal to ask. Run again with --yes to apply this plan without asking.`, and exits 1 without writing anything.

After the changes, it prints a report:

```
passes.vip: updated
    wrote: price
Apply complete: 0 created, 0 replaced, 1 updated, 0 removed, 0 skipped, 0 failed.
```

### Reading the report

Each resource that changed gets a line with its outcome: `created` or `replaced` (with the new ID), `updated`, `removed`, `skipped` or `failed`. Under it:

- `wrote:` lists the properties rollout sent.
- `unconfirmed:` marks a property that was sent, but whose live value still differed or could not be read back. Run `rollout plan` to see what differs. When it says `Roblox stored <value>, not what was written`, Roblox keeps the value in its own form: write that form in `rollout.yml` and the difference goes away.
- `skipped:` marks something rollout chose not to do, with the reason.
- `error:` gives the reason for a failure.

An order write gets its own line, such as `thumbnails: order written` or `thumbnails: order failed`; the source-language thumbnail order write was refused live on 2026-12-01. The completed apply exits 1 if any resource or order write failed, or if state still holds a create that an earlier run started and never recorded (a lost lock or a killed run leaves one; the plan holds the create back, or, when its label has left `rollout.yml`, names the record under its own heading; see [State](state.md#rollout-state-bind-and-rollout-state-unbind)), and 0 otherwise. In that second case the report ends with the line `N create(s) started by an earlier run need settling: see above.`, where `N` is how many addresses wait, and a plan with nothing else in it prints that line and exits 1 as well. With `--json`, `apply.succeeded` is false in both cases: it is true only when the run exits 0, and for a plan with nothing else in it that exits 1 (for a create that waits, or a change that commits money that could not be judged), `apply` is a report with nothing in it and `succeeded` false (it is `null` only when nothing was applied and the run exits 0, or when the run stopped on an error before it had a report). Other skips and unconfirmed items do not make it 1.

Before sending each write, apply checks the built body for required fields, including fields inside a JSON value. A call that lacks one is not sent and the resource fails, for example `not sent: Roblox requires filter/1/values`. A response with HTTP 200 can also be a failed write: when the definition names a failure field, rollout checks it. Translations use `failedOperations` for this.

### Flags

| Flag | What it does |
|---|---|
| `--yes` | Skip the question. Needed in scripts and CI, where there is no terminal to ask. |
| `--publish` | Include changed place files. Without it, a changed place file is skipped with `file - needs --publish`. A published place file becomes the live version of that place. |
| `--allow-purchases` | Allow creates marked as potentially costing Robux: badges and assets. Both built-in definitions request a cost of zero; the flag does not enable a paid upload. Without it, the create is skipped with `creating this can cost Robux; pass --allow-purchases`. |
| `--allow-spending` | Allow writes that commit real money: creating an ad campaign, resuming one, and changing its budget, its automatic reload of credit, its schedule or its creatives. Without it, each is skipped with `this spends money; pass --allow-spending`, and the plan lists every amount under `spends money:`. Independent of `--allow-purchases`. |
| `--json` | Print one JSON object on standard output, and the readable report on standard error. Needs `--yes`. `apply.succeeded` is true only when the run exits 0, and when nothing was applied and the run exits 1 all the same (a create waits to be settled, or a change that commits money could not be judged), `apply` is a report with nothing in it and `succeeded` false, not `null`. |
| `--universe <id>` | Stop with an error if the chosen environment's universe is not this one. A guard against applying to the wrong experience. |
| `--env`, `--project` | As for `plan`. |

rollout uses a lock to reject another apply with `another apply holds the lock`. With state in a data store, two and three applies started at the same moment were tried live on 2026-12-01, and the lock let exactly one through each time. Faults are still known that need other timings, such as a machine that sleeps past its lease; run one job at a time. If a run is dead, see `rollout state unlock` in [State](state.md).

If apply stops partway, some changes may already be made. Run `rollout plan` to see where things stand.

## Where next

- [The project file](project-file.md) for everything you can write in `rollout.yml`.
- [Authentication](authentication.md) if `rollout doctor` says you need a cookie.
- [When Roblox changes](when-roblox-changes.md) when a plan skips a property you expected to compare.
- [State](state.md) for `rollout outputs`, which gives your game scripts the Roblox IDs.
