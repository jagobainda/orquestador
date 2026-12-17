# Provider modules outside macros

## Context

ADR 0007 registered each provider with one line of a declarative macro that also declared its module. `cargo fmt` does not descend into modules declared inside a macro invocation, so unformatted adapter code passed `cargo fmt --all -- --check`.

## Decision

Each provider module is declared with a plain `mod` item in `crates/orq-engine/src/providers/mod.rs` and added as one entry of the static registry list. No macro declares modules. The registry stays a compile-time list, and the trait, descriptors and shared adapter suite of ADR 0007 do not change.

## Consequences

`cargo fmt --all` formats and checks every adapter. Adding a provider takes a module declaration and a registry entry instead of one macro line, as `.agents/adding-a-provider.md` describes.
