# Claude CLI worker stream

Partly superseded by [ADR 0038](0038-providers-only-interface.md): the viewer correlation and live view no longer exist.

## Context

The legacy worker emits a final JSON object and the viewer needs live messages and a session identifier.

## Decision

Change Claude CLI worker output to stream-json with --verbose. Extract the worker session ID from system/init, preserve the native Agent integration and keep the supervisor's app launch ID as the parent correlation.

## Consequences

P-094 and related worker stdout and metadata differ deliberately. Assert exact flag replacement and fixture-driven live view. A turn result does not end a worker.
