//! How claude tells dispatcher what it's doing, without scraping its screen.
//!
//! Every claude dispatcher starts gets extra hooks through `--settings` (the
//! user's own settings files are untouched). Each hook runs `dispatcher hook`,
//! which forwards the hook's JSON over a Unix socket to the running app.

use std::io::{Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use serde_json::json;

use crate::agent_status::parse_hook_payload;
use crate::app_event::{AppEvent, SessionId};
use crate::latency_log::SLOW_HOOK;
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
    std::thread::Builder::new()
        .name("hook listener".into())
        .spawn(move || {
            for connection in listener.incoming() {
                match connection {
                    Ok(stream) => {
                        receive_in_background(Arc::new(stream), &app_events, log_payloads)
                    }
                    Err(error) => log(format!("hook connection failed: {error}")),
                }
            }
        })
        .context("starting the thread that listens for claude hooks")?;
    Ok(HookServer { socket_path })
}

/// Each report on its own thread: one slow or stalled hook must not hold up the
/// others (claude waits for every hook it runs). The threads can finish out of
/// order; `connected_at` keeps the order for hooks claude runs one after another.
/// If the system refuses a thread, the report is read right here instead, so it
/// isn't lost and the listener keeps running.
fn receive_in_background(
    stream: Arc<UnixStream>,
    app_events: &Sender<AppEvent>,
    log_payloads: bool,
) {
    let connected_at = Instant::now();
    let report = {
        let stream = Arc::clone(&stream);
        let app_events = app_events.clone();
        move || receive_report(&stream, connected_at, &app_events, log_payloads)
    };
    if let Err(error) = std::thread::Builder::new()
        .name("hook report".into())
        .spawn(report)
    {
        log(format!(
            "couldn't start a thread for a hook report ({error}); reading it on the listener thread"
        ));
        receive_report(&stream, connected_at, app_events, log_payloads);
    }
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
fn receive_report(
    mut stream: &UnixStream,
    connected_at: Instant,
    app_events: &Sender<AppEvent>,
    log_payloads: bool,
) {
    let _ = stream.set_read_timeout(Some(CONNECTION_READ_TIMEOUT));
    let mut message = String::new();
    if let Err(error) = stream.read_to_string(&mut message) {
        log(format!(
            "reading a hook report failed after {} ms: {error}",
            connected_at.elapsed().as_millis()
        ));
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
    let reading = connected_at.elapsed();
    if reading > SLOW_HOOK {
        log(format!(
            "hook from session {session} took {} ms to arrive ({} KB)",
            reading.as_millis(),
            message.len() / 1024
        ));
    }
    if log_payloads {
        log(format!("hook from session {session}: {}", payload.trim()));
    }
    match parse_hook_payload(payload) {
        Ok(event) => {
            let _ = app_events.send(AppEvent::ClaudeHook(session, event, connected_at));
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
    forward_report(&socket, &session, std::io::stdin())
}

/// Connects before reading the payload: dispatcher orders reports by when they
/// connect, and reading a large payload first would make it look sent later.
fn forward_report(socket: &str, session: &str, mut payload: impl Read) -> Result<()> {
    let mut stream = UnixStream::connect(socket)
        .with_context(|| format!("dispatcher isn't listening on {socket}"))?;
    stream
        .write_all(format!("{session}\n").as_bytes())
        .context("sending the hook to dispatcher")?;
    std::io::copy(&mut payload, &mut stream).context("sending the hook to dispatcher")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent_status::HookEvent;

    /// Every hook server in one test process gets the same socket path (it's
    /// named after the process id), so tests that start one take turns.
    static HOOK_SERVER_TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn wait_for_hook_server_turn() -> std::sync::MutexGuard<'static, ()> {
        HOOK_SERVER_TURN
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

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
    fn a_stalled_hook_connection_does_not_hold_up_other_reports() {
        let _turn = wait_for_hook_server_turn();
        let (app_events, events) = std::sync::mpsc::channel();
        let server = start_hook_server(app_events).unwrap();
        // Connects and never sends anything, like a hook that hangs.
        let _stalled = UnixStream::connect(&server.socket_path).unwrap();
        let mut report = UnixStream::connect(&server.socket_path).unwrap();
        report
            .write_all(b"3\n{\"hook_event_name\":\"SessionStart\"}")
            .unwrap();
        drop(report);
        match events.recv_timeout(Duration::from_millis(500)) {
            Ok(AppEvent::ClaudeHook(3, HookEvent::SessionStart, _)) => {}
            _ => panic!("the report was held up behind the stalled connection"),
        }
    }

    #[test]
    fn reports_keep_the_order_their_hooks_started_in() {
        /// A payload claude is still writing to the hook's stdin.
        struct SlowPayload(&'static [u8]);
        impl Read for SlowPayload {
            fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
                if self.0.is_empty() {
                    return Ok(0);
                }
                std::thread::sleep(Duration::from_millis(100));
                let length = self.0.len().min(buffer.len());
                buffer[..length].copy_from_slice(&self.0[..length]);
                self.0 = &self.0[length..];
                Ok(length)
            }
        }
        fn next_report(events: &std::sync::mpsc::Receiver<AppEvent>) -> (HookEvent, Instant) {
            match events.recv_timeout(Duration::from_secs(1)) {
                Ok(AppEvent::ClaudeHook(_, event, sent_at)) => (event, sent_at),
                _ => panic!("expected a hook report"),
            }
        }
        let _turn = wait_for_hook_server_turn();
        let (app_events, events) = std::sync::mpsc::channel();
        let server = start_hook_server(app_events).unwrap();
        let socket = server.socket_path.to_string_lossy().into_owned();
        let started_first = {
            let socket = socket.clone();
            std::thread::spawn(move || {
                let payload = SlowPayload(br#"{"hook_event_name":"PostToolUse"}"#);
                forward_report(&socket, "3", payload)
            })
        };
        std::thread::sleep(Duration::from_millis(30));
        forward_report(&socket, "3", &br#"{"hook_event_name":"Stop"}"#[..]).unwrap();
        started_first.join().unwrap().unwrap();

        let (arrived_first, started_second_at) = next_report(&events);
        let (arrived_last, started_first_at) = next_report(&events);
        assert!(matches!(arrived_first, HookEvent::Stop { .. }));
        assert!(matches!(arrived_last, HookEvent::ToolFinished { .. }));
        assert!(
            started_first_at < started_second_at,
            "the report that arrived last was sent first"
        );
    }

    #[test]
    fn single_quotes_in_paths_are_escaped() {
        assert_eq!(shell_quote("/it's/here"), r"'/it'\''s/here'");
    }
}
