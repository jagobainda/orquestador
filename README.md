<div align="center">

<img src="src-tauri/icons/icon.png" alt="Orquestador Desktop" width="64" height="64">

# Orquestador Desktop

One Claude Code session leading a team of Claude, Codex, Antigravity and Kimi agents.

</div>

<p align="center">
  <img src="docs/images/agent-map.png" alt="Agent map in VS Code with 51 subagents auditing four projects at once" width="720">
</p>

Describe a task once with `/orquestador` in Claude Code. The orchestrator plans
the work, splits it into independent tracks and hands each one to the model most
likely to get it right. The tracks run in parallel, and then the orchestrator
integrates, reviews and tests the result before handing it back to you.

## What it does

- **Picks the right model for each task.** It learns from past results which
  model works best for each kind of work, and checks your remaining quota before
  every launch.
- **Uses all your subscriptions.** Workers run on Claude, Codex, Antigravity or
  Kimi. Codex, Antigravity and Kimi workers appear in Claude Code's Agent map
  like any other subagent, with their live progress and final report, and spend
  no Claude tokens.
- **Checks the work.** Another model reviews every change, and tests and builds
  run before anything is accepted.
- **Keeps you in control.** It asks before using a top-tier model or trying a
  model for the first time.

<p align="center">
  <img src="docs/images/providers.png" alt="Providers page with the status and remaining quota of each provider">
</p>

The desktop app shows every provider, lets you turn each one on or off and
shows how much quota it has left.

## Get started

Orquestador Desktop runs on Windows 10 and 11. Download the latest setup from
[Releases](https://github.com/jagobainda/orquestador/releases/latest) and follow
the [installation guide](INSTALL.md).

To build it yourself or contribute, see [CONTRIBUTING.md](CONTRIBUTING.md).
