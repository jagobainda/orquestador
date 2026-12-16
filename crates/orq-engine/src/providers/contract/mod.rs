mod fictional;

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::{DateTime, TimeZone, Utc};
use orq_core::config::{Integration, validate_providers};
use orq_core::event::{Event, EventBody, INPUT_SUMMARY_LIMIT, TEXT_LIMIT, TimestampSource};
use orq_core::projection::WorkerRole;
use orq_core::provider::{IntegrationDescriptor, IntegrationKind, ProviderFeature};
use orq_core::secrets::contains_secret;
use serde_json::{Value, json};
use uuid::Uuid;

use super::{
    AdapterError, Availability, Brief, CatalogModel, CommandOutput, CommandRequest, CommandRunner,
    Environment, HttpRequest, LaunchRequest, LaunchSpec, LoopbackHttp, NativeSpec, ObservedEvent,
    ObservedRun, ProbeRequest, ProcessSession, ProcessSpec, ProviderAdapter, ProviderIo,
    QuotaSnapshot, RecordPayload, Registry, SessionMetadata, SessionRequest, StdinKind,
    SystemFiles, TranscriptContext, TranscriptLocation, TranscriptRecord, TranscriptSource,
    WorkerExit, WorkerOutcome, generic,
};

pub const RUN_ID: Uuid = Uuid::from_u128(0x11111111_1111_4111_8111_111111111111);
pub const LAUNCH_ID: Uuid = Uuid::from_u128(0x33333333_3333_4333_8333_333333333333);
pub const PORT: u16 = 4242;

macro_rules! provider_contract {
    ($adapter:expr) => {
        $crate::providers::contract::provider_contract!($adapter, $crate::providers::REGISTRY);
    };
    ($adapter:expr, $registry:expr) => {
        #[test]
        fn provider_contract_registration() {
            $crate::providers::contract::assert_registered(&$registry, &$adapter);
            $crate::providers::contract::assert_configurable(&$registry, &$adapter);
        }

        #[test]
        fn provider_contract_unsupported_paths() {
            $crate::providers::contract::assert_unsupported_paths(&$adapter);
        }

        #[test]
        fn provider_contract_tolerates_malformed_records() {
            $crate::providers::contract::assert_tolerates_malformed(&$adapter);
        }
    };
}

pub(crate) use provider_contract;

type CommandKey = (String, Vec<String>);

#[derive(Default)]
struct Script {
    commands: Vec<(CommandKey, Result<CommandOutput, AdapterError>)>,
    sessions: Vec<(CommandKey, (Vec<String>, bool))>,
    http: Vec<(String, Result<Vec<u8>, AdapterError>)>,
    vars: HashMap<String, String>,
    home: Option<PathBuf>,
}

#[derive(Default)]
struct Journal {
    commands: Vec<CommandRequest>,
    sessions: Vec<SessionRequest>,
    http: Vec<HttpRequest>,
}

#[derive(Default)]
struct FakeState {
    script: Script,
    journal: Mutex<Journal>,
    session_input: Arc<Mutex<Vec<u8>>>,
}

#[derive(Default)]
pub struct FakeIo {
    state: Arc<FakeState>,
}

impl FakeIo {
    fn script(&mut self) -> &mut Script {
        &mut Arc::get_mut(&mut self.state)
            .expect("FakeIo se configura antes de usarse")
            .script
    }

    pub fn var(mut self, name: &str, value: &str) -> Self {
        self.script().vars.insert(name.into(), value.into());
        self
    }

    pub fn home(mut self, path: &Path) -> Self {
        self.script().home = Some(path.to_path_buf());
        self
    }

    pub fn command(
        mut self,
        executable: &str,
        args: &[&str],
        result: Result<CommandOutput, AdapterError>,
    ) -> Self {
        self.script()
            .commands
            .push((command_key(executable, args), result));
        self
    }

    pub fn session(self, executable: &str, args: &[&str], lines: &[&str]) -> Self {
        self.scripted_session(executable, args, lines, false)
    }

    pub fn stalled_session(self, executable: &str, args: &[&str], lines: &[&str]) -> Self {
        self.scripted_session(executable, args, lines, true)
    }

