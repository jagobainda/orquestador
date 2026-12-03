use std::collections::{HashMap, HashSet};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use chrono::{DateTime, Utc};
use orq_core::event::{EventBody, INPUT_SUMMARY_LIMIT, TEXT_LIMIT};
use orq_core::projection::WorkerRole;
use orq_core::secrets::contains_secret;
use orq_engine::providers::{
    AdapterError, CommandOutput, CommandRequest, CommandRunner, Environment, ObservedEvent,
    ObservedRun, ProcessSession, ProviderAdapter, ProviderIo, REGISTRY, RecordPayload,
    SessionRequest, SystemFiles, TranscriptContext, TranscriptLocation, TranscriptRecord,
    TranscriptSource, UreqLoopback,
};
use serde_json::{Value, json};
use uuid::Uuid;

mod antigravity;
mod claude;
mod codex;
mod kimi;

const CWD: &str = r"C:\proyectos\demo";
const RUN_ID: &str = "99999999-9999-4999-8999-999999999999";
const LAUNCH: &str = "launch:66666666-6666-4666-8666-666666666666";
const STARTED: &str = "2026-01-02T10:00:00Z";
const RECEIVED: &str = "2026-01-02T10:30:00Z";
const WHOLE: usize = usize::MAX;
const CHUNK_SIZES: [usize; 4] = [1, 7, 64, 4096];
const JUNK: &[&[u8]] = &[
    b"\xff\xfe sin utf-8\n",
    b"{\"type\":\"assistant\",\"event\":\"result\",\"message\":{\"content\":\"caf\xe9\"}}\n",
    b"{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"te\n",
    b"\r\n",
    b"\n",
    b"null\n",
    b"[]\n",
    b"texto libre\r\n",
    b"{\"type\":\"desconocido\",\"event\":\"desconocido\",\"role\":\"desconocido\"}\n",
];

pub fn fixture(path: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/transcripts/fixtures")
        .join(path)
}

pub fn offset_of(path: &Path, line_start: &str) -> u64 {
    fs::read_to_string(path)
        .unwrap()
        .find(line_start)
        .unwrap_or_else(|| panic!("{line_start} en {}", path.display())) as u64
}

struct NoCommands;

impl CommandRunner for NoCommands {
    fn run(&self, _request: &CommandRequest) -> Result<CommandOutput, AdapterError> {
        Err(AdapterError::Unsupported)
    }

    fn spawn(&self, _request: &SessionRequest) -> Result<Box<dyn ProcessSession>, AdapterError> {
        Err(AdapterError::Unsupported)
    }
}

struct Vendor {
    vars: HashMap<String, String>,
    home: Option<PathBuf>,
}

impl Environment for Vendor {
    fn var(&self, name: &str) -> Option<String> {
        self.vars.get(name).cloned()
    }

    fn home(&self) -> Option<PathBuf> {
        self.home.clone()
    }

    fn now(&self) -> DateTime<Utc> {
        RECEIVED.parse().unwrap()
    }
}

pub fn io(vars: &[(&str, &Path)], home: Option<&Path>) -> ProviderIo {
    ProviderIo {
        commands: Arc::new(NoCommands),
        http: Arc::new(UreqLoopback),
        files: Arc::new(SystemFiles),
        environment: Arc::new(Vendor {
            vars: vars
                .iter()
                .map(|(name, path)| ((*name).into(), path.to_str().unwrap().into()))
                .collect(),
            home: home.map(Path::to_owned),
        }),
    }
}

pub fn run(integration: &str, stdout: PathBuf, session: Option<&str>) -> ObservedRun {
    ObservedRun {
        run_id: Some(RUN_ID.parse().unwrap()),
        launch_id: None,
        integration: integration.into(),
        session_id: session.map(str::to_owned),
        cwd: PathBuf::from(CWD),
        started_at: STARTED.parse().unwrap(),
        stderr: stdout.with_extension("stderr.log"),
        stdout,
        report: None,
        outcome: None,
    }
}

