mod agent_status;
mod app;
mod app_event;
mod claude_hooks;
mod clipboard;
mod frame_writer;
mod host_colors;
mod host_terminal;
mod input_encoding;
mod latency_log;
mod logging;
mod mouse_selection;
mod paths;
mod projects;
mod prompt;
mod pty_events;
mod pty_session;
mod spawn_spec;
mod terminal_view;
mod ui;
mod workspace;
mod worktree;

use std::process::ExitCode;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use crossterm::execute;
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use ratatui::layout::Rect;
use signal_hook::consts::{SIGHUP, SIGTERM};
use signal_hook::iterator::Signals;

use crate::app::{App, ClaudeLaunch};
use crate::app_event::AppEvent;
use crate::clipboard::Clipboard;
use crate::frame_writer::{FIRST_FRAME, FrameSender, FrameWriter};
use crate::host_terminal::HostOutput;
use crate::logging::log;
use crate::projects::ProjectStore;

/// Redraws are capped at ~120 per second; bursts of output merge into one frame.
/// A new frame also waits until the host has taken the previous one.
const FRAME_INTERVAL: Duration = Duration::from_millis(8);
/// How often an idle screen is redrawn, so elapsed-time labels stay current.
const CLOCK_TICK: Duration = Duration::from_secs(1);
/// Upper bound on events handled between two frames, so a flood of output can't starve drawing.
const MAX_EVENTS_PER_FRAME: usize = 2048;

type HostTerminal = Terminal<CrosstermBackend<FrameWriter>>;

fn main() -> ExitCode {
    if std::env::args().nth(1).as_deref() == Some("hook") {
        return claude_hooks::run_hook_client();
    }
    let launched_at = Instant::now();
    match run(launched_at) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            log(format!("fatal: {error:#}"));
            eprintln!("dispatcher: {error:#}");
            ExitCode::FAILURE
        }
    }
}

fn run(launched_at: Instant) -> Result<()> {
    logging::init()?;
    log("starting");
    log(latency_log::thresholds_line());
    let cwd = std::env::current_dir().context("reading the current directory")?;
    // Before the UI takes over the terminal, so a broken file is reported plainly.
    let projects = ProjectStore::load(&paths::projects_file()?)?;

    host_terminal::install_panic_hook();
    host_terminal::enter_raw_mode().context("switching the terminal to raw mode")?;
    let host = host_colors::query_host_terminal();
    let result = host_terminal::enter_ui(host.supports_kitty_keyboard)
        .context("preparing the terminal")
        .and_then(|()| run_ui(launched_at, host, &cwd, projects));
    host_terminal::restore();
    result
}

fn run_ui(
    launched_at: Instant,
    host: host_colors::HostTerminalInfo,
    cwd: &std::path::Path,
    projects: ProjectStore,
) -> Result<()> {
    let (app_events, events) = mpsc::channel();
    let (frame_writer, mut frame_sender) = frame_writer::start(HostOutput, app_events.clone())?;
    let mut terminal =
        Terminal::new(CrosstermBackend::new(frame_writer)).context("starting ratatui")?;
    spawn_input_thread(app_events.clone());
    spawn_signal_thread(app_events.clone())?;
    let hook_server = claude_hooks::start_hook_server(app_events.clone())?;
    let dispatcher_exe = std::env::current_exe()
        .context("finding dispatcher's own executable for claude's hooks")?;
    let claude_launch = ClaudeLaunch {
        settings_json: claude_hooks::hook_settings_json(&dispatcher_exe),
        socket_path: hook_server.socket_path.clone(),
    };

    let size = terminal.size().context("reading the terminal size")?;
    let clipboard = Clipboard::start(app_events.clone())?;
    let mut app = App::new(
        host,
        app_events,
        clipboard,
        claude_launch,
        Rect::new(0, 0, size.width, size.height),
        cwd,
        projects,
    );
    let result = run_event_loop(
        &mut terminal,
        &mut frame_sender,
        &mut app,
        events,
        launched_at,
    );
    app.shutdown();
    // The host terminal is restored after this returns, so every frame must be out first.
    frame_sender.finish();
    result?;
    match app.fatal_error.take() {
        Some(message) => bail!(message),
        None => Ok(()),
    }
}