    fn scripted_session(
        mut self,
        executable: &str,
        args: &[&str],
        lines: &[&str],
        stalls: bool,
    ) -> Self {
        let lines = lines.iter().map(|line| line.to_string()).collect();
        self.script()
            .sessions
            .push((command_key(executable, args), (lines, stalls)));
        self
    }

    pub fn http(mut self, path: &str, result: Result<Vec<u8>, AdapterError>) -> Self {
        self.script().http.push((path.into(), result));
        self
    }

    pub fn io(&self) -> ProviderIo {
        ProviderIo {
            commands: self.state.clone(),
            http: self.state.clone(),
            files: Arc::new(SystemFiles),
            environment: self.state.clone(),
        }
    }

    pub fn commands_run(&self) -> Vec<CommandRequest> {
        self.state.journal.lock().unwrap().commands.clone()
    }

    pub fn sessions_spawned(&self) -> Vec<SessionRequest> {
        self.state.journal.lock().unwrap().sessions.clone()
    }

    pub fn session_input(&self) -> String {
        String::from_utf8(self.state.session_input.lock().unwrap().clone()).unwrap()
    }

    pub fn http_requests(&self) -> Vec<HttpRequest> {
        self.state.journal.lock().unwrap().http.clone()
    }

    fn untouched(&self) -> bool {
        let journal = self.state.journal.lock().unwrap();
        journal.commands.is_empty() && journal.sessions.is_empty() && journal.http.is_empty()
    }
}

fn command_key(executable: &str, args: &[&str]) -> CommandKey {
    (
        executable.into(),
        args.iter().map(|arg| arg.to_string()).collect(),
    )
}

fn missing_executable(executable: &str) -> AdapterError {
    AdapterError::Unavailable(format!("no se encuentra '{executable}' en PATH"))
}

impl FakeState {
    fn scripted<'a, T>(
        entries: &'a [(CommandKey, T)],
        executable: &str,
        args: &[String],
    ) -> Option<&'a T> {
        entries
            .iter()
            .find(|((name, expected), _)| name == executable && expected == args)
            .map(|(_, value)| value)
    }
}

impl CommandRunner for FakeState {
    fn run(&self, request: &CommandRequest) -> Result<CommandOutput, AdapterError> {
        self.journal.lock().unwrap().commands.push(request.clone());
        Self::scripted(&self.script.commands, &request.executable, &request.args)
            .cloned()
            .unwrap_or_else(|| Err(missing_executable(&request.executable)))
    }

    fn spawn(&self, request: &SessionRequest) -> Result<Box<dyn ProcessSession>, AdapterError> {
        self.journal.lock().unwrap().sessions.push(request.clone());
        let (lines, stalls) =
            Self::scripted(&self.script.sessions, &request.executable, &request.args)
                .ok_or_else(|| missing_executable(&request.executable))?;
        Ok(Box::new(FakeSession {
            lines: lines.iter().cloned().collect(),
            stalls: *stalls,
            input: self.session_input.clone(),
        }))
    }
}

impl LoopbackHttp for FakeState {
    fn get(&self, request: &HttpRequest) -> Result<Vec<u8>, AdapterError> {
        self.journal.lock().unwrap().http.push(request.clone());
        self.script
            .http
            .iter()
            .find(|(path, _)| *path == request.path)
            .map(|(_, result)| result.clone())
            .unwrap_or_else(|| {
                Err(AdapterError::Unavailable(format!(
                    "HTTP Error 404: {}",
                    request.path
                )))
            })
    }

    fn free_port(&self) -> Result<u16, AdapterError> {
        Ok(PORT)
    }
}

impl Environment for FakeState {
    fn var(&self, name: &str) -> Option<String> {
        self.script.vars.get(name).cloned()
    }

    fn home(&self) -> Option<PathBuf> {
        self.script.home.clone()
    }

    fn now(&self) -> DateTime<Utc> {
        now()
    }
}

struct FakeSession {
    lines: VecDeque<String>,
    stalls: bool,
    input: Arc<Mutex<Vec<u8>>>,
}

impl ProcessSession for FakeSession {
    fn write(&mut self, bytes: &[u8]) -> Result<(), AdapterError> {
        self.input.lock().unwrap().extend_from_slice(bytes);
        Ok(())
    }

