# Hosted worker handoff

Superseded by [ADR 0038](0038-providers-only-interface.md).

## Context

Supervisor workers are separate CLI processes. PID, timestamps and free-form output cannot establish parentage or file ownership.

## Decision

The host passes the local app run ID and a private run-owned directory to descendants through environment variables. Successful validar-plan writes a per-run plan projection keyed by task ID. lanzar adds a separate atomic launch record, linked to the assignment ID when supplied, with owned paths, lifecycle, the adapter session ID when known and the bounded redacted report. Match explicit observed launch/assignment IDs to validated plan or native metadata. Use the run root when child parent evidence is absent. The exact variables, files and fields are the hosted run handoff.

## Consequences

The legacy meta and SQL schema stay compatible. Without the variables, orq behaves exactly like the Python tool. Unknown phase, files, motive or parent evidence remain null or empty. Only records under the approved run root and verified provider locations enter the viewer.

The hosted orchestrator keeps its scratchpad in a subdirectory of `ORQ_APP_RUN_DIR`, never at its top level, because a scratch `plan.json` there would collide with the `validar-plan` projection. The skill states this rule.
