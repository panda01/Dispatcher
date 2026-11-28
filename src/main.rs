mod agent_status;
mod app;
mod app_event;
mod claude_hooks;
mod host_colors;
mod host_terminal;
mod input_encoding;
mod logging;
mod paths;
mod prompt;
mod pty_events;
mod pty_session;
mod spawn_spec;
mod terminal_view;
mod ui;
mod workspace;

use std::io::stdout;
use std::process::ExitCode;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use crossterm::execute;
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use ratatui::layout::Rect;

use crate::app::{App, ClaudeLaunch};
use crate::app_event::AppEvent;
use crate::logging::log;

/// Redraws are capped at ~120 per second; bursts of output merge into one frame.
const FRAME_INTERVAL: Duration = Duration::from_millis(8);
/// How often an idle screen is redrawn, so elapsed-time labels stay current.
const CLOCK_TICK: Duration = Duration::from_secs(1);
/// Upper bound on events handled between two frames, so a flood of output can't starve drawing.
const MAX_EVENTS_PER_FRAME: usize = 2048;

type HostTerminal = Terminal<CrosstermBackend<std::io::Stdout>>;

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
    let cwd = std::env::current_dir().context("reading the current directory")?;

    host_terminal::install_panic_hook();
    host_terminal::enter_raw_mode().context("switching the terminal to raw mode")?;
    let host = host_colors::query_host_terminal();
    let result = host_terminal::enter_ui(host.supports_kitty_keyboard)
        .context("preparing the terminal")
        .and_then(|()| run_ui(launched_at, host, &cwd));
    host_terminal::restore();
    result
}

fn run_ui(
    launched_at: Instant,
    host: host_colors::HostTerminalInfo,
    cwd: &std::path::Path,
) -> Result<()> {
    let mut terminal =
        Terminal::new(CrosstermBackend::new(stdout())).context("starting ratatui")?;
    let (app_events, events) = mpsc::channel();
    spawn_input_thread(app_events.clone());
    let hook_server = claude_hooks::start_hook_server(app_events.clone())?;
    let dispatcher_exe = std::env::current_exe()
        .context("finding dispatcher's own executable for claude's hooks")?;
    let claude_launch = ClaudeLaunch {
        settings_json: claude_hooks::hook_settings_json(&dispatcher_exe),
        socket_path: hook_server.socket_path.clone(),
    };

    let size = terminal.size().context("reading the terminal size")?;
    let mut app = App::new(
        host,
        app_events,
        claude_launch,
        Rect::new(0, 0, size.width, size.height),
        cwd,
    );
    let result = run_event_loop(&mut terminal, &mut app, events, launched_at);
    app.shutdown();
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
                Ok(input) => AppEvent::Input(input),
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

fn run_event_loop(
    terminal: &mut HostTerminal,
    app: &mut App,
    events: Receiver<AppEvent>,
    launched_at: Instant,
) -> Result<()> {
    let mut needs_draw = true;
    let mut last_draw: Option<Instant> = None;
    let mut cursor_style = None;

    while !app.should_quit {
        let frame_due = last_draw.is_none_or(|drawn| drawn.elapsed() >= FRAME_INTERVAL);
        if needs_draw && frame_due {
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
            if last_draw.is_none() {
                log(format!(
                    "first frame drawn {} ms after launch",
                    launched_at.elapsed().as_millis()
                ));
            }
            last_draw = Some(Instant::now());
            needs_draw = false;
        }

        let wait = match (needs_draw, last_draw) {
            (true, Some(drawn)) => FRAME_INTERVAL.saturating_sub(drawn.elapsed()),
            _ => CLOCK_TICK,
        };
        match events.recv_timeout(wait) {
            Ok(event) => {
                app.handle(event);
                for event in events.try_iter().take(MAX_EVENTS_PER_FRAME) {
                    app.handle(event);
                }
                needs_draw = true;
            }
            // Nothing happened for a while: redraw anyway so "up 42m" style clocks move.
            Err(RecvTimeoutError::Timeout) => needs_draw = true,
            Err(RecvTimeoutError::Disconnected) => bail!("every event source stopped unexpectedly"),
        }
    }
    Ok(())
}