    fn read_line(&mut self, timeout: Duration) -> Result<Option<String>, AdapterError> {
        match self.lines.pop_front() {
            Some(line) => Ok(Some(line)),
            None if self.stalls => Err(AdapterError::Timeout(format!(
                "sin respuesta en {} s",
                timeout.as_secs()
            ))),
            None => Ok(None),
        }
    }

    fn close(&mut self, _grace: Duration) {
        self.lines.clear();
    }
}

pub fn now() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 2, 18, 0, 0).unwrap()
}

pub fn output(exit_code: i32, stdout: &str, stderr: &str) -> CommandOutput {
    CommandOutput {
        exit_code: Some(exit_code),
        stdout: stdout.as_bytes().to_vec(),
        stderr: stderr.as_bytes().to_vec(),
    }
}

pub fn integration_config(adapter: &str, executable: &str) -> Integration {
    integration_value(adapter, IntegrationKind::Cli, Some(executable))
}

pub fn integration_for(descriptor: &IntegrationDescriptor) -> Integration {
    integration_value(
        descriptor.id,
        descriptor.kind,
        descriptor.executables.first().copied(),
    )
}

fn integration_value(
    adapter: &str,
    kind: IntegrationKind,
    executable: Option<&str>,
) -> Integration {
    let mut value =
        json!({"adaptador": adapter, "tipo": kind, "escritura": true, "solo_lectura": "no"});
    if let Some(executable) = executable {
        value["ejecutable"] = json!(executable);
    }
    serde_json::from_value(value).unwrap()
}

pub fn launch_request(read_only: bool) -> LaunchRequest {
    let root = std::env::temp_dir().join("orq-contract");
    LaunchRequest {
        model: "modelo-1".into(),
        alias: None,
        effort: Some("high".into()),
        role: if read_only {
            WorkerRole::Review
        } else {
            WorkerRole::Implementation
        },
        orchestrator: None,
        read_only,
        unsandboxed_authorized: false,
        project: root.join("proyecto"),
        scratch: Some(root.join("scratch")),
        extra_dirs: Vec::new(),
        report: Some(root.join("scratch").join("informe.md")),
        brief_ref: None,
        briefs: vec![Brief::File(root.join("scratch").join("brief.md"))],
        resources_dir: root.join("resources"),
    }
}

pub fn process_spec(executable: &str) -> ProcessSpec {
    ProcessSpec {
        executable: executable.into(),
        args: Vec::new(),
        env: Vec::new(),
        stdin: StdinKind::Brief,
        brief_by_file: false,
        resources: Vec::new(),
    }
}

pub fn observed_run(dir: &Path, integration: &str) -> ObservedRun {
    ObservedRun {
        integration: integration.into(),
        session_id: None,
        cwd: dir.to_path_buf(),
        started_at: now(),
        stdout: dir.join("trabajador.stdout.log"),
        stderr: dir.join("trabajador.stderr.log"),
        report: Some(dir.join("informe.md")),
        outcome: None,
    }
}

pub fn transcript_context(provider: &str) -> TranscriptContext {
    TranscriptContext {
        run_id: RUN_ID,
        agent_id: format!("launch:{LAUNCH_ID}"),
        parent_agent_id: Some("root".into()),
        role: Some(WorkerRole::Implementation),
        provider: provider.into(),
        model: Some("modelo-1".into()),
        effort: Some("high".into()),
        received_at: now(),
        correlation: HashMap::new(),
        consoles: HashMap::new(),
        held: Vec::new(),
    }
}

pub fn record(source: &str, offset: u64, line: &str) -> TranscriptRecord {
    TranscriptRecord {
        source: source.into(),
        offset,
        payload: serde_json::from_str(line)
            .map(RecordPayload::Json)
            .unwrap_or_else(|_| RecordPayload::Text(line.into())),
    }
}

pub fn records(source: &str, text: &str) -> Vec<TranscriptRecord> {
    let mut offset = 0;
    text.split_inclusive('\n')
        .map(|line| {
            let parsed = record(source, offset, line.trim_end_matches(['\r', '\n']));
            offset += line.len() as u64;
            parsed
        })
        .collect()
}

fn integration_descriptor(
    adapter: &dyn ProviderAdapter,
    integration_id: &str,
) -> &'static IntegrationDescriptor {
    adapter
        .descriptor()
        .integrations
        .iter()
        .find(|integration| integration.id == integration_id)
        .unwrap_or_else(|| {
            panic!(
                "{integration_id} no pertenece a {}",
                adapter.descriptor().id
            )
        })
}