pub fn context(provider: &str, agent: &str, role: WorkerRole, model: &str) -> TranscriptContext {
    TranscriptContext {
        run_id: RUN_ID.parse::<Uuid>().unwrap(),
        agent_id: agent.into(),
        parent_agent_id: (agent != "root").then(|| "root".into()),
        role: Some(role),
        provider: provider.into(),
        model: Some(model.into()),
        effort: Some("high".into()),
        received_at: RECEIVED.parse().unwrap(),
        correlation: HashMap::new(),
        consoles: HashMap::new(),
        held: Vec::new(),
    }
}

pub fn envelope(context: &TranscriptContext) -> Value {
    json!({
        "agentId": context.agent_id,
        "parentAgentId": context.parent_agent_id,
        "role": context.role,
        "provider": context.provider,
        "model": context.model,
        "effort": context.effort,
        "timestamp": RECEIVED,
        "timestampSource": "received",
    })
}

pub fn with(base: &Value, fields: Value) -> Value {
    let mut merged = base.clone();
    for (key, value) in fields.as_object().unwrap() {
        merged[key] = value.clone();
    }
    merged
}

pub fn event(base: &Value, id: impl Into<String>, kind: &str, content: Value) -> Value {
    with(
        base,
        json!({"id": id.into(), "kind": kind, "content": content}),
    )
}

pub fn at(event: Value, timestamp: &str) -> Value {
    with(
        &event,
        json!({"timestamp": timestamp, "timestampSource": "provider"}),
    )
}

pub fn record(source: &str, offset: u64, line: &[u8]) -> TranscriptRecord {
    let line = line.strip_suffix(b"\n").unwrap_or(line);
    let line = line.strip_suffix(b"\r").unwrap_or(line);
    let payload = match std::str::from_utf8(line) {
        Ok(text) => serde_json::from_str(text)
            .map(RecordPayload::Json)
            .unwrap_or_else(|_| RecordPayload::Text(text.into())),
        Err(_) => RecordPayload::Text(String::from_utf8_lossy(line).into_owned()),
    };
    TranscriptRecord {
        source: source.into(),
        offset,
        payload,
    }
}

pub struct Tail {
    identity: String,
    offset: u64,
    pending: Vec<u8>,
}

impl Tail {
    pub fn at(identity: &str, offset: u64) -> Self {
        Self {
            identity: identity.into(),
            offset,
            pending: Vec::new(),
        }
    }

    pub fn poll(&mut self, path: &Path) -> Vec<TranscriptRecord> {
        self.read(&fs::read(path).unwrap_or_default())
    }

    fn read(&mut self, bytes: &[u8]) -> Vec<TranscriptRecord> {
        let mut read = self.offset as usize + self.pending.len();
        if bytes.len() < read {
            self.offset = 0;
            self.pending.clear();
            read = 0;
        }
        self.pending.extend_from_slice(&bytes[read..]);
        let mut records = Vec::new();
        while let Some(end) = self.pending.iter().position(|byte| *byte == b'\n') {
            let line: Vec<u8> = self.pending.drain(..=end).collect();
            records.push(record(&self.identity, self.offset, &line));
            self.offset += line.len() as u64;
        }
        records
    }
}

pub fn append(path: &Path, bytes: &[u8]) {
    OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .and_then(|mut file| file.write_all(bytes))
        .unwrap();
}

pub fn normalize(
    adapter: &dyn ProviderAdapter,
    context: &mut TranscriptContext,
    records: &[TranscriptRecord],
) -> Vec<ObservedEvent> {
    records
        .iter()
        .flat_map(|record| adapter.normalize(record, context).unwrap())
        .collect()
}

pub fn view(observed: &ObservedEvent) -> Value {
    let mut value = serde_json::to_value(&observed.event).unwrap();
    let fields = value.as_object_mut().unwrap();
    fields.remove("runId");
    fields.remove("receivedAt");
    value
}

pub fn project(observed: &[ObservedEvent]) -> Vec<Value> {
    let mut published = HashSet::new();
    let mut order = Vec::new();
    let mut latest = HashMap::new();
    for item in observed {
        if !published.insert(item.dedup_key.clone()) {
            continue;
        }
        if !latest.contains_key(&item.event.id) {
            order.push(item.event.id.clone());
        }
        latest.insert(item.event.id.clone(), view(item));
    }
    order.iter().map(|id| latest[id].clone()).collect()
}

