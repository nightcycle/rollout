# Resources

A resource definition is the hand-written part of rollout. It says which operations read and write a resource, and how each property maps onto their fields. The spec cannot supply this: by path alone, only 136 of 456 distinct writes pair with a read.

Definitions are data files, embedded in the binary and patchable by a project. Everything here is **Proposed** unless marked.

## What a definition looks like

```yaml
resource: badge
parent: experience
identity: /id

list:
  op: GET badges/v1/universes/{universeId}/badges
  items: /data
  paginate: { style: cursor, param: cursor, next: /nextPageCursor }
read:
  op: GET badges/v1/badges/{badgeId}
create:
  op: POST badges/v1/universes/{universeId}/badges
  costs-robux: true
update:
  op: PATCH badges/v1/badges/{badgeId}
delete: none            # Roblox has no delete

properties:
  name:
    read: /name
    write: name
  description:
    read: /description
    write: description
  enabled:
    read: /enabled
    create: isActive    # create and update use different names
    update: enabled
  icon:
    kind: file
    grade: identity
    read: /iconImageId
    write:
      op: POST publish/v1/badges/{badgeId}/icon
      part: files
    import:
      - op: GET apis/asset-delivery-api/v1/assetId/{assetId}
        with: { assetId: /iconImageId }
      - thumbnail: GET thumbnails/v1/badges/icons
        size: 150x150
        lossy: true

create-only:
  expectedCost: computed
  paymentSourceType: from-project
```

The operation IDs above use the service name, so each resolves to the API key transport where one exists.

## Read grades

Every property has one of three grades.

| Grade | What the read returns | How rollout detects a change |
|---|---|---|
| **Full** | The value itself. | Compares the live value with the project's value. No state needed. |
| **Identity** | An ID or version number, not the content. Icons, place files and asset files are like this. | Stores the local file's hash next to the ID in state. A new local hash means upload. A new ID on Roblox means someone changed it elsewhere. |
| **None** | Nothing. Secret values and asset permissions are like this. | It cannot. |

The badge call shows all three in one request: `name` and `description` are full, the icon is identity, and `expectedCost` and `paymentSourceType` are not properties at all.

## The read-before-write rule

Requirement 6 is **Decided**. The reading of it below is **Proposed**.

- A **full** property is seamless. `plan` and `apply` manage it on every run.
- An **identity** property is seamless only while state holds a binding for it. Whether it should count as seamless at all is **Open**; see [11-decisions.md](11-decisions.md).
- A **none** property is never seamless. It is written on create, and after that only when asked, as `rollout apply --rewrite secrets.DISCORD.value` asks for a secret's value to be sent again. A `sealed` property is the one that is written this way (see [13-resource-definitions.md](13-resource-definitions.md)).
- A resource with no read operation cannot be a declarative resource. Its writes are actions, reached through `rollout api` or a dedicated command.
- A property whose live value came back unknown is skipped for that run and reported. If it is marked `money`, the resource fails as well, so the run does not pass over a change that may commit money (`docs/13`, "A guard on spending").

Publishing a place file follows from this. The content cannot be read back, so whether `apply` publishes automatically or `rollout publish` is a separate step is the same open question.

## Cookie requirements

A property needs a cookie when its best read or its best write is cookie-only. The engine computes that from the spec and the overlays, never from a hard-coded list. It feeds three places:

- the 🍪 marks in the README coverage table;
- the plan output, which lists the properties forcing cookie auth;
- `rollout doctor`, which says whether the current project needs a cookie at all.

A project can set `auth: key-only`. Any property that needs a cookie is then an error at plan time, with the property named.

## Import

`rollout import` builds a project from a live experience. It needs a lower bar than `plan` (requirement 8).

For each resource it:

1. Lists the existing items.
2. Reads each one and writes the full-grade properties into `rollout.yml`.
3. Downloads each file property, trying the sources in the definition's `import` list in order.
4. Records the bindings in state: the label it chose, the Roblox ID, and for each file the downloaded file's hash next to the ID it came from.

Three rules keep import safe:

- **Bind the copy to what is live.** Without step 4, the next `apply` would see a "new" local file and upload a thumbnail over the original.
- **Mark lossy files.** When a file came from a thumbnail, import says so in its output and in a comment beside the property. The documented caps are 150×150 for badge and game pass icons, 420×420 for developer product icons, 512×512 for the experience icon and 768×432 for experience thumbnails.
- **Write only `rollout.yml`, as it is written.** A project split into files with `$include` is imported into as it stands: every `$include` is written back as it was, a resource that came from a fragment is left as it is with a note (`places.start comes from maps/forest/map.place.yml; import left it as it is`), and nothing is written into a fragment or copied out of one, since a label is defined in one file. A second environment's differences go into `overrides`, as for any project.

Asset delivery is the better source because it serves the asset itself. It is marked EXPERIMENTAL and has not been tested.

## Things Roblox cannot do

- **No delete.** Game passes, developer products, badges and assets cannot be deleted. Removing one from the project takes it off sale, disables it or archives it, and drops it from state. Mantle renamed them `zzz_DEPRECATED`; whether to do the same is **Open**.
- **No create for experiences or places.** A project adopts them by ID.
- **Purchases.** A create that costs Robux is skipped unless `--allow-purchases` is given, and the plan shows the price first.
- **Spending.** A write that commits real money (an ad campaign's create, its budget, its automatic reload of credit, its schedule, its creatives, a resume) is skipped unless `--allow-spending` is given, and the plan lists every amount under `spends money:`. The two flags are independent.

## Fields rollout does not know yet

A project can use a field Roblox added yesterday without waiting for a release, by adding the property in a patch file under `patches/`:

```yaml
rollout-patch:
  reason: Roblox added a trial length to passes.
resources:
  pass:
    properties:
      trialDays:
        type: integer
        read: main:/trialDays
        write: [create:/trialDays, main:/trialDays]
        undocumented: true
```

The property then behaves like any built-in one: it is read, compared, written and confirmed.

An earlier version of this plan had an `extra` map under each resource, whose fields were merged into the write body unread. That is dropped. A field that is written and never read cannot be compared or confirmed, which breaks the rule that what cannot be read is not written, and a patch already does the job properly. `extra` in a project file is an error that says so.

## Coverage order

The first resources are the ones with STABLE or BETA endpoints and full reads: experience, place, game pass, developer product and badge. The full order is in [10-roadmap.md](10-roadmap.md), and the property list is the coverage table in the root README.
