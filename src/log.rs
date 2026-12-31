//! Tiny append-only daemon log: `~/.local/state/tinydict/daemon.log` (rotated to
//! `.old` past 1 MiB on startup). Also echoes to stderr with `--verbose`.

use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

static START: OnceLock<Instant> = OnceLock::new();
static VERBOSE: AtomicBool = AtomicBool::new(false);
static LOG_PATH: OnceLock<Option<PathBuf>> = OnceLock::new();

fn state_dir() -> PathBuf {
    if let Some(x) = std::env::var_os("XDG_STATE_HOME").filter(|x| !x.is_empty()) {
        return PathBuf::from(x).join("tinydict");
    }
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    home.join(".local").join("state").join("tinydict")
}

pub fn is_initialized() -> bool {
    LOG_PATH.get().is_some()
}

pub fn init(verbose: bool) {
    VERBOSE.store(verbose, Ordering::Relaxed);
    START.get_or_init(Instant::now);
    let path = LOG_PATH.get_or_init(|| {
        let dir = state_dir();
        if std::fs::create_dir_all(&dir).is_err() {
            return None;
        }
        let p = dir.join("daemon.log");
        if let Ok(md) = std::fs::metadata(&p) {
            if md.len() > 1024 * 1024 {
                let _ = std::fs::rename(&p, dir.join("daemon.log.old"));
            }
        }
        Some(p)
    });
    if let Some(p) = path {
        if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(p) {
            let _ = f.write_all(format!("--- tinydict {} starting ---\n", env!("CARGO_PKG_VERSION")).as_bytes());
        }
    }
}

pub fn log(msg: &str) {
    let t = START.get_or_init(Instant::now).elapsed().as_secs_f64();
    let line = format!("[{t:8.3}] {msg}\n");
    if let Some(Some(p)) = LOG_PATH.get() {
        if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(p) {
            let _ = f.write_all(line.as_bytes());
        }
    }
    if VERBOSE.load(Ordering::Relaxed) {
        eprint!("{line}");
    }
}

#[macro_export]
macro_rules! log {
    ($($arg:tt)*) => { $crate::log::log(&format!($($arg)*)) };
}
