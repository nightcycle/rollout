# rollout

Infrastructure-as-code for Roblox experiences. You describe an experience in a file, and rollout makes Roblox match it.

rollout is inspired by [Mantle](https://github.com/blake-mealey/mantle), which is no longer maintained.

> **Status: early.** rollout's writes have run against Roblox since 2026-12-01, under supervision, in one sandbox experience. The table under [What rollout implements today](#what-rollout-implements-today) says how far each property has been proven: `verified` means it was written to Roblox and read back as written; the rest are `documented` or `probed`. **Three things do not work, because Roblox refuses them**: uploading the experience's icon, and ordering, describing or deleting its thumbnails, for the experience's own language. Its documented calls answer "You can't update translations for source language". A few other writes are **in doubt**; the table marks each one and says why, and `rollout plan` says so under any change that would make one. Anything that can spend Robux or ad credit is held unless `rollout apply` is given the flag that allows it (`--allow-purchases`, `--allow-spending`), and ad campaigns have not been run against Roblox at all. **Run it from one job at a time.** Independent reviews of the write engine have each found faults, fixed in the rounds that followed. From the eighth, on 2026-12-01, each has judged `plan` and `apply` fit to run unattended in one arrangement only: state kept in a data store, and your CI system running one rollout job at a time for an environment, with every writer in that one group (the deploy job, `rollout import`, the `rollout state` commands, and anyone running it by hand). It is not fit for jobs that overlap: rollout's lock is a backstop, and no lock can recall a request Roblox has already been sent. That judgement is about unattended jobs only. A person running rollout at a desk can keep state in the project folder with `state: local`. [Verification](docs/09-verification.md) lists every finding of every review, the conditions each judgement was made on, and what happened in each live run. To use rollout, start with the [user guide](docs/guide/README.md).

## Install

With [Rokit](https://github.com/rojo-rbx/rokit), in a project that has a `rokit.toml` (`rokit init` makes one):

```
rokit add nightcycle/rollout
```

Releases are built for Windows (x64), macOS (Intel and Apple silicon) and Linux (x64 and Arm64). To build from source instead, with Rust 1.90 or later, see [Getting started](docs/guide/getting-started.md#1-install-rollout).

## How rollout differs from Mantle

- **The API layer is data, not code.** rollout reads Roblox's published OpenAPI document at run time, so a new or changed endpoint does not need a new release. That layer is a library with a command line of its own, [rbx-web](https://github.com/nightcycle/rbx-web-cli).
- **It is forgiving.** A renamed field or an unexpected value produces a warning, not a crash.
- **Projects can patch it.** A project can ship its own fixes for an endpoint without waiting for an upstream release.
- **State can live in Roblox.** It does by default: state is kept in a data store inside each environment's experience, with no S3 bucket. `state: datastore` says so outright, and `rollout init` writes it. It ran against Roblox on 2026-12-01: for one job at a time, and with two and three applies started at once, where its lock let exactly one through. A lock left as a dead run would leave it was refused, cleared with `state unlock --force`, and taken over once expired. No warning is printed. `state: local` keeps state in the project folder instead, and a project that has state there and leaves out `state` is stopped with instructions, not moved; `rollout state push` and `pull` copy snapshots between the two.
- **It reads before it writes.** rollout only manages a property automatically when it can read the live value back.
- **It watches the docs.** A scheduled job compares Roblox's API document with the copy rollout was built against and opens an issue when a difference breaks something rollout uses.

## Coverage

For every property, three questions:

| Column | Question |
|---|---|
| **Import** | Can rollout pull the live value into a new project, as a config value or a downloaded file? |
| **Read** | Can rollout read the live value on every run, to detect drift? |
| **Write** | Can rollout set it? |

| Mark | Meaning |
|---|---|
| ✅ | Works with an Open Cloud API key, or with no credentials at all. |
| 🍪 | Works, but only with a `.ROBLOSECURITY` cookie. |
| ❌ | Not possible through any documented Roblox API. |

Three phrases recur in the notes:

- **ID only**: the read returns an asset ID or version number, not the content. rollout detects drift by comparing that ID with the one stored in its state.
- **Thumbnail**: the import downloads an image Roblox re-rendered at a capped size, not the file that was uploaded.
- **Not in the documented read**: Roblox's document omits the field from the read response. The API may still return it.

### What rollout implements today

<!-- coverage:begin (generated by cargo xtask coverage; do not edit) -->

These tables are generated from the definitions in `resources/`. The marks follow the legend above: ✅ works with an API key or with no credential, 🍪 needs a `.ROBLOSECURITY` cookie, and ❌ is not available. **Checked** says how far each property has been proven: `documented` means it matches Roblox's document and has not been run, `probed` means the read has been run against Roblox, and `verified` means a full round trip has been run. A level followed by `in doubt` marks a write that Roblox's document, or a read of the live API, gives a reason to think will be refused, and that no live write has settled; the list at the end of the tables says why.

40 kinds, 335 properties: 215 documented, 36 probed, 84 verified, 31 in doubt.

#### `experience`

Can be updated. rollout cannot list this kind. rollout cannot create one. Removing one only drops it from state.

| Property | Type | Import | Read | Write | Checked |
|---|---|---|---|---|---|
| `name` | string | ❌ | ✅ | ❌ | probed |
| `description` | string | ❌ | ✅ | ❌ | probed |
| `visibility` | enum | ❌ | ✅ | ❌ | probed |
| `active` | boolean | ✅ | ✅ | ✅ | probed, in doubt |
| `devices` | flags | ✅ | ✅ | ✅ | verified |
| `voiceChat` | boolean | ✅ | ✅ | ✅ | probed |
| `privateServers.price` | integer | ✅ | ✅ | ✅ | documented |
| `socialLinks.facebook.title` | string | ✅ | ✅ | ✅ | documented |
| `socialLinks.facebook.uri` | string | ✅ | ✅ | ✅ | documented |
| `socialLinks.twitter.title` | string | ✅ | ✅ | ✅ | documented |
| `socialLinks.twitter.uri` | string | ✅ | ✅ | ✅ | documented |
| `socialLinks.youtube.title` | string | ✅ | ✅ | ✅ | documented |
| `socialLinks.youtube.uri` | string | ✅ | ✅ | ✅ | documented |
| `socialLinks.twitch.title` | string | ✅ | ✅ | ✅ | verified |
| `socialLinks.twitch.uri` | string | ✅ | ✅ | ✅ | verified |
| `socialLinks.discord.title` | string | ✅ | ✅ | ✅ | documented |
| `socialLinks.discord.uri` | string | ✅ | ✅ | ✅ | documented |
| `socialLinks.robloxGroup.title` | string | ✅ | ✅ | ✅ | documented |
| `socialLinks.robloxGroup.uri` | string | ✅ | ✅ | ✅ | documented |
| `socialLinks.guilded.title` | string | ✅ | ✅ | ✅ | documented |
| `socialLinks.guilded.uri` | string | ✅ | ✅ | ✅ | documented |
| `ageRating` | string | ❌ | ✅ | ❌ | probed |
| `owner.user` | string | ❌ | ✅ | ❌ | documented |
| `owner.group` | string | ❌ | ✅ | ❌ | documented |
| `startPlace` | string | ❌ | ✅ | ❌ | probed |
| `genre` | enum | 🍪 | 🍪 | 🍪 | verified |
| `avatar.type` | enum | 🍪 | 🍪 | 🍪 | probed |
| `avatar.animation` | enum | 🍪 | 🍪 | 🍪 | probed |
| `avatar.collision` | enum | 🍪 | 🍪 | 🍪 | verified |
| `avatar.jointPositioning` | enum | 🍪 | 🍪 | 🍪 | probed |
| `friendsOnly` | boolean | 🍪 | 🍪 | 🍪 | probed |
| `paidAccess.enabled` | boolean | 🍪 | 🍪 | 🍪 | probed |
| `paidAccess.price` | integer | 🍪 | 🍪 | 🍪 | probed |
| `privateServers.allowed` | boolean | 🍪 | 🍪 | 🍪 | probed |
| `studioAccessToApis` | boolean | 🍪 | 🍪 | 🍪 | probed |
| `meshTextureApiAccess` | boolean | 🍪 | 🍪 | 🍪 | probed |
| `rewardedAds` | boolean | 🍪 | 🍪 | 🍪 | probed |
| `promotionalText` | string | 🍪 | 🍪 | 🍪 | probed |
| `archived` | boolean | 🍪 | 🍪 | 🍪 | probed |
| `teamCreate` | boolean | ✅ | ✅ | ✅ | probed |
| `sourceLanguage` | string | 🍪 | 🍪 | ✅ | documented |
| `sourceLanguageName` | string | ❌ | 🍪 | ❌ | documented |
| `sourceLanguageNativeName` | string | ❌ | 🍪 | ❌ | documented |
| `icon` | file | ✅ | ✅ | ❌ | documented |
| `iconModeration` | enum | ❌ | ✅ | ❌ | documented |
| `translationQuota.monthly.remaining` | integer | ❌ | 🍪 | ❌ | probed |
| `translationQuota.monthly.capacity` | integer | ❌ | 🍪 | ❌ | probed |
| `translationQuota.monthly.previousRefresh` | string | ❌ | 🍪 | ❌ | probed |
| `translationQuota.monthly.nextRefresh` | time | ❌ | 🍪 | ❌ | probed |
| `translationQuota.bank.remaining` | integer | ❌ | 🍪 | ❌ | probed |
| `translationQuota.bank.capacity` | integer | ❌ | 🍪 | ❌ | probed |
| `translationEligibility.allowed` | boolean | ❌ | 🍪 | ❌ | probed |
| `translationEligibility.switchesEnabled` | boolean | ❌ | 🍪 | ❌ | probed |

#### `places`

Can be listed and updated. rollout cannot create one. Removing one only drops it from state.

| Property | Type | Import | Read | Write | Checked |
|---|---|---|---|---|---|
| `name` | string | ✅ | ✅ | ✅ | probed |
| `description` | string | ✅ | ✅ | ✅ | probed |
| `maxPlayers` | integer | ✅ | ✅ | ✅ | verified |
| `serverFill` | enum | 🍪 | 🍪 | 🍪 | probed |
| `reservedSlots` | integer | 🍪 | 🍪 | 🍪 | verified |
| `allowCopying` | boolean | 🍪 | 🍪 | 🍪 | probed |
| `file` | file | ✅ | ✅ | ✅ | verified |
| `scoringConfiguration` | string | ✅ | ✅ | ✅ | verified, in doubt |

#### `passes`

Can be listed, created and updated. Removing one sets `forSale` to `false`.

| Property | Type | Import | Read | Write | Checked |
|---|---|---|---|---|---|
| `name` | string | ✅ | ✅ | ✅ | verified |
| `description` | string | ✅ | ✅ | ✅ | verified |
| `forSale` | boolean | ✅ | ✅ | ✅ | verified |
| `price` | integer | ✅ | ✅ | ✅ | verified |
| `regionalPricing` | boolean | ✅ | ✅ | ✅ | documented |
| `trial` | boolean | ✅ | ✅ | ✅ | documented |
| `icon` | file | ✅ | ✅ | ✅ | verified |

#### `products`

Can be listed, created and updated. Removing one sets `forSale` to `false`.

| Property | Type | Import | Read | Write | Checked |
|---|---|---|---|---|---|
| `name` | string | ✅ | ✅ | ✅ | verified |
| `description` | string | ✅ | ✅ | ✅ | verified |
| `forSale` | boolean | ✅ | ✅ | ✅ | verified |
| `price` | integer | ✅ | ✅ | ✅ | verified |
| `regionalPricing` | boolean | ✅ | ✅ | ✅ | documented |
| `icon` | file | ✅ | ✅ | ✅ | verified |

#### `badges`

Can be listed, created and updated. Removing one sets `enabled` to `false`.

| Property | Type | Import | Read | Write | Checked |
|---|---|---|---|---|---|
| `name` | string | ✅ | ✅ | ✅ | verified |
| `description` | string | ✅ | ✅ | ✅ | verified |
| `enabled` | boolean | ✅ | ✅ | ✅ | verified |
| `icon` | file | ✅ | ✅ | ✅ | verified |

#### `secrets`

Can be listed, created and updated. Removing one calls Roblox, then drops it from state.

| Property | Type | Import | Read | Write | Checked |
|---|---|---|---|---|---|
| `value` | sealed | ❌ | ❌ | ✅ | documented |
| `domain` | string | ✅ | ✅ | ✅ | verified |

#### `notifications`

Can be listed, created and updated. Removing one calls Roblox, then drops it from state.

| Property | Type | Import | Read | Write | Checked |
|---|---|---|---|---|---|
| `name` | string | ✅ | ✅ | ✅ | verified |
| `content` | string | ✅ | ✅ | ✅ | verified |

#### `events`

Can be listed, created and updated. Removing one calls Roblox, then drops it from state.

| Property | Type | Import | Read | Write | Checked |
|---|---|---|---|---|---|
| `title` | string | ✅ | ✅ | ✅ | verified |
| `subtitle` | string | ✅ | ✅ | ✅ | verified |
| `description` | string | ✅ | ✅ | ✅ | verified |
| `tagline` | string | ✅ | ✅ | ✅ | documented |
| `startTime` | time | ✅ | ✅ | ✅ | verified |
| `endTime` | time | ✅ | ✅ | ✅ | verified |
| `visibility` | enum | ✅ | ✅ | ✅ | verified |
| `featuringStatus` | enum | ✅ | ✅ | ✅ | documented |
| `placeId` | integer | ✅ | ✅ | ✅ | documented |
| `categories` | json | ✅ | ✅ | ✅ | documented |
| `thumbnails` | json | ✅ | ✅ | ✅ | documented |
| `displayTitle` | string | ❌ | ✅ | ❌ | documented |
| `displaySubtitle` | string | ❌ | ✅ | ❌ | documented |
| `displayDescription` | string | ❌ | ✅ | ❌ | documented |
| `allThumbnailsCreated` | boolean | ❌ | ✅ | ❌ | documented |

#### `playerAttributes`

Can be listed, created and updated. Removing one calls Roblox, then drops it from state.

| Property | Type | Import | Read | Write | Checked |
|---|---|---|---|---|---|
| `name` | string | ✅ | ✅ | ✅ (at creation) | verified |
| `dataType` | enum | ✅ | ✅ | ✅ (at creation) | verified |
| `defaultValue.boolValue` | boolean | ✅ | ✅ | ✅ | documented |
| `defaultValue.numericValue` | number | ✅ | ✅ | ✅ | verified |
| `defaultValue.stringValue` | string | ✅ | ✅ | ✅ | documented |
| `defaultValue.type` | enum | ✅ | ✅ | ✅ | verified |
| `valueLocation.locationCase` | enum | ✅ | ✅ | ✅ | verified |
| `valueLocation.dataStoreName` | string | ✅ | ✅ | ✅ | verified |
| `valueLocation.scope` | string | ✅ | ✅ | ✅ | verified |
| `valueLocation.keyTemplate` | string | ✅ | ✅ | ✅ | verified |
| `valueLocation.valuePath` | string | ✅ | ✅ | ✅ | verified |

#### `serverAttributes`

Can be listed, created and updated. Removing one calls Roblox, then drops it from state.

| Property | Type | Import | Read | Write | Checked |
|---|---|---|---|---|---|
| `name` | string | ✅ | ✅ | ✅ (at creation) | verified |
| `dataType` | enum | ✅ | ✅ | ✅ (at creation) | verified |
| `defaultValue.sourceCase` | enum | ✅ | ✅ | ✅ | verified |
| `defaultValue.constant.boolValue` | boolean | ✅ | ✅ | ✅ | documented |
| `defaultValue.constant.numericValue` | number | ✅ | ✅ | ✅ | documented |
| `defaultValue.constant.stringValue` | string | ✅ | ✅ | ✅ | verified |
| `defaultValue.constant.type` | enum | ✅ | ✅ | ✅ | verified |
| `defaultValue.playerAttributeReference` | string | ✅ | ✅ | ✅ | documented |

#### `scoringConfigurations`

Can be listed, created and updated. Removing one calls Roblox, then drops it from state.

| Property | Type | Import | Read | Write | Checked |
|---|---|---|---|---|---|
| `name` | string | ✅ | ✅ | ✅ | verified |
| `weights.occupancy` | number | ✅ | ✅ | ✅ | verified |
| `weights.age` | number | ✅ | ✅ | ✅ | documented |
| `weights.language` | number | ✅ | ✅ | ✅ | documented |
| `weights.latency` | number | ✅ | ✅ | ✅ | verified |
| `weights.preferredPlayers` | number | ✅ | ✅ | ✅ | documented |
| `weights.voiceChat` | number | ✅ | ✅ | ✅ | documented |
| `weights.deviceType` | number | ✅ | ✅ | ✅ | documented |
| `weights.playHistory` | number | ✅ | ✅ | ✅ | documented |
| `weights.textChat` | number | ✅ | ✅ | ✅ | documented |
| `customSignalWeights` | json | ✅ | ✅ | ✅ | verified, in doubt |
| `template` | enum | ❌ | ❌ | ✅ (at creation) | documented |

#### `customSignals`

Can be listed, created and updated. Removing one calls Roblox, then drops it from state.

| Property | Type | Import | Read | Write | Checked |
|---|---|---|---|---|---|
| `scoringConfiguration` | string | ✅ | ✅ | ✅ (at creation) | verified |
| `name` | string | ✅ | ✅ | ✅ (at creation) | verified |
| `type` | enum | ✅ | ✅ | ✅ | verified, in doubt |
| `weight` | number | ❌ | ✅ | ❌ | documented |
| `description` | string | ✅ | ✅ | ✅ | verified |
| `playerCategorical.playerAttribute` | string | ✅ | ✅ | ✅ | documented |
| `playerCategorical.curve` | enum | ✅ | ✅ | ✅ | documented |
| `serverCategorical.serverAttribute` | string | ✅ | ✅ | ✅ | documented |
| `serverCategorical.playerAttribute` | string | ✅ | ✅ | ✅ | documented |
| `serverCategorical.comparison` | enum | ✅ | ✅ | ✅ | documented |
| `serverCategorical.constant` | string | ✅ | ✅ | ✅ | documented |
| `serverNumerical.serverAttribute` | string | ✅ | ✅ | ✅ | documented |
| `serverNumerical.playerAttribute` | string | ✅ | ✅ | ✅ | documented |
| `serverNumerical.comparison` | enum | ✅ | ✅ | ✅ | documented |
| `serverNumerical.maxRelevantDifference` | number | ✅ | ✅ | ✅ | documented |
| `serverNumerical.constant` | number | ✅ | ✅ | ✅ | documented |
| `playerNumerical.playerAttribute` | string | ✅ | ✅ | ✅ | verified |
| `playerNumerical.aggregation` | enum | ✅ | ✅ | ✅ | verified |
| `playerNumerical.comparison` | enum | ✅ | ✅ | ✅ | verified |
| `playerNumerical.maxRelevantDifference` | number | ✅ | ✅ | ✅ | verified |
| `playerNumerical.constant` | number | ✅ | ✅ | ✅ | verified |

#### `analyticsAlerts`

Can be listed, created and updated. Removing one calls Roblox, then drops it from state.

| Property | Type | Import | Read | Write | Checked |
|---|---|---|---|---|---|
| `name` | string | ✅ | ✅ | ✅ | documented |
| `metric` | string | ✅ | ✅ | ✅ | documented |
| `description` | string | ✅ | ✅ | ✅ | documented |
| `severity` | enum | ✅ | ✅ | ✅ | documented |
| `interval` | enum | ✅ | ✅ | ✅ | documented |
| `consecutiveOccurrences` | integer | ✅ | ✅ | ✅ | documented |
| `condition.operator` | enum | ✅ | ✅ | ✅ | documented |
| `condition.threshold` | number | ✅ | ✅ | ✅ | documented |
| `condition.evaluationMode` | enum | ✅ | ✅ | ✅ | documented |
| `condition.periodOffsetMultiplier` | integer | ✅ | ✅ | ✅ | documented |
| `configState` | enum | ✅ | ✅ | ✅ | documented |
| `filter` | json | ✅ | ✅ | ✅ | documented |
| `breakdown` | json | ✅ | ✅ | ✅ | documented |
| `webhookReceiverConfig` | json | ✅ | ✅ | ✅ | documented |
| `firingStatus` | enum | ❌ | ✅ | ❌ | documented |
| `lastFiredAt` | string | ❌ | ✅ | ❌ | documented |
| `createdAt` | string | ❌ | ✅ | ❌ | documented |
| `lastModifiedAt` | string | ❌ | ✅ | ❌ | documented |
| `lastModifiedBy` | string | ❌ | ✅ | ❌ | documented |

#### `logAttributeRules`

Can be listed and updated. rollout cannot create one. Removing one calls Roblox, then drops it from state.

| Property | Type | Import | Read | Write | Checked |
|---|---|---|---|---|---|
| `pattern` | string | ✅ | ✅ | ✅ | documented |
| `output` | string | ✅ | ✅ | ✅ | documented |
| `regexOperation` | enum | ✅ | ✅ | ✅ | documented |
| `order` | integer | ✅ | ✅ | ✅ | documented |
| `regexStatus` | enum | ❌ | ✅ | ❌ | documented |
| `matchedCount` | integer | ❌ | ✅ | ❌ | documented |
| `sampleMessage` | string | ❌ | ✅ | ❌ | documented |
| `createdTime` | string | ❌ | ✅ | ❌ | documented |
| `updatedTime` | string | ❌ | ✅ | ❌ | documented |

#### `thumbnails`

Can be listed. rollout cannot create one. rollout cannot update one. Removing one only drops it from state.

| Property | Type | Import | Read | Write | Checked |
|---|---|---|---|---|---|
| `image` | file | ✅ | 🍪 | ❌ | documented |
| `altText` | string | ❌ | 🍪 | ❌ | documented |
| `state` | enum | ❌ | 🍪 | ❌ | documented |

#### `assets`

Can be created and updated. rollout cannot list this kind. Removing one only drops it from state.

| Property | Type | Import | Read | Write | Checked |
|---|---|---|---|---|---|
| `type` | enum | ✅ | ✅ | ✅ (at creation) | verified |
| `name` | string | ✅ | ✅ | ✅ | verified |
| `description` | string | ✅ | ✅ | ✅ | verified |
| `creator.user` | string | ✅ | ✅ | ✅ (at creation) | documented |
| `creator.group` | string | ✅ | ✅ | ✅ (at creation) | documented |
| `creator.experience` | string | ✅ | ✅ | ✅ (at creation) | documented, in doubt |
| `file` | file | ✅ | ✅ | ✅ | verified, in doubt |
| `state` | enum | ✅ | ✅ | ✅ | verified |
| `published` | boolean | ✅ | ✅ | ✅ | documented, in doubt |
| `moderation` | enum | ❌ | ✅ | ❌ | documented |
| `revisionTime` | time | ❌ | ✅ | ❌ | documented |

#### `assetVersions`

Can be listed. Reported only: rollout reads these for each asset state binds, shows the newest in `rollout plan` and `rollout import`, and binds only the ones it shows in state. A project does not name one, and rollout never creates, updates or removes one.

| Property | Type | Import | Read | Write | Checked |
|---|---|---|---|---|---|
| `asset` | string | ❌ | ✅ | ❌ | documented |
| `path` | string | ❌ | ✅ | ❌ | documented |
| `published` | boolean | ❌ | ✅ | ❌ | documented |
| `createTime` | time | ❌ | ✅ | ❌ | documented |
| `moderation` | enum | ❌ | ✅ | ❌ | documented |
| `creator.user` | string | ❌ | ✅ | ❌ | documented |
| `creator.group` | string | ❌ | ✅ | ❌ | documented |
| `creator.experience` | string | ❌ | ✅ | ❌ | documented |

#### `configs`

Can be created and updated. rollout cannot list this kind. Removing one only drops it from state.

| Property | Type | Import | Read | Write | Checked |
|---|---|---|---|---|---|
| `entries` | json | ✅ | ✅ | ✅ | verified |
| `conditionalRules.rules` | json | ✅ | ✅ | ✅ | verified |
| `conditionalRules.rulesOrder` | json | ✅ | ✅ | ✅ | verified |
| `configVersion` | integer | ❌ | ✅ | ❌ | documented |

#### `configRevisions`

Can be listed. Reported only: rollout reads these for each config state binds, shows the newest in `rollout plan` and `rollout import`, and binds only the ones it shows in state. A project does not name one, and rollout never creates, updates or removes one.

| Property | Type | Import | Read | Write | Checked |
|---|---|---|---|---|---|
| `repository` | string | ❌ | ✅ | ❌ | documented |
| `revisionId` | string | ❌ | ✅ | ❌ | documented |
| `version` | integer | ❌ | ✅ | ❌ | documented |
| `time` | time | ❌ | ✅ | ❌ | documented |
| `publishedBy` | string | ❌ | ✅ | ❌ | documented |
| `message` | string | ❌ | ✅ | ❌ | documented |
| `deploymentResult` | string | ❌ | ✅ | ❌ | documented |
| `autoRestoreToVersion` | integer | ❌ | ✅ | ❌ | documented |

#### `languages`

Can be listed, created and updated. Removing one calls Roblox, then drops it from state.

| Property | Type | Import | Read | Write | Checked |
|---|---|---|---|---|---|
| `name` | string | ❌ | 🍪 | ❌ | documented |
| `automaticTranslation` | boolean | ✅ | ✅ | ✅ | documented |
| `imageTranslation` | boolean | ✅ | ✅ | ✅ | documented |
| `nameTranslation` | boolean | ✅ | ✅ | ✅ | documented |
| `automaticTranslationAllowed` | boolean | ❌ | 🍪 | ❌ | documented |

#### `translations`

Can be listed, created and updated. Removing one sets `name` to `""`, `description` to `""`.

| Property | Type | Import | Read | Write | Checked |
|---|---|---|---|---|---|
| `name` | string | 🍪 | 🍪 | ✅ | documented |
| `description` | string | 🍪 | 🍪 | ✅ | documented |

#### `translators`

Can be listed and created. rollout cannot update one. Removing one calls Roblox, then drops it from state.

| Property | Type | Import | Read | Write | Checked |
|---|---|---|---|---|---|
| `name` | string | ❌ | 🍪 | ❌ | documented |

#### `translatorGroups`

Can be listed and created. rollout cannot update one. Removing one calls Roblox, then drops it from state.

| Property | Type | Import | Read | Write | Checked |
|---|---|---|---|---|---|
| `name` | string | ❌ | 🍪 | ❌ | documented |

#### `translatorGroupRoles`

Can be listed and created. rollout cannot update one. Removing one calls Roblox, then drops it from state.

| Property | Type | Import | Read | Write | Checked |
|---|---|---|---|---|---|
| `name` | string | ❌ | 🍪 | ❌ | documented |

#### `plugins`

Can be updated. rollout cannot list this kind. rollout cannot create one. Removing one only drops it from state.

| Property | Type | Import | Read | Write | Checked |
|---|---|---|---|---|---|
| `name` | string | ✅ | ✅ | 🍪 | documented |
| `description` | string | ✅ | ✅ | 🍪 | documented |
| `commentsEnabled` | boolean | ✅ | ✅ | 🍪 | documented |
| `versionId` | integer | ❌ | ✅ | ❌ | documented |
| `created` | string | ❌ | ✅ | ❌ | documented |
| `updated` | string | ❌ | ✅ | ❌ | documented |

#### `dashboards`

Can be listed, created and updated. Removing one calls Roblox, then drops it from state.

| Property | Type | Import | Read | Write | Checked |
|---|---|---|---|---|---|
| `name` | string | ✅ | ✅ | ✅ | documented |
| `description` | string | ✅ | ✅ | ✅ | documented |
| `isPinned` | boolean | ✅ | ✅ | ✅ | documented |
| `document` | json | ✅ | ✅ | ✅ | documented |
| `latestPublishedVersion` | string | ❌ | ✅ | ❌ | documented |

#### `icons`

Can be listed, created and updated. Removing one calls Roblox, then drops it from state.

| Property | Type | Import | Read | Write | Checked |
|---|---|---|---|---|---|
| `image` | file | ✅ | ✅ | ✅ | documented |
| `moderation` | enum | ❌ | ✅ | ❌ | documented |

#### `groupEvents`

Can be listed, created and updated. Removing one calls Roblox, then drops it from state.

| Property | Type | Import | Read | Write | Checked |
|---|---|---|---|---|---|
| `groupId` | integer | ✅ | ✅ | ✅ (at creation) | documented, in doubt |
| `title` | string | ✅ | ✅ | ✅ | documented |
| `subtitle` | string | ✅ | ✅ | ✅ | documented |
| `description` | string | ✅ | ✅ | ✅ | documented |
| `tagline` | string | ✅ | ✅ | ✅ | documented |
| `startTime` | time | ✅ | ✅ | ✅ | documented |
| `endTime` | time | ✅ | ✅ | ✅ | documented |
| `visibility` | enum | ✅ | ✅ | ✅ | documented |
| `featuringStatus` | enum | ✅ | ✅ | ✅ | documented |
| `placeId` | integer | ✅ | ✅ | ✅ | documented |
| `categories` | json | ✅ | ✅ | ✅ | documented |
| `thumbnails` | json | ✅ | ✅ | ✅ | documented |
| `displayTitle` | string | ❌ | ✅ | ❌ | documented |
| `displaySubtitle` | string | ❌ | ✅ | ❌ | documented |
| `displayDescription` | string | ❌ | ✅ | ❌ | documented |
| `allThumbnailsCreated` | boolean | ❌ | ✅ | ❌ | documented |

#### `adCreatives`

Can be listed and created. rollout cannot update one. Removing one calls Roblox, then drops it from state.

| Property | Type | Import | Read | Write | Checked |
|---|---|---|---|---|---|
| `assetName` | string | ❌ | ✅ | ❌ | documented |
| `moderationStatus` | enum | ❌ | ✅ | ❌ | documented |
| `width` | integer | ❌ | ✅ | ❌ | documented |
| `height` | integer | ❌ | ✅ | ❌ | documented |
| `source` | enum | ❌ | ✅ | ❌ | documented |

#### `adCampaigns`

Can be listed, created and updated. Creating one spends money and needs `--allow-spending`. Removing one calls Roblox, then drops it from state.

| Property | Type | Import | Read | Write | Checked |
|---|---|---|---|---|---|
| `name` | string | ✅ | ✅ | ✅ | documented |
| `objective` | enum | ✅ | ✅ | ✅ (at creation) | documented |
| `paymentType` | enum | ✅ | ✅ | ✅ (at creation) | documented |
| `billingAccountId` | string | ✅ | ✅ | ✅ (at creation) | documented |
| `budget.type` | enum | ✅ | ✅ | ✅ (at creation) | documented |
| `budget.amountMicros` | string | ✅ | ✅ | ✅ | documented |
| `schedule.startTime` | time | ✅ | ✅ | ✅ | documented, in doubt |
| `schedule.durationInDays` | integer | ✅ | ✅ | ✅ | documented, in doubt |
| `status` | enum | ✅ | ✅ | ✅ | documented, in doubt |
| `autoReloadAdCreditEnabled` | boolean | ✅ | ✅ | ✅ | documented |
| `creativeAssetIds` | json | ✅ | ✅ | ✅ | documented |
| `targeting` | json | ✅ | ✅ | ✅ (at creation) | documented, in doubt |
| `video.source` | enum | ✅ | ✅ | ✅ | documented, in doubt |
| `deliveryStatus` | enum | ❌ | ✅ | ❌ | documented |

#### `homepageThumbnails`

Can be listed and created. rollout cannot update one. Removing one calls Roblox, then drops it from state.

| Property | Type | Import | Read | Write | Checked |
|---|---|---|---|---|---|
| `image` | file | ✅ | ✅ | ✅ (at creation) | verified, in doubt |
| `assetId` | integer | ❌ | ✅ | ❌ | documented |
| `moderation` | enum | ❌ | ✅ | ❌ | documented |
| `status` | enum | ❌ | ✅ | ❌ | documented |
| `personalizationStatus` | enum | ❌ | ✅ | ❌ | documented |

#### `homepagePersonalizations`

Can be listed and updated. rollout cannot create one. Removing one only drops it from state.

| Property | Type | Import | Read | Write | Checked |
|---|---|---|---|---|---|
| `status` | enum | ❌ | ✅ | ❌ | documented |
| `thumbnails` | json | ✅ | ✅ | ✅ | documented, in doubt |
| `created` | time | ❌ | ✅ | ❌ | documented |

#### `creatorStoreProducts`

Can be updated. rollout cannot list this kind. rollout cannot create one. Removing one sets `published` to `false`.

| Property | Type | Import | Read | Write | Checked |
|---|---|---|---|---|---|
| `published` | boolean | ✅ | ✅ | ✅ | documented, in doubt |
| `basePrice.currencyCode` | string | ✅ | ✅ | ✅ | documented, in doubt |
| `basePrice.quantity.significand` | integer | ✅ | ✅ | ✅ | documented, in doubt |
| `basePrice.quantity.exponent` | integer | ✅ | ✅ | ✅ | documented, in doubt |
| `assetId` | string | ❌ | ✅ | ❌ | documented |
| `purchasable` | boolean | ❌ | ✅ | ❌ | documented |
| `seller.user` | string | ❌ | ✅ | ❌ | documented |
| `seller.group` | string | ❌ | ✅ | ❌ | documented |
| `restrictions` | json | ❌ | ✅ | ❌ | documented |

#### `localizedThumbnails`

Can be listed, created and updated. Removing one calls Roblox, then drops it from state.

| Property | Type | Import | Read | Write | Checked |
|---|---|---|---|---|---|
| `language` | string | 🍪 | 🍪 | ✅ (at creation) | verified, in doubt |
| `image` | file | ✅ | 🍪 | ✅ (at creation) | verified |
| `altText` | string | 🍪 | 🍪 | ✅ | verified, in doubt |
| `moderation` | enum | ❌ | 🍪 | ❌ | documented |

#### `localizationEntries`

Can be listed, created and updated. Roblox lists these a table at a time, so rollout reads the ones the project names. Removing one calls Roblox, then drops it from state.

| Property | Type | Import | Read | Write | Checked |
|---|---|---|---|---|---|
| `table` | uuid | ✅ | ✅ | ✅ (at creation) | verified, in doubt |
| `key` | string | ✅ | ✅ | ✅ (at creation) | verified, in doubt |
| `context` | string | ✅ | ✅ | ✅ (at creation) | verified |
| `source` | string | ✅ | ✅ | ✅ (at creation) | verified |
| `example` | string | ✅ | ✅ | ✅ | verified, in doubt |
| `translations` | json | ✅ | ✅ | ✅ | verified, in doubt |

#### `experiments`

Can be listed, created and updated. Removing one calls Roblox, then drops it from state. An update or a removal is made only while `state` reads `draft` and `operationalStatus` reads `ready` (or is not set); an item that does not meet every condition, or one whose value cannot be read, is held and reported. An item whose `state` reads `deleted`, or whose read answers 404, is gone: removing it only forgets it, and nothing is sent.

| Property | Type | Import | Read | Write | Checked |
|---|---|---|---|---|---|
| `name` | string | ✅ | ✅ | ✅ | verified |
| `description` | string | ✅ | ✅ | ✅ | verified |
| `exposurePercent` | integer | ✅ | ✅ | ✅ | verified |
| `durationSeconds` | integer | ✅ | ✅ | ✅ | verified |
| `productType` | enum | ✅ | ✅ | ✅ | verified, in doubt |
| `universeGoalMetric` | enum | ✅ | ✅ | ✅ | verified |
| `inGameConfigVariants` | json | ✅ | ✅ | ✅ | verified, in doubt |
| `matchmakingVariants` | json | ✅ | ✅ | ✅ | documented, in doubt |
| `targetingRule` | json | ✅ | ✅ | ✅ | documented, in doubt |
| `operationalStatus` | enum | ❌ | ✅ | ❌ | documented |
| `state` | enum | ✅ | ✅ | ✅ | documented, in doubt |
| `scheduledStartTime` | time | ✅ | ✅ | ✅ | documented, in doubt |
| `completeWith` | string | ❌ | ❌ | ✅ | documented |

#### `autoGeneratedLogRules`

Can be listed. Reported only, and read only when asked for: rollout reads these for the experience when `observe` in `rollout.yml` names `autoGeneratedLogRules`, shows the newest in `rollout plan` and `rollout import`, and binds only the ones it shows in state. A project does not name one as a section, and rollout never creates, updates or removes one.

| Property | Type | Import | Read | Write | Checked |
|---|---|---|---|---|---|
| `pattern` | string | ❌ | ✅ | ❌ | documented |
| `output` | string | ❌ | ✅ | ❌ | documented |
| `regexOperation` | enum | ❌ | ✅ | ❌ | documented |
| `order` | integer | ❌ | ✅ | ❌ | documented |
| `regexStatus` | enum | ❌ | ✅ | ❌ | documented |
| `matchedCount` | integer | ❌ | ✅ | ❌ | documented |
| `sampleMessage` | string | ❌ | ✅ | ❌ | documented |

#### `ignoredLogRules`

Can be listed. Reported only, and read only when asked for: rollout reads these for the experience when `observe` in `rollout.yml` names `ignoredLogRules`, shows the newest in `rollout plan` and `rollout import`, and binds only the ones it shows in state. A project does not name one as a section, and rollout never creates, updates or removes one.

| Property | Type | Import | Read | Write | Checked |
|---|---|---|---|---|---|
| `pattern` | string | ❌ | ✅ | ❌ | documented |
| `output` | string | ❌ | ✅ | ❌ | documented |
| `regexOperation` | enum | ❌ | ✅ | ❌ | documented |
| `order` | integer | ❌ | ✅ | ❌ | documented |
| `regexStatus` | enum | ❌ | ✅ | ❌ | documented |
| `matchedCount` | integer | ❌ | ✅ | ❌ | documented |
| `sampleMessage` | string | ❌ | ✅ | ❌ | documented |

#### `videoThumbnails`

Can be listed. Reported only, and read only when asked for: rollout reads these for the experience when `observe` in `rollout.yml` names `videoThumbnails`, shows the newest in `rollout plan` and `rollout import`, and binds only the ones it shows in state. A project does not name one as a section, and rollout never creates, updates or removes one.

| Property | Type | Import | Read | Write | Checked |
|---|---|---|---|---|---|
| `videoHash` | string | ❌ | ✅ | ❌ | documented |
| `videoTitle` | string | ❌ | ✅ | ❌ | documented |
| `videoId` | string | ❌ | ✅ | ❌ | documented |
| `assetType` | string | ❌ | ✅ | ❌ | documented |
| `approved` | boolean | ❌ | ✅ | ❌ | documented |
| `altText` | string | ❌ | ✅ | ❌ | documented |

#### `assetQuotas`

Can be listed. Reported only, and read only when asked for: rollout reads these for the experience when `observe` in `rollout.yml` names `assetQuotas`, shows the newest in `rollout plan` and `rollout import`, and binds only the ones it shows in state. A project does not name one as a section, and rollout never creates, updates or removes one.

| Property | Type | Import | Read | Write | Checked |
|---|---|---|---|---|---|
| `quotaType` | enum | ❌ | ✅ | ❌ | probed |
| `assetType` | enum | ❌ | ✅ | ❌ | probed |
| `usage` | string | ❌ | ✅ | ❌ | documented |
| `capacity` | string | ❌ | ✅ | ❌ | probed |
| `period` | enum | ❌ | ✅ | ❌ | probed |
| `usageResetTime` | string | ❌ | ✅ | ❌ | documented |

**Write-only.** `secrets.value` is sealed: Roblox never returns the value, so it is never read, compared or imported. It is encrypted with the experience's public key and sent when the item is created, and afterwards only when `--rewrite` names it.

**In doubt.**

- `experience.active`: On 2026-12-07 Roblox refused the activate call for a test experience with a 403 ("You are not authorized to configure this universe."), though the API key had the scope and could manage the experience. Why is not known. Deactivate was not tried.
- `places.scoringConfiguration`: Roblox's document gives the assign call a summary and no list of errors, marks the configuration's ID nullable without saying what null does, and does not say whether it replaces a configuration the place already has; rollout takes a configuration away with the unassign call, and never sends null.
- `scoringConfigurations.customSignalWeights`: Seen live on 2026-12-02: the update sets the weight of each signal the map names, and a signal the map leaves out keeps the weight it had (a map of no entries, sent for a signal at weight 1, left it at 1; a map naming only a, sent to a configuration with signals a and b, left b's weight as it was), so rollout compares the map as a merge and sends the entries that differ; not tried: an entry for a signal that does not exist yet.
- `customSignals.type`: Roblox's document gives these calls a summary and no description, lists no error for them, lists Invalid among the types, and does not say what an update does to a field it leaves out, whether a type can be changed, or whether the configuration of another type than the signal's may be sent; seen live on 2026-12-02 only for a player-numerical signal, whose update took the whole signal, so a change of type and the fields of the other types have not been written, and neither has an update that leaves out a weight the scoring configuration set (rollout never sends the weight).
- `assets.creator.experience`: Roblox's document gives a creator's experienceId no description, and says only that one creator ID is set, according to the creator type; it does not say that an asset can be created for an experience.
- `assets.file`: Model content updates were accepted live for `.rbxmx` on 2026-12-05, through the API and then through rollout (an apply, then a plan with no changes). The guide's ".fbx only" for updates disagrees with that. Other asset types are refused by the plan, from the spec and the guide.
- `assets.published`: Roblox's document describes `published` as whether to publish the version a request creates, and says to set it to true when a Place's content is updated; it does not say that a request which changes no content publishes the current revision, or that false withdraws it.
- `groupEvents.groupId`: Roblox's document says a create without groupId is hosted by the authenticated user, and gives for a create the error `Caller lacks permission or quota is exhausted`; it does not say what permission in the group the caller needs, or whether an API key can host an event for a group.
- `adCampaigns.schedule.startTime`: Roblox's document allows a schedule change only before the campaign starts, so a change to a campaign that has started may be refused.
- `adCampaigns.schedule.durationInDays`: Roblox's document allows a schedule change only before the campaign starts, so a change to a campaign that has started may be refused.
- `adCampaigns.status`: The spec does not say a campaign can be created paused, so a status set for a new campaign is an update straight after the create, and Roblox's document says any other edit to a cancelled campaign is refused.
- `adCampaigns.targeting`: Roblox's update schema lists targeting, but its prose says targeting is fixed after creation and a request that includes it returns 400, so rollout writes it only when the campaign is created.
- `adCampaigns.video.source`: Roblox's document says a request with video returns 400 when the campaign's billing account does not allow it.
- `homepageThumbnails.image`: A 1920 by 1080 PNG was uploaded, replaced and removed through rollout on the sandbox (2026-12-03), but Roblox's document does not say which other image types or sizes an upload accepts, what makes an upload fail, or whether a thumbnail whose image moderation rejects is still made; the upload's status has no failed state, and its aggregate status is a number the document does not explain.
- `homepagePersonalizations.thumbnails`: Roblox's document says the update replaces the thumbnails of an active configuration, that up to five are supported, and lists a 404 for it without a reason, and it gives each thumbnail of a configuration a status of its own, Active or Inactive; it does not say whether the thumbnails must be approved, whether an empty list is accepted, whether their order is kept, or whether a thumbnail the update takes out stays listed as Inactive.
- `creatorStoreProducts.published`: Roblox's document lists a rate limit on distributing an asset on the Creator Store, and does not say whether publishing a product counts against it or what the update answers when it is used up.
- `creatorStoreProducts.basePrice.currencyCode`: Roblox's document says only a base price in USD can be set, and that a free product must still set the currency code to USD.
- `creatorStoreProducts.basePrice.quantity.significand`: Roblox's document says each product type supports only a fixed set of prices, lists them for a plugin alone ($0, then $4.99 to $249.99), and refers to a `productType` attribute that its schema does not have.
- `creatorStoreProducts.basePrice.quantity.exponent`: Roblox's document says the exponent must be -9, but its example of a free product uses an exponent of 0.
- `localizedThumbnails.language`: Roblox's document lists error 53, Language is not supported for the game, for each call that names a language, and does not say what makes a language supported, or that a thumbnail's ID is unique across languages, which the list needs to tell which language a thumbnail is in.
- `localizedThumbnails.altText`: Roblox's document lists errors 19 (New name is null or whitespaces or new name/description is too long) and 20 (New name or description is moderated) for this call, and does not say what an empty text does or how long the text may be.
- `localizationEntries.table`: Roblox's document says that creating a table does not give any experience access to it and that more setup is needed, lists errors 3 (the table ID is invalid), 4 (the table does not exist) and 14 (the game ID is invalid) for the calls that name one, and a refusal for a caller without permission, and has no call that reads which tables an experience uses, so whether this experience may use this table is known only when a call is made. Seen live on 2026-12-03: the sandbox's automatic table, found with the autolocalization call, took every call; a table made by another means was not tried, and Roblox's call that makes a table answered 503 Feature is disabled.
- `localizationEntries.key`: Roblox's document does not say whether an entry may have an empty key, context or source, whether an entry whose context is empty is the one that has none, which rollout sends as "" in a create, an update and a removal alike (an entry with a context and a source ran live on 2026-12-03; one with either empty has not), or whether the list shows entries of every format: every call says the format Legacy, which the list takes as its default. Seen live on 2026-12-03: the list gave the format as `null` in an entry's identifier, and the calls that named the entry with Legacy found it all the same; whether an entry in another format is listed, or is named by a call that says Legacy, is not known. It does not say whether Roblox compares the parts of an identifier without case, so a create whose ID differs from a listed entry's only in case (`play` beside `Play`) is held until a live run shows how Roblox compares keys.
- `localizationEntries.example`: Roblox's document does not say what an empty example does, or whether it clears one. A new example and a changed one ran live on 2026-12-03.
- `localizationEntries.translations`: Roblox's document does not say what an update does to a translation it leaves out, what the deletion flag does to a translation the entry does not have (rollout sends none: a locale the entry lacks is no change), or whether a translation's text may be empty. Seen live on 2026-12-03: a translation was made, changed and taken away through rollout and read back; a deletion sent with no text was refused (HTTP 500, An unknown error occurred) and the same deletion with the translation's text took it away, so rollout sends the text Roblox has beside the flag; an update that took a translation away and set the entry's example in one call did not write the example, so the translations to take away go in a call of their own, after the call that carries the other changes; and a create with a translation whose locale was not one of the experience's languages was answered 200 with the entry listed in failedEntriesAndTranslations (errorCode 0, LocalizationTargetNotSupported) while the entry was made with no translations, so a translation's locale must be one of the experience's languages (languages.<locale> in the project). The answer lists the entries and translations that failed, each with an error code and a message; rollout reads the entry back to see what was made, binds an entry the list shows, confirms each property the read shows written, and reports each it does not show as not written, with that error.
- `experiments.productType`: The spec lists an unexpected-product-type error for matchmaking, so the variants of the other product type may be refused when this one is set.
- `experiments.inGameConfigVariants`: Roblox refuses a baseline variant that has a value (leave `entryValue` out of the control: it defers to the published config value) and a config key that is not published in the experience's config yet (put the key in the project's `configs`). The spec lists a missing-baseline error (exactly one variant must be the baseline) and says weights need not total 100.
- `experiments.matchmakingVariants`: The spec lists matchmaking errors for overlapping runtime, unbalanced or non-positive weights, duplicate places, places the variants do not all cover and a control variant that must match the current configuration, and none of them is checked here.
- `experiments.targetingRule`: The spec lists an invalid-targeting-criteria error and a targeting-not-allowed error, and does not say when targeting is allowed.
- `experiments.state`: The spec does not say from which states a start, a schedule or a completion is allowed, whether an experience that is private or not active can run an experiment, or how a start or a completion can be repeated safely: rollout moves a draft to running or scheduled and a running experiment to completed, and holds every other move.
- `experiments.scheduledStartTime`: The spec says only that the schedule's body must include `scheduledStartTime` as an ISO-8601 UTC timestamp for 'a future UTC time': whether Roblox refuses a time that is in the past or too near is not said.

<!-- coverage:end -->

The [resource reference](docs/guide/reference.md) gives accepted values and examples for the implemented properties. The sections below describe what Roblox's API allows, property by property, whether or not rollout implements it yet.

### Where these marks come from

- Derived on 2026-11-30 from Roblox's [pinned OpenAPI document](https://github.com/nightcycle/rbx-web-cli/blob/main/crates/rbx-web/spec/openapi.json), commit `47ec857d6a` (2026-11-25); re-checked on 2026-12-01 with the built-in overlays and [remaining-resource survey](docs/14-remaining-resources.md). Credentials come from the merged operation's transports.
- Live results are in [verification](docs/09-verification.md). These sections describe what Roblox's API allows, from its document; they are not a record of what was run. The first live writes, on 2026-12-01, contradicted them in places: where they did, the row says so.
- Anonymous probes overrode cookie labels for badge reads, the experience media list, and experience icon, thumbnail and developer product thumbnail downloads. Some localization reads also succeeded anonymously. With an API key they are refused: Roblox's document asks for the scope `universe.localization:read`, and Roblox's own catalog of the scopes a key can be given has no such scope. rollout reads and writes localization with the cookie.
- Many endpoints used here are marked BETA or EXPERIMENTAL by Roblox. Stability is listed per section.

### Experience

Cloud v2: `GET` and `PATCH /cloud/v2/universes/{id}` (STABLE, API key).
Legacy: `GET develop/v1/universes/{id}/configuration`, `PATCH develop/v1/universes/{id}/configuration` and its v2 counterpart (EXPERIMENTAL, cookie).

| Operation | | Notes |
|---|---|---|
| Adopt an existing experience by ID | ✅ | The starting point for every project. |
| Create an experience | ❌ | No published operation. The `Universe` schema refers to a `CreateUniverse` method, but the document does not include it. Mantle used an undocumented cookie endpoint. |
| List the experiences you own | 🍪 | `GET develop/v1/user/universes`. |
| Delete an experience | ❌ | Roblox has no delete. Archive it instead. |
| Archive or unarchive | 🍪 | `isArchived` on the legacy configuration. |
| Activate or deactivate | ✅ | `POST legacy-develop/v1/universes/{id}/activate` and `/deactivate`. |
| Transfer ownership to a group | ❌ | `ownership-transfer/v1` inspects, cancels and rejects transfers; no operation initiates or accepts one. |
| Restart or shut down servers | ✅ | `:restartServers` and `server-management/v1`. Asked for in Mantle #72. |
| Publish a message to live servers | ✅ | `:publishMessage`. |

| Property | API field | Import | Read | Write | Notes |
|---|---|---|---|---|---|
| Name | `displayName` | ✅ | ✅ | ✅ | Read-only on the experience. Written through the start place's name. |
| Description | `description` | ✅ | ✅ | ✅ | Read-only on the experience. Written through the start place's description. |
| Visibility (public or private) | `visibility` | ✅ | ✅ | ❌ | Roblox's universe update accepts the field and does not apply it (its document says so; seen live on 2026-12-07). Set in Creator Hub. |
| Friends-only access | `isFriendsOnly` | 🍪 | 🍪 | 🍪 | Legacy. |
| Active | `isActive` | ✅ | ✅ | ✅ | Read from `GET develop/v1/universes/{id}`. Written with activate and deactivate. |
| Playable devices | `desktopEnabled`, `mobileEnabled`, `tabletEnabled`, `consoleEnabled`, `vrEnabled` | ✅ | ✅ | ✅ | |
| Voice chat | `voiceChatEnabled` | ✅ | ✅ | ✅ | |
| Private server price | `privateServerPriceRobux` | ✅ | ✅ | ✅ | Unset means private servers are unsupported. Disabling needs a field mask; changing price cancels subscriptions. |
| Private servers allowed | `allowPrivateServers` | 🍪 | 🍪 | 🍪 | Legacy. The price field above covers the same setting with an API key. |
| Social links | `facebookSocialLink`, `twitterSocialLink`, `youtubeSocialLink`, `twitchSocialLink`, `discordSocialLink`, `robloxGroupSocialLink`, `guildedSocialLink` | ✅ | ✅ | ✅ | Each has `title` and `uri`; removal sends the whole link as null with a field mask, seen live on 2026-12-01. Unset links were omitted in the live read. Roblox removed `www.` from the test Twitch address; rollout reports the stored value so the project can match it. |
| Age rating | `ageRating` | ✅ | ✅ | ❌ | The referenced age-rating enum explicitly says this field is read-only. |
| Owner | `user`, `group` | ✅ | ✅ | ❌ | `user` is read-only. The document does not say whether PATCH can set `group`; no transfer-initiation operation is published. |
| Start place | `rootPlace` | ✅ | ✅ | ❌ | |
| Genre | `genre` | 🍪 | 🍪 | 🍪 | Legacy. |
| Avatar type | `universeAvatarType` | 🍪 | 🍪 | 🍪 | Legacy. |
| Avatar animation type | `universeAnimationType` | 🍪 | 🍪 | 🍪 | Legacy. |
| Avatar collision type | `universeCollisionType` | 🍪 | 🍪 | 🍪 | Legacy. |
| Avatar joint positioning | `universeJointPositioningType` | 🍪 | 🍪 | 🍪 | Legacy. |
| Avatar body and scale type | `universeBodyType`, `universeScaleType` | 🍪 | 🍪 | 🍪 | Read from legacy v1 configuration; writable through its v1 PATCH, not v2. |
| Avatar scale limits | `universeAvatarMinScales`, `universeAvatarMaxScales` | 🍪 | 🍪 | 🍪 | `GET avatar/v1/game-start-info?universeId=...` documents this read, with a mixed-mode reliability warning; untested. The legacy configuration read omitted it live. |
| Avatar asset overrides | `universeAvatarAssetOverrides` | 🍪 | 🍪 | 🍪 | `GET avatar/v1/game-start-info?universeId=...` documents this read, with a mixed-mode reliability warning; untested. The legacy configuration read omitted it live. |
| Paid access in Robux | `isForSale`, `price` | 🍪 | 🍪 | 🍪 | Legacy. |
| Paid access in real currency | `isForSaleInFiat` (read), `fiatProductChangeType` (write), `fiatBasePriceId` | 🍪 | 🍪 | 🍪 | Legacy. The write action activates, changes the price or deactivates the product. |
| Studio access to API services | `isStudioAccessToApisAllowed` (read), `studioAccessToApisAllowed` (write) | 🍪 | 🍪 | 🍪 | The read and write use different field names. |
| Third-party teleports, sales and assets; client teleports | `permissions.*` | ❌ | ❌ | 🍪 | Not returned by the configuration read, checked live on 2026-12-01. |
| Mesh and texture API access | `isMeshTextureApiAccessAllowed` | 🍪 | 🍪 | 🍪 | Legacy. |
| Rewarded on-demand ads | `isRewardedOnDemandAdsAllowed` | 🍪 | 🍪 | 🍪 | Legacy. |
| Promotional text | `promotionalText` | 🍪 | 🍪 | 🍪 | Legacy. |
| Audiences | `audiences` | ✅ | ✅ | 🍪 | Public `GET develop/v1/universes/{id}` reads it; legacy v2 PATCH replaces the audience set. |
| Demo mode | `demoModeEnabled` | 🍪 | 🍪 | 🍪 | Legacy. |
| Region opt-in and opt-out | `optInRegions`, `optOutRegions` | ❌ | ❌ | 🍪 | Not returned by the configuration read, checked live on 2026-12-01. |
| Team Create enabled | `isEnabled` | ✅ | ✅ | ✅ | `legacy-develop/v1/universes/{id}/teamcreate` (EXPERIMENTAL). |
| Collaborators and their permissions | `userId` (removal only) | ❌ | ❌ | ✅ (remove only) | No complete collaborator-permission list or add API. Caller permissions and active Team Create members are readable; `DELETE legacy-develop/v1/universes/{id}/teamcreate/memberships` removes a user. |
| Playtesters | `playtesters` | 🍪 | 🍪 | 🍪 | Legacy. |
| Start place override | `dataStoreLocation`, `enabled` | 🍪 | 🍪 | 🍪 | `matchmaking-api/v1/.../start-place` (BETA). |
| Camera setting ("Enable Camera") | none | ❌ | ❌ | ❌ | Asked for in Mantle #198. No such field in the document. |
| Subscription products | none | ❌ | ❌ | ❌ | No product-management API. Individual subscriptions are readable; `universe:write` permits reading other users' subscriptions. Asked for in Mantle #199. |

### Icon and thumbnails

Icon reads and writes use `legacy-game-internationalization/v1/game-icon/...`; thumbnail writes use `/game-thumbnails/...` (EXPERIMENTAL). The localized thumbnail list is `gameinternationalization/v1/game-thumbnails/.../images`. Localization needs the cookie: Roblox's document asks for `universe.localization:read` or `:write`, but its catalog of key scopes has neither. Rendered downloads also come from `thumbnails.roblox.com` without credentials.

| Property | API field | Import | Read | Write | Notes |
|---|---|---|---|---|---|
| Icon | `Files` (write), `imageId`, `imageUrl` (read) | 🍪 | 🍪 | ❌ (source language) | ID-only read per language; rendered import defaults to 512×512. Icon listing uses `legacy-universe:manage`, but finding the source language needs the cookie. Roblox refused the source-language upload live on 2026-12-01; no other documented upload sets it. rollout reads and imports it but cannot write it. Other languages were not tried. |
| Thumbnail images | `Files` (write), `mediaAssetId`, `mediaAssetUrl` (read) | 🍪 | 🍪 | ✅ other languages, ❌ source language | ID-only read per language; rendered import defaults to 768×432. On 2026-12-01 Roblox refused the source-language upload and delete through the per-language calls. The upload with no language was accepted, but its `targetId` differs from the list's `mediaAssetId`. rollout reads and imports source-language images under `thumbnails` but cannot write them. Other languages are `localizedThumbnails`: an upload, a replacement and a delete passed live on 2026-12-02, and the upload answers with the ID the list gives. |
| Thumbnail order | `mediaAssetIds` (write) | 🍪 | 🍪 | ❌ (source language) | Read with the cookie as the order in which the thumbnail list returns the images. Whether this is the display order, or what an order write does with IDs it leaves out, remains untested; rollout sends every ID. Roblox refused the source-language order write live on 2026-12-01. Not built for other languages: it needs an order made once per language. |
| Thumbnail alt text | `mediaAssetAltText` (localized read), `altText` (write and public media read) | 🍪 | 🍪 | ✅ other languages, ❌ source language | Localized reads need the cookie; writes use `thumbnailId` and language. Roblox refused the source-language write live on 2026-12-01. For other languages (`localizedThumbnails`) a write passed live on 2026-12-02. The document does not say which language the public media list represents; it did not list the uploaded thumbnail a minute later. |
| Video thumbnails | `videoHash`, `videoTitle`, `videoId` | ✅ | ✅ | ❌ | Metadata only from `games/v2/games/{id}/media`; no video attachment, update or removal operation. The document does not say how to download the video. Asked for in Mantle #217. |
| Homepage thumbnails | `files` (write), `assetId` (read) | ✅ | ✅ | ✅ | `thumbnail-personalization-api/v1` (EXPERIMENTAL). ID-only read; upload needs polling. Import uses asset delivery and is untested for these images. Personalization selects up to five thumbnails. |

### Places

Cloud v2: `GET` and `PATCH /cloud/v2/universes/{id}/places/{placeId}` (STABLE, API key).
Legacy: `GET` and `PATCH develop/v2/places/{placeId}` (EXPERIMENTAL, cookie).

| Operation | | Notes |
|---|---|---|
| Adopt an existing place by ID | ✅ | |
| List the places in an experience | ✅ | `GET develop/v1/universes/{id}/places`, no credentials. |
| Create a place | ❌ | No published operation. Mantle used an undocumented cookie endpoint. |
| Remove a place from an experience | ❌ | No published operation. |
| Publish a place file | ✅ | `POST /universes/v1/{id}/places/{placeId}/versions` (BETA), as Saved or Published. |
| Roll back to an earlier version | ✅ | Assets API `.../versions:rollback` accepts an asset-version path. The document does not say whether rollback republishes a place. |
| Run a Luau script against a place | ✅ | `luau-execution-session-tasks` (STABLE). Creation returns a task; poll its state for completion. |

| Property | API field | Import | Read | Write | Notes |
|---|---|---|---|---|---|
| Name | `displayName` | ✅ | ✅ | ✅ | The start place's name is the experience's name. |
| Description | `description` | ✅ | ✅ | ✅ | |
| Maximum players | `serverSize` | ✅ | ✅ | ✅ | Changing this also changed reserved slots live on 2026-12-01; the next plan saw the difference and put them back. |
| Server fill | `socialSlotType`, `customSocialSlotsCount` | 🍪 | 🍪 | 🍪 | Legacy. |
| Allow copying | `allowCopying` | 🍪 | 🍪 | 🍪 | Legacy. Roblox refused to enable copying for the test account on 2026-12-01: `You are ineligible to unlock this place for copying`. Enabling it is not verified. |
| Gear settings | `allowedGearTypes`, `isAllGenresAllowed` | 🍪 | 🍪 | 🍪 | Legacy. `allowedGearTypes` is an integer enum on read and strings on write; the document does not give their mapping. |
| Place file contents | `.rbxl` or `.rbxlx` file, read back as a version number | ✅ | ✅ | ✅ | Read is ID only. Import uses asset delivery, which returned a valid binary place file on 2026-12-01. Whether the bytes match what was last published is untested. |
| Version history | `version`, `isPublished`, `createdBy`, `createdTime` | ✅ | ✅ | ❌ | `place-version-history-api/v1` (EXPERIMENTAL). |
| Instances in the data model | `engineInstance` | ✅ | ✅ | ✅ | `.../instances/{id}` (BETA), through asynchronous operations. The update schema covers Folder, Script, LocalScript and ModuleScript details; no instance create/delete operation. |
| Matchmaking scoring configuration | `placeScoringConfigurations[placeId].id` (read), `scoringConfigurationId` (write) | ✅ | ✅ | ✅ | `matchmaking-api/v1` (BETA). Read from the experience's assignment map; assign or remove by place ID. `places.<label>.scoringConfiguration`: assigned and taken away live on 2026-12-02; a place with none is left out of the map. |
| Direct-join permission per place | none | ❌ | ❌ | ❌ | Asked for in Mantle #225. |
| Place template | `templatePlace` | ❌ | ❌ | ❌ | Asked for in Mantle #164. The field only applies when a place is created, and creation is not published. |

### Game passes

`POST /game-passes/v1/universes/{id}/game-passes`, `PATCH .../game-passes/{passId}`, read with `GET .../game-passes/{passId}/creator` (BETA, API key).

| Operation | | Notes |
|---|---|---|
| List | ✅ | `GET .../game-passes/creator`. |
| Create | ✅ | |
| Update | ✅ | |
| Delete | ❌ | Roblox has no delete. Take it off sale. |

| Property | API field | Import | Read | Write | Notes |
|---|---|---|---|---|---|
| Name | `name` | ✅ | ✅ | ✅ | |
| Description | `description` | ✅ | ✅ | ✅ | |
| On sale | `isForSale` | ✅ | ✅ | ✅ | |
| Price | `price` (write), `priceInformation.defaultPriceInRobux` (read) | ✅ | ✅ | ✅ | The read and write use different field names. |
| Regional pricing | `isManagedPricingEnabled` | ✅ | ✅ | ✅ | |
| Trial | `isTrialEnabled` | ✅ | ✅ | ✅ | |
| Icon | `imageFile`, read back as `iconAssetId` | ✅ | ✅ | ✅ | Read is ID only. Import is a thumbnail of at most 150×150. |
| Translated name, description and icon | `name`, `description`, `imageId`, `imageUrl` per `languageCode`; icon write `Files` | ✅ | ✅ | ✅ | `legacy-game-internationalization/v1/game-passes/...` (EXPERIMENTAL). Icon read is ID only; import uses rendered `imageUrl`. Icon upload returns no ID; re-list. |

### Developer products

`POST /developer-products/v2/universes/{id}/developer-products`, `PATCH .../developer-products/{productId}`, read with `GET .../developer-products/{productId}/creator` (BETA, API key).

| Operation | | Notes |
|---|---|---|
| List | ✅ | `GET .../developer-products/creator`. |
| Create | ✅ | |
| Update | ✅ | |
| Delete | ❌ | Roblox has no delete. Take it off sale. |

| Property | API field | Import | Read | Write | Notes |
|---|---|---|---|---|---|
| Name | `name` | ✅ | ✅ | ✅ | |
| Description | `description` | ✅ | ✅ | ✅ | |
| On sale | `isForSale` | ✅ | ✅ | ✅ | |
| Price | `price` (write), `priceInformation.defaultPriceInRobux` (read) | ✅ | ✅ | ✅ | The read and write use different field names. |
| Regional pricing | `isManagedPricingEnabled` | ✅ | ✅ | ✅ | |
| Icon | `imageFile`, read back as `iconImageAssetId` | ✅ | ✅ | ✅ | Read is ID only. Import is a thumbnail of at most 420×420. |
| Translated name, description and icon | `name`, `description`, `imageId`, `imageUrl` per `languageCode`; icon write `Files` | ✅ | ✅ | ✅ | `legacy-game-internationalization/v1/developer-products/...` (EXPERIMENTAL). Icon read is ID only; import uses rendered `imageUrl`. Icon upload returns no ID; re-list. |

### Badges

`POST legacy-badges/v1/universes/{id}/badges`, `PATCH legacy-badges/v1/badges/{badgeId}`, read with `GET badges/v1/badges/{badgeId}` (EXPERIMENTAL).

| Operation | | Notes |
|---|---|---|
| List | ✅ | `GET badges/v1/universes/{id}/badges`, no credentials. |
| Create | ✅ | Costs Robux once the free daily quota is used. The request carries `expectedCost` and `paymentSourceType`. |
| Check the free quota | ✅ | `GET badges/v1/universes/{id}/free-badges-quota`. |
| Update | ✅ | |
| Delete | ❌ | Roblox has no delete. Disable it. |

| Property | API field | Import | Read | Write | Notes |
|---|---|---|---|---|---|
| Name | `name` | ✅ | ✅ | ✅ | |
| Description | `description` | ✅ | ✅ | ✅ | |
| Enabled | `isActive` (create), `enabled` (update and read) | ✅ | ✅ | ✅ | Create uses a different field name. A disabled badge is absent from Roblox's list, so import does not find it again; seen live on 2026-12-01. |
| Icon | `files` (create), `Files` (icon update), `iconImageId` (read) | ✅ | ✅ | ✅ | Read is ID only. Import is a thumbnail; the document lists 150×150. Written with `POST legacy-publish/v1/badges/{badgeId}/icon`. |
| Translated name, description and icon | `name`, `description`, `imageId`, `imageUrl` per `languageCode`; icon write `Files` | ✅ | ✅ | ✅ | `legacy-game-internationalization/v1/badges/...` (EXPERIMENTAL). Icon read is ID only; import uses rendered `imageUrl`. Icon upload returns no ID; re-list. |

### Assets

`POST /assets/v1/assets`, `PATCH` and `GET /assets/v1/assets/{assetId}` (BETA, API key). The asset-type enum is not a list of supported uploads. An image was uploaded, read back, renamed, archived and restored in the sandbox on 2026-12-01. Other upload types were not tried. Content updates are documented for Models and Places.

| Operation | | Notes |
|---|---|---|
| Upload a new asset | ✅ | Asynchronous. The result is polled from `GET /assets/v1/operations/{id}`. rollout implements uploads under `assets`, with `--allow-purchases` and an expected price of zero. Adopt an existing asset with `state bind`; rollout cannot list assets. |
| Upload a new version | ✅ | Content updates are documented for Models and Places. Poll the returned operation; Place publication uses `published=true`. |
| Download | ✅ | `GET /asset-delivery-api/v1/assetId/{assetId}` (EXPERIMENTAL, `legacy-asset:manage`). Documented for all asset types; only a place file was downloaded live. |
| List versions and roll back | ✅ | `.../versions` lists version resource paths; `.../versions:rollback` takes one as `assetVersion`. The document does not say whether rollback republishes a Place revision. |
| Archive and restore | ✅ | `:archive` and `:restore`. Archived assets become unusable or invisible in experiences. |
| Delete | ❌ | Roblox has no delete. Archive it. |
| Check the upload quota | ✅ | `GET /cloud/v2/users/{id}/asset-quotas`; also covers Creator Store distribution. Read-only. |
| Revoke an asset permission | ❌ | The permissions API grants access; no revoke operation is documented. |

| Property | API field | Import | Read | Write | Notes |
|---|---|---|---|---|---|
| Display name | `displayName` | ✅ | ✅ | ✅ | `readMask` narrows the read; rollout omits it to read every field, seen live on 2026-12-01. Writes put metadata in multipart `request`. |
| Description | `description` | ✅ | ✅ | ✅ | `readMask` narrows the read; rollout omits it to read every field, seen live on 2026-12-01. Writes put metadata in multipart `request`. |
| File contents | `fileContent`, read back as `revisionId` | ✅ | ✅ | ✅ (Models and Places on update) | Read is ID only. A content change creates a revision and a metadata change does not (seen live on 2026-12-05). A Model's `.rbxmx` goes as `model/x-rbxm`, and a changed file for an asset that is not a Model is refused by the plan. Download uses asset delivery. A file above 20,000,000 bytes goes in chunks through Roblox's EXPERIMENTAL multipart calls; a content update that way was seen live on 2026-12-06. |
| Asset type | `assetType` | ✅ | ✅ | ✅ (at creation) | Required on create; supported upload types are not established by the enum. No type-change operation is described. |
| Creator | `creationContext.creator` | ✅ | ✅ | ✅ (at creation) | Supply one creator ID on create. No creator-change operation is described. |
| Asset privacy on creation | `creationContext.assetPrivacy` | ❌ | ❌ | ✅ (at creation) | Write-only; applies only to types supporting privacy override. |
| Moderation state | `moderationResult.moderationState` | ✅ | ✅ | ❌ | |
| Archived | `state` | ✅ | ✅ | ✅ | Written with the archive and restore actions. |
| Creator Store listing | `published`, `basePrice` (Store product); `icon`, `previews`, social links (asset) | ✅ | ✅ | ✅ | Store distribution uses `/cloud/v2/creator-store-products`, separate from asset-version publication. On the asset read, `readMask` narrows the fields returned and rollout omits it; social links are update-only. Video-preview schema and PATCH prose disagree. Store distribution was not tried. |
| Permission to use the asset | `subjectType`, `subjectId`, `action` | ❌ | ❌ | ✅ | `PATCH /asset-permissions-api/v1/assets/permissions` grants only; no read or revoke. Check per-asset successes and errors, even on HTTP 200. |
| Named asset aliases (`rbxgameasset://`) | none | ❌ | ❌ | ❌ | No list/create/update/delete or target-ID read contract. Cookie-only `assetdelivery/v1` and `v2/alias/{universeId}/{assetName}` resolve known names, but document no response schema. |

### Localization

Reads use `gameinternationalization/v1/...`; writes and table operations also use `legacy-game-internationalization/v1/...` and `legacy-localization-tables/v1/...` (EXPERIMENTAL). The calls that ask for `universe.localization:read` or `:write` need the cookie: neither scope is in Roblox's catalog of key scopes. Asked for in Mantle #80.

| Property | API field | Import | Read | Write | Notes |
|---|---|---|---|---|---|
| Source language | `languageCode` | 🍪 | 🍪 | 🍪 | Needs the cookie; no key can have the documented localization scopes. Write `languageCode` in the query; changing the source language was not tried. Implemented as `experience.sourceLanguage`; it is excluded from rollout's `languages` and `translations` lists. |
| Supported languages | `languageCode`, `languageCodeType` | 🍪 | 🍪 | 🍪 | Needs the cookie. PATCH adds/removes language-and-type pairs in a root array; returns no IDs. rollout implements `Language` entries under `languages`, with the exact language code as the label. Spanish was added and removed live on 2026-12-01. |
| Translated experience name and description | `name`, `description` per `languageCode` | 🍪 | 🍪 | 🍪 | Needs the cookie. PATCH returns per-language successes/failures; rollout implements `translations`, labelled by language code, and treats `failedOperations` as a failed write. Writing and changing Spanish text, then removing it by blanking both fields, were seen live on 2026-12-01. Roblox drops the blank row, but rollout kept its state binding and offered removal again; `state unbind translations.<code>` settles it. |
| Automatic translation settings | `isAutomaticTranslationEnabled`, `isImageTranslationEnabled`, `isUniverseDisplayInfoAutomaticTranslationEnabled` per language | ✅ | ✅ | ✅ | Per-language writes are JSON booleans. Table settings come from a POST; the document does not say whether it has side effects. |
| Localization table entries | built as `localizationEntries` (see its table above) | ✅ | ✅ (list only) | ✅ (text entries) | Each entry names its table by ID; the experience's automatic table is found with the documented automatic-table call, which makes it when there is none. Roblox answers a standalone table's create with `503 Feature is disabled` (seen live on 2026-12-03). Image entries are read only. |
| Image localization source fields | `sourceAssetId`, `sourceAssetVersion`, `assetType`, `assetClass`, `assetProp` | ✅ | ✅ (list only) | ❌ | The asset-entry list exposes these fields; no matching mutation schema is documented. |
| Translator roles | `id`, `type` (read); `assigneeId`, `assigneeType`, `role`, `revoke` (write) | 🍪 | 🍪 | ✅ | `translationroles/v1`; only the `translator` role is documented. List users, groups or group roles; reads need the cookie and are skipped with `auth: key-only`. Grant/revoke by type and ID was not tried live. |

### Other experience resources

These are not yet broken down by field. Each resource stays in one row; exceptions below it name specific API limits. A list-only read can return properties without a single-resource GET; partial writes cover only the cases in the note.

| Resource | Import | Read | Write | Notes |
|---|---|---|---|---|
| Secret name and domain | ✅ (list only) | ✅ (list only) | ✅ (partial) | `/cloud/v2/universes/{id}/secrets` (BETA). Name is `id`, set only at creation; domain can be updated. rollout creates a secret with its sealed value (built on 2026-12-01; not yet run against Roblox). No single-secret GET; list needs `universe.secret:read`. |
| Secret value | ❌ | ❌ | ✅ | Write-only in the API, so rollout sends it when the secret is created and afterwards only with `--rewrite`; the project names an environment variable, never the value. rollout fetches the universe public key, encrypts with a LibSodium sealed box, base64-encodes and sends `secret` plus `key_id`. The sealed box was opened with LibSodium itself; the call has not yet been run against Roblox. List prose excludes content despite the shared schema. |
| Notification strings | ✅ | ✅ | ✅ | `notifications/v1/developer-configuration` (EXPERIMENTAL). List requires `Count` 1–100, confirmed live; removal is an archive. |
| Configs | ✅ | ✅ | ✅ (partial) | `creator-configs-public-api/v1/configs` (BETA). Stage then publish using `draftHash`; null deletes, overwrite removes omissions. Entry descriptions are readable but have no documented writer. rollout implements `configs`, labelled by repository name, with draft overwrite followed by immediate publish. Updates require entries, rules and rule order together. First publish, an entry change and its removal were seen live on 2026-12-01; no conditional rules returns null, treated as empty rules and order. **Restore is not built**: the project is the config's desired state, so the way back to an earlier revision is to revert `rollout.yml` and apply, which publishes through the guarded overwrite. Roblox's restore stages a revision that no call can read first, clears any pending draft with nothing to make that conditional, and restores the rules, entries and winners the project does not manage. |
| Experiments | ✅ | ✅ | ✅ (partial) | `creator-configs-public-api/v1/experimentation` (EXPERIMENTAL). Poll mutations; PATCH replaces mutable fields. Start/schedule/complete are transitions; completion rolls out a variant, deletion retains a Deleted record. |
| Data store entries | ✅ | ✅ | ✅ | `/cloud/v2/.../data-stores` (STABLE). Lists return keys only; GET returns values. PATCH requires the value and clears omitted users/attributes; use the live etag for conditional writes. State saves ran live on 2026-12-01 for one job at a time, and the lock held when two and three applies were started at once. Roblox keeps about one revision per hour, so data store state history and rollback reach back by the hour. |
| Ordered data store entries | ✅ | ✅ | ✅ | Cloud v2 (STABLE) lists/reads/writes numeric entries within a supplied store and scope. This family has no store/scope enumeration. |
| Memory store items | ✅ (maps) | ✅ (maps) | ✅ (partial) | Sorted/hash maps have CRUD; hash lists return keys only. Queues support add/read/discard, not item updates. Queue reads use an invisibility window; sorted-map/queue TTL is write-only, expiry is readable. |
| Non-mutating queue inventory | ❌ | ❌ | ❌ | No queue inventory or individual-item GET. Queue read uses dequeue scope and an invisibility window. |
| User restrictions (bans) | ✅ | ✅ | ✅ (ban/unban) | `/cloud/v2/.../user-restrictions` (BETA). PATCH sets `active`; no create/delete. Start time and inheritance are read-only; lists include past bans. |
| Matchmaking attributes and scoring configurations | ✅ (attributes: list only) | ✅ (attributes: list only) | ✅ (partial) | `matchmaking-api/v1` (BETA). Attribute names/types are create-only; scoring template is write-only at creation. Configurations also have a single-resource GET; custom signals have separate writes (`customSignals`, a kind of its own since 2026-12-02). A player attribute and scoring configuration were created and removed live on 2026-12-01; their updates replace the whole item, and rollout sends the whole item. A custom signal's weight is set through its configuration's `customSignalWeights`: seen live on 2026-12-02, Roblox ignores the weight in the signal's own create and update, and refuses the signal's update without the configuration's ID in its body. |
| Game events | ✅ | ✅ | ✅ (partial) | `virtual-events/v3` (EXPERIMENTAL). Group host is create-only; display text is read-only. PATCH null/omitted fields stay unchanged; default listing excludes ended events. Deletion is permanent. |
| Analytics alerts and custom dashboards | ✅ (alerts: list only) | ✅ (alerts: list only) | ✅ (partial) | Alerts (EXPERIMENTAL) need PerformanceMonitoringV2 enrolment (403 live); firing status is read-only. Dashboards (BETA) have a single-resource GET; metadata/publish/delete use the live `headEtag`. A dashboard create with a hand-written document was refused on 2026-12-01: `Dashboard validation failed`. It is not verified; a document made in Creator Hub and imported is needed to continue. |
| Log attribute rules | ✅ (list only) | ✅ (list only) | ✅ (partial) | `log-attribute-http-service/v1` (EXPERIMENTAL). List requires one `status`, confirmed live; no single-rule GET. Create returns only `order`; ignore has no documented inverse. |
| Create a log rule and get its ID | ❌ | ❌ | ❌ | Create returns no ID. The list returns IDs, but the document gives no unique match to the newly created rule. |
| Ad campaigns and creatives | ✅ | ✅ | ✅ (partial) | `ads-management/v1` (BETA; some actions EXPERIMENTAL). Targeting and budget type are create-only; creative IDs append. Running budget decreases wait until next midnight in the account time zone; cancellation is permanent. Creative paths use `assetId`, not registration `id`. |
| Remove a creative from a campaign | ❌ | ❌ | ❌ | Campaign creative IDs are append-only; an empty update is a no-op. Ads can be paused, not removed. |
| Plugins as a deploy target | ✅ (known IDs) | ✅ (known IDs) | 🍪 (details/icon) | Public `GET develop/v1/plugins` reads supplied IDs, not owner inventory. Details and icon writes need a cookie; the document does not establish a Plugin inventory filter. |
| Plugin icon | ❌ | ❌ | 🍪 | Plugin details expose no icon identity. The document does not establish equivalence with the Assets API's `icon`. |
| Plugin content | ✅ | ✅ | ❌ | Asset delivery documents downloads; plugin details return `versionId`. Assets content updates are documented only for Models and Places. |

### Not tracked here

Roblox's document also covers accounts, avatars, trades, friends, inventory, groups and more: nearly a thousand distinct operations in all. `rollout api call` can call operations directly from the spec, subject to the credentials each needs, but they are not experience infrastructure, so they are not listed as properties.

## Documentation

- [User guide](docs/guide/README.md): getting started, the project file, authentication, what to do when Roblox changes its API, and state.
- [Editor support](docs/guide/project-file.md#editor-support): a JSON Schema of `rollout.yml` for VS Code (Red Hat's YAML extension), which `rollout init` links on the first line and `rollout schema` writes for a project with patch files.
- [Build plan](docs/README.md): how rollout is designed and built, and [`docs/STATUS.md`](docs/STATUS.md) for where the build stands.
