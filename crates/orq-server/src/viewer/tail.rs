use std::fs::{self, File, Metadata};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use orq_engine::providers::{RecordPayload, TranscriptRecord};

const LINE_LIMIT: usize = 16 << 20;
const BATCH_LIMIT: u64 = 4 << 20;
const HEAD_LIMIT: usize = 1024;
const LONG_LINE: &str = "Se descartó una línea de transcripción de más de 16 MiB.";
#[cfg(windows)]
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;

pub(super) struct Tail {
    pub identity: String,
    pub path: PathBuf,
    offset: u64,
    position: u64,
    pending: Vec<u8>,
    discarding: bool,
    head: Vec<u8>,
}

impl Tail {
    pub fn new(identity: String, path: PathBuf) -> Self {
        Self {
            identity,
            path,
            offset: 0,
            position: 0,
            pending: Vec::new(),
            discarding: false,
            head: Vec::new(),
        }
    }

    pub fn poll(&mut self) -> Vec<TranscriptRecord> {
        if !is_plain_file(&self.path) {
            return Vec::new();
        }
        let Ok(mut file) = File::open(&self.path) else {
            return Vec::new();
        };
        let Ok(length) = file.metadata().map(|metadata| metadata.len()) else {
            return Vec::new();
        };
        if length < self.position || !self.same_head(&mut file) {
            *self = Self::new(std::mem::take(&mut self.identity), self.path.clone());
        }
        let mut chunk = Vec::new();
        let read = file
            .seek(SeekFrom::Start(self.position))
            .and_then(|_| file.take(BATCH_LIMIT).read_to_end(&mut chunk));
        match read {
            Ok(_) => self.consume(&chunk),
            Err(_) => Vec::new(),
        }
    }

    fn same_head(&self, file: &mut File) -> bool {
        let mut current = Vec::with_capacity(self.head.len());
        file.by_ref()
            .take(self.head.len() as u64)
            .read_to_end(&mut current)
            .is_ok_and(|_| current == self.head)
    }

    fn consume(&mut self, chunk: &[u8]) -> Vec<TranscriptRecord> {
        let start = self.position;
        let missing_head = HEAD_LIMIT.saturating_sub(self.head.len()).min(chunk.len());
        self.head.extend_from_slice(&chunk[..missing_head]);
        self.position += chunk.len() as u64;
        let mut records = Vec::new();
        let mut from = 0;
        for end in chunk
            .iter()
            .enumerate()
            .filter_map(|(index, byte)| (*byte == b'\n').then_some(index))
        {
            if !self.discarding {
                self.pending.extend_from_slice(&chunk[from..=end]);
                if self.pending.len() > LINE_LIMIT + 1 {
                    eprintln!("{LONG_LINE}");
                } else {
                    records.push(record(&self.identity, self.offset, &self.pending));
                }
                self.pending.clear();
            }
            self.discarding = false;
            from = end + 1;
            self.offset = start + from as u64;
        }
        if !self.discarding {
            self.pending.extend_from_slice(&chunk[from..]);
            if self.pending.len() > LINE_LIMIT {
                eprintln!("{LONG_LINE}");
                self.pending.clear();
                self.discarding = true;
            }
        }
        records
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

pub(super) fn is_plain_file(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_file() && !is_reparse(&metadata))
}

#[cfg(windows)]
fn is_reparse(metadata: &Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;

    metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

#[cfg(not(windows))]
fn is_reparse(_metadata: &Metadata) -> bool {
    false
}
