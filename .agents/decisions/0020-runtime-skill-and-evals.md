# Runtime skill and evaluation fixtures

Partly superseded by [ADR 0051](0051-retire-python-prototype.md): there is no `orq.py` left to replace in `evals/`.

## Context

The runtime skill must contain only Markdown. The installed skill clones also hold `evals/`, which includes YAML cases, is not runtime content and must be preserved.

## Decision

The repository has only `skill/orquestador/`, strictly Markdown. It does not copy `evals/`. In both installed clones `evals/` stays intact. The skill worker delivers in its report the exact list of references to `orq.py` or Python inside `evals/`, read from the installed clones, each with its replacement. The final step of phase 7 applies that list after the user confirms the cutover.

## Consequences

The repository passes the Markdown-only gate without a second skill tree. The eval corpus never leaves the clones, and its only change is the reviewed command reference update during the confirmed cutover.
