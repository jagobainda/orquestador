use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::Duration;

use chrono::Utc;
use orq_core::event::Event;
use uuid::Uuid;

use super::tail::Tail;
use crate::providers::{
    LaunchRequest, ObservedRun, ProviderAdapter, ProviderIo, TranscriptContext, TranscriptLocation,
};

const POLL: Duration = Duration::from_millis(400);
const AGENT_ID: &str = "trabajador";

pub type ProgressSink<'a> = &'a (dyn Fn(&Event) + Sync);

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

pub(super) struct Progress<'a> {
    adapter: &'a dyn ProviderAdapter,
    context: TranscriptContext,
    tails: Vec<Tail>,
    seen: HashSet<String>,
    sink: ProgressSink<'a>,
}

impl<'a> Progress<'a> {
    pub fn new(
        adapter: &'a dyn ProviderAdapter,
        io: &ProviderIo,
        run: &ObservedRun,
        provider: &str,
        request: &LaunchRequest,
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
        }
    }

    pub fn follow(mut self, stop: &Receiver<()>) {
        while stop.recv_timeout(POLL) == Err(RecvTimeoutError::Timeout) {
            self.poll(false);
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
                    if self.seen.insert(item.dedup_key) {
                        (self.sink)(&item.event);
                    }
                }
            }
        }
        advanced
    }
}
