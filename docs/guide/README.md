# rollout user guide

rollout is infrastructure-as-code for Roblox experiences. You describe an experience in a file called `rollout.yml`, `rollout plan` shows how Roblox differs from that file, and `rollout apply` changes Roblox to match. When Roblox changes an API field, rollout skips the affected property with a warning and carries on, and you can fix it with a small patch file in your project.

## What you need

- A Roblox experience that you can manage. rollout does not create experiences.
- An Open Cloud API key for that experience. Most properties work with the key alone.
- Optionally, the `.ROBLOSECURITY` cookie of your account. A few properties (marked 🍪 in the [coverage tables](../../README.md#what-rollout-implements-today)) cannot be read or written with a key. Prefer the key wherever it works; see [authentication](authentication.md).
- A Rust toolchain, version 1.90 or later. There are no release downloads yet, so you build rollout from source.

## Pages

| Page | What it covers |
|---|---|
| [Getting started](getting-started.md) | Build rollout, set credentials, import an experience, read a plan, change a value, apply it. |
| [Moving from Mantle](migrating-from-mantle.md) | Import a deployed Mantle experience, compare every configuration field, and account for differences in environments, state and commands. |
| [The project file](project-file.md) | Everything `rollout.yml` accepts: environments, overrides, sections, labels, files, and what removing something does. |
| [Resource reference](reference.md) | Every built-in kind, its properties, types, allowed values, defaults, cookie requirements and lifecycle, with generated YAML examples. |
| [Authentication](authentication.md) | The API key and the cookie: which is used when, `auth: key-only`, and keeping both out of your repository. |
| [When Roblox changes](when-roblox-changes.md) | What rollout does when a field is renamed or removed, and how to fix it with `rollout patch new`. |
| [State](state.md) | Which Roblox ID each label stands for, `rollout state`, `rollout outputs` for game scripts, and recovering lost state. |
| [Continuous deployment](continuous-deployment.md) | Run plans, deploys and nightly checks from CI, share state between runs, and recover an interrupted deploy. |

The continuous deployment page includes a GitHub Actions example and explains the limits of the data store state backend.

## What has been tested

`rollout import` and `rollout plan` have read a real experience and place from Roblox. No write has run against Roblox yet, so `rollout apply` is untested against the real service. The [getting started](getting-started.md) page repeats this where you reach `apply`.