pub struct Feed {
    identity: String,
    bytes: Vec<u8>,
}

pub fn feeds(sources: &[TranscriptSource]) -> Vec<Feed> {
    let mut tailed: Vec<_> = sources
        .iter()
        .filter(|source| !matches!(source.location, TranscriptLocation::VendorLookup(_)))
        .collect();
    tailed.sort_by_key(|source| source.priority);
    tailed
        .into_iter()
        .map(|source| Feed {
            identity: source.identity.clone(),
            bytes: fs::read(source.location.path()).unwrap(),
        })
        .collect()
}

pub fn read_in_chunks(
    adapter: &dyn ProviderAdapter,
    feeds: &[Feed],
    chunk: usize,
    mut context: TranscriptContext,
) -> Vec<ObservedEvent> {
    let mut observed = Vec::new();
    for feed in feeds {
        let mut tail = Tail::at(&feed.identity, 0);
        let mut written = 0;
        while written < feed.bytes.len() {
            written = written.saturating_add(chunk).min(feed.bytes.len());
            let records = tail.read(&feed.bytes[..written]);
            observed.extend(normalize(adapter, &mut context, &records));
        }
    }
    observed
}

fn read_resumed_at_committed_offsets(
    adapter: &dyn ProviderAdapter,
    feeds: &[Feed],
    mut context: TranscriptContext,
) -> Vec<ObservedEvent> {
    let dir = tempfile::tempdir().unwrap();
    let mut observed = Vec::new();
    for (index, feed) in feeds.iter().enumerate() {
        let path = dir.path().join(format!("{index}.jsonl"));
        let (head, rest) = feed.bytes.split_at(feed.bytes.len() / 2);
        fs::write(&path, head).unwrap();
        let mut before = Tail::at(&feed.identity, 0);
        observed.extend(normalize(adapter, &mut context, &before.poll(&path)));
        let committed = before.offset;
        drop(before);
        append(&path, rest);
        let mut after = Tail::at(&feed.identity, committed);
        observed.extend(normalize(adapter, &mut context, &after.poll(&path)));
    }
    observed
}

fn read_with_junk_and_partial_tail(
    adapter: &dyn ProviderAdapter,
    feeds: &[Feed],
    mut context: TranscriptContext,
) -> Vec<ObservedEvent> {
    let dir = tempfile::tempdir().unwrap();
    let mut observed = Vec::new();
    for (index, feed) in feeds.iter().enumerate() {
        let path = dir.path().join(format!("{index}.jsonl"));
        let first_line = feed.bytes.split(|byte| *byte == b'\n').next().unwrap();
        fs::write(&path, &feed.bytes).unwrap();
        for junk in JUNK {
            append(&path, junk);
        }
        append(&path, first_line);
        let mut tail = Tail::at(&feed.identity, 0);
        observed.extend(normalize(adapter, &mut context, &tail.poll(&path)));
        let partial_start = tail.offset;
        append(&path, b"\n");
        let completed = tail.poll(&path);
        assert_eq!(completed.len(), 1, "{}", feed.identity);
        assert_eq!(completed[0].offset, partial_start, "{}", feed.identity);
    }
    observed
}

fn assert_consistent_duplicates(observed: &[ObservedEvent]) {
    let mut by_key: HashMap<&str, Value> = HashMap::new();
    for item in observed {
        let mut projection = view(item);
        let fields = projection.as_object_mut().unwrap();
        fields.remove("timestamp");
        fields.remove("timestampSource");
        let first = by_key
            .entry(&item.dedup_key)
            .or_insert_with(|| projection.clone());
        assert_eq!(*first, projection, "{}", item.dedup_key);
    }
}

