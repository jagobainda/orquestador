# Medium criticality exploration

Partly superseded by [ADR 0051](0051-retire-python-prototype.md): there is no Python reference or parity suite.

## Context

Selection ranks by demonstrated quality and uses quota only to break ties between equivalent candidates. Exploration was limited to low criticality tasks, which orchestrators rarely declare. A model with a long history therefore stayed the only demonstrated candidate and won every medium and high task, while models with spare subscription quota never collected evidence. In practice Claude Opus took almost every task with its weekly quota at 31 % while Codex and Antigravity sat mostly unused.

## Decision

The default policy lists `baja` and `media` in `exploracion.criticidades`. The engine already accepted `media`; validation still rejects `alta` and `critica`.

## Consequences

Verifiable and reversible medium tasks may go to the least evidenced premium candidate with normal quota, within `fraccion_max` per run, so the first selections of a run never explore. High and critical tasks keep choosing by demonstrated quality. Existing data roots keep their own `politica.json` until the user edits it. The Python reference keeps its own default, which the parity suite does not compare.
