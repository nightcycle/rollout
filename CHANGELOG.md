# Changelog

## 0.1.0 (2026-12-02)

The first release. rollout is early: read the status note at the top of the [README](README.md) before you point it at an experience that matters.

Install it with [Rokit](https://github.com/rojo-rbx/rokit), in a project that has a `rokit.toml`:

```
rokit add nightcycle/rollout
```

Builds are for Windows (x64), macOS (Intel and Apple silicon) and Linux (x64 and Arm64). `SHA256SUMS` lists the SHA-256 of each download.

### What it does

- You describe an experience in `rollout.yml`. `rollout plan` shows how Roblox differs from it and changes nothing; `rollout apply` shows the plan, asks, and makes Roblox match. `rollout import` writes a project, and its state, from an experience that already exists.
- 32 kinds of resource and 264 properties: the experience and its places, passes, products, badges, notification strings, events, matchmaking, analytics alerts, assets, configs, localization, plugins, thumbnails, ads and Creator Store products. The [coverage table](README.md#what-rollout-implements-today) says, for each property, whether rollout can import, read and write it, whether that needs a `.ROBLOSECURITY` cookie (🍪), and how far it has been proven. 69 properties have made a full round trip against Roblox (`verified`).
- State, the record of which Roblox ID each label stands for, is kept in a data store inside the experience by default, under a lock, so CI needs no bucket. `state: local` keeps it in the project folder. `rollout state` shows, binds, moves, rolls back and unlocks it, and `rollout outputs` gives the IDs to game code, as JSON, YAML or a Luau module.
- Roblox's API document is read at run time. A field Roblox renames or removes is skipped with a warning, not a crash, and a project can patch an endpoint itself (`rollout patch new`) without waiting for a release.
- A property is written only if rollout can read it back, and every write is read again and confirmed.
- Anything that can spend Robux or ad credit is held unless `rollout apply` is given the flag that allows it: `--allow-purchases`, `--allow-spending`. Place files are published only with `--publish`.
- `rollout doctor` lists the API key scopes a project needs and checks the credentials; `rollout check` compares the definitions with what Roblox returns, sending GET requests only.

### Known limits

- **Run one rollout job at a time for each environment.** Fifteen independent reviews of the write engine have found faults, and each was fixed in the rounds that followed. From the eighth on, they judged `plan` and `apply` fit to run unattended only with state in a data store and one job at a time; `rollout import` is for a person to run. [Verification](docs/09-verification.md) gives each judgement and its conditions.
- Roblox refuses three writes through its documented calls: the experience's icon, and the order, captions and deletion of its thumbnails in the experience's own language.
- Some writes are **in doubt**: the coverage table marks each one and says why, and `rollout plan` says so under any change that would make one.
- Not written to Roblox yet: ad campaigns and creatives (no ad account), translator groups and roles and group events (no group), analytics alerts and log rules (the test experience is not enrolled), homepage thumbnails and personalizations (read only), dashboards and Creator Store products. The coverage table gives each property's proof.
- Removals run parents first, so removing a scoring configuration with its signals, or a player attribute with the signals that use it, can take a second `rollout apply`.
- A project that bound custom signals before this release must bind them again; see the guide's matchmaking section.

Start with the [user guide](docs/guide/README.md).
