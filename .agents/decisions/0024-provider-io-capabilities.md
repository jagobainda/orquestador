# Provider IO capabilities

Partly superseded by [ADR 0051](0051-retire-python-prototype.md): tri-state availability no longer follows a Python reference.

## Context

Adapters need processes, interactive sessions, loopback HTTP, files and environment, and the contract suite must exercise them without real CLIs or quotas.

## Decision

Every adapter side effect goes through `ProviderIo`: `CommandRunner` (`run`, and `spawn` for interactive sessions), `LoopbackHttp` (requests and the free loopback port), `FileReader` (bounded reads, globs, path checks and the immutable SQLite connection) and `Environment`. Tests inject `FakeIo`, and the contract suite is test-only. Availability is tri-state for parity with Python. The registry keeps the legacy adapter order. Spawning resolves the executable first, so a missing CLI is an unavailability error before any port is reserved or request sent (P-069). Kimi quota starts its own loopback web process on a free port and treats a transport failure as an unknown quota. Antigravity reads its conversation SQLite only through an immutable read-only URI.

## Consequences

Adapters never touch the real filesystem, network or vendor homes in tests. A new transport is a new `ProviderIo` capability with a fake, not a direct call.
