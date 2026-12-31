# When Roblox changes

Roblox's API changes without notice. A field is renamed, moved, removed, or starts coming back as a different type. rollout is built so that this costs you one property, not the whole run. This page shows what you see when it happens and how to fix it yourself, without waiting for a new release of rollout.

## What rollout does

When a response from Roblox is missing a field rollout expects, or the field has the wrong type:

1. **That one property is skipped.** The plan lists it with a `?` and the reason. Nothing is compared for it.
2. **Nothing is written for it.** The plan holds no change for a property it could not read, and `apply` sends only what the plan shows. A changed API cannot cause a blind overwrite.
3. **A warning is printed** on standard error, naming the resource, the field it looked for, and what it found.
4. **Everything else carries on.** Other properties, other resources and the rest of the plan are still compared. Skips do not fail the plan: it exits 0, or 2 with `--detailed-exitcode` when other changes remain. The one exception is a property that commits money (an ad campaign's budget or status, say) whose live value could not be read: `--detailed-exitcode` exits 2 for it, and `rollout apply` fails that resource, sending nothing for it.

When there are warnings, the plan ends with a hint: `If Roblox renamed a field, rollout patch new writes a patch for it.`

A mistake in your own file is different. A misspelled property or a wrong type in `rollout.yml` is an error that stops the plan, because that is a problem you can fix at once. See [The project file](project-file.md).

## A worked example

Roblox's pass read returns the price at `/priceInformation/defaultPriceInRobux`. Suppose Roblox renames that field to `defaultPrice`. Your project has this:

```yaml
passes:
  vip:
    price: 499
```

### The plan shows the problem

```
rollout plan
```

Standard output:

```
rollout plan: production (universe 5678901234)

~ passes.vip
    ? price: skipped (the live value could not be read)

Plan: no changes. 1 property skipped.
```

Standard error:

```
state: data store `rollout` in universe 1234567890
warning: passes.vip: /priceInformation/defaultPriceInRobux: expected the field to be in the response, found no such field
If Roblox renamed a field, rollout patch new writes a patch for it.
```

The warning gives the field rollout looked for. Nothing else in the plan is affected.

### Find the new name

Look at the live response. This reads from Roblox and changes nothing. The operation and its parameters come from the definition in [`resources/pass.yml`](../../resources/pass.yml):

```
rollout api call "GET apis/game-passes/v1/universes/{universeId}/game-passes/{gamePassId}/creator" -p universeId=5678901234 -p gamePassId=3001002003
```

The JSON that comes back has `"priceInformation": {"defaultPrice": 499}`. Roblox's own change notes, if there are any, are the other place to look.

### Write the patch

A **patch** is a small YAML file in your project's `patches/` folder that corrects how rollout reads or writes a property. Make one with `rollout patch new`:

```
rollout patch new price-renamed --property pass.price --read main:/priceInformation/defaultPrice
```

- `price-renamed` is the patch's name, and becomes `patches/price-renamed.yml`. Use 1 to 64 letters, digits, `-` and `_`.
- `--property` is `<kind>.<property>`. The kind is the resource's own name, `pass`, not the section name `passes`. Use the `kind:` value in its definition under `resources/`, such as `playerAttribute` in `player-attribute.yml`. The error lists the kinds if you get one wrong.
- `--read` is `<source>:<pointer>`. The source is the name of the call in the definition: `main` for a pass (see `read:` in `resources/pass.yml`), or `item` for a value taken from a list. The pointer is the path to the field in the JSON response. If the source name is wrong, the error lists the valid ones.

Output:

```
The spec does not document that field, so the property is marked undocumented.
Wrote patches/price-renamed.yml
Run rollout plan to check it. Once it comes back clean, run this command again with --verified --force to record the date.
```

The first line appears because Roblox's published document does not know the new field yet. rollout marks the property `undocumented` and goes ahead. It does not call Roblox. The file it writes:

```yaml
rollout-patch:
  reason: Read pass.price from main:/priceInformation/defaultPrice.
resources:
  pass:
    properties:
      price:
        read: main:/priceInformation/defaultPrice
        undocumented: true
```

Replace the default `reason` with one that tells the next reader what changed; use `--reason "<text>"` when you run the command. The file has no `verified` line: rollout checks the patched definition against the spec, but makes no request to Roblox. Once `rollout plan` comes back clean with the patch in place, run the same command again with `--verified --force` and rollout adds `verified: <today>`, the date you saw the read work. This records your check; it does not verify a write.

A `--read` replaces the property's whole list of read locations. Give `--read` more than once to keep alternatives, tried in order, until one is present:

```
rollout patch new price-renamed --force --property pass.price --read main:/priceInformation/defaultPrice --read main:/priceInformation/defaultPriceInRobux
```

That is useful while Roblox rolls a change out and some responses still have the old field. `--force` replaces the whole existing patch file of the same name; repeat every option you want to keep.

If the request field was renamed too, add `--write <target>:<pointer>` in the same way. The targets are `create` and the names under `update:` in the definition. Like `--read`, **`--write` replaces the property's whole list of bindings**. Repeat it for every target you want to keep; omitting `--write` leaves the existing writes alone. For example, if both the pass create and update now accept `defaultPrice` instead of `price`:

```
rollout patch new price-renamed --force --property pass.price --read main:/priceInformation/defaultPrice --read main:/priceInformation/defaultPriceInRobux --write create:/defaultPrice --write main:/defaultPrice
rollout patch check
```

This keeps both create and update writes. The new pointers are marked undocumented, as in the read-only example. If a rename leaves a required request field without any writer, `patch new` refuses it with `nothing was written`; fix the spec's `required` list in a spec patch as well. Marking a property undocumented does not waive required fields.

### The plan is clean

```
rollout plan
```

```
rollout plan: production (universe 5678901234)

Plan: no changes.
```

No skip, no warning and no hint. `plan`, `apply`, `import` and `doctor` all read `patches/` in the project folder, so the same fix applies to all of them. A property a patch adds is not in the editor's schema until you run `rollout schema --out rollout.schema.json` again: see [Editor support](project-file.md#editor-support). Commit `patches/` so the people and the CI jobs that share your project get the fix as well.

## A false alarm: the field is missing because it is not set

Some Roblox responses leave a field out when it has no value. rollout cannot tell that from a removed field, so it skips the property and warns, with exactly the output above, even though nothing changed on Roblox's side.

If the property is genuinely unset on Roblox, tell rollout that a missing field means "not set". This is a separate example, using the original price read without the `price-renamed` patch:

```
rollout patch new price-unset --property pass.price --omitted-when-unset
```

```
Wrote patches/price-unset.yml
Run rollout plan to check it. Once it comes back clean, run this command again with --verified --force to record the date.
```

Afterwards, a missing field reads as "no value". The plan then compares it with your file, and shows a change from nothing if you have set a value:

```
~ passes.vip
    price: 499
```

Use `--omitted-when-unset` only when you know Roblox omits the field when it is unset. Otherwise a field that really was removed would be read as "not set", and the plan would offer to write a value over something rollout cannot read. If you are unsure, look at the live response with `rollout api call` first.

You can combine `--omitted-when-unset` with `--read` and `--write` in one patch.

## Checking whether patches are still needed

```
rollout patch check
```

It lists every patch rollout has loaded, built-in and yours, with whether it still does anything. Built-in patches correct read schemas, authentication, required list parameters and required create fields. A patch alone does not verify a write. During the live writes on 2026-12-01, project patches corrected the asset read's `readMask` and the handling of null conditional rules in a config; the built-in definitions then received those fixes. For the first read-only example, an excerpt of the report:

```
public-reads (built-in): active - On 2026-12-01 these six operations, which the document labels cookie-only, answered 200 to requests with no credentials.
price-renamed (project): active - Read pass.price from main:/priceInformation/defaultPrice.
```

A patch that changes nothing is shown as `stale`, and the command exits 1. A patch to Roblox's API document is stale when the document already says what it says. A patch to a definition, like the one above, is stale when the definitions come out the same without it, with every other patch applied. It is then shown as `stale - changes no definition; it can be deleted`. Both project patches from the first live run were reported this way when the fixed steps ran again on 2026-12-01. A patch with both parts is stale only when both are. `rollout doctor` shows the same thing: `Result: ok, with 1 stale overlay`.

`patch check` reads `patches/` in the current folder. To check another project, pass `--project <dir>`, as the other commands do.

## Reporting the change to rollout

A patch in your project fixes your project. The built-in definitions in rollout's own `resources/` folder fix everyone's, and so do the corrections to Roblox's document in the [rbx-web library](https://github.com/nightcycle/rbx-web-cli/tree/main/crates/rbx-web/overlays), which rollout is built on. When you have a working patch, open an issue at <https://github.com/nightcycle/rollout/issues> with:

- the warning line from your plan;
- the contents of your patch file;
- the date you saw the change, and, if you can, a few lines of the live response around the field with any IDs removed. Never include your key or cookie.

With that, the maintainers can fix the built-in definition. When you upgrade to a release that has the fix, delete your patch and run `rollout plan` to check it is clean.

For your own patches to Roblox's API document (rather than to how a property is read), the file format is in [The spec and overlays](../03-spec-and-overlays.md#format).
