//! A tiny append-only log file. stdout belongs to the UI, so everything worth
//! knowing after the fact (startup timing, ignored terminal requests, errors)
//! goes to `~/.config/dispatcher/dispatcher.log`.

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};

use crate::paths;

static LOG_FILE: OnceLock<Mutex<File>> = OnceLock::new();

pub fn init() -> Result<PathBuf> {
    let dir = paths::config_dir()?;
    fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    let path = dir.join("dispatcher.log");
    let file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .with_context(|| format!("opening log file {}", path.display()))?;
    let _ = LOG_FILE.set(Mutex::new(file));
    Ok(path)
}

pub fn log(message: impl AsRef<str>) {
    let Some(file) = LOG_FILE.get() else { return };
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let mut file = file.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let _ = writeln!(
        file,
        "{}.{:03} {}",
        now.as_secs(),
        now.subsec_millis(),
        message.as_ref()
    );
}
