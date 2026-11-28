//! How claude tells dispatcher what it's doing, without scraping its screen.
//!
//! Every claude dispatcher starts gets extra hooks through `--settings` (the
//! user's own settings files are untouched). Each hook runs `dispatcher hook`,
//! which forwards the hook's JSON over a Unix socket to the running app.

use std::io::{Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::mpsc::Sender;
use std::time::Duration;

use anyhow::{Context, Result};
use serde_json::json;

use crate::agent_status::parse_hook_payload;
use crate::app_event::{AppEvent, SessionId};
use crate::logging::log;

/// Set on every claude process; hook commands inherit them.
pub const SOCKET_VAR: &str = "DISPATCHER_SOCKET";
pub const SESSION_VAR: &str = "DISPATCHER_SESSION";

/// The events dispatcher listens to (see `agent_status::transition`).
const HOOKED_EVENTS: &[&str] = &[
    "SessionStart",
    "UserPromptSubmit",
    "PreToolUse",
    "PostToolUse",
    "PermissionRequest",
    "Notification",
    "Stop",
    "StopFailure",
    "SessionEnd",
];
const HOOK_TIMEOUT_SECONDS: u64 = 5;
const CONNECTION_READ_TIMEOUT: Duration = Duration::from_secs(2);

/// The `--settings` value: one command hook per event, matching everything.
pub fn hook_settings_json(dispatcher_exe: &Path) -> String {
    let command = format!("{} hook", shell_quote(&dispatcher_exe.to_string_lossy()));
    let hook = json!([{ "hooks": [{ "type": "command", "command": command, "timeout": HOOK_TIMEOUT_SECONDS }] }]);
    let hooks: serde_json::Map<String, serde_json::Value> = HOOKED_EVENTS
        .iter()
        .map(|event| (event.to_string(), hook.clone()))
        .collect();
    json!({ "hooks": hooks }).to_string()
}

fn shell_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', r"'\''"))
}

/// The listening side, inside the app. The socket file is removed when this is dropped.
pub struct HookServer {
    pub socket_path: PathBuf,
}

impl Drop for HookServer {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.socket_path);
    }
}

pub fn start_hook_server(app_events: Sender<AppEvent>) -> Result<HookServer> {
    remove_sockets_of_dead_dispatchers();
    let socket_path = socket_path_for(std::process::id());
    // A leftover from an earlier process with the same pid.
    let _ = std::fs::remove_file(&socket_path);
    let listener = UnixListener::bind(&socket_path)
        .with_context(|| format!("listening for claude hooks on {}", socket_path.display()))?;
    let log_payloads = std::env::var("DISPATCHER_LOG_HOOKS").is_ok_and(|value| value == "1");
    std::thread::spawn(move || {
        for connection in listener.incoming() {
            match connection {
                Ok(stream) => receive_report(stream, &app_events, log_payloads),
                Err(error) => log(format!("hook connection failed: {error}")),
            }
        }
    });
    Ok(HookServer { socket_path })
}

fn socket_path_for(pid: u32) -> PathBuf {
    std::env::temp_dir().join(format!("{SOCKET_PREFIX}{pid}{SOCKET_SUFFIX}"))
}

const SOCKET_PREFIX: &str = "dispatcher-";
const SOCKET_SUFFIX: &str = ".sock";

/// A dispatcher that was killed (window closed, SIGKILL) can't remove its socket.
fn remove_sockets_of_dead_dispatchers() {
    let Ok(entries) = std::fs::read_dir(std::env::temp_dir()) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let pid = name
            .strip_prefix(SOCKET_PREFIX)
            .and_then(|rest| rest.strip_suffix(SOCKET_SUFFIX))
            .and_then(|pid| pid.parse::<i32>().ok());
        // SAFETY: kill with signal 0 only checks whether the process exists.
        if let Some(pid) = pid
            && unsafe { libc::kill(pid, 0) } != 0
            && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH)
        {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// One connection = one hook call: the session id on the first line, then the hook's JSON.
fn receive_report(mut stream: UnixStream, app_events: &Sender<AppEvent>, log_payloads: bool) {
    let _ = stream.set_read_timeout(Some(CONNECTION_READ_TIMEOUT));
    let mut message = String::new();
    if let Err(error) = stream.read_to_string(&mut message) {
        log(format!("reading a hook report failed: {error}"));
        return;
    }
    let Some((session_line, payload)) = message.split_once('\n') else {
        log(format!("malformed hook report: {message:?}"));
        return;
    };
    let Ok(session) = session_line.trim().parse::<SessionId>() else {
        log(format!(
            "hook report with a bad session id: {session_line:?}"
        ));
        return;
    };
    if log_payloads {
        log(format!("hook from session {session}: {}", payload.trim()));
    }
    match parse_hook_payload(payload) {
        Ok(event) => {
            let _ = app_events.send(AppEvent::ClaudeHook(session, event));
        }
        Err(error) => log(format!(
            "unreadable hook payload from session {session}: {error}"
        )),
    }
}

/// `dispatcher hook`: run by claude for every hooked event. Prints nothing on
/// stdout (claude would add it to its context) and fails loudly on stderr.
pub fn run_hook_client() -> ExitCode {
    match forward_hook_to_app() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("dispatcher hook: {error:#}");
            ExitCode::FAILURE
        }
    }
}

fn forward_hook_to_app() -> Result<()> {
    let socket = std::env::var(SOCKET_VAR).with_context(|| {
        format!("{SOCKET_VAR} is not set; was this claude started by dispatcher?")
    })?;
    let session =
        std::env::var(SESSION_VAR).with_context(|| format!("{SESSION_VAR} is not set"))?;
    let mut payload = String::new();
    std::io::stdin()
        .read_to_string(&mut payload)
        .context("reading the hook payload from stdin")?;
    let mut stream = UnixStream::connect(&socket)
        .with_context(|| format!("dispatcher isn't listening on {socket}"))?;
    stream
        .write_all(format!("{session}\n{payload}").as_bytes())
        .context("sending the hook to dispatcher")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_register_one_quoted_command_per_event() {
        let settings: serde_json::Value =
            serde_json::from_str(&hook_settings_json(Path::new("/opt/my apps/dispatcher")))
                .unwrap();
        let hooks = settings["hooks"].as_object().unwrap();
        assert_eq!(hooks.len(), HOOKED_EVENTS.len());
        let stop = &hooks["Stop"][0]["hooks"][0];
        assert_eq!(stop["type"], "command");
        assert_eq!(stop["command"], "'/opt/my apps/dispatcher' hook");
        assert_eq!(stop["timeout"], 5);
        assert!(hooks["PreToolUse"][0].get("matcher").is_none());
    }

    #[test]
    fn single_quotes_in_paths_are_escaped() {
        assert_eq!(shell_quote("/it's/here"), r"'/it'\''s/here'");
    }
}
