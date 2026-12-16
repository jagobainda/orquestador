# Owned process Jobs

Partly superseded by [ADR 0038](0038-providers-only-interface.md): the hosted orchestrator spawn and nested hosted jobs no longer exist.

## Context

PID or image-name termination can affect unrelated processes and can miss descendants. Many CLI installations expose npm shims.

## Decision

Use process-wrap Windows Jobs with kill-on-close and enrollment before execution, and the library's process groups for supported POSIX tests. Resolve native .exe or a recognized npm package's real native or Node entry point. Reject arbitrary batch shims. When selecting a .cmd/.bat candidate apply the legacy metacharacter and NUL checks before resolving its native target. Leave logical argv structured and execute it without a shell. Build, probes, host and worker spawns share the same process boundary.

## Consequences

Keep the legacy marker and meta contract. Fail closed if job enrollment or verified shim resolution fails. Test immediate child creation, exit races, nested hosted jobs, cleanup after callbacks, paths with spaces, UTF-8 and cancel. PID liveness checks are advisory only.

## Waiting for a command

`run` waits for the leader process and EOF on its pipes, not for the Job to empty, which matches Python's `communicate`. A file-logged worker reads the leader's exit through the wrapper just inside the Job, so `KillOnDrop` must be wrapped before `JobObject`; the other order would wait for the whole Job. Detached descendants die when the Job closes. Interactive sessions drain stdout continuously so a full pipe never stalls the child. The real process and loopback I/O block the calling thread, so async callers use `spawn_blocking` or a dedicated thread.
