# Launch confirmation families

Partly superseded by [ADR 0054](0054-registered-launch-authorizations.md): a launch covered by a registered authorization no longer emits `requiere_confirmacion_lanzamiento`.

## Context

The runtime skill requires explicit user confirmation before every launch of top-tier model families (`claude-fable`, `gpt-astra` and `gemini-carbon`). Selection had no policy rule for those families, so controlled exploration could pick an unevaluated model such as `codex/gpt-6.3-astra` on a routine medium-criticality task even when a demonstrated equivalent was available.

## Decision

Add the optional `familias_confirmacion_lanzamiento` field to `politica.json` as a list of non-empty strings compared against each model's `familia`. Both `crates/orq-engine/defaults/politica.json` and older policies that omit the field default to `["claude-fable", "gpt-astra", "gemini-carbon"]`; an explicit empty list disables the rule.

Exclude models from listed families from controlled exploration. If no other eligible candidate can be explored, selection skips exploration and returns the best equivalent.

Whenever the final chosen model belongs to a listed family—whether selected by quality, conservative tier, retry or `--forzar`, and regardless of prior first-use authorization—emit `requiere_confirmacion_lanzamiento: true` immediately after `autorizacion_pendiente` and append `Confirmación: <proveedor>/<modelo> pertenece a la familia <familia>, que requiere confirmación del usuario en cada lanzamiento.` to `explicacion` before any `Aviso:` line. Omit the key for all other families.

## Consequences

Controlled exploration no longer proposes confirmation-gated families without demonstrated advantage, while keeping the exploration fraction behavior unchanged for non-listed families. Existing data roots inherit the default in memory without rewriting `politica.json`, and selection JSON for non-listed families remains byte-compatible with the Python baseline.
