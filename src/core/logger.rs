use chrono::Local;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use super::paths::portable_log_path;

const MAX_LOG_BYTES: u64 = 2 * 1024 * 1024;

struct LoggerState {
    path: PathBuf,
    file: Option<File>,
    written_bytes: u64,
}

static LOG_STATE: OnceLock<Mutex<LoggerState>> = OnceLock::new();

fn rotate_if_needed(path: &Path, max_bytes: u64) {
    if let Ok(meta) = fs::metadata(path) {
        if meta.len() > max_bytes {
            let old_path = path.with_extension("log.1");
            let _ = fs::remove_file(&old_path);
            let _ = fs::rename(path, &old_path);
        }
    }
}

fn open_log_file(path: &Path) -> (Option<File>, u64) {
    let f = OpenOptions::new().create(true).append(true).open(path).ok();
    let len = f
        .as_ref()
        .and_then(|file| file.metadata().ok())
        .map_or(0, |m| m.len());
    (f, len)
}

fn write_log_line(state: &mut LoggerState, line: &[u8], max_bytes: u64) {
    if state.written_bytes.saturating_add(line.len() as u64) > max_bytes {
        state.file.take();
        rotate_if_needed(&state.path, max_bytes);
        let (f, len) = open_log_file(&state.path);
        state.file = f;
        state.written_bytes = len;
    }
    if let Some(file) = state.file.as_mut() {
        if file.write_all(line).is_ok() {
            state.written_bytes = state.written_bytes.saturating_add(line.len() as u64);
        }
        let _ = file.flush();
    }
}

pub fn init_file_logger() {
    let log_path = portable_log_path();
    rotate_if_needed(&log_path, MAX_LOG_BYTES);
    let (file, written_bytes) = open_log_file(&log_path);
    let _ = LOG_STATE.set(Mutex::new(LoggerState {
        path: log_path,
        file,
        written_bytes,
    }));
}

pub fn write_log(level: &str, msg: &str) {
    let now = Local::now().format("%Y-%m-%d %H:%M:%S%.3f");
    let line = format!("[{now}] {level}: {msg}\n");
    if let Some(mutex) = LOG_STATE.get() {
        let mut guard = mutex.lock().unwrap_or_else(|e| e.into_inner());
        write_log_line(&mut guard, line.as_bytes(), MAX_LOG_BYTES);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_runtime_log_rotation() {
        let dir = std::env::temp_dir().join(format!("scrshot_log_rot_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let log_path = dir.join("scrshot.log");
        let (file, written_bytes) = open_log_file(&log_path);
        let mut st = LoggerState {
            path: log_path.clone(),
            file,
            written_bytes,
        };
        let chunk = vec![b'A'; 64];
        write_log_line(&mut st, &chunk, 100);
        write_log_line(&mut st, &chunk, 100);
        write_log_line(&mut st, &chunk, 100);
        assert!(log_path.exists());
        assert!(log_path.with_extension("log.1").exists() || st.written_bytes <= 128);
        drop(st);
        let _ = fs::remove_dir_all(&dir);
    }
}
