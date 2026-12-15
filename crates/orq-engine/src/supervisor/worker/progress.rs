use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use chrono::Utc;
use orq_core::event::{Event, EventBody, Message, Speaker};
use uuid::Uuid;

use super::tail::Tail;
use crate::providers::{
    LaunchRequest, ObservedRun, ProviderAdapter, ProviderIo, TranscriptContext, TranscriptLocation,
};

const POLL: Duration = Duration::from_millis(400);
const DEFAULT_HEARTBEAT: Duration = Duration::from_secs(120);
const HEARTBEAT_ENV: &str = "ORQ_LATIDO_S";
const AGENT_ID: &str = "trabajador";
const TEXT_CHARS: usize = 1000;
const TOOL_CHARS: usize = 200;

pub type ProgressSink<'a> = &'a (dyn Fn(&str) + Sync);

pub fn one_line(text: &str, limit: usize) -> String {
    let line = text
        .split(|character: char| {
            character.is_whitespace()
                || character.is_control()
                || matches!(
                    character,
                    '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
                )
        })
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
    match line.char_indices().nth(limit) {
        Some((end, _)) => format!("{}…", &line[..end]),
        None => line,
    }
}

fn progress_line(event: &Event) -> Option<String> {
    match &event.body {
        EventBody::Message(Message {
            speaker: Speaker::Assistant,
            text,
            provisional: false,
        }) => Some(format!("asistente: {}", one_line(text, TEXT_CHARS))),
        EventBody::ToolUse(tool) => {
            let name = one_line(&tool.name, TOOL_CHARS);
            let input = tool
                .console
                .as_ref()
                .map_or(&tool.input_summary, |console| &console.command);
            Some(match one_line(input, TOOL_CHARS) {
                summary if summary.is_empty() => format!("herramienta: {name}"),
                summary => format!("herramienta: {name}: {summary}"),
            })
        }
        _ => None,
    }
}

fn heartbeat_interval(io: &ProviderIo) -> Duration {
    io.environment
        .var(HEARTBEAT_ENV)
        .and_then(|value| value.trim().parse::<u64>().ok())
        .filter(|seconds| *seconds > 0)
        .map_or(DEFAULT_HEARTBEAT, Duration::from_secs)
}

pub(super) struct Progress<'a> {
    adapter: &'a dyn ProviderAdapter,
    context: TranscriptContext,
    tails: Vec<Tail>,
    seen: HashSet<String>,
    sink: ProgressSink<'a>,
    started: Instant,
    last_line: Instant,
    heartbeat: Duration,
}

impl<'a> Progress<'a> {
    pub fn new(
        adapter: &'a dyn ProviderAdapter,
        io: &ProviderIo,
        run: &ObservedRun,
        provider: &str,
        request: &LaunchRequest,
        started: Instant,
        sink: ProgressSink<'a>,
    ) -> Self {
        let mut sources = adapter.transcript_sources(run, io).unwrap_or_default();
        sources.sort_by_key(|source| source.priority);
        let tails = sources
            .into_iter()
            .filter_map(|source| match source.location {
                TranscriptLocation::OwnedLog(path) => Some(Tail::new(source.identity, path)),
                _ => None,
            })
            .collect();
        Self {
            adapter,
            context: TranscriptContext {
                run_id: Uuid::nil(),
                agent_id: AGENT_ID.into(),
                parent_agent_id: None,
                role: Some(request.role),
                provider: provider.into(),
                model: Some(request.model.clone()),
                effort: request.effort.clone(),
                received_at: Utc::now(),
                correlation: HashMap::new(),
                consoles: HashMap::new(),
                held: Vec::new(),
            },
            tails,
            seen: HashSet::new(),
            sink,
            started,
            last_line: started,
            heartbeat: heartbeat_interval(io),
        }
    }

    pub fn follow(mut self, stop: &Receiver<()>) {
        loop {
            let wait = POLL.min(self.heartbeat.saturating_sub(self.last_line.elapsed()));
            if stop.recv_timeout(wait) != Err(RecvTimeoutError::Timeout) {
                break;
            }
            self.poll(false);
            if self.last_line.elapsed() >= self.heartbeat {
                let elapsed = self.started.elapsed().as_secs();
                (self.sink)(&format!("latido: {elapsed} s"));
                self.last_line = Instant::now();
            }
        }
        while self.poll(false) {}
        self.poll(true);
    }

    fn poll(&mut self, finish: bool) -> bool {
        self.context.received_at = Utc::now();
        let mut advanced = false;
        for tail in &mut self.tails {
            let records = if finish {
                tail.finish().map(|record| vec![record])
            } else {
                tail.poll()
            };
            let Some(records) = records else {
                continue;
            };
            advanced = true;
            for record in records {
                let observed = self
                    .adapter
                    .normalize(&record, &mut self.context)
                    .unwrap_or_default();
                for item in observed {
                    if self.seen.insert(item.dedup_key)
                        && let Some(line) = progress_line(&item.event)
                    {
                        (self.sink)(&line);
                        self.last_line = Instant::now();
                    }
                }
            }
        }
        advanced
    }
}