fn supports(adapter: &dyn ProviderAdapter, integration_id: &str, feature: ProviderFeature) -> bool {
    integration_descriptor(adapter, integration_id)
        .features
        .contains(&feature)
}

fn forced(outcome: &WorkerOutcome) -> bool {
    matches!(outcome.state, WorkerExit::Timeout | WorkerExit::Cancelado)
}

pub fn assert_registered(registry: &Registry<'_>, adapter: &dyn ProviderAdapter) {
    registry.validate().unwrap();
    let descriptor = adapter.descriptor();
    assert!(
        !descriptor.integrations.is_empty(),
        "{}: sin integraciones",
        descriptor.id
    );
    for integration in descriptor.integrations {
        let found = registry
            .find(integration.id)
            .unwrap_or_else(|| panic!("{} no registrado", integration.id));
        assert!(
            std::ptr::eq(found.descriptor(), descriptor),
            "{}",
            integration.id
        );
        assert!(std::ptr::eq(
            registry.provider_for([integration.id]).unwrap(),
            descriptor
        ));
    }
    assert!(registry.find("integracion-desconocida").is_none());
    assert!(std::ptr::eq(
        registry
            .find_or_generic("integracion-desconocida")
            .descriptor(),
        generic::Adapter.descriptor()
    ));
    assert_eq!(
        serde_json::to_value(descriptor).unwrap(),
        json!({"id": descriptor.id, "name": descriptor.name, "color": descriptor.color, "icon": descriptor.icon})
    );
}

pub fn provider_document(adapter: &dyn ProviderAdapter) -> Value {
    let descriptor = adapter.descriptor();
    let budget = format!("{}-manual", descriptor.id);
    let integrations: Vec<_> = descriptor
        .integrations
        .iter()
        .map(|integration| serde_json::to_value(integration_for(integration)).unwrap())
        .collect();
    let mut document = json!({
        "version_esquema": 1,
        "presupuestos": {},
        "proveedores": [{
            "id": descriptor.id,
            "nombre": descriptor.name,
            "habilitado": false,
            "estado_verificacion": "pendiente",
            "integraciones": integrations,
            "orden_esfuerzos": ["low", "high"],
            "concurrencia_max": 1,
            "timeouts_s": {"exploracion": 600, "implementacion": 600, "integracion": 600, "revision": 600},
            "modelo_predeterminado": "modelo-1",
            "modelos": [{
                "id": "modelo-1",
                "familia": "familia",
                "version": "1",
                "gama": "estandar",
                "habilitado": false,
                "esfuerzos": ["low", "high"],
                "esfuerzo": "high",
                "presupuestos": [budget]
            }]
        }]
    });
    document["presupuestos"][budget.as_str()] = json!({
        "proveedor": descriptor.id,
        "fuente_cuota": "manual",
        "medidor": {},
        "reserva_cierre_pct": 10,
        "umbral_presion_pct": 50
    });
    document
}

pub fn assert_configurable(registry: &Registry<'_>, adapter: &dyn ProviderAdapter) {
    let errors = validate_providers(&provider_document(adapter), &registry.validation());
    assert!(errors.is_empty(), "{errors:#?}");
}

