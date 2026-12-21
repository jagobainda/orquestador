# Provider adapter contract

An object-safe trait lives in `orq-engine::providers`. The process/HTTP capabilities in its context are supplied by the engine and injectable for tests. Synchronous provider calls stay off axum's async executor. A registered provider can expose multiple integrations. Core receives the descriptor and resolved capabilities by value.

```rust
pub trait ProviderAdapter: Send + Sync {
    fn descriptor(&self) -> &'static ProviderDescriptor;
    fn probe(&self, integration: &Integration, request: &ProbeRequest, io: &ProviderIo) -> Result<Availability, AdapterError>;
    fn catalog(&self, integration: &Integration, io: &ProviderIo) -> Result<Option<Vec<CatalogModel>>, AdapterError>;
    fn command(&self, integration: &Integration, request: &LaunchRequest, io: &ProviderIo) -> Result<LaunchSpec, AdapterError>;
    fn input(&self, launch: &LaunchSpec, brief: &str) -> Result<Vec<u8>, AdapterError>;
    fn quota(&self, integration: &Integration, io: &ProviderIo) -> Result<Option<QuotaSnapshot>, AdapterError>;
    fn metadata(&self, run: &ObservedRun, io: &ProviderIo) -> Result<Option<SessionMetadata>, AdapterError>;
    fn classify_result(&self, outcome: &WorkerOutcome, metadata: Option<&SessionMetadata>, report: Option<&str>) -> Option<WorkerOutcome>;
    fn final_report(&self, run: &ObservedRun, io: &ProviderIo) -> Result<Option<String>, AdapterError>;
    fn transcript_sources(&self, run: &ObservedRun, io: &ProviderIo) -> Result<Vec<TranscriptSource>, AdapterError>;
    fn normalize(&self, record: &TranscriptRecord, context: &mut TranscriptContext) -> Result<Vec<ObservedEvent>, AdapterError>;
    fn npm_shim(&self) -> Option<NpmShim> { None }
}
```

