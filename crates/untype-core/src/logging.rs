//! Logging backend: stderr + file (`~/.local/state/untype/logs/untype.log`)
//! + bounded in-memory ring buffer for the Debug panel's live log viewer.

use chrono::Local;
use env_filter::Builder as EnvFilterBuilder;
use log::{Level, LevelFilter, Log, Metadata, Record};
use once_cell::sync::OnceCell;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::Mutex;
use tokio::sync::broadcast;

use crate::paths;

const MAX_RING_ENTRIES: usize = 500;
const MAX_LOG_FILE_BYTES: u64 = 5 * 1024 * 1024;

pub static FILE_LOG_LEVEL: AtomicU8 = AtomicU8::new(LevelFilter::Debug as u8);
pub static LIVE_LOG_STREAMING: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LogEntry {
    pub timestamp: String,
    pub level: String,
    pub target: String,
    pub message: String,
}

struct UntypeLogger {
    console_filter: env_filter::Filter,
    file_path: PathBuf,
    file_lock: Mutex<()>,
    ring: Mutex<VecDeque<LogEntry>>,
    tx: broadcast::Sender<LogEntry>,
}

static LOGGER: OnceCell<UntypeLogger> = OnceCell::new();

fn level_filter_from_u8(value: u8) -> LevelFilter {
    match value {
        0 => LevelFilter::Off,
        1 => LevelFilter::Error,
        2 => LevelFilter::Warn,
        3 => LevelFilter::Info,
        4 => LevelFilter::Debug,
        _ => LevelFilter::Trace,
    }
}

fn build_console_filter() -> env_filter::Filter {
    let mut builder = EnvFilterBuilder::new();
    match std::env::var("RUST_LOG") {
        Ok(spec) if !spec.trim().is_empty() => {
            if builder.try_parse(&spec).is_err() {
                builder.filter_level(LevelFilter::Info);
            }
        }
        _ => {
            builder.filter_level(LevelFilter::Info);
        }
    }
    builder.build()
}

pub fn init_logging(file_level: LevelFilter) {
    FILE_LOG_LEVEL.store(file_level as u8, Ordering::Relaxed);
    let log_dir = paths::log_dir_path();
    let _ = fs::create_dir_all(&log_dir);
    let file_path = log_dir.join("untype.log");

    let (tx, _) = broadcast::channel(256);
    let logger = LOGGER.get_or_init(|| UntypeLogger {
        console_filter: build_console_filter(),
        file_path,
        file_lock: Mutex::new(()),
        ring: Mutex::new(VecDeque::with_capacity(MAX_RING_ENTRIES)),
        tx,
    });

    let _ = log::set_logger(logger);
    log::set_max_level(LevelFilter::Trace);
}

pub fn set_file_log_level(level: LevelFilter) {
    FILE_LOG_LEVEL.store(level as u8, Ordering::Relaxed);
}

pub fn set_live_log_streaming(enabled: bool) {
    LIVE_LOG_STREAMING.store(enabled, Ordering::Relaxed);
}

pub fn recent_logs() -> Vec<LogEntry> {
    LOGGER
        .get()
        .map(|l| l.ring.lock().unwrap_or_else(|e| e.into_inner()).iter().cloned().collect())
        .unwrap_or_default()
}

pub fn subscribe_logs() -> Option<broadcast::Receiver<LogEntry>> {
    LOGGER.get().map(|l| l.tx.subscribe())
}

impl Log for UntypeLogger {
    fn enabled(&self, metadata: &Metadata) -> bool {
        let file_max = level_filter_from_u8(FILE_LOG_LEVEL.load(Ordering::Relaxed));
        metadata.level() <= file_max || self.console_filter.enabled(metadata)
    }

    fn log(&self, record: &Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        let ts = Local::now().format("%H:%M:%S%.3f").to_string();
        let level_str = match record.level() {
            Level::Error => "ERROR",
            Level::Warn => "WARN",
            Level::Info => "INFO",
            Level::Debug => "DEBUG",
            Level::Trace => "TRACE",
        };
        let msg = format!("{}", record.args());
        let target = record.target().to_string();

        if self.console_filter.matches(record) {
            eprintln!("[{ts} {level_str} {target}] {msg}");
        }

        let file_max = level_filter_from_u8(FILE_LOG_LEVEL.load(Ordering::Relaxed));
        if record.level() <= file_max {
            let _guard = self.file_lock.lock().unwrap_or_else(|e| e.into_inner());
            if let Ok(meta) = fs::metadata(&self.file_path) {
                if meta.len() > MAX_LOG_FILE_BYTES {
                    let rotated = self.file_path.with_extension("log.1");
                    let _ = fs::rename(&self.file_path, rotated);
                }
            }
            if let Ok(mut f) = OpenOptions::new()
                .create(true)
                .append(true)
                .open(&self.file_path)
            {
                let _ = writeln!(f, "[{ts} {level_str} {target}] {msg}");
            }
        }

        let entry = LogEntry {
            timestamp: ts,
            level: level_str.to_string(),
            target,
            message: msg,
        };
        {
            let mut ring = self.ring.lock().unwrap_or_else(|e| e.into_inner());
            if ring.len() >= MAX_RING_ENTRIES {
                ring.pop_front();
            }
            ring.push_back(entry.clone());
        }
        if LIVE_LOG_STREAMING.load(Ordering::Relaxed) {
            let _ = self.tx.send(entry);
        }
    }

    fn flush(&self) {}
}
