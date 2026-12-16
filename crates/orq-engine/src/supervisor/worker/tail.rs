use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;

use crate::providers::{RecordPayload, TranscriptRecord};
use crate::supervisor::process::LINE_LIMIT;

const BATCH_LIMIT: u64 = 4 << 20;

pub(super) struct Tail {
    identity: String,
    path: PathBuf,
    position: u64,
    line_start: u64,
    line: Vec<u8>,
    discarding: bool,
}

impl Tail {
    pub fn new(identity: String, path: PathBuf) -> Self {
        Self {
            identity,
            path,
            position: 0,
            line_start: 0,
            line: Vec::new(),
            discarding: false,
        }
    }

    pub fn poll(&mut self) -> Option<Vec<TranscriptRecord>> {
        let mut chunk = Vec::new();
        File::open(&self.path)
            .and_then(|mut file| {
                file.seek(SeekFrom::Start(self.position))?;
                file.take(BATCH_LIMIT).read_to_end(&mut chunk)
            })
            .ok()
            .filter(|&read| read > 0)?;
        let mut records = Vec::new();
        for piece in chunk.split_inclusive(|byte| *byte == b'\n') {
            self.position += piece.len() as u64;
            if !self.discarding {
                self.line.extend_from_slice(piece);
                if self.line.len() > LINE_LIMIT + 1 {
                    self.line.clear();
                    self.discarding = true;
                }
            }
            if piece.ends_with(b"\n") {
                if !self.discarding {
                    records.push(record(&self.identity, self.line_start, &self.line));
                }
                self.line.clear();
                self.discarding = false;
                self.line_start = self.position;
            }
        }
        Some(records)
    }

    pub fn finish(&mut self) -> Option<TranscriptRecord> {
        let line = std::mem::take(&mut self.line);
        if self.discarding || line.is_empty() || line.len() > LINE_LIMIT {
            return None;
        }
        let record = record(&self.identity, self.line_start, &line);
        matches!(record.payload, RecordPayload::Json(_)).then_some(record)
    }
}

fn record(source: &str, offset: u64, line: &[u8]) -> TranscriptRecord {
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
