//! Puts text on the macOS clipboard.
//!
//! This uses pbcopy, not OSC 52 to iTerm2: iTerm2 drops OSC 52 without a word
//! unless "Applications in terminal may access clipboard" is on, and it's off by
//! default. pbcopy always works for a local session.

use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};

use anyhow::{Context, Result, bail};

use crate::app_event::AppEvent;
use crate::logging::log;

const PBCOPY: &str = "/usr/bin/pbcopy";

/// Text for the clipboard, and what copied it (for the log).
struct Copy {
    text: String,
    source: String,
}

/// Hands copies to one clipboard thread, so a slow pbcopy never holds up the
/// UI and copies land in the order they were made.
pub struct Clipboard {
    copies: Sender<Copy>,
}

impl Clipboard {
    /// Starts the clipboard thread. A copy that fails comes back as
    /// [`AppEvent::CopyFailed`]. The thread ends when the `Clipboard` is dropped.
    pub fn start(app_events: Sender<AppEvent>) -> Result<Self> {
        let (copies, waiting) = mpsc::channel();
        std::thread::Builder::new()
            .name("clipboard".into())
            .spawn(move || copy_in_order(&waiting, &app_events))
            .context("starting the clipboard thread")?;
        Ok(Self { copies })
    }

    /// Queues `text` for the clipboard. `source` says what copied it, for the log.
    pub fn copy(&self, text: String, source: String) -> Result<()> {
        self.copies
            .send(Copy { text, source })
            .ok()
            .context("the clipboard thread has stopped")
    }
}

/// Runs pbcopy for each copy, one at a time and in order. When several copies
/// are waiting, only the newest runs: the others would be replaced at once. So a
/// flood of copies (a program sending OSC 52 in a loop) runs one pbcopy at a time.
fn copy_in_order(waiting: &Receiver<Copy>, app_events: &Sender<AppEvent>) {
    while let Ok(oldest) = waiting.recv() {
        let newest = waiting.try_iter().last().unwrap_or(oldest);
        match run_pbcopy(&newest.text) {
            // Only the length: the text itself may be private.
            Ok(()) => log(format!(
                "put {} characters on the clipboard from {}",
                newest.text.chars().count(),
                newest.source
            )),
            Err(error) => {
                let _ = app_events.send(AppEvent::CopyFailed(format!("{error:#}")));
            }
        }
    }
}

fn run_pbcopy(text: &str) -> Result<()> {
    let mut pbcopy = Command::new(PBCOPY)
        // pbcopy reads its input in the locale's encoding. Without a UTF-8
        // locale, anything beyond ASCII ("café ✓") arrives garbled.
        .env("LC_ALL", "en_US.UTF-8")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("starting {PBCOPY}"))?;
    // The pipe closes when the taken stdin is dropped at the end of this
    // statement, which tells pbcopy the text is complete.
    pbcopy
        .stdin
        .take()
        .context("pbcopy has no stdin")?
        .write_all(text.as_bytes())
        .context("writing to pbcopy")?;
    let output = pbcopy.wait_with_output().context("waiting for pbcopy")?;
    if !output.status.success() {
        bail!(
            "pbcopy failed ({}): {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(())
}
