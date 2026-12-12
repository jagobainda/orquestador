# Native subagent task ID

Superseded by [ADR 0038](0038-providers-only-interface.md).

## Context

Native Claude subagents launched with `Agent` and `subagent_type: "general-purpose"` showed no role, because the server only maps `Explore` and the legacy Spanish roles. The plan assigns each task a phase, but the `Agent` call carries no task ID. Assuming implementation for every `general-purpose` agent is wrong for reviews, and matching by launch order against history assignments breaks with parallel launches.

## Decision

The orchestrator skill requires every native `Agent` `description` to start with the plan task ID in brackets, such as `[P1-desktop-sesiones] Implementa…`. The host extracts that ID and the viewer resolves it against the run's `plan.json`, deriving role from phase, phase and assigned files, as it does for `orq lanzar` records. Without an ID, or with an ID missing from the plan, the `subagent_type` mapping still applies.

## Consequences

Role, phase and files of native subagents follow the validated plan and update when it changes. Sessions running an older skill keep the previous behavior. The ID is bounded and matched exactly, so the description never addresses files.