fn spawn_input_thread(app_events: Sender<AppEvent>) {
    std::thread::spawn(move || {
        loop {
            let event = match crossterm::event::read() {
                Ok(input) => AppEvent::Input(input, Instant::now()),
                Err(error) => {
                    let _ = app_events.send(AppEvent::InputFailed(error.to_string()));
                    return;
                }
            };
            if app_events.send(event).is_err() {
                return;
            }
        }
    });
}

/// Closing the iTerm2 tab sends SIGHUP, and `kill` sends SIGTERM. By default
/// either ends dispatcher on the spot: the terminal isn't restored and children
/// that ignore SIGHUP keep running. Here both quit through the normal shutdown.
/// Registered before any child starts. Children still get the default actions,
/// because caught signals are reset when a child execs.
fn spawn_signal_thread(app_events: Sender<AppEvent>) -> Result<()> {
    let mut signals =
        Signals::new([SIGHUP, SIGTERM]).context("listening for SIGHUP and SIGTERM")?;
    std::thread::Builder::new()
        .name("signals".into())
        .spawn(move || {
            for signal in signals.forever() {
                let name = if signal == SIGHUP {
                    "SIGHUP"
                } else {
                    "SIGTERM"
                };
                if app_events.send(AppEvent::QuitSignal(name)).is_err() {
                    return;
                }
            }
        })
        .context("starting the signal thread")?;
    Ok(())
}

fn run_event_loop(
    terminal: &mut HostTerminal,
    frame_sender: &mut FrameSender,
    app: &mut App,
    events: Receiver<AppEvent>,
    launched_at: Instant,
) -> Result<()> {
    let mut needs_draw = true;
    let mut last_draw: Option<Instant> = None;
    // While the frame writer is still sending a frame, the next one waits.
    let mut frame_in_flight = false;
    let mut cursor_style = None;

    while !app.should_quit {
        let frame_due =
            !frame_in_flight && last_draw.is_none_or(|drawn| drawn.elapsed() >= FRAME_INTERVAL);
        if needs_draw && frame_due {
            let render_started = Instant::now();
            let mut cursor = None;
            terminal
                .draw(|frame| cursor = app.draw(frame))
                .context("drawing the screen")?;
            if let Some(placement) = cursor
                && cursor_style != Some(placement.style)
            {
                execute!(terminal.backend_mut(), placement.style)
                    .context("setting the cursor shape")?;
                cursor_style = Some(placement.style);
            }
            let frame = frame_sender.send_frame()?;
            app.frame_rendered(frame, render_started.elapsed());
            frame_in_flight = true;
            last_draw = Some(Instant::now());
            needs_draw = false;
        }

        let wait = match (needs_draw && !frame_in_flight, last_draw) {
            (true, Some(drawn)) => FRAME_INTERVAL.saturating_sub(drawn.elapsed()),
            // Otherwise the next event wakes the loop: a key, output, or the frame being written.
            _ => CLOCK_TICK,
        };
        match events.recv_timeout(wait) {
            Ok(first) => {
                let batch =
                    std::iter::once(first).chain(events.try_iter().take(MAX_EVENTS_PER_FRAME));
                for event in batch {
                    match &event {
                        AppEvent::FrameWritten(written) => {
                            frame_in_flight = false;
                            if written.frame == FIRST_FRAME {
                                log(format!(
                                    "first frame drawn {} ms after launch",
                                    launched_at.elapsed().as_millis()
                                ));
                            }
                        }
                        _ => needs_draw = true,
                    }
                    app.handle(event);
                }
            }
            // Nothing happened for a while: redraw anyway so "up 42m" style clocks move.
            Err(RecvTimeoutError::Timeout) => needs_draw = true,
            Err(RecvTimeoutError::Disconnected) => bail!("every event source stopped unexpectedly"),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sigterm_asks_the_app_to_quit() {
        let (app_events, events) = mpsc::channel();
        spawn_signal_thread(app_events).unwrap();
        signal_hook::low_level::raise(SIGTERM).unwrap();
        match events.recv_timeout(Duration::from_secs(2)) {
            Ok(AppEvent::QuitSignal("SIGTERM")) => {}
            _ => panic!("expected QuitSignal(\"SIGTERM\")"),
        }
    }
}
