# Add or remove a provider

## Add a provider

1. Read the [adapter contract](contracts/provider-adapter.md). Add one module under `crates/orq-engine/src/providers/`. Define its provider descriptor and its integrations with the allowed executable names, supported behaviors and quota sources. Keep vendor identifiers and protocol branches in that module. If its CLI installs as an npm `.cmd` shim named after one of its executables, return the package entry from `npm_shim`. The supervisor resolves only shims that a registered adapter declares. Provide an original label, marker color and plain-text icon.
2. Implement the shared trait using maintained libraries and the supervisor process boundary. Report genuinely unsupported operations as such. Expose live transcript sources and normalize into the same message, tool, result and status events. Tie every external file to verified session identity.
3. Add one module registration invocation to `crates/orq-engine/src/providers/mod.rs`. The same invocation declares the module and inserts its adapter into the compile-time registry. Claude's multiple integrations are descriptors of one provider module. There is one registry for validation, selection, dispatch and presentation.
4. Add synthetic fixtures under that module's fixture folder and invoke the common adapter suite from its tests. Include failure, truncation, unavailable CLI, unknown quota and fallback cases that apply. Inject the test registry and fake executable instead of using a live CLI. Run `cargo test --locked -p orq-engine provider_contract`.
5. Add the configured provider, integration IDs, models and budgets to `proveedores.json` in the shared data folder or its distributed seed when applicable. Start disabled until verified. Run `orq validar` with temporary data and enable it using `orq proveedor activar <id>` after verification. A fixture-only provider uses its own config and registry and exercises this same path.
6. To launch it from Claude Code as a native subagent, add `claude-plugin/orquestador/agents/<provider>.md` as the [plugin contract](contracts/claude-code-plugin.md) describes, with the configured provider ID as `<provider>`.

Core, storage logic, server, API and React stay provider-neutral. The registry supplies display metadata and adapter availability across the existing wire contract.

## Remove a provider

1. Disable the provider and remove its configuration entry and owned budgets when they are no longer required. Resolve references such as another integration's `solo_desde`. Preserve historical assignments.
2. Remove the module, its own fixtures and the one registry invocation. Run configuration validation and the shared suite. Historical rows and already-recorded logs remain readable through the generic adapter. Remove or replace any configured reference to an unregistered integration before strict CLI validation.
3. Remove its agent file from `claude-plugin/orquestador/agents/`.