pub fn assert_unsupported_paths(adapter: &dyn ProviderAdapter) {
    let dir = tempfile::tempdir().unwrap();
    for integration in adapter.descriptor().integrations {
        let fake = FakeIo::default();
        let io = fake.io();
        let config = integration_for(integration);
        let run = observed_run(dir.path(), integration.id);
        let lacks = |feature| !integration.features.contains(&feature);
        if lacks(ProviderFeature::Catalog) {
            assert_eq!(
                adapter.catalog(&config, &io),
                Ok(None),
                "{}",
                integration.id
            );
        }
        if integration.quota_source.is_none() {
            assert_eq!(adapter.quota(&config, &io), Ok(None), "{}", integration.id);
        }
        if lacks(ProviderFeature::SessionMetadata) {
            assert_eq!(adapter.metadata(&run, &io), Ok(None), "{}", integration.id);
        }
        if lacks(ProviderFeature::FinalReport) {
            assert_eq!(
                adapter.final_report(&run, &io),
                Ok(None),
                "{}",
                integration.id
            );
        }
        assert!(
            fake.untouched(),
            "{}: E/S en una operación no admitida",
            integration.id
        );
    }
    let classifies = adapter.descriptor().integrations.iter().any(|integration| {
        integration
            .features
            .contains(&ProviderFeature::ResultClassification)
    });
    let metadata = SessionMetadata(
        json!({"error": "individual quota reached", "estado_resultado": "ERROR", "acciones_denegadas": ["write_file"]})
            .as_object()
            .unwrap()
            .clone(),
    );
    for state in [
        WorkerExit::Terminado,
        WorkerExit::Fallido,
        WorkerExit::Timeout,
        WorkerExit::Cancelado,
    ] {
        let outcome = WorkerOutcome { state, cause: None };
        for report in [None, Some("informe")] {
            if forced(&outcome) || !classifies {
                assert_eq!(
                    adapter.classify_result(&outcome, Some(&metadata), report),
                    None
                );
            }
        }
    }
}

pub fn assert_probe(
    adapter: &dyn ProviderAdapter,
    integration: &Integration,
    request: &ProbeRequest,
    fake: &FakeIo,
    expected: Value,
) {
    let availability: Availability = adapter
        .probe(integration, request, &fake.io())
        .unwrap_or_else(|error| panic!("{}: {error}", integration.adaptador));
    assert_eq!(serde_json::to_value(availability).unwrap(), expected);
    if integration_descriptor(adapter, &integration.adaptador).kind == IntegrationKind::Nativo {
        assert!(
            fake.untouched(),
            "{}: una integración nativa no ejecuta nada",
            integration.adaptador
        );
    }
}

pub fn assert_catalog(
    adapter: &dyn ProviderAdapter,
    integration: &Integration,
    fake: &FakeIo,
    expected: Result<Option<Vec<CatalogModel>>, AdapterError>,
) {
    let catalog = adapter.catalog(integration, &fake.io());
    assert_eq!(catalog, expected);
    if matches!(catalog, Ok(Some(_))) {
        assert!(supports(
            adapter,
            &integration.adaptador,
            ProviderFeature::Catalog
        ));
    }
}

pub fn assert_quota(
    adapter: &dyn ProviderAdapter,
    integration: &Integration,
    fake: &FakeIo,
    expected: Result<Option<QuotaSnapshot>, AdapterError>,
) {
    let quota = adapter.quota(integration, &fake.io());
    assert_eq!(quota, expected);
    if let Ok(Some(snapshot)) = &quota {
        assert_eq!(
            Some(snapshot.source.as_str()),
            integration_descriptor(adapter, &integration.adaptador).quota_source
        );
    }
}

pub fn assert_unknown_quota(
    adapter: &dyn ProviderAdapter,
    integration: &Integration,
    fake: &FakeIo,
) {
    let snapshot = adapter
        .quota(integration, &fake.io())
        .unwrap_or_else(|error| panic!("{}: {error}", integration.adaptador))
        .unwrap_or_else(|| panic!("{}: cuota no admitida", integration.adaptador));
    assert!(snapshot.meters.is_empty(), "{snapshot:?}");
    assert!(!snapshot.warnings.is_empty(), "{snapshot:?}");
    assert_eq!(
        Some(snapshot.source.as_str()),
        integration_descriptor(adapter, &integration.adaptador).quota_source
    );
}

pub fn assert_native_launch(
    adapter: &dyn ProviderAdapter,
    integration: &Integration,
    request: &LaunchRequest,
    fake: &FakeIo,
    expected: &NativeSpec,
) {
    assert_eq!(
        integration_descriptor(adapter, &integration.adaptador).kind,
        IntegrationKind::Nativo
    );
    assert_eq!(
        adapter.command(integration, request, &fake.io()),
        Ok(LaunchSpec::Native(expected.clone()))
    );
    assert!(fake.untouched());
}

