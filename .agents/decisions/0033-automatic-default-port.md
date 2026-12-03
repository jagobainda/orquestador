# Automatic default port

## Context

The conventional web port `4317` can already be in use when `orq-server` starts without a configured port. An explicit port is part of the caller's startup configuration.

## Decision

After acquiring the data root's server lock, bind IPv4 loopback on `4317` when neither `--port` nor `ORQ_PORT` is set. On `AddrInUse`, and only then, bind port `0` on the same address. Other bind errors, such as `PermissionDenied` for an excluded port range, and an explicit port in use remain startup errors. Use the actual bound port for the printed launch URL and [origin-bound authentication](0030-origin-bound-session.md).

## Consequences

The launch line provides the browser URL even when the OS allocates the port. A second server on the same data root still fails before binding. Desktop continues to request an ephemeral port directly.
