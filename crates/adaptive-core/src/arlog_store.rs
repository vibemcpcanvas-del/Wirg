//! Dedicated logging-only storage module for Adaptive Runner's custom `.arlog` format.
//!
//! Architecture (zero interference with real-time motor / profiling loops):
//! - **Non-blocking Bounded MPSC Channel (`sync_channel(1024)`) + Dedicated Writer Thread**:
//!   Callers (`habit_profiler`, `runner`) enqueue records via lock-free `try_send`; disk I/O,
//!   batch `sync_data()`, and rotation happen exclusively on the background `arlog-writer` thread.
//! - **Custom `.arlog` Append-Only WAL Format**:
//!   - Header line: `ARLOG\t1\tadaptive-runner-telemetry`
//!   - Record line: `ARLOG1|<seq>|<crc32_hex>|<json_payload>\n`
//! - **Crash Safety**: Every line carries an IEEE CRC32 checksum; partial/truncated tail lines
//!   from sudden power loss fail checksum verification and are safely skipped on reopen.
//! - **Automatic Size Rotation + Gzip Archiving**:
//!   When the active `.arlog` file reaches `max_active_bytes` (default 10 MiB), the writer thread
//!   atomically compresses it into `archive/session-<ts_ms>-<seq>.arlog.gz` and opens a fresh
//!   active `.arlog` file without dropping subsequent records.

use flate2::write::GzEncoder;
use flate2::Compression;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::VecDeque;
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, SyncSender, TrySendError};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{SystemTime, UNIX_EPOCH};
use thiserror::Error;
use uuid::Uuid;

pub const ARLOG_EXTENSION: &str = "arlog";
pub const ARLOG_HEADER: &str = "ARLOG\t1\tadaptive-runner-telemetry";
pub const DEFAULT_MAX_ACTIVE_BYTES: u64 = 10 * 1024 * 1024; // 10 MiB
const RECORD_PREFIX: &str = "ARLOG1";
const WRITER_CHANNEL_CAPACITY: usize = 1024;
const RECENT_RING_CAPACITY: usize = 512;
const BATCH_SYNC_INTERVAL: usize = 16;

