# Architecture decisions

Each ADR records one non-obvious decision. Add the next number and a row here when a decision is taken. A decision that replaces an earlier one keeps the earlier text, with links to removed documents turned into plain text. The earlier ADR gets a `Superseded by` or `Partly superseded by` line under its title, naming what no longer applies, and its row names the new ADR.

| ADR | Title | Superseded by |
| --- | --- | --- |
| [0001](0001-crate-boundaries.md) | Crate boundaries | [0038](0038-providers-only-interface.md) in part |
| [0002](0002-shared-axum-ui.md) | Shared axum UI | [0038](0038-providers-only-interface.md) in part |
| [0003](0003-loopback-authentication.md) | Loopback authentication | [0030](0030-origin-bound-session.md) and [0038](0038-providers-only-interface.md) in part |
| [0004](0004-local-data-root.md) | Local data root | [0051](0051-retire-python-prototype.md) in part |
| [0005](0005-sqlite-legacy-schema.md) | SQLite legacy schema | [0038](0038-providers-only-interface.md) in part |
| [0006](0006-portable-zip-snapshots.md) | Portable ZIP snapshots | [0038](0038-providers-only-interface.md) in part |
| [0007](0007-static-provider-registry.md) | Static provider registry | [0038](0038-providers-only-interface.md) and [0050](0050-provider-modules-outside-macros.md) in part |
| [0008](0008-claude-worker-stream.md) | Claude CLI worker stream | [0038](0038-providers-only-interface.md) in part |
| [0009](0009-owned-process-jobs.md) | Owned process Jobs | [0038](0038-providers-only-interface.md) in part |
| [0010](0010-jsonl-tail-and-correlation.md) | JSONL tail and source correlation | [0038](0038-providers-only-interface.md) in part |
| [0011](0011-parity-quota-transports.md) | Quota transports | [0051](0051-retire-python-prototype.md) in part |
| [0012](0012-deliberate-python-differences.md) | Deliberate Python differences | [0051](0051-retire-python-prototype.md) |
| [0013](0013-legacy-migration-sources.md) | Legacy migration sources | [0051](0051-retire-python-prototype.md) |
| [0014](0014-engine-provider-resources.md) | Engine provider resources |  |
| [0015](0015-tailwind-theme.md) | Tailwind theme | [0038](0038-providers-only-interface.md) in part |
| [0016](0016-webview2-prerequisite.md) | WebView2 prerequisite |  |
| [0017](0017-windows-release-packaging.md) | Windows release packaging |  |
| [0018](0018-safe-markdown.md) | Safe markdown | [0038](0038-providers-only-interface.md) in part |
| [0019](0019-atomic-provider-toggle.md) | Atomic provider toggle | [0038](0038-providers-only-interface.md) in part |
| [0020](0020-runtime-skill-and-evals.md) | Runtime skill and evaluation fixtures | [0051](0051-retire-python-prototype.md) in part |
| [0021](0021-hosted-worker-handoff.md) | Hosted worker handoff | [0038](0038-providers-only-interface.md) |
| [0022](0022-desktop-smoke.md) | Desktop smoke |  |
| [0023](0023-stdio-host-interactions.md) | Stdio host interactions | [0038](0038-providers-only-interface.md) |
| [0024](0024-provider-io-capabilities.md) | Provider IO capabilities | [0051](0051-retire-python-prototype.md) in part |
| [0025](0025-transcript-attribution-and-dedup.md) | Transcript attribution and dedup | [0038](0038-providers-only-interface.md) |
| [0026](0026-hosted-run-lifecycle.md) | Hosted run lifecycle | [0038](0038-providers-only-interface.md) |
| [0027](0027-desktop-window-lifecycle.md) | Desktop window lifecycle | [0038](0038-providers-only-interface.md) in part |
| [0028](0028-data-integrity-guards.md) | Data integrity guards | [0038](0038-providers-only-interface.md) and [0051](0051-retire-python-prototype.md) in part |
| [0029](0029-hosted-run-coordination.md) | Hosted run coordination | [0038](0038-providers-only-interface.md) |
| [0030](0030-origin-bound-session.md) | Origin-bound session | [0038](0038-providers-only-interface.md) in part |
| [0031](0031-hosted-runs-and-workers-bypass-permissions.md) | Hosted runs and workers bypass permissions | [0038](0038-providers-only-interface.md) in part |
| [0032](0032-one-active-run-per-project.md) | One active run per project | [0038](0038-providers-only-interface.md) |
| [0033](0033-automatic-default-port.md) | Automatic default port |  |
| [0034](0034-selectable-orchestrator-model.md) | Selectable orchestrator model | [0038](0038-providers-only-interface.md) |
| [0035](0035-hosted-run-pause.md) | Hosted run pause | [0038](0038-providers-only-interface.md) |
| [0036](0036-native-subagent-task-id.md) | Native subagent task ID | [0038](0038-providers-only-interface.md) |
| [0037](0037-medium-criticality-exploration.md) | Medium criticality exploration | [0051](0051-retire-python-prototype.md) in part |
| [0038](0038-providers-only-interface.md) | Providers-only interface | [0051](0051-retire-python-prototype.md) in part |
| [0039](0039-workers-as-native-subagents.md) | Workers as native subagents | [0047](0047-worker-token-usage.md) in part |
| [0040](0040-launch-progress-from-owned-logs.md) | Launch progress from owned logs |  |
| [0041](0041-flow-metrics-and-release-cutoff.md) | Flow metrics and release cutoff | [0051](0051-retire-python-prototype.md) in part |
| [0042](0042-worker-display-model-and-native-close.md) | Worker display model and native close |  |
| [0043](0043-launch-outcome-and-quota-warning.md) | Launch outcome and quota warning |  |
| [0044](0044-selection-overrides.md) | Selection overrides |  |
| [0045](0045-launch-confirmation-families.md) | Launch confirmation families | [0054](0054-registered-launch-authorizations.md) in part |
| [0046](0046-readable-skill-roots.md) | Readable skill roots |  |
| [0047](0047-worker-token-usage.md) | Worker token usage |  |
| [0048](0048-reviewer-model-identity.md) | Reviewer model identity |  |
| [0049](0049-unsafe-inventory-and-lints.md) | Unsafe inventory and lints |  |
| [0050](0050-provider-modules-outside-macros.md) | Provider modules outside macros |  |
| [0051](0051-retire-python-prototype.md) | Retire the Python prototype |  |
| [0052](0052-scheduled-start-and-night-mode.md) | Scheduled start and night mode | [0054](0054-registered-launch-authorizations.md) in part |
| [0053](0053-pause-and-progress.md) | Pause cuts and progress estimation |  |
| [0054](0054-registered-launch-authorizations.md) | Registered launch authorizations |  |
| [0055](0055-readonly-toolchain-source-roots.md) | Read-only toolchain source roots |  |
| [0056](0056-debate-mode-in-the-skill.md) | Debate mode in the skill |  |