pub fn assert_process_launch(
    adapter: &dyn ProviderAdapter,
    integration: &Integration,
    request: &LaunchRequest,
    fake: &FakeIo,
    brief: &str,
    expected: &ProcessSpec,
    expected_input: &[u8],
) {
    let descriptor = integration_descriptor(adapter, &integration.adaptador);
    assert_ne!(descriptor.kind, IntegrationKind::Nativo);
    let spec = adapter
        .command(integration, request, &fake.io())
        .unwrap_or_else(|error| panic!("{}: {error}", integration.adaptador));
    assert_eq!(spec, LaunchSpec::Process(expected.clone()));
    assert_eq!(expected.brief_by_file, descriptor.brief_by_file);
    if descriptor.kind == IntegrationKind::Cli {
        assert_eq!(integration.ejecutable.as_ref(), Some(&expected.executable));
        assert!(
            descriptor
                .executables
                .contains(&expected.executable.as_str())
        );
    }
    assert!(
        expected
            .args
            .iter()
            .chain(expected.env.iter().flat_map(|(key, value)| [key, value]))
            .all(|value| !value.contains('\0'))
    );
    for resource in &expected.resources {
        assert!(
            resource.is_inside(&request.resources_dir),
            "{}",
            resource.path.display()
        );
        assert!(
            !resource.path.exists(),
            "{}: command no debe escribir recursos",
            resource.path.display()
        );
    }
    let input = adapter
        .input(&spec, brief)
        .unwrap_or_else(|error| panic!("{}: {error}", integration.adaptador));
    assert_eq!(input, expected_input);
    match expected.stdin {
        StdinKind::Brief => assert_eq!(input, brief.as_bytes()),
        StdinKind::Empty => assert!(input.is_empty()),
        StdinKind::StreamJson => {
            assert!(input.ends_with(b"\n"));
            for line in std::str::from_utf8(&input).unwrap().lines() {
                serde_json::from_str::<Value>(line).unwrap();
            }
        }
    }
}

pub fn assert_classification(
    adapter: &dyn ProviderAdapter,
    outcome: &WorkerOutcome,
    metadata: Option<&SessionMetadata>,
    report: Option<&str>,
    expected: Option<WorkerOutcome>,
) {
    let classified = adapter.classify_result(outcome, metadata, report);
    assert_eq!(classified, expected);
    if classified.is_some() {
        assert!(!forced(outcome));
        assert!(adapter.descriptor().integrations.iter().any(|integration| {
            integration
                .features
                .contains(&ProviderFeature::ResultClassification)
        }));
    }
}

pub fn assert_metadata(
    adapter: &dyn ProviderAdapter,
    run: &ObservedRun,
    fake: &FakeIo,
    expected: Result<Option<SessionMetadata>, AdapterError>,
) {
    let metadata = adapter.metadata(run, &fake.io());
    assert_eq!(metadata, expected);
    if matches!(metadata, Ok(Some(_))) {
        assert!(supports(
            adapter,
            &run.integration,
            ProviderFeature::SessionMetadata
        ));
    }
}

pub fn assert_final_report(
    adapter: &dyn ProviderAdapter,
    run: &ObservedRun,
    fake: &FakeIo,
    expected: Result<Option<String>, AdapterError>,
) {
    let report = adapter.final_report(run, &fake.io());
    assert_eq!(report, expected);
    if matches!(report, Ok(Some(_))) {
        assert!(supports(
            adapter,
            &run.integration,
            ProviderFeature::FinalReport
        ));
    }
}

pub fn assert_transcript_sources(
    adapter: &dyn ProviderAdapter,
    run: &ObservedRun,
    fake: &FakeIo,
    expected: &[TranscriptSource],
) {
    let sources = adapter
        .transcript_sources(run, &fake.io())
        .unwrap_or_else(|error| panic!("{}: {error}", run.integration));
    assert_eq!(sources, expected);
    let mut identities = HashSet::new();
    for source in &sources {
        assert!(identities.insert(&source.identity), "{}", source.identity);
        let path = source.location.path();
        assert!(path.is_absolute(), "{}", path.display());
        assert!(
            path.components()
                .all(|component| component != Component::ParentDir),
            "{}",
            path.display()
        );
        if let TranscriptLocation::OwnedLog(path) = &source.location {
            assert!(
                *path == run.stdout || *path == run.stderr || Some(path) == run.report.as_ref(),
                "{}",
                path.display()
            );
        }
    }
}

