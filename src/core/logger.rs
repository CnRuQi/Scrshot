use chrono::Local;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::sync::{Mutex, OnceLock};

use super::paths::portable_log_path;

const MAX_LOG_BYTES: u64 = 2 * 1024 * 1024;

static LOG_FILE: OnceLock<Mutex<Option<File>>> = OnceLock::new();

pub fn init_file_logger() {
    let log_path = portable_log_path();
    if let Ok(meta) = fs::metadata(&log_path) {
        if meta.len() > MAX_LOG_BYTES {
            let old_path = log_path.with_extension("log.1");
            let _ = fs::remove_file(&old_path);
            let _ = fs::rename(&log_path, &old_path);
        }
    }
    let opened = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
        .ok();
    let _ = LOG_FILE.set(Mutex::new(opened));
}

pub fn write_log(level: &str, msg: &str) {
    let now = Local::now().format("%Y-%m-%d %H:%M:%S%.3f");
    let line = format!("[{now}] {level}: {msg}\n");
    if let Some(mutex) = LOG_FILE.get() {
        let mut guard = mutex.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(file) = guard.as_mut() {
            let _ = file.write_all(line.as_bytes());
            let _ = file.flush();
        }
    }
    #[cfg(debug_assertions)]
    eprint!("{line}");
}

#[macro_export]
macro_rules! log_debug {
    ($($arg:tt)*) => {
        $crate::core::logger::write_log("DEBUG", &format!($($arg)*))
    };
}

#[macro_export]
macro_rules! log_info {
    ($($arg:tt)*) => {
        $crate::core::logger::write_log("INFO", &format!($($arg)*))
    };
}

#[macro_export]
macro_rules! log_warn {
    ($($arg:tt)*) => {
        $crate::core::logger::write_log("WARN", &format!($($arg)*))
    };
}

#[macro_export]
macro_rules! log_error {
    ($($arg:tt)*) => {
        $crate::core::logger::write_log("CRIT", &format!($($arg)*))
    };
}
