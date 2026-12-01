# Who builds it

rollout is built by coding agents working in turn. This file says which agent does what and how work passes between them.

## Decided

- Claude's share of the build runs on **Claude Opus 5.5**.
- **Codex** (OpenAI) and **Antigravity** (Google, the `agy` command) join partway through.
- Claude may query both of them from the terminal when it has a question.

## The agents

Checked on the project owner's machine on 2026-11-30.

| Agent | Command | Version | One-shot question |
|---|---|---|---|
| Claude Code | `claude` | | |
| Codex | `codex` | codex-cli 0.172.0 | `codex exec -s read-only "<question>"` |
| Antigravity | `agy` | 1.5.20 | `agy --mode plan -p "<question>"` |

Antigravity's model list also includes Claude Opus 5.5 and Claude Sonnet 5.5, alongside Google's own models.

## Shared instructions

All three read the same rules.

- `AGENTS.md` at the repository root holds them. Codex and Antigravity read that file by convention.
- `CLAUDE.md` contains one line that imports `AGENTS.md`, so Claude Code gets the same text.
- Keep `AGENTS.md` under 12,000 characters. A third-party guide reports that as Antigravity's limit per rules file; it has not been confirmed.

This was tested on 2026-12-01: asked with the one-shot commands above, Codex and Antigravity each listed all seven rules and named `AGENTS.md` as the source.

No agent can see another's private memory or history. Anything worth keeping goes in `docs/`.

## Who does what

**Decided 2026-12-01:** a director model. One Claude session directs; the others implement.

| Role | Agent | Does |
|---|---|---|
| Director | Claude (Opus) | Designs each crate's public interface, writes the task briefs, reviews every result, runs the full test suite, keeps the docs true, and runs live checks. Writes code itself only where the design is the work. |
| Implementer | Claude Sonnet, as a subagent of the director | About half of the implementation. |
| Implementer | Codex and Antigravity, driven from the director's terminal | The other half. |

How a piece of work flows:

1. The director writes a brief: the boundary (which directory), the public interface, the behaviour, the tests required, and facts to assert.
2. One implementer builds it, with unit tests, inside that directory only.
3. The director checks that nothing outside the boundary changed, then runs format, lint and tests for the whole workspace, and reads the code.
4. The director records the result in `docs/STATUS.md`.

## Working rules

1. **One writer per directory.** Each brief names one crate or one resource definition. Two agents never work in the same one at once.
2. **Separate build directories.** Each implementer builds into its own `target/w-<name>` so parallel builds do not block each other.
3. **CI is the referee.** The lint rules and tests apply to every agent's work. A change that fails them is not done, whoever wrote it.
   The director runs the **whole workspace's** tests before committing anything, not only the changed crate's. The engine and the binary test against the built-in definitions, so a change under `resources/` can break tests in crates it never touched.
4. **Unit tests come with the work.** A brief lists the tests required, and the director rejects work that lacks them.
5. **Only the director touches credentials.** Implementers never read `.env` and never call Roblox. The director runs live checks, and asks the project owner before calling anything that changes an experience.
6. **Cross-review.** Work by one tool is reviewed by the director, and for larger pieces by a second tool. `codex review` does this non-interactively.

## Asking another agent

Claude can put a question to either tool with the one-shot commands above. Both forms are read-only.

Use it for:

- a second opinion on a design choice before committing to it;
- a review of a finished change;
- checking how that tool will read `AGENTS.md` or a task description before handing work over.

Do not use it for facts about Roblox's API. The pinned spec and a live probe are the sources for those; another model's recollection is not.

Each query spends that tool's quota, so ask when the answer changes what happens next.

## Checking what each tool has left

Neither tool states its allowance in tokens; both report a percentage of a window.

| Tool | How to check | What it reports |
|---|---|---|
| Antigravity | `agy -p "/usage"` and `agy -p "/credits"` | Weekly and five-hour percentages remaining, separately for Gemini models and for Claude and GPT models, plus purchased credits. Costs no quota. |
| Codex | `/status` inside an interactive session. | Percentage of the weekly window used, the reset time and the plan type. |

Codex has no one-shot usage command. Each session log under `~/.codex/sessions/` records the same snapshot in a `rate_limits` field, so the newest log shows the figure as of the last query.

In `agy -p`, only real built-in commands are free. An unknown one, such as `/status`, is run as an ordinary prompt and spends quota.

## Cost

At Anthropic's API list prices on 2026-11-30, the whole build on Claude Opus 5.5 alone was estimated at about $450, with a range of $200 to $900. Under the director model the Claude side was estimated at about $180. These figures rest on a token estimate that has not been tested against a real milestone; revise them after M1.

The project owner is on a Claude plan, so Claude's share is not billed per token. It draws on the plan's weekly allowance, as long as usage credits stay off. Codex and Antigravity draw on their own plans' allowances.
