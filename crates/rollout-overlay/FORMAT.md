# Overlay format and application

Each YAML file must contain a `rollout-patch` mapping with a non-empty string
`reason`. Its optional `verified` and `issue` fields are strings. An unquoted date
such as `verified: 2026-12-01` is accepted. Unknown header or top-level keys are
errors. The old `rollout-patch.target` field is not supported.

At least one of `operations`, `spec`, or `resources` must be present; they may
appear together. Empty mappings are allowed. `operations` and `resources` are
mappings with non-empty string keys. Each patch value is JSON-compatible YAML
and follows `rollout_spec::merge_patch` (RFC 7386): object members merge, null
members remove keys, and arrays replace arrays.

```yaml
rollout-patch:
  reason: Correct the authentication and resource read binding.
  verified: 2026-12-01
operations:
  "GET badges/v1/badges/{badgeId} @ badges.roblox.com":
    security: []
spec:
  components:
    schemas:
      Example: {type: object}
resources:
  badge:
    properties:
      enabled: {read: "main:/isEnabled"}
```

Operation selectors use `Spec::operation`, including case-insensitive IDs and
Roblox's `operationId` aliases. An optional ` @ host` suffix matches the entire
host in the transport base URL, case-insensitively, excluding ports and paths.
Without it, all transports are patched. Unknown operations and hosts are errors.

Within one file, selectors resolve against the incoming operation index and
their merge patches run in YAML mapping order. The raw `spec` patch then applies
to the whole document. An operation added by the raw patch can be selected by a
subsequent overlay. Every transport of a newly added logical operation must
carry `x-rollout-source: undocumented` on its operation object. The index is
rebuilt and checked before committing the overlay. Failure leaves the spec at
the state produced by the preceding successful overlay.

Built-in files are embedded through the explicit `BUILTIN` list in `src/lib.rs`.
They load in file-name order, then project `.yml` and `.yaml` files directly in
the supplied directory load in file-name order. Missing directories are empty.
Names omit the extension; errors retain the full file name and project path.
Resource patches are retained for the definition loader, without application.

`Applied.changed` always describes actual spec-document changes. Each overlay,
including a resources-only overlay, gets an `Applied` record. The extra
`Applied.touches_spec` flag distinguishes resources-only records, which have
`changed: false` but are **not stale**. Consumers must use `Applied::is_stale()`:
`touches_spec && !changed`. Resource patch staleness cannot be evaluated without
resource definitions. A mixed overlay is checked for spec staleness only.

`added_operations` lists new canonical IDs; `changed_operations` lists changed
or removed canonical IDs, excluding newly added ones. Comparison includes raw
operation objects, so edits to response schemas and other unindexed metadata
are recorded too. Both lists are sorted.

The binary loads the project's `patches` folder before running its commands
(the current directory's, unless `--project` says otherwise). `patch check`
lists origin, active/stale status and reason, returning 1 if any overlay is
stale. An overlay is stale when its spec part no longer changes the spec and
its `resources` part no longer changes any definition, with every other
overlay applied.
`api describe` prints overlay provenance and the undocumented marker when
applicable; its JSON form includes `patched_by` and `undocumented` fields.
