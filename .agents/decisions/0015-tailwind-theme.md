# Tailwind theme

Partly superseded by [ADR 0038](0038-providers-only-interface.md): the typography plugin and its token bridge no longer exist.

## Context

The app has a single warm neumorphic visual system in web and desktop. Main transcript text and controls need separate contrast checks.

## Decision

Use Tailwind CSS 4 and its official Vite plugin. Keep semantic values in a single @theme in web/src/styles/theme.css. Use utilities and the typography plugin. Add custom CSS only for the typography token bridge, the `prefers-contrast: more` shade override and the validated runtime provider marker.

## Consequences

Terracotta is a supplemental status color, with a darker token for text. High-contrast surfaces and focus use the same tokens. Phase 6 checks the single owner, contrast and screenshots.