- `ProviderDescriptor` carries a module ID, name, six-digit hex decorative color, original plain-text icon and a list of integration descriptors. An integration descriptor has the stable adapter ID, integration kind, verified status, allowed executable leaf names, supported features, optional quota source ID and `brief_by_file`. Descriptor values are the allowlist consumed by pure core validation. The registry validates unique integration IDs and quota capabilities at startup/test. The configured provider ID can be distinct from module ID (test fixtures may use a simulated integration).
- The simulated integration allows the configured executable name `simulado` and launches the absolute path in `ORQ_SIMULATED_BIN` with argv `--modelo <id> --salida <salida>` plus `--esfuerzo <e>` when resolved. It requires `ORQUESTADOR_SIMULADO=1` (otherwise failing with `el adaptador simulado solo funciona con ORQUESTADOR_SIMULADO=1`) and requires `--salida` as UTF-8. A missing, relative or non-file `ORQ_SIMULATED_BIN` makes the integration unavailable (`ok: false` in probe, exit 2 in `comando`/`lanzar`). The fake executable is built from `e2e/fake-cli/` and writes reports with LF.
- `ProbeRequest` is `{orchestrator: Option<String>}`, the `--orquestador` provider ID. The native `claude-agent` probe fails when both `solo_desde` and `orchestrator` are present and differ (`solo disponible con orquestador <id>`), and otherwise reports pending native availability without spawning a process.
- `CatalogModel` is `{id, name, efforts, is_default: Option<bool>, default_effort: Option<String>}`, serialized with the keys `id`, `nombre`, `esfuerzos`, `predeterminado` and `esfuerzo_predeterminado`. Absent options are omitted. Codex fills `predeterminado`; Kimi fills `esfuerzo_predeterminado`.
- `LaunchRequest` has the selected model, alias, resolution of effort and restrictions from core, project, scratch, extra directories, report and brief paths. Core resolves configured effort (`maximo` picks the highest entry in `orden_esfuerzos` present in the model's `esfuerzos`, and integrations with `esfuerzo_por_invocacion: false` require `esfuerzo_predeterminado` to match the target effort). The adapter specifies whether and how to express that effort and read-only mode. Antigravity and Kimi append existing `~/.claude/skills` and `~/.agents/skills` to `--add-dir` in order `scratch`, `~/.claude/skills`, `~/.agents/skills`, `extras`, deduplicated ([ADR 0046](../decisions/0046-readable-skill-roots.md)); Codex appends `--skip-git-repo-check` when `project` has no `.git` ancestor. `LaunchRequest.resources_dir` is the `<data>/resources` folder where the adapter places its provider resources. `LaunchSpec` is `Native(NativeSpec)` or `Process(ProcessSpec)`; the latter holds executable, argv elements, allowed env additions, stdin kind and file-brief requirement. `ProcessSpec.resources` lists the templates the provider CLI reads by path, each with an absolute path inside `resources_dir`; `command` never writes them and the supervisor materializes them before spawning ([ADR 0014](../decisions/0014-engine-provider-resources.md)). Executable validation and final native argv handling belong to supervisor.
- `NpmShim` is `Native(entry)` or `Node(entry)`, the path inside the npm package that replaces a `.cmd` shim named after one of the adapter's executables. The supervisor resolves only shims that a registered adapter declares ([ADR 0009](../decisions/0009-owned-process-jobs.md)).
- For read-only Antigravity launches with a `Cargo.toml` file at the project root, existing Rust source directories are appended after the skill roots and before explicit extra directories, using the same deduplication. The adapter uses the successful absolute path from `rustc --print sysroot` in the launcher's environment to find `lib/rustlib/src`, and `CARGO_HOME` or `~/.cargo` to find `registry/src`. It skips any missing directory or source path that resolves outside its expected location ([ADR 0055](../decisions/0055-readonly-toolchain-source-roots.md)). This discovery is also used to build the argv for `orq comando`.
- `ProviderIo` owns safe command execution, injected time and bounded, read-only path access. Its `FileReader` also answers existence, file and directory checks and opens foreign SQLite only as immutable read-only connections. Its `LoopbackHttp` also reserves a free loopback port for a vendor web server. It does not expose a shell or raw credential lookup. Transports use the quotas and catalogs in [ADR 0011](../decisions/0011-parity-quota-transports.md).
- `ObservedRun` carries integration, optional provider session ID, cwd, owned log/report locations and process outcome. `SessionMetadata` records provider session details and, when usage events are present, `tokens` with keys in order `entrada`, `salida`, `pensamiento`, `cache_leida`, `total` ([launch meta](orq-cli.md#launch-meta)). `TranscriptSource` is a validated owned log, verified external JSONL or a safe read-only vendor lookup with source identity and priority. `TranscriptRecord` carries source kind, offset and parsed or plain payload. `TranscriptContext` tracks adapter-specific correlation and bounded parser state. `ObservedEvent` contains the [normalized event](normalized-event.md) and stable deduplication key.
- `QuotaSnapshot` retains provider, source, UTC observation, meters, warnings and separate extra usage. A supported unavailable reading is an observation with no meters. `None` denotes unsupported. Report reconstruction uses `final_report` to write `salida` from the adapter's final message only when the worker did not create `salida`. Reclassify only if the supervisor did not force a timeout or cancel.

### Registry and generic view

Use one compile-time `REGISTRY` list in `providers/mod.rs`: each module has a plain `pub mod` declaration, which `cargo fmt` formats, and one adapter entry in the list. Look up by integration ID; map configured providers through their integrations. Keep presentation and executable allowlists there too. No extra registration framework. The generic adapter serves unresolved historical integration IDs and renders status, duration, exit code and stdout/stderr as bounded text. It exposes no launch or probe capability. Strict configuration validation surfaces an unknown configured integration.

Example serialization for a descriptor projected to the UI:

```json
{"id":"example","name":"Example","color":"#3B6C75","icon":"◇"}
```

### Contract suite

Every module invokes the same `provider_contract` assertions with its own fixture case. Check registration/descriptor uniqueness, unknown lookup, capabilities, availability/version, supported catalog and quota, exact argv/input/env, effort and read-only translation, process/session identity, final metadata/classification/report, transcript mapping and benign malformed/unknown output. Include unsupported paths and explicit unknown quota. Use fake processes and sanitized JSONL/HTTP/RPC responses. Inject an independent test registry that adds a fictional provider and proves validation, selection, adapter dispatch and UI descriptor projection using existing interfaces. Its production registry and other modules remain unchanged.
