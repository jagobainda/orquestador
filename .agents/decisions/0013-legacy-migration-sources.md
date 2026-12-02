# Legacy migration sources

## Context

The two installed skill clones carry old SQLite copies. The real legacy engine reads a different file.

## Decision

Read configuration from --desde and compare both installed copies as normalized JSON when available. Choose the active legacy history via --historico, ORQUESTADOR_HISTORICO or %LOCALAPPDATA%\\orquestador\\historico.sqlite3. Stage a writable snapshot without modifying the source. Apply schema migrations, compare logical data for idempotence and require --sobrescribir with backup on differing existing data.

## Consequences

Clone JSON disagreement, a busy legacy source and unsupported schema fail before replacement. Old skill history copies are reported as ignored. The final live migration and skill swap remain under user confirmation.
