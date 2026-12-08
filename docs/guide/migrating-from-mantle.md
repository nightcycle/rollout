# Moving from Mantle

Import the experience Mantle already deployed, then compare the result with `mantle.yml`. You do not need to translate the whole file or convert Mantle's state.

## Before you start

rollout is early: its first live writes ran under supervision in one sandbox experience on 2026-12-01. The [coverage table](../../README.md#what-rollout-implements-today) marks completed write/read-back round trips as `verified`; the rest remain `documented` or `probed`. Run one job at a time: the lock held when applies were started together in a live check, but faults that need other timings are still known. Keep your Mantle project, its state and its original files until rollout has applied cleanly on a test experience.

## The short version

### One environment

Install rollout as described in [Getting started](getting-started.md#1-install-rollout). Set `ROLLOUT_API_KEY` for the experience; Mantle's `MANTLE_OPEN_CLOUD_API_KEY` variable is not read by rollout. Set `ROBLOSECURITY` as well if you manage cookie-only settings, such as genre or avatar type; rollout does not get the cookie from Studio. See [Authentication](authentication.md).

Find the universe ID of the experience Mantle deployed to this environment. The examples call the test environment `staging`; use your own environment name in the Mantle command. Mantle's outputs include the universe ID at `experience_singleton.experience.assetId`; the start place ID is a different number:

```
mantle outputs --environment staging
```

Start in a new folder so the downloaded files stay separate from your Mantle files. Every ID below is invented; substitute your environment's universe ID.

```
mkdir rollout-project
cd rollout-project
```

Make your credentials available in that folder, then import and check:

```
rollout import --env staging --universe 6789012345
rollout doctor --env staging
rollout plan --env staging
```

Import reads live settings and writes `rollout.yml`, downloaded place files and icons under `assets/`, and state in a data store in the staging experience, which is where rollout keeps state by default. That needs the API key to have read and write on the experience's data stores; if it does not, the error says so, and says to add `state: local` to keep state in the project folder instead. To start with local state, run `rollout init --env staging --universe 6789012345` first, change its `state: datastore` to `state: local`, and import into that file: the state is then under `.rollout/state/staging/`. Import does not change Roblox's resources. Read its `Skipped:` entries: a failed list or a missing credential can leave a whole kind or some properties out while the rest succeeds.

Compare the imported file with `mantle.yml`, including that environment's `targetNamePrefix`, `targetAccess` and `targetOverrides`. Use the table below to find anything Mantle set that rollout did not pick up. A clean plan only covers what is in `rollout.yml`; it does not mean every Mantle feature migrated. Resolve skips for the properties you need, and keep a record of the unsupported settings.

Keep the labels import chose until you have checked their IDs. Keep the downloaded files for the first comparison too. An image marked `(thumbnail copy)` is a re-rendered copy, so keep your original artwork. For future development, change the file paths to your own place builds and images; paths are relative to the folder holding `rollout.yml`, and different file contents will appear as changes.

On the test experience, make a small intended change, review the plan and apply it:

```
rollout plan --env staging
rollout apply --env staging --universe 6789012345
rollout plan --env staging
```

Check the apply report for `skipped`, `unconfirmed` and `failed`, as well as checking the next plan. When you intend to publish changed place files, include them explicitly:

```
rollout apply --env staging --universe 6789012345 --publish
```

After that test succeeds, repeat the import and review for production. Stop the old Mantle deployment job before making rollout responsible for the same experience.

### Several environments in one project

Import each deployed experience into the same project, one after another. Start with staging, using the import above. That first import writes everything it reads into the shared top-level sections, as for one environment.

Now import production into the same project:

```
rollout import --env production --universe 5678901234
```

The project already describes staging, so this is an additional import, and it does not touch the shared sections. It compares what it reads from production with what the project already says for production, and writes only the differences into `environments.production.overrides`, at the same section, label and property. A resource that exists on production and not in the shared sections goes into the overrides whole. A resource the shared sections have and production lacks is left alone, and the next `rollout plan --env production` offers to create it. Files are kept apart: production's downloads go to `assets/production/<section>/<label>/<property>.<extension>`, and the override points at them. A file that is byte for byte the one the project already names for that property is not kept twice: no copy and no override, and production's state records the existing path.

The summary ends with `Wrote rollout.yml (N values added under environments.production.overrides; the shared sections were not changed) and state for production.`, or `rollout.yml already describes production; nothing added.` when production matches what the file says. For a project with only a start place and experience settings, the result might be:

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
        voiceChat: true
      places:
        start:
          name: Harbor Run
          file: assets/production/places/start/file.rbxl
experience:
  voiceChat: false
places:
  start:
    name: '[STAGING] Harbor Run'
    file: assets/places/start/file.rbxl
```

Repeat for any other environments, then compare each with its Mantle configuration and check each explicitly:

```
rollout doctor --env staging
rollout plan --env staging
rollout doctor --env production
rollout plan --env production
```

Right after an additional import, `rollout plan` for that environment agrees with the values imported, and the plan for every other environment is what it was. Labels inherited from the shared sections but absent from that experience can still be planned as creates. Importing an environment again compares with the overrides too: a value in its overrides that no longer matches Roblox is replaced with the live one, and counted in the summary.

The first environment's values sit in the shared sections, so the others inherit them. If you would rather keep every environment's differences in its own overrides, move the first environment's values there yourself. Labels need to agree across environments: if production's state labels a resource differently from the shared file, align them using the state moves below, because a label in the shared file that one environment's state lacks is a create there.

## Field by field

The tables follow Mantle's [`config.rs`](https://github.com/blake-mealey/mantle/blob/main/mantle/rbx_mantle/src/config.rs) in schema order, expanding each group where it is used. `[]` means a list item, `<label>` is a resource label, and `<env>` is an environment name. Dotted rollout paths mean nested YAML maps, as in [The project file](project-file.md).

**Not yet** means the resource or property is absent from today's definitions in [`resources/`](../../resources/). **No equivalent** means there is no corresponding rollout configuration setting; the note explains how to handle it. A section or project key is identified as such, rather than counted as a managed Roblox property. The [generated coverage table](../../README.md#what-rollout-implements-today) gives import, read, write and verification marks for the properties that exist.

### Owner and payments

| Mantle key | rollout equivalent | What changes |
|---|---|---|
| `owner` | no equivalent | Mantle chooses the owner when creating resources. rollout adopts an existing experience; its owner is already set. `experience.owner.user` and `experience.owner.group` are read-only and cannot be set in the file. |
| `owner.group` | no equivalent | Import the experience belonging to that group. This is not an ownership-transfer setting. |
| `payments` | no equivalent | No choice of `owner`, `personal` or `group` payment source. Badge creates currently request zero cost only; the purchases flag does not enable paid badges. |

### Environments

| Mantle key | rollout equivalent | What changes |
|---|---|---|
| `environments` | `environments` (project map) | A map keyed by environment name, instead of a list. Each entry needs `universe`. |
| `environments[].label` | `environments.<env>` (map key) | Use the label as the map key. |
| `environments[].branches` | `environments.<env>.branches` (project key) | Still a list. rollout supports whole-name matching with `*` and `?`; all other characters are literal. |
| `environments[].tagCommit` | no equivalent | rollout does not tag commits with place versions. |
| `environments[].targetNamePrefix` | no equivalent | Write each complete place name in `environments.<env>.overrides.places.<label>.name`. There is no `environmentLabel` expansion. |
| `environments[].targetNamePrefix.custom` | no equivalent | Include the literal prefix in each overridden place name. |
| `environments[].targetAccess` | `environments.<env>.overrides.experience.active`, `environments.<env>.overrides.experience.friendsOnly` | As for `playability` below. rollout reads `visibility` and cannot set it: Roblox's universe update accepts the field and does not apply it (its document says so; seen live on 2026-12-07), so import does not write it, and a project file written by an earlier version must drop the `visibility` line under `experience` and under any environment's `overrides.experience`, and an `experience:` that this leaves empty under `overrides`; an `overrides:` that this leaves empty in turn loads as no overrides, and `rollout doctor --offline` checks every environment at once ([Upgrading a project file](project-file.md#sections-and-properties)). Roblox refused the activate call for a test experience on 2026-12-07 (a 403), so a change to `active`, either way, is in doubt, and the plan says so. |
| `environments[].targetOverrides` | `environments.<env>.overrides` (project key) | Use rollout's section layout. Mantle applies these after its name prefix and access override. rollout has no automatic prefix or access step. |

### Target and experience configuration

In the next table, `configuration` means `target.experience.configuration` in Mantle.

| Mantle key | rollout equivalent | What changes |
|---|---|---|
| `target` | no equivalent | Remove this wrapper. rollout's sections go at the top level or inside an environment's `overrides`. |
| `target.experience` | `experience`, `places`, `products`, `passes`, `badges`, `notifications`, `thumbnails`, `assets` (sections) | Its children are split among sections. rollout cannot create an experience; supply its universe ID. |
| `configuration` | `experience` (section) | Its supported properties go directly in this section. |
| `configuration.genre` | `experience.genre` | Same enum names, including `building`, `naval`, `sciFi` and `townAndCity`. |
| `configuration.playableDevices` | `experience.devices` | `computer` becomes `desktop`; `phone` becomes `mobile`; `tablet`, `console` and `vr` keep their names. Still a list. |
| `configuration.playability` | `experience.active`, `experience.friendsOnly` | Mantle's `private` deactivates the experience; `public` activates it with friends-only off; `friends` activates it with friends-only on. rollout reads `visibility` (`public` or `private`) and cannot set it: Roblox's universe update accepts the field and does not apply it (its document says so; seen live on 2026-12-07), so import does not write it, and a project file written by an earlier version must drop the `visibility` line under `experience` and under any environment's `overrides.experience`, and an `experience:` that this leaves empty under `overrides`; an `overrides:` that this leaves empty in turn loads as no overrides, and `rollout doctor --offline` checks every environment at once ([Upgrading a project file](project-file.md#sections-and-properties)). There is no `visibility: friends`. Roblox refused the activate call for a test experience on 2026-12-07 (a 403), so a change to `active`, either way, is in doubt, and the plan says so. |
| `configuration.paidAccess` | `experience.paidAccess.enabled` | `disabled` becomes `enabled: false`; the priced form becomes `enabled: true` plus `price`. |
| `configuration.paidAccess.price` | `experience.paidAccess.price` | Same integer price, beside `enabled: true`. |
| `configuration.privateServers` | `experience.privateServers.allowed` | `disabled` becomes `allowed: false`; `free` becomes `allowed: true` and `price: 0`; the priced form needs `allowed: true` and `price`. |
| `configuration.privateServers.price` | `experience.privateServers.price` | Same integer price. |
| `configuration.enableStudioAccessToApis` | `experience.studioAccessToApis` | Same boolean. |
| `configuration.allowThirdPartySales` | not yet | No property in the experience definition. |
| `configuration.allowThirdPartyTeleports` | not yet | No property in the experience definition. |
| `configuration.avatarType` | `experience.avatar.type` | Same values: `r6`, `r15`, `playerChoice`. |
| `configuration.avatarAnimationType` | `experience.avatar.animation` | Same values: `standard`, `playerChoice`. |
| `configuration.avatarCollisionType` | `experience.avatar.collision` | Same values: `outerBox`, `innerBox`. |
| `configuration.avatarScaleConstraints` | not yet | No avatar scale properties. Its children are listed below. |
| `configuration.avatarScaleConstraints.height` | not yet | Mantle takes a map of limits. |
| `configuration.avatarScaleConstraints.height.min` | not yet | Minimum height. |
| `configuration.avatarScaleConstraints.height.max` | not yet | Maximum height. |
| `configuration.avatarScaleConstraints.width` | not yet | Mantle takes a map of limits. |
| `configuration.avatarScaleConstraints.width.min` | not yet | Minimum width. |
| `configuration.avatarScaleConstraints.width.max` | not yet | Maximum width. |
| `configuration.avatarScaleConstraints.head` | not yet | Mantle takes a map of limits. |
| `configuration.avatarScaleConstraints.head.min` | not yet | Minimum head scale. |
| `configuration.avatarScaleConstraints.head.max` | not yet | Maximum head scale. |
| `configuration.avatarScaleConstraints.bodyType` | not yet | Mantle takes a map of limits. |
| `configuration.avatarScaleConstraints.bodyType.min` | not yet | Minimum body type. |
| `configuration.avatarScaleConstraints.bodyType.max` | not yet | Maximum body type. |
| `configuration.avatarScaleConstraints.proportions` | not yet | Mantle takes a map of limits. |
| `configuration.avatarScaleConstraints.proportions.min` | not yet | Minimum proportions. |
| `configuration.avatarScaleConstraints.proportions.max` | not yet | Maximum proportions. |
| `configuration.avatarAssetOverrides` | not yet | No avatar asset override properties. |
| `configuration.avatarAssetOverrides.face` | not yet | Mantle takes an asset ID. |
| `configuration.avatarAssetOverrides.head` | not yet | Mantle takes an asset ID. |
| `configuration.avatarAssetOverrides.torso` | not yet | Mantle takes an asset ID. |
| `configuration.avatarAssetOverrides.leftArm` | not yet | Mantle takes an asset ID. |
| `configuration.avatarAssetOverrides.rightArm` | not yet | Mantle takes an asset ID. |
| `configuration.avatarAssetOverrides.leftLeg` | not yet | Mantle takes an asset ID. |
| `configuration.avatarAssetOverrides.rightLeg` | not yet | Mantle takes an asset ID. |
| `configuration.avatarAssetOverrides.tshirt` | not yet | Mantle spells this `tshirt`. |
| `configuration.avatarAssetOverrides.shirt` | not yet | Mantle takes an asset ID. |
| `configuration.avatarAssetOverrides.pants` | not yet | Mantle takes an asset ID. |

### Places

Here and in the remaining resource tables, Mantle paths start under `target.experience`.

| Mantle key | rollout equivalent | What changes |
|---|---|---|
| `places` | `places` (section) | Still a map of labels. A first import labels the root place `start`; later imports preserve bound labels. rollout cannot create additional places: create them on Roblox and import them. |
| `places.<label>.file` | `places.<label>.file` | A file path relative to the project folder. Publishing needs the `--publish` flag. |
| `places.<label>.configuration` | `places.<label>` (property map) | Remove the `configuration` wrapper. |
| `places.<label>.configuration.name` | `places.<label>.name` | Same string. Use `places.start.name` for the experience's name; `experience.name` is read-only. |
| `places.<label>.configuration.description` | `places.<label>.description` | Same string. Use `places.start.description` for the experience's description. |
| `places.<label>.configuration.maxPlayerCount` | `places.<label>.maxPlayers` | Same integer. |
| `places.<label>.configuration.allowCopying` | `places.<label>.allowCopying` | Same boolean. |
| `places.<label>.configuration.serverFill` | `places.<label>.serverFill` | `robloxOptimized` and `maximum` keep their names. The object form becomes `serverFill: reservedSlots` with a separate `reservedSlots` property. |
| `places.<label>.configuration.serverFill.reservedSlots` | `places.<label>.reservedSlots` | Same integer, beside `serverFill: reservedSlots`. |

### Icon and thumbnails

| Mantle key | rollout equivalent | What changes |
|---|---|---|
| `icon` | `experience.icon` | A file path. rollout reads and imports the source-language icon but cannot write it: Roblox refused its upload live on 2026-12-01, and no other documented upload sets it. Other languages were not tried. |
| `thumbnails` | `thumbnails` (section) | Replace the ordered list with a map of labels, each with `image: <path>` and optional `altText`. rollout reads and imports source-language thumbnails but cannot write them. Roblox refused their per-language upload, alt text, order and delete calls live on 2026-12-01. The upload with no language was accepted but returned an ID the list does not use. Other languages and the interpretation of the list's order were not tried. |

### Social links

`<service>` below is one of `facebook`, `twitter`, `youtube`, `twitch`, `discord`, `robloxGroup` or `guilded`.

| Mantle key | rollout equivalent | What changes |
|---|---|---|
| `socialLinks` | `experience.socialLinks` (property map) | A map keyed by service, instead of Mantle's list of links. |
| `socialLinks[].title` | `experience.socialLinks.<service>.title` | Same string. Set both title and URI when managing a link. |
| `socialLinks[].url` | `experience.socialLinks.<service>.uri` | `url` becomes `uri`; choose the service key explicitly. |

### Products

| Mantle key | rollout equivalent | What changes |
|---|---|---|
| `products` | `products` (section) | Still a map of labels, now at the top level. |
| `products.<label>.name` | `products.<label>.name` | Same string. The label and the displayed name are different things. |
| `products.<label>.description` | `products.<label>.description` | Same string. Omitting it leaves the live value unmanaged. |
| `products.<label>.icon` | `products.<label>.icon` | Still a file path. Keep the original image if import returns a thumbnail copy. |
| `products.<label>.price` | `products.<label>.price` | Same integer. rollout also has a separate `products.<label>.forSale` boolean; keep its imported value. |

### Passes

| Mantle key | rollout equivalent | What changes |
|---|---|---|
| `passes` | `passes` (section) | Still a map of labels, now at the top level. |
| `passes.<label>.name` | `passes.<label>.name` | Same string. |
| `passes.<label>.description` | `passes.<label>.description` | Same string. Omitting it leaves the live value unmanaged. |
| `passes.<label>.icon` | `passes.<label>.icon` | Still a file path. |
| `passes.<label>.price` | `passes.<label>.price`, `passes.<label>.forSale` | Mantle makes a pass off-sale when price is omitted. In rollout, set `forSale: false` to take it off sale; omitting `price` does not do that. To sell it, set `forSale: true` and the price. |

### Badges

| Mantle key | rollout equivalent | What changes |
|---|---|---|
| `badges` | `badges` (section) | Still a map of labels. Creating one requires `--allow-purchases`, even though today's definition requests only a free badge. |
| `badges.<label>.name` | `badges.<label>.name` | Same string. |
| `badges.<label>.description` | `badges.<label>.description` | Same string. |
| `badges.<label>.icon` | `badges.<label>.icon` | Still a file path. |
| `badges.<label>.enabled` | `badges.<label>.enabled` | Same boolean. Mantle defaults it to true; rollout leaves an omitted property unmanaged. |

### Assets

| Mantle key | rollout equivalent | What changes |
|---|---|---|
| `assets` | `assets` (section) | Use a map of labels, with `type`, `name`, `description`, `file` and a creator ID for a new upload; see the [resource reference](reference.md). No file globs or `rbxgameasset` aliases. Bind an existing asset with `rollout state bind`; Roblox cannot list these. Asset creation needs `--allow-purchases` and requests a cost of zero. An image upload, read-back, rename, archive and restore were seen live in the sandbox on 2026-12-01. Other upload types were not tried; the type enum does not establish which uploads Roblox accepts. |
| `assets[].file` | `assets.<label>.file` | One path per label. Content updates are documented for Models and Places only. |
| `assets[].name` | not yet | No counterpart for the `rbxgameasset` alias. |

### Spatial voice

| Mantle key | rollout equivalent | What changes |
|---|---|---|
| `spatialVoice` | `experience.voiceChat` | Replace the object with its boolean value. |
| `spatialVoice.enabled` | `experience.voiceChat` | Same boolean. |

### Notifications

| Mantle key | rollout equivalent | What changes |
|---|---|---|
| `notifications` | `notifications` (section) | Still a map of labels, now at the top level. |
| `notifications.<label>.name` | `notifications.<label>.name` | Mantle uses the label when the name is omitted. rollout has no such default; keep the imported name or set it explicitly. |
| `notifications.<label>.content` | `notifications.<label>.content` | Keep the string, including `{experienceName}` and any `{displayName}` placeholder. rollout sends the string without expanding those placeholders. |

### State

`state` follows `target` at the top level of Mantle's schema.

| Mantle key | rollout equivalent | What changes |
|---|---|---|
| `state` | `state` (project key) | `datastore` (the default) uses a Roblox data store in each environment's experience; `local` uses `.rollout/state/<env>/`. The data store backend ran live on 2026-12-01 for one job at a time, and its lock held when two and three applies were started at once. It prints no warning. | 
| `state.localKey` | no equivalent | No configurable prefix for the local state filename. |
| `state.remote` | `state: datastore` | Uses Roblox, not Mantle's S3 storage. Existing Mantle state is not converted. |
| `state.remote.region` | no equivalent | No S3 region setting. |
| `state.remote.region.custom` | no equivalent | No custom S3-compatible endpoint setting. |
| `state.remote.region.custom.name` | no equivalent | No custom region name setting. |
| `state.remote.region.custom.endpoint` | no equivalent | No endpoint URL setting. |
| `state.remote.bucket` | no equivalent | No bucket setting. |
| `state.remote.key` | no equivalent | No remote object key setting. |

## What rollout does not do yet

These resource gaps are planned coverage. Check [What rollout implements today](../../README.md#what-rollout-implements-today) to see what has landed; the lower README tables describe API possibilities, not implemented support.

- Asset file globs and `rbxgameasset` aliases.
- Third-party sales and third-party teleports.
- Avatar scale constraints, including every minimum and maximum.
- Avatar asset overrides for the face, body parts and clothing.

There are also workflow differences in the table: no automatic commit tags or name prefixes, no payment-source choice, and no S3 state backend. Do those steps separately if you need them. Create new experiences and places on Roblox before importing them; paid badge creation is not supported today.

## What works differently

### State is rebuilt by import

Mantle keeps deployment state in `.mantle-state.yml`, a custom `<key>.mantle-state.yml`, or remote storage. Its documentation covers S3 and Cloudflare R2. rollout does not read those files: import builds its own label-to-ID and file-hash records from Roblox. By default state is kept in a Roblox data store in each environment's experience (`state: datastore`, or no `state` key at all), which ran live on 2026-12-01 for one job at a time, and whose lock held when two and three applies were started at once. It prints no warning. Roblox keeps about one revision per hour, so state history and rollback reach back by the hour. With `state: local`, keep `.rollout/state/<env>/` with the project and arrange to share it if you use more than one machine. A project that has state in that folder and leaves out `state` is stopped, with instructions, rather than moved to an empty data store: add `state: local`, or use `state push` to move it. See [State](state.md) for recovery and revisions.

### Choose the environment explicitly while migrating

Mantle uses `--environment`, or the first environment whose branch globs match. rollout uses `--env`; its plan and apply commands also choose the first matching environment in file order when the flag is absent. With a known branch and no match, they do nothing and exit 0. Without a git repository or on a detached HEAD, they exit 1 and ask for `--env`. Import, outputs and state commands require the flag. Use it in migration commands and scripts even when there is only one environment.

Mantle's prefix and access settings do not carry over as rules. Import reads their deployed results. Preserve those results under each environment's `overrides`, and write future names and access settings there explicitly. rollout merges maps, replaces lists and removes keys when an override is `null`; see [Overrides](project-file.md#overrides).

### Labels identify resources

Mantle's product, pass and badge map keys become state identities such as `product_fiftyCoins`, `pass_vip` and `badge_firstVisit`. rollout uses `products.fiftyCoins`, `passes.vip` and `badges.firstVisit`. Changing a label in either project file alone is a removal of the old resource and a creation under the new label, not a display-name change.

On a first import, rollout derives labels from live names in lower camel case; it cannot recover Mantle's labels from Roblox. Check the IDs before adapting code that uses them. To keep an existing Roblox ID while renaming a rollout label:

```
rollout state mv passes.vip passes.founder --env staging
```

Rename the key in `rollout.yml` too, then plan again. Move the binding in each environment that uses it before changing a shared label. A later import preserves labels still bound in rollout's state; if that state is lost, import must derive them again. See [Labels](project-file.md#labels).

### Plan before applying, and include place publishing deliberately

Mantle's diff compares the project with its saved deployment state. rollout's plan compares the properties you set with live values. Missing properties are left unmanaged: removing `price` from a pass, for example, is different from setting `forSale: false`.

Mantle deploys the configured changes with its deploy command. rollout's apply command builds and prints a plan, asks for lower-case `yes` when there are changes, and carries out that exact plan. `--yes` skips the question. Changed place files are skipped unless you pass `--publish`. A badge create needs `--allow-purchases`, but the current badge definition still requests zero cost; it cannot buy a badge after the free allowance is exhausted.

### Removing a label acts on the existing resource

Mantle documents removal of products and passes as renaming them to `zzz_Deprecated(<date-time>)` and saving their previous details in the description; badges are also disabled. rollout takes products and passes off sale, disables badges, and leaves their names and descriptions alone. It then drops their bindings from state. A disabled badge is absent from Roblox's list, so import does not find it again; seen live on 2026-12-01. Removing a place only drops rollout's binding; it leaves the place on Roblox. Removing a notification archives it. There is no destroy command; read [Removing a resource](project-file.md#removing-a-resource) before deleting labels or whole sections.

### Credentials have different roles

Mantle's authentication guide requires a cookie for most resource management and an Open Cloud key for such operations as place publishing and asset management. It can extract a cookie from a logged-in Studio installation. rollout reads only `ROLLOUT_API_KEY` and `ROBLOSECURITY`, preferring the key where the operation accepts it. Cookie-only settings include genre, avatar type, friends-only access, server-fill settings and localization. No key can have the localization scopes Roblox's document asks for. A refused read is retried with the cookie when the operation and project allow it, and rollout says so. With `auth: key-only`, rollout never sends the cookie and skips those settings. Use doctor with an explicit environment to check what the imported project needs; see [Authentication](authentication.md).

### Regenerate outputs for game code

Mantle outputs contain its resource identities and output objects, including IDs and place versions. rollout outputs contain the stored IDs under sections and labels; all IDs are strings. It offers JSON, YAML and a Luau module. Update any code that reads Mantle's output shape, and convert strings to numbers where a Roblox function requires a numeric ID. To write a module into an existing source folder:

```
rollout outputs --env staging --format luau > src/shared/Ids.luau
```

The command reads the selected state backend. With state in a data store, the default, it needs the API key and reads the state entry; with local state it makes no requests. See [Outputs](state.md#rollout-outputs) for an example of using the module.

### Review skips when an API changes

When rollout cannot read a field or finds the wrong type, the affected property is skipped with a warning. Review those warnings even when the plan exits successfully. [When Roblox changes](when-roblox-changes.md) shows how to inspect the response and add a project patch for the read or write binding.

## Commands side by side

These are subcommand names; environment flags change from `--environment` to `--env`. Mantle accepts a positional project folder or config file. rollout takes a project folder through `--project` and reads `rollout.yml` there.

| Mantle subcommand | Nearest rollout subcommand | Difference |
|---|---|---|
| `deploy` | `apply` | Prints a plan and asks first. Include `--publish` for place files. |
| `diff` | `plan` | Reads live values instead of comparing with saved deployment values. |
| `import` | `import` | Writes a project and downloads files as well as recording state. Use `--universe` in place of `--target-id`. |
| `outputs` | `outputs` | Different output shape; Luau is available as well as JSON and YAML. |
| `destroy` | none | Remove individual labels and review the resulting plan. |
| `state download` | `state pull` | Copies rollout's current data store snapshot to local state. It does not read Mantle state. |
| `state upload` | `state push` | Copies rollout's current local snapshot to its data store. It does not convert Mantle state. |

For example, the comparison commands are:

```
mantle diff --environment staging
rollout plan --env staging
```

Mantle's import command adopts a target for an existing Mantle configuration; its documentation explicitly says it does not generate that configuration. rollout's import is the starting point for this migration:

```
mantle import --environment staging --target-id 6789012345
rollout import --env staging --universe 6789012345
```

Use the rollout command in your new project folder. You do not need to run Mantle's import as part of moving an already deployed project.
