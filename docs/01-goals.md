# Goals

rollout is infrastructure-as-code for Roblox experiences. It follows [Mantle](https://github.com/blake-mealey/mantle), which is no longer maintained, and exists to fix the specific ways Mantle failed.

## Requirements

All eight are **Decided**.

1. **A forgiving translation layer.** Mantle's API bindings broke whenever Roblox changed a response's formatting. A changed field must degrade one property, not the whole run.
2. **Patching within projects.** When Roblox changes something, a project must be able to fix it locally without waiting for a rollout release.
3. **State in a Roblox data store.** No third-party storage. Mantle needed S3 or R2 for shared state.
4. **Full coverage** of the APIs at <https://create.roblox.com/docs/cloud>. Mantle could not keep up with new ones.
5. **A spec watcher.** When Roblox's API documentation changes, an issue is opened describing the desync.
6. **Read before write.** "If we can't read it seamlessly, we don't write it seamlessly."
7. **Cookies are allowed but labelled.** Anything that needs a `.ROBLOSECURITY` cookie is clearly marked in the documentation.
8. **Lossy reads are acceptable for import.** Populating a new project does not need a byte-perfect copy.

## Principles

These follow from the requirements. They are the tests to apply to any design choice.

- **The API is data.** Endpoints, fields and auth requirements come from Roblox's document and from patch files, never from hand-written Rust types. This serves requirements 1, 2 and 4.
- **Degrade, don't fail.** An unexpected response produces a warning and an "unknown" value for the affected property. Only a failed write stops a run.
- **No silent writes.** rollout changes a property automatically only when it can tell what the live value is. Everything else needs an explicit command.
- **Roblox is the source of truth.** rollout reads live values on every run. Its own state holds only what Roblox cannot tell it.
- **Say what needs a cookie.** The plan output and the documentation both name the properties that force cookie auth.
- **Say what is untested.** Coverage marks record whether they come from the document, from an anonymous probe, or from a real round trip.

## Non-goals

All **Proposed**.

- rollout does not build place files. Rojo or Studio does that.
- rollout does not manage accounts, avatars, trades or friends. Those operations can be called directly, but they are not experience infrastructure.
- rollout does not create experiences or places, because Roblox publishes no operation for it. See [11-decisions.md](11-decisions.md).

## Terms

| Term | Meaning |
|---|---|
| Experience | A Roblox game. The API calls it a universe. |
| Spec | Roblox's OpenAPI document, `openapi.json` in `Roblox/creator-docs`. |
| Operation | One method on one path in the spec, such as `GET /cloud/v2/universes/{id}`. |
| Resource | A thing rollout manages: an experience, a place, a game pass, a badge. |
| Property | One configurable value on a resource, such as a badge's name. |
| Resource definition | A data file that says which operations read and write a resource, and how its properties map to their fields. |
| Binding | The link between one property and one field of one operation. |
| Overlay | A patch file that changes the spec or a resource definition. |
| Read grade | How well a property can be read back: full, identity, or none. See [05-resources.md](05-resources.md). |
| Seamless | Managed automatically on every run, with no extra command. |
| State | What rollout stores between runs. See [06-state.md](06-state.md). |