pub fn assert_bounded_and_redacted(observed: &[ObservedEvent]) {
    for item in observed {
        let texts: Vec<(&str, usize)> = match &item.event.body {
            EventBody::Message(message) => vec![(&message.text, TEXT_LIMIT)],
            EventBody::ToolUse(tool) => [
                (&tool.call_id, TEXT_LIMIT),
                (&tool.name, TEXT_LIMIT),
                (&tool.input_summary, INPUT_SUMMARY_LIMIT),
            ]
            .into_iter()
            .map(|(text, limit)| (text.as_str(), limit))
            .chain(tool.console.iter().flat_map(|console| {
                std::iter::once((console.command.as_str(), INPUT_SUMMARY_LIMIT)).chain(
                    console
                        .description
                        .as_deref()
                        .map(|text| (text, TEXT_LIMIT)),
                )
            }))
            .collect(),
            EventBody::ToolResult(result) => {
                vec![(&result.call_id, TEXT_LIMIT), (&result.output, TEXT_LIMIT)]
            }
            EventBody::ConsoleEnded(ended) => vec![(&ended.call_id, TEXT_LIMIT)],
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
        };
        for (text, limit) in texts {
            assert!(text.len() <= limit, "{} > {limit}", text.len());
            assert!(!contains_secret(text), "{text}");
        }
    }
}

fn assert_sources(case: &Case, sources: &[TranscriptSource]) {
    let identities: Vec<_> = sources
        .iter()
        .map(|source| source.identity.as_str())
        .collect();
    let expected: Vec<_> = case.sources.iter().map(|(identity, _)| *identity).collect();
    assert_eq!(identities, expected);
    assert_eq!(
        sources[0],
        TranscriptSource {
            identity: "stdout".into(),
            priority: 0,
            location: TranscriptLocation::OwnedLog(case.run.stdout.clone()),
        }
    );
    for (source, (_, path)) in sources.iter().zip(&case.sources).skip(1) {
        let found = source.location.path();
        assert!(source.priority > 0, "{}", source.identity);
        assert!(matches!(
            source.location,
            TranscriptLocation::ExternalJsonl(_)
        ));
        assert!(found.is_absolute(), "{}", found.display());
        assert!(
            found
                .components()
                .all(|component| component != Component::ParentDir),
            "{}",
            found.display()
        );
        assert_eq!(
            fs::canonicalize(found).unwrap(),
            fs::canonicalize(path).unwrap()
        );
    }
}

pub struct Case {
    pub adapter: &'static dyn ProviderAdapter,
    pub run: ObservedRun,
    pub io: ProviderIo,
    pub context: TranscriptContext,
    pub sources: Vec<(&'static str, PathBuf)>,
    pub projection: Vec<Value>,
}

impl Case {
    pub fn new(
        integration: &str,
        run: ObservedRun,
        io: ProviderIo,
        context: TranscriptContext,
    ) -> Self {
        Self {
            adapter: REGISTRY.find(integration).unwrap(),
            run,
            io,
            context,
            sources: Vec::new(),
            projection: Vec::new(),
        }
    }

    pub fn feeds(&self) -> Vec<Feed> {
        feeds(
            &self
                .adapter
                .transcript_sources(&self.run, &self.io)
                .unwrap(),
        )
    }

    pub fn observe(&self) -> Vec<ObservedEvent> {
        read_in_chunks(self.adapter, &self.feeds(), WHOLE, self.context.clone())
    }

    pub fn check(&self) {
        let sources = self
            .adapter
            .transcript_sources(&self.run, &self.io)
            .unwrap();
        assert_sources(self, &sources);
        let feeds = feeds(&sources);
        let observed = read_in_chunks(self.adapter, &feeds, WHOLE, self.context.clone());
        assert_eq!(project(&observed), self.projection);
        assert_consistent_duplicates(&observed);
        assert_bounded_and_redacted(&observed);
        for chunk in CHUNK_SIZES {
            assert_eq!(
                read_in_chunks(self.adapter, &feeds, chunk, self.context.clone()),
                observed,
                "bloques de {chunk} bytes"
            );
        }
        assert_eq!(
            read_resumed_at_committed_offsets(self.adapter, &feeds, self.context.clone()),
            observed
        );
        assert_eq!(
            read_with_junk_and_partial_tail(self.adapter, &feeds, self.context.clone()),
            observed
        );
    }
}