#[derive(Debug, Error)]
pub enum ArlogError {
    #[error("arlog io error: {0}")]
    Io(#[from] io::Error),
    #[error("arlog json error: {0}")]
    Json(#[from] serde_json::Error),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArlogStream {
    HabitKey,
    HabitMouse,
    CadenceMetric,
    ProfileSnapshot,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ArlogRecord {
    pub seq: u64,
    pub ts_ms: u64,
    pub stream: ArlogStream,
    pub payload: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ArlogStats {
    pub file_path: String,
    pub record_count: u64,
    pub skipped_corrupt_lines: u64,
    pub enabled: bool,
    #[serde(default)]
    pub dropped_events: u64,
    #[serde(default)]
    pub rotated_archive_count: u64,
}

enum WriterCmd {
    Append(ArlogRecord),
    Flush(mpsc::Sender<()>),
    Shutdown,
}

struct SharedCounters {
    enabled: AtomicBool,
    next_seq: AtomicU64,
    record_count: AtomicU64,
    skipped_corrupt_lines: AtomicU64,
    dropped_events: AtomicU64,
    rotated_archive_count: AtomicU64,
}

/// Thread-safe, non-blocking, append-only `.arlog` telemetry logger backed by a dedicated
/// background I/O thread with automatic size-based gzip rotation.
pub struct ArlogLogger {
    path: PathBuf,
    counters: Arc<SharedCounters>,
    recent_ring: Arc<Mutex<VecDeque<ArlogRecord>>>,
    tx: SyncSender<WriterCmd>,
    worker: Mutex<Option<JoinHandle<()>>>,
}

impl ArlogLogger {
    /// Opens or creates `<path>` with the default 10 MiB rotation threshold.
    pub fn open(path: impl AsRef<Path>, enabled_by_default: bool) -> Result<Self, ArlogError> {
        Self::open_with_max_bytes(path, enabled_by_default, DEFAULT_MAX_ACTIVE_BYTES)
    }

    /// Opens or creates `<path>` with a custom rotation threshold (useful for tests).
    pub fn open_with_max_bytes(
        path: impl AsRef<Path>,
        enabled_by_default: bool,
        max_active_bytes: u64,
    ) -> Result<Self, ArlogError> {
        let path = path.as_ref().to_path_buf();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }

        let (record_count, last_seq, skipped_corrupt_lines) = if path.exists() {
            Self::scan_existing(&path)?
        } else {
            create_fresh_arlog_file(&path)?;
            (0, 0, 0)
        };

        let archive_dir = archive_dir_for(&path);
        let initial_archives = count_existing_archives(&archive_dir);
        let initial_size = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);

        let counters = Arc::new(SharedCounters {
            enabled: AtomicBool::new(enabled_by_default),
            next_seq: AtomicU64::new(last_seq + 1),
            record_count: AtomicU64::new(record_count),
            skipped_corrupt_lines: AtomicU64::new(skipped_corrupt_lines),
            dropped_events: AtomicU64::new(0),
            rotated_archive_count: AtomicU64::new(initial_archives),
        });

        let (tx, rx) = mpsc::sync_channel::<WriterCmd>(WRITER_CHANNEL_CAPACITY);
        let worker_path = path.clone();
        let worker_counters = Arc::clone(&counters);
        let rotation_limit = max_active_bytes.max(512);

        let handle = thread::Builder::new()
            .name("arlog-writer".into())
            .spawn(move || {
                writer_thread_loop(
                    worker_path,
                    archive_dir,
                    rotation_limit,
                    initial_size,
                    worker_counters,
                    rx,
                );
            })?;

        Ok(Self {
            path,
            counters,
            recent_ring: Arc::new(Mutex::new(VecDeque::with_capacity(RECENT_RING_CAPACITY))),
            tx,
            worker: Mutex::new(Some(handle)),
        })
    }

    /// Phase 21 (RT-25): Non-panicking disabled in-memory fallback logger when disk is unavailable.
    pub fn disabled_fallback(path: PathBuf) -> Self {
        let (tx, _rx) = mpsc::sync_channel::<WriterCmd>(1);
        let counters = Arc::new(SharedCounters {
            enabled: AtomicBool::new(false),
            next_seq: AtomicU64::new(1),
            record_count: AtomicU64::new(0),
            skipped_corrupt_lines: AtomicU64::new(0),
            dropped_events: AtomicU64::new(0),
            rotated_archive_count: AtomicU64::new(0),
        });
        Self {
            path,
            counters,
            recent_ring: Arc::new(Mutex::new(VecDeque::with_capacity(RECENT_RING_CAPACITY))),
            tx,
            worker: Mutex::new(None),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn set_enabled(&self, enabled: bool) {
        self.counters.enabled.store(enabled, Ordering::Release);
        if !enabled {
            let _ = self.flush();
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.counters.enabled.load(Ordering::Acquire)
    }

    pub fn stats(&self) -> ArlogStats {
        ArlogStats {
            file_path: self.path.to_string_lossy().to_string(),
            record_count: self.counters.record_count.load(Ordering::Acquire),
            skipped_corrupt_lines: self.counters.skipped_corrupt_lines.load(Ordering::Acquire),
            enabled: self.counters.enabled.load(Ordering::Acquire),
            dropped_events: self.counters.dropped_events.load(Ordering::Acquire),
            rotated_archive_count: self.counters.rotated_archive_count.load(Ordering::Acquire),
        }
    }

    /// Non-blocking enqueue into the dedicated writer thread.
    /// Never blocks real-time callers; drops and counts if the 1024-slot queue is saturated.
    pub fn append(
        &self,
        stream: ArlogStream,
        payload: Value,
    ) -> Result<Option<ArlogRecord>, ArlogError> {
        if !self.counters.enabled.load(Ordering::Acquire) {
            return Ok(None);
        }

        let seq = self.counters.next_seq.fetch_add(1, Ordering::AcqRel);
        let record = ArlogRecord {
            seq,
            ts_ms: now_ms(),
            stream,
            payload,
        };

        match self.tx.try_send(WriterCmd::Append(record.clone())) {
            Ok(()) => {
                self.counters.record_count.fetch_add(1, Ordering::Release);
                if let Ok(mut ring) = self.recent_ring.lock() {
                    if ring.len() >= RECENT_RING_CAPACITY {
                        ring.pop_front();
                    }
                    ring.push_back(record.clone());
                }
                Ok(Some(record))
            }
            Err(TrySendError::Full(_)) | Err(TrySendError::Disconnected(_)) => {
                self.counters.dropped_events.fetch_add(1, Ordering::Relaxed);
                Ok(None)
            }
        }
    }

    /// Synchronization barrier guaranteeing all previously enqueued records have been
    /// written and `sync_data()`'d to disk by the writer thread.
    pub fn flush(&self) -> Result<(), ArlogError> {
        let (ack_tx, ack_rx) = mpsc::channel();
        if self.tx.send(WriterCmd::Flush(ack_tx)).is_ok() {
            let _ = ack_rx.recv();
        }
        Ok(())
    }

    /// Reads up to the newest `limit` valid records from the active `.arlog` file,
    /// optionally filtered by `stream`. Corrupted or truncated lines are skipped.
    pub fn read_recent(
        &self,
        stream_filter: Option<ArlogStream>,
        limit: usize,
    ) -> Result<Vec<ArlogRecord>, ArlogError> {
        // Phase 24 (RT-11): Serve recent records directly from the O(1) non-blocking 512-slot
        // ring buffer when populated, avoiding blocking flush() + full 10 MiB file scans on IPC.
        if let Ok(ring) = self.recent_ring.lock() {
            if !ring.is_empty() {
                let mut out: Vec<ArlogRecord> = ring
                    .iter()
                    .filter(|rec| stream_filter.map(|s| s == rec.stream).unwrap_or(true))
                    .cloned()
                    .collect();
                if limit > 0 && out.len() > limit {
                    let start = out.len() - limit;
                    out.drain(0..start);
                }
                return Ok(out);
            }
        }
        self.flush()?;
        if !self.path.exists() {
            return Ok(Vec::new());
        }
        let file = File::open(&self.path)?;
        let reader = BufReader::new(file);
        let mut records = Vec::new();
        for line in reader.lines() {
            let line = match line {
                Ok(l) => l,
                Err(_) => continue,
            };
            if let Some(rec) = decode_record_line(&line) {
                if stream_filter.map(|s| s == rec.stream).unwrap_or(true) {
                    records.push(rec);
                }
            }
        }
        if limit > 0 && records.len() > limit {
            let start = records.len() - limit;
            records.drain(0..start);
        }
        Ok(records)
    }

    fn scan_existing(path: &Path) -> Result<(u64, u64, u64), ArlogError> {
        let file = File::open(path)?;
        let reader = BufReader::new(file);
        let mut count = 0u64;
        let mut last_seq = 0u64;
        let mut skipped = 0u64;

        for (idx, line) in reader.lines().enumerate() {
            let line = match line {
                Ok(l) => l,
                Err(_) => {
                    skipped += 1;
                    continue;
                }
            };
            let trimmed = line.trim();
            if trimmed.is_empty() || (idx == 0 && trimmed.starts_with("ARLOG\t")) {
                continue;
            }
            match decode_record_line(trimmed) {
                Some(rec) => {
                    count += 1;
                    if rec.seq > last_seq {
                        last_seq = rec.seq;
                    }
                }
                None => {
                    skipped += 1;
                }
            }
        }
        Ok((count, last_seq, skipped))
    }
}

impl Drop for ArlogLogger {
    fn drop(&mut self) {
        let _ = self.tx.send(WriterCmd::Shutdown);
        if let Ok(mut guard) = self.worker.lock() {
            if let Some(handle) = guard.take() {
                let _ = handle.join();
            }
        }
    }
}

fn writer_thread_loop(
    path: PathBuf,
    archive_dir: PathBuf,
    max_active_bytes: u64,
    mut current_size: u64,
    counters: Arc<SharedCounters>,
    rx: mpsc::Receiver<WriterCmd>,
) {
    let mut file = OpenOptions::new().create(true).append(true).open(&path).ok();
    let mut pending_since_sync = 0usize;

    while let Ok(cmd) = rx.recv() {
        match cmd {
            WriterCmd::Append(record) => {
                let encoded = match encode_record_line(&record) {
                    Ok(line) => line,
                    Err(_) => continue,
                };
                if file.is_none() {
                    file = OpenOptions::new().create(true).append(true).open(&path).ok();
                }
                if let Some(ref mut f) = file {
                    let bytes = encoded.as_bytes();
                    if f.write_all(bytes).is_ok() && f.write_all(b"\n").is_ok() {
                        current_size = current_size.saturating_add(bytes.len() as u64 + 1);
                        pending_since_sync += 1;
                        if pending_since_sync >= BATCH_SYNC_INTERVAL
                            || matches!(record.stream, ArlogStream::ProfileSnapshot)
                        {
                            let _ = f.flush();
                            let _ = f.sync_data();
                            pending_since_sync = 0;
                        }
                    }
                }

                if current_size >= max_active_bytes {
                    if let Some(mut f) = file.take() {
                        let _ = f.flush();
                        let _ = f.sync_data();
                    }
                    if rotate_active_to_gzip(&path, &archive_dir, record.seq).is_ok() {
                        counters
                            .rotated_archive_count
                            .fetch_add(1, Ordering::Release);
                        current_size = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
                    }
                    file = OpenOptions::new().create(true).append(true).open(&path).ok();
                    pending_since_sync = 0;
                }
            }
            WriterCmd::Flush(ack) => {
                if let Some(ref mut f) = file {
                    let _ = f.flush();
                    let _ = f.sync_data();
                }
                pending_since_sync = 0;
                let _ = ack.send(());
            }
            WriterCmd::Shutdown => {
                if let Some(ref mut f) = file {
                    let _ = f.flush();
                    let _ = f.sync_data();
                }
                break;
            }
        }
    }
}

fn create_fresh_arlog_file(path: &Path) -> io::Result<()> {
    let mut file = File::create(path)?;
    writeln!(file, "{ARLOG_HEADER}")?;
    file.sync_all()?;
    Ok(())
}

fn archive_dir_for(active_path: &Path) -> PathBuf {
    active_path
        .parent()
        .unwrap_or_else(|| Path::new("."))
        .join("archive")
}

fn count_existing_archives(archive_dir: &Path) -> u64 {
    let Ok(entries) = fs::read_dir(archive_dir) else {
        return 0;
    };
    entries
        .flatten()
        .filter(|e| {
            e.file_name()
                .to_str()
                .map(|n| n.ends_with(".arlog.gz"))
                .unwrap_or(false)
        })
        .count() as u64
}

fn rotate_active_to_gzip(active_path: &Path, archive_dir: &Path, last_seq: u64) -> io::Result<()> {
    fs::create_dir_all(archive_dir)?;
    let stem = active_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("session");
    // Phase 24 (RT-11): Atomically move active -> staging BEFORE gzip compression so Windows
    // ERROR_SHARING_VIOLATION aborts cleanly with 0 duplicate .arlog.gz archives.
    let staging_path = active_path.with_file_name(format!(".staging-{}.arlog", Uuid::new_v4()));
    fs::rename(active_path, &staging_path)?;
    create_fresh_arlog_file(active_path)?;

    let final_name = format!("{stem}-{}-{last_seq}.{ARLOG_EXTENSION}.gz", now_ms());
    let final_path = archive_dir.join(final_name);
    let tmp_path = archive_dir.join(format!(".rotate-{}.tmp", Uuid::new_v4()));

    let write_res = (|| -> io::Result<()> {
        let mut src = File::open(&staging_path)?;
        let dst = File::create(&tmp_path)?;
        let mut encoder = GzEncoder::new(dst, Compression::fast());
        io::copy(&mut src, &mut encoder)?;
        let dst_file = encoder.finish()?;
        dst_file.sync_all()?;
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        let _ = fs::remove_file(&staging_path);
        return Err(err);
    }
    if let Err(err) = fs::rename(&tmp_path, &final_path) {
        let _ = fs::remove_file(&tmp_path);
        let _ = fs::remove_file(&staging_path);
        return Err(err);
    }
    let _ = fs::remove_file(&staging_path);
    Ok(())
}

pub fn encode_record_line(record: &ArlogRecord) -> Result<String, ArlogError> {
    let json = serde_json::to_string(record)?;
    let crc = crc32_ieee(json.as_bytes());
    Ok(format!("{RECORD_PREFIX}|{}|{:08x}|{json}", record.seq, crc))
}

pub fn decode_record_line(line: &str) -> Option<ArlogRecord> {
    let trimmed = line.trim();
    let mut parts = trimmed.splitn(4, '|');
    let magic = parts.next()?;
    if magic != RECORD_PREFIX {
        return None;
    }
    let seq_str = parts.next()?;
    let crc_hex = parts.next()?;
    let json_str = parts.next()?;

    let expected_seq: u64 = seq_str.parse().ok()?;
    let expected_crc: u32 = u32::from_str_radix(crc_hex, 16).ok()?;
    if crc32_ieee(json_str.as_bytes()) != expected_crc {
        return None;
    }
    let record: ArlogRecord = serde_json::from_str(json_str).ok()?;
    if record.seq != expected_seq {
        return None;
    }
    Some(record)
}

/// Pure-Rust IEEE 802.3 CRC32 (no external crate dependency).
pub fn crc32_ieee(bytes: &[u8]) -> u32 {
    let mut crc: u32 = 0xFFFF_FFFF;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::read::GzDecoder;
    use std::io::Read;
    use tempfile::TempDir;

    #[test]
    fn arlog_round_trip_and_crash_tail_recovery() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("telemetry.arlog");

        {
            let logger = ArlogLogger::open(&path, true).unwrap();
            logger
                .append(
                    ArlogStream::HabitKey,
                    serde_json::json!({"key": "d", "dwell_ms": 62.0}),
                )
                .unwrap();
            logger
                .append(
                    ArlogStream::CadenceMetric,
                    serde_json::json!({"robotic_risk": 0.22}),
                )
                .unwrap();
            logger.flush().unwrap();
        }

        // Simulate abrupt power loss leaving a truncated/corrupted tail line.
        let mut raw = OpenOptions::new().append(true).open(&path).unwrap();
        writeln!(raw, "ARLOG1|3|deadbeef|{{\"partial\":tru").unwrap();
        drop(raw);

        let reopened = ArlogLogger::open(&path, true).unwrap();
        let stats = reopened.stats();
        assert_eq!(stats.record_count, 2);
        assert_eq!(stats.skipped_corrupt_lines, 1);

        let cadence = reopened
            .read_recent(Some(ArlogStream::CadenceMetric), 10)
            .unwrap();
        assert_eq!(cadence.len(), 1);
        assert_eq!(cadence[0].seq, 2);
    }

    #[test]
    fn arlog_rotates_into_valid_gzip_archive_when_size_limit_reached() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("session.arlog");
        let logger = ArlogLogger::open_with_max_bytes(&path, true, 600).unwrap();

        for i in 0..20 {
            logger
                .append(
                    ArlogStream::CadenceMetric,
                    serde_json::json!({"index": i, "robotic_risk_score": 0.18, "note": "rotation-check"}),
                )
                .unwrap();
        }
        logger.flush().unwrap();

        let stats = logger.stats();
        assert!(stats.rotated_archive_count >= 1);
        assert_eq!(stats.dropped_events, 0);

        let archive_dir = dir.path().join("archive");
        let gz_file = fs::read_dir(&archive_dir)
            .unwrap()
            .flatten()
            .find(|e| e.file_name().to_string_lossy().ends_with(".arlog.gz"))
            .expect("expected rotated .arlog.gz archive");

        let mut decoder = GzDecoder::new(File::open(gz_file.path()).unwrap());
        let mut decompressed = String::new();
        decoder.read_to_string(&mut decompressed).unwrap();
        assert!(decompressed.starts_with(ARLOG_HEADER));
        let valid_count = decompressed
            .lines()
            .filter_map(decode_record_line)
            .count();
        assert!(valid_count >= 1);
    }

    #[test]
    fn disabled_logger_drops_appends_cleanly() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("disabled.arlog");
        let logger = ArlogLogger::open(&path, false).unwrap();
        let appended = logger
            .append(ArlogStream::HabitKey, serde_json::json!({"key": "a"}))
            .unwrap();
        assert!(appended.is_none());
        logger.flush().unwrap();
        assert_eq!(logger.stats().record_count, 0);
    }
}
