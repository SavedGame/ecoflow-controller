//! Кольцевой логгер в $XDG_STATE_HOME/ecoflow-controller/ecoflow_v1.log
//! (fallback: ~/.local/state/ecoflow-controller/ecoflow_v1.log -> /tmp/ecoflow_v1.log).
//! Лимит размера: 128 КБ с обрезкой до 64 КБ по границе строки.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_LOG_BYTES: u64 = 128 * 1024;
const KEEP_LOG_BYTES: usize = 64 * 1024;

static LOG_LOCK: Mutex<()> = Mutex::new(());
static LOGGING_ENABLED: AtomicBool = AtomicBool::new(true);

pub fn set_enabled(enabled: bool) {
    LOGGING_ENABLED.store(enabled, Ordering::Relaxed);
}

pub fn is_enabled() -> bool {
    LOGGING_ENABLED.load(Ordering::Relaxed)
}

pub fn state_dir() -> PathBuf {
    if let Ok(xdg) = std::env::var("XDG_STATE_HOME") {
        if !xdg.trim().is_empty() {
            return PathBuf::from(xdg).join("ecoflow-controller");
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        if !home.trim().is_empty() {
            return PathBuf::from(home)
                .join(".local")
                .join("state")
                .join("ecoflow-controller");
        }
    }
    PathBuf::from("/tmp")
}

pub fn log_path() -> PathBuf {
    let dir = state_dir();
    if fs::create_dir_all(&dir).is_ok() {
        dir.join("ecoflow_v1.log")
    } else {
        PathBuf::from("/tmp/ecoflow_v1.log")
    }
}

fn utc_timestamp() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let h = rem / 3600;
    let m = (rem % 3600) / 60;
    let s = rem % 60;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mo = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if mo <= 2 { y + 1 } else { y };
    format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}Z", y, mo, d, h, m, s)
}

pub fn log(level: &str, msg: &str) {
    if !is_enabled() {
        return;
    }
    let Ok(_guard) = LOG_LOCK.lock() else {
        return;
    };
    let path = log_path();
    if let Ok(meta) = fs::metadata(&path) {
        if meta.len() > MAX_LOG_BYTES {
            if let Ok(bytes) = fs::read(&path) {
                let start = bytes.len().saturating_sub(KEEP_LOG_BYTES);
                let slice = match bytes[start..].iter().position(|&b| b == b'\n') {
                    Some(pos) => &bytes[start + pos + 1..],
                    None => &bytes[start..],
                };
                let _ = fs::write(&path, slice);
            }
        }
    }
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(f, "[{}] [{}] {}", utc_timestamp(), level, msg);
    }
}

pub fn info(msg: &str) {
    log("INFO", msg);
}

pub fn warn(msg: &str) {
    log("WARN", msg);
}

pub fn err(msg: &str) {
    log("ERR", msg);
}

pub fn ensure_log_exists() -> PathBuf {
    let path = log_path();
    if !path.exists() {
        let _ = OpenOptions::new().create(true).append(true).open(&path);
    }
    path
}
