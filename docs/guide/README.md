# rollout user guide

rollout is infrastructure-as-code for Roblox experiences. You describe an experience in a file called `rollout.yml`, `rollout plan` shows how Roblox differs from that file, and `rollout apply` changes Roblox to match. When Roblox changes an API field, rollout skips the affected property with a warning and carries on, and you can fix it with a small patch file in your project.

## What you need

- A Roblox experience that you can manage. rollout does not create experiences.
- An Open Cloud API key for that experience. Most properties work with the key alone.
- Optionally, the `.ROBLOSECURITY` cookie of your account. A few properties (marked 🍪 in the [coverage tables](../../README.md#what-rollout-implements-today)) cannot be read or written with a key. Prefer the key wherever it works; see [authentication](authentication.md).
- [Rokit](https://github.com/rojo-rbx/rokit) to install rollout, or a Rust toolchain (1.90 or later) to build it from source.

## Pages

| Page | What it covers |
|---|---|
| [Getting started](getting-started.md) | Install rollout, set credentials, import an experience, read a plan, change a value, apply it. |
| [Moving from Mantle](migrating-from-mantle.md) | Import a deployed Mantle experience, compare every configuration field, and account for differences in environments, state and commands. |
| [The project file](project-file.md) | Everything `rollout.yml` accepts: environments, overrides, sections, labels, files, splitting the project into several files with `$include`, what removing something does, and editor support (a JSON Schema for VS Code). |
| [Resource reference](reference.md) | Every built-in kind, its properties, types, allowed values, defaults, cookie requirements and lifecycle, with generated YAML examples. |
| [Authentication](authentication.md) | The API key and the cookie: which is used when, `auth: key-only`, and keeping both out of your repository. |
| [When Roblox changes](when-roblox-changes.md) | What rollout does when a field is renamed or removed, and how to fix it with `rollout patch new`. |
| [State](state.md) | Which Roblox ID each label stands for, `rollout state`, `rollout outputs` for game scripts, and recovering lost state. |
| [Continuous deployment](continuous-deployment.md) | Run plans, deploys and nightly checks from CI, share state between runs, and recover an interrupted deploy. |

The continuous deployment page includes a GitHub Actions example and explains the limits of the data store state backend.

## What has been tested

The first live writes ran under supervision in one sandbox experience on 2026-12-01. The [coverage table](../../README.md#what-rollout-implements-today) marks the properties that completed a write/read-back round trip as `verified`; the rest remain `documented` or `probed`. State in a data store ran with one job at a time. Two and three applies started at the same moment were also tried: one applied each time and the others were refused before sending anything. The [verification report](../09-verification.md#first-live-writes-on-2026-12-01) records what passed, what Roblox refused and what remains untried. The [getting started](getting-started.md) page repeats these limits where you reach `apply`.