pub fn assert_normalized(
    adapter: &dyn ProviderAdapter,
    records: &[TranscriptRecord],
    expected: &[Value],
) {
    let events = normalize_all(adapter, records);
    assert_eq!(events.len(), expected.len(), "{events:#?}");
    for (observed, expected) in events.iter().zip(expected) {
        let actual = serde_json::to_value(&observed.event).unwrap();
        for (key, value) in expected.as_object().expect("evento esperado como objeto") {
            assert_eq!(&actual[key], value, "{key} en {actual}");
        }
    }
}

pub fn assert_tolerates_malformed(adapter: &dyn ProviderAdapter) {
    let oversized = format!("{} sk-{}", "x".repeat(TEXT_LIMIT + 10), "A".repeat(24));
    let secret = format!("clave sk-{}", "B".repeat(20));
    let lines = [
        r#"{"type":"assistant","message":{"content":[{"type":"te"#,
        "",
        "texto libre sin formato",
        r#"{"type":"tipo_desconocido","payload":{"x":1}}"#,
        "{}",
        "42",
        "null",
        "[]",
        r#"{"type":5,"event":null,"method":[],"tipo":{}}"#,
        &oversized,
        &secret,
    ];
    let records: Vec<_> = ["stdout", "stderr", "fuente-desconocida"]
        .iter()
        .flat_map(|source| {
            lines
                .iter()
                .enumerate()
                .map(|(offset, line)| record(source, offset as u64, line))
        })
        .collect();
    normalize_all(adapter, &records);
}

fn normalize_all(
    adapter: &dyn ProviderAdapter,
    records: &[TranscriptRecord],
) -> Vec<ObservedEvent> {
    let provider = adapter.descriptor().id;
    let normalize = || {
        let mut context = transcript_context(provider);
        records
            .iter()
            .flat_map(|record| {
                adapter
                    .normalize(record, &mut context)
                    .unwrap_or_else(|error| panic!("{provider}: {error} en {record:?}"))
            })
            .collect::<Vec<_>>()
    };
    let events = normalize();
    assert_eq!(
        events,
        normalize(),
        "{provider}: normalización no determinista"
    );
    for observed in &events {
        assert_event(observed, &transcript_context(provider));
    }
    events
}

fn assert_event(observed: &ObservedEvent, context: &TranscriptContext) {
    let event = &observed.event;
    assert!(
        !observed.dedup_key.is_empty() && !event.id.is_empty(),
        "{event:?}"
    );
    assert_eq!(event.run_id, context.run_id);
    assert_eq!(event.provider, context.provider);
    assert_eq!(event.received_at, context.received_at);
    if event.timestamp_source == TimestampSource::Received {
        assert_eq!(event.timestamp, event.received_at);
    }
    for (text, limit) in event_texts(&event.body) {
        assert!(text.len() <= limit, "{} bytes > {limit}", text.len());
        assert!(!contains_secret(text), "{text}");
    }
    let json = serde_json::to_string(event).unwrap();
    assert_eq!(&serde_json::from_str::<Event>(&json).unwrap(), event);
}

fn event_texts(body: &EventBody) -> Vec<(&str, usize)> {
    match body {
        EventBody::Message(message) => vec![(message.text.as_str(), TEXT_LIMIT)],
        EventBody::ToolUse(tool) => [
            (tool.call_id.as_str(), TEXT_LIMIT),
            (tool.name.as_str(), TEXT_LIMIT),
            (tool.input_summary.as_str(), INPUT_SUMMARY_LIMIT),
        ]
        .into_iter()
        .chain(tool.console.iter().flat_map(|console| {
            std::iter::once((console.command.as_str(), INPUT_SUMMARY_LIMIT)).chain(
                console
                    .description
                    .as_deref()
                    .map(|text| (text, TEXT_LIMIT)),
            )
        }))
        .collect(),
        EventBody::ToolResult(tool) => vec![
            (tool.call_id.as_str(), TEXT_LIMIT),
            (tool.output.as_str(), TEXT_LIMIT),
        ],
        EventBody::ConsoleEnded(ended) => vec![(ended.call_id.as_str(), TEXT_LIMIT)],
        EventBody::Result(result) => result
            .summary
            .iter()
            .map(|summary| (summary.as_str(), TEXT_LIMIT))
            .collect(),
        EventBody::Status(status) => status
            .detail
            .iter()
            .map(|detail| (detail.as_str(), TEXT_LIMIT))
            .collect(),
    }
}
