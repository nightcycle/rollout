# rollout

Infrastructure-as-code for Roblox experiences. You describe an experience in a file, and rollout makes Roblox match it.

rollout is inspired by [Mantle](https://github.com/blake-mealey/mantle), which is no longer maintained.

> **Status: design stage.** There is no code yet. The build plan is in [`docs/`](docs/README.md). Every row in the coverage tables below is a target, not a shipped feature.

## How rollout differs from Mantle

- **The API layer is data, not code.** rollout reads Roblox's published OpenAPI document at run time, so a new or changed endpoint does not need a new release.
- **It is forgiving.** A renamed field or an unexpected value produces a warning, not a crash.
- **Projects can patch it.** A project can ship its own fixes for an endpoint without waiting for an upstream release.
- **State lives in Roblox.** rollout stores its state in a data store inside the experience. No S3 bucket.
- **It reads before it writes.** rollout only manages a property automatically when it can read the live value back.
- **It watches the docs.** A scheduled job compares Roblox's API document with the copy rollout was built against and opens an issue when they differ.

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

### Where these marks come from

- They are derived from Roblox's OpenAPI document at [`Roblox/creator-docs`](https://github.com/Roblox/creator-docs/blob/main/content/en-us/reference/cloud/openapi.json), commit `47ec857d6a` (2026-11-25), as read on 2026-11-30.
- Nothing here has been exercised with credentials yet. Each row is re-checked against live calls as its resource is built; see [`docs/09-verification.md`](docs/09-verification.md).
- The document over-reports cookie requirements. Where an anonymous request succeeded on 2026-11-30, the row is marked ✅ even though the document says cookie. That applies to badge reads, the experience media list, and the icon, thumbnail and developer product thumbnail downloads.
- Many endpoints used here are marked BETA or EXPERIMENTAL by Roblox. Stability is listed per section.

### Experience

Cloud v2: `GET` and `PATCH /cloud/v2/universes/{id}` (STABLE, API key).
Legacy: `GET develop/v1/universes/{id}/configuration` and `PATCH develop/v2/universes/{id}/configuration` (EXPERIMENTAL, cookie).

| Operation | | Notes |
|---|---|---|
| Adopt an existing experience by ID | ✅ | The starting point for every project. |
| Create an experience | ❌ | No published operation. The `Universe` schema refers to a `CreateUniverse` method, but the document does not include it. Mantle used an undocumented cookie endpoint. |
| List the experiences you own | 🍪 | `GET develop/v1/user/universes`. |
| Delete an experience | ❌ | Roblox has no delete. Archive it instead. |
| Archive or unarchive | 🍪 | `isArchived` on the legacy configuration. |
| Activate or deactivate | ✅ | `POST legacy-develop/v1/universes/{id}/activate` and `/deactivate`. |
| Transfer ownership to a group | ✅ | `ownership-transfer/v1` (EXPERIMENTAL). A one-way action, never reconciled. |
| Restart or shut down servers | ✅ | `:restartServers` and `server-management/v1`. Asked for in Mantle #72. |
| Publish a message to live servers | ✅ | `:publishMessage`. |

| Property | API field | Import | Read | Write | Notes |
|---|---|---|---|---|---|
| Name | `displayName` | ✅ | ✅ | ✅ | Read-only on the experience. Written through the start place's name. |
| Description | `description` | ✅ | ✅ | ✅ | Read-only on the experience. Written through the start place's description. |
| Visibility (public or private) | `visibility` | ✅ | ✅ | ✅ | |
| Friends-only access | `isFriendsOnly` | 🍪 | 🍪 | 🍪 | Legacy. |
| Active | `isActive` | ✅ | ✅ | ✅ | Read from `GET develop/v1/universes/{id}`. Written with activate and deactivate. |
| Playable devices | `desktopEnabled`, `mobileEnabled`, `tabletEnabled`, `consoleEnabled`, `vrEnabled` | ✅ | ✅ | ✅ | |
| Voice chat | `voiceChatEnabled` | ✅ | ✅ | ✅ | |
| Private server price | `privateServerPriceRobux` | ✅ | ✅ | ✅ | Unset disables private servers. |
| Private servers allowed | `allowPrivateServers` | 🍪 | 🍪 | 🍪 | Legacy. The price field above covers the same setting with an API key. |
| Social links | `facebookSocialLink`, `twitterSocialLink`, `youtubeSocialLink`, `twitchSocialLink`, `discordSocialLink`, `robloxGroupSocialLink`, `guildedSocialLink` | ✅ | ✅ | ✅ | Each has a `title` and a `uri`. |
| Age rating | `ageRating` | ✅ | ✅ | ❌ | Comes from Roblox's maturity questionnaire. The document does not mark the field read-only, so this needs checking. |
| Owner | `user`, `group` | ✅ | ✅ | ❌ | Changing the owner is the transfer action above. |
| Start place | `rootPlace` | ✅ | ✅ | ❌ | |
| Genre | `genre` | 🍪 | 🍪 | 🍪 | Legacy. |
| Avatar type | `universeAvatarType` | 🍪 | 🍪 | 🍪 | Legacy. |
| Avatar animation type | `universeAnimationType` | 🍪 | 🍪 | 🍪 | Legacy. |
| Avatar collision type | `universeCollisionType` | 🍪 | 🍪 | 🍪 | Legacy. |
| Avatar joint positioning | `universeJointPositioningType` | 🍪 | 🍪 | 🍪 | Legacy. |
| Avatar body and scale type | `universeBodyType`, `universeScaleType` | 🍪 | 🍪 | ❌ | In the read response only. |
| Avatar scale limits | `universeAvatarMinScales`, `universeAvatarMaxScales` | ❌ | ❌ | 🍪 | Not returned by the configuration read, checked live on 2026-12-01. |
| Avatar asset overrides | `universeAvatarAssetOverrides` | ❌ | ❌ | 🍪 | Not returned by the configuration read, checked live on 2026-12-01. |
| Paid access in Robux | `isForSale`, `price` | 🍪 | 🍪 | 🍪 | Legacy. |
| Paid access in real currency | `isForSaleInFiat`, `fiatBasePriceId` | 🍪 | 🍪 | 🍪 | Legacy. |
| Studio access to API services | `isStudioAccessToApisAllowed` (read), `studioAccessToApisAllowed` (write) | 🍪 | 🍪 | 🍪 | The read and write use different field names. |
| Third-party teleports, sales and assets; client teleports | `permissions.*` | ❌ | ❌ | 🍪 | Not returned by the configuration read, checked live on 2026-12-01. |
| Mesh and texture API access | `isMeshTextureApiAccessAllowed` | 🍪 | 🍪 | 🍪 | Legacy. |
| Rewarded on-demand ads | `isRewardedOnDemandAdsAllowed` | 🍪 | 🍪 | 🍪 | Legacy. |
| Promotional text | `promotionalText` | 🍪 | 🍪 | 🍪 | Legacy. |
| Audiences | `audiences` | 🍪 | 🍪 | 🍪 | Legacy. |
| Demo mode | `demoModeEnabled` | 🍪 | 🍪 | 🍪 | Legacy. |
| Region opt-in and opt-out | `optInRegions`, `optOutRegions` | ❌ | ❌ | 🍪 | Not returned by the configuration read, checked live on 2026-12-01. |
| Team Create enabled | `isEnabled` | ✅ | ✅ | ✅ | `legacy-develop/v1/universes/{id}/teamcreate` (EXPERIMENTAL). |
| Collaborators and their permissions | none | ❌ | ❌ | ❌ | Asked for in Mantle #116. The API only says whether the caller can manage or edit. Team Create members can be removed but not added. |
| Playtesters | `playtesters` | 🍪 | 🍪 | 🍪 | Legacy. |
| Start place override | `dataStoreLocation`, `enabled` | 🍪 | 🍪 | 🍪 | `matchmaking-api/v1/.../start-place` (BETA). |
| Camera setting ("Enable Camera") | none | ❌ | ❌ | ❌ | Asked for in Mantle #198. No such field in the document. |
| Subscription products | none | ❌ | ❌ | ❌ | Asked for in Mantle #199. Only one user's subscription status is readable. |

### Icon and thumbnails

`legacy-game-internationalization/v1/game-icon/...` and `/game-thumbnails/...` (EXPERIMENTAL, API key). Downloads come from `thumbnails.roblox.com` with no credentials.

| Property | API field | Import | Read | Write | Notes |
|---|---|---|---|---|---|
| Icon | image file, read back as `imageId` | ✅ | ✅ | ✅ | Read is ID only. Import is a thumbnail of at most 512×512. Set per language. |
| Thumbnail images | image file, read back as `mediaAssetId` | ✅ | ✅ | ✅ | Read is ID only. Import is a thumbnail of at most 768×432. |
| Thumbnail order | `mediaAssetIds` | ✅ | ✅ | ✅ | |
| Thumbnail alt text | `altText` | ✅ | ✅ | ✅ | Asked for in Mantle #167. |
| Video thumbnails | `videoHash`, `videoTitle` | ✅ | ✅ | ❌ | Listed by `games/v2/games/{id}/media`. No operation attaches a video. Asked for in Mantle #217. |
| Homepage thumbnails | image file, read back as `assetId` | ✅ | ✅ | ✅ | `thumbnail-personalization-api/v1` (EXPERIMENTAL). Read is ID only. Import is untested. |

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
| Roll back to an earlier version | ❌ | No published operation. Publish the older file again. |
| Run a Luau script against a place | ✅ | `luau-execution-session-tasks` (BETA). |

| Property | API field | Import | Read | Write | Notes |
|---|---|---|---|---|---|
| Name | `displayName` | ✅ | ✅ | ✅ | The start place's name is the experience's name. |
| Description | `description` | ✅ | ✅ | ✅ | |
| Maximum players | `serverSize` | ✅ | ✅ | ✅ | |
| Server fill | `socialSlotType`, `customSocialSlotsCount` | 🍪 | 🍪 | 🍪 | Legacy. |
| Allow copying | `allowCopying` | 🍪 | 🍪 | 🍪 | Legacy. |
| Gear settings | `allowedGearTypes`, `isAllGenresAllowed` | 🍪 | 🍪 | 🍪 | Legacy. |
| Place file contents | `.rbxl` or `.rbxlx` file, read back as a version number | ✅ | ✅ | ✅ | Read is ID only. Import uses asset delivery, which returned a download location for a place on 2026-12-01. Whether the bytes match what was published is untested. |
| Version history | `version`, `isPublished`, `createdBy`, `createdTime` | ✅ | ✅ | ❌ | `place-version-history-api/v1` (EXPERIMENTAL). |
| Instances in the data model | `engineInstance` | ✅ | ✅ | ✅ | `.../instances/{id}` (BETA). Not planned as a declarative resource. |
| Matchmaking scoring configuration | `scoringConfigurationId` | ✅ | ✅ | ✅ | `matchmaking-api/v1` (BETA). |
| Direct-join permission per place | none | ❌ | ❌ | ❌ | Asked for in Mantle #225. |
| Place template | `templatePlace` | ❌ | ❌ | ❌ | Asked for in Mantle #164. The field only applies when a place is created, and creation is not published. |

### Game passes

`POST` and `PATCH /game-passes/v1/universes/{id}/game-passes`, read with `GET .../game-passes/{passId}/creator` (BETA, API key).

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
| Translated name, description and icon | per `languageCode` | ✅ | ✅ | ✅ | `legacy-game-internationalization/v1/game-passes/...` (EXPERIMENTAL). |

### Developer products

`POST` and `PATCH /developer-products/v2/universes/{id}/developer-products`, read with `GET .../developer-products/{productId}/creator` (BETA, API key).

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
| Translated name, description and icon | per `languageCode` | ✅ | ✅ | ✅ | `legacy-game-internationalization/v1/developer-products/...` (EXPERIMENTAL). |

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
| Enabled | `isActive` (create), `enabled` (update and read) | ✅ | ✅ | ✅ | Create uses a different field name. |
| Icon | `files`, read back as `iconImageId` | ✅ | ✅ | ✅ | Read is ID only. Import is a thumbnail; 150×150 is documented, and 420×420 was served on request. Written with `POST legacy-publish/v1/badges/{badgeId}/icon`. |
| Translated name, description and icon | per `languageCode` | ✅ | ✅ | ✅ | `legacy-game-internationalization/v1/badges/...` (EXPERIMENTAL). |

### Assets

`POST /assets/v1/assets`, `PATCH` and `GET /assets/v1/assets/{assetId}` (BETA, API key). The document's asset type list includes images, audio, models, meshes, animations and video. Which of those the upload accepts has not been checked yet.

| Operation | | Notes |
|---|---|---|
| Upload a new asset | ✅ | Asynchronous. The result is polled from `GET /assets/v1/operations/{id}`. |
| Upload a new version | ✅ | |
| Download | ✅ | `GET /asset-delivery-api/v1/assetId/{assetId}` (EXPERIMENTAL). Untested. |
| List versions and roll back | ✅ | `.../versions` and `.../versions:rollback`. |
| Archive and restore | ✅ | `:archive` and `:restore`. |
| Delete | ❌ | Roblox has no delete. Archive it. |
| Check the upload quota | ✅ | `GET /cloud/v2/users/{id}/asset-quotas`. |

| Property | API field | Import | Read | Write | Notes |
|---|---|---|---|---|---|
| Display name | `displayName` | ✅ | ✅ | ✅ | |
| Description | `description` | ✅ | ✅ | ✅ | |
| File contents | `fileContent`, read back as `revisionId` | ✅ | ✅ | ✅ | Read is ID only. |
| Asset type | `assetType` | ✅ | ✅ | ❌ | Chosen at creation and fixed afterwards. |
| Creator | `creationContext.creator` | ✅ | ✅ | ❌ | Chosen at creation and fixed afterwards. |
| Moderation state | `moderationResult.moderationState` | ✅ | ✅ | ❌ | |
| Archived | `state` | ✅ | ✅ | ✅ | Written with the archive and restore actions. |
| Creator Store listing | `published`, `icon`, `previews`, social link fields | ✅ | ✅ | ✅ | Social links can only be added on update, not on create. |
| Permission to use the asset | `subjectType`, `subjectId`, `action` | ❌ | ❌ | ✅ | `PATCH /asset-permissions-api/v1/assets/permissions` (BETA). There is no read operation. |
| Named asset aliases (`rbxgameasset://`) | none | ❌ | ❌ | ❌ | Not in the document. Mantle used an undocumented cookie endpoint. |

### Localization

`legacy-game-internationalization/v1/...` and `legacy-localization-tables/v1/...` (EXPERIMENTAL, API key). Asked for in Mantle #80.

| Property | API field | Import | Read | Write | Notes |
|---|---|---|---|---|---|
| Source language | `languageCode` | ✅ | ✅ | ✅ | |
| Supported languages | `languageCode`, `languageCodeType` | ✅ | ✅ | ✅ | |
| Translated experience name and description | `name`, `description` per `languageCode` | ✅ | ✅ | ✅ | |
| Automatic translation settings | per `languageCode` | ✅ | ✅ | ✅ | |
| Localization table entries | not yet broken down by field | ✅ | ✅ | ✅ | |
| Translator roles | `role`, assignees | ✅ | ✅ | ✅ | `translationroles/v1`. |

### Other experience resources

These are not yet broken down by field. Each row is the whole resource.

| Resource | Import | Read | Write | Notes |
|---|---|---|---|---|
| Secret name and domain | ✅ | ✅ | ✅ | `/cloud/v2/universes/{id}/secrets` (BETA). |
| Secret value | ❌ | ❌ | ✅ | Roblox never returns secret content. |
| Notification strings | ✅ | ✅ | ✅ | `notifications/v1/developer-configuration` (EXPERIMENTAL). Removal is an archive. |
| Configs | ✅ | ✅ | ✅ | `creator-configs-public-api/v1/configs` (BETA). Written as a draft, then published. |
| Experiments | ✅ | ✅ | ✅ | `creator-configs-public-api/v1/experimentation`. |
| Data store entries | ✅ | ✅ | ✅ | `/cloud/v2/.../data-stores` (STABLE). Seeding was asked for in Mantle #95. |
| Ordered data store entries | ✅ | ✅ | ✅ | |
| Memory store items | ✅ | ✅ | ✅ | Sorted maps, hash maps and queues. |
| User restrictions (bans) | ✅ | ✅ | ✅ | `/cloud/v2/.../user-restrictions` (BETA). |
| Matchmaking attributes and scoring configurations | ✅ | ✅ | ✅ | `matchmaking-api/v1` (BETA). |
| Game events | ✅ | ✅ | ✅ | `virtual-events/v3` (EXPERIMENTAL). |
| Analytics alerts and custom dashboards | ✅ | ✅ | ✅ | |
| Log attribute rules | ✅ | ✅ | ✅ | `log-attribute-http-service/v1`. |
| Ad campaigns and creatives | ✅ | ✅ | ✅ | `ads-management/v1`. Asked about in Mantle #65. |
| Plugins as a deploy target | ✅ | ✅ | 🍪 | Asked for in Mantle #85. Details are public; updating details and the icon needs a cookie. Uploading plugin content through the Assets API is untested. |

### Not tracked here

Roblox's document also covers accounts, avatars, trades, friends, inventory, groups and more: 958 distinct operations in all. rollout will be able to call every one of them directly, but they are not experience infrastructure, so they are not listed as properties.

## Documentation

The build plan is in [`docs/`](docs/README.md).
